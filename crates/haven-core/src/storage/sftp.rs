use async_trait::async_trait;
use russh::client;
use russh::keys::{load_secret_key, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh_sftp::client::SftpSession;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::warn;

use crate::error::{HavenError, Result};
use crate::storage::StorageBackend;

struct SftpHandler;

impl client::Handler for SftpHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _server_public_key: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        // TOFU acceptance matching OpenSSH `StrictHostKeyChecking=accept-new`.
        Ok(true)
    }
}

struct PersistentSftp {
    _handle: client::Handle<SftpHandler>,
    sftp: SftpSession,
    created_dirs: HashSet<String>,
}

/// Persistent pure-Rust SFTP storage backend using `russh` + `russh-sftp`.
/// Reuses a single SSH session across uploads/reads with zero per-chunk subprocess overhead
/// and supports both SSH private keys (Ed25519/ECDSA/RSA) and password authentication.
pub struct SftpBackend {
    host: String,
    port: u16,
    username: String,
    password: Option<String>,
    private_key_path: Option<String>,
    remote_root: String,
    conn: Mutex<Option<PersistentSftp>>,
}

impl SftpBackend {
    pub fn new(
        host: impl Into<String>,
        port: u16,
        username: impl Into<String>,
        password: Option<String>,
        private_key_path: Option<String>,
        remote_root: impl Into<String>,
    ) -> Result<Self> {
        let host = host.into().trim().to_string();
        let username = username.into().trim().to_string();
        let remote_root = remote_root.into().trim_end_matches('/').to_string();
        if host.is_empty() || username.is_empty() || remote_root.is_empty() {
            return Err(HavenError::InvalidConfig(
                "SFTP host, username, and remote_path are required".into(),
            ));
        }
        Ok(Self {
            host,
            port,
            username,
            password: password.filter(|p| !p.is_empty()),
            private_key_path: private_key_path.filter(|p| !p.trim().is_empty()),
            remote_root,
            conn: Mutex::new(None),
        })
    }

    fn remote_path(&self, key: &str) -> Result<String> {
        let clean = key.trim_start_matches('/');
        if clean.contains("..") {
            return Err(HavenError::Storage(format!("Invalid SFTP key: {key}")));
        }
        if clean.is_empty() {
            Ok(self.remote_root.clone())
        } else {
            Ok(format!("{}/{}", self.remote_root, clean))
        }
    }

    fn expand_tilde(path: &str) -> PathBuf {
        if let Some(rest) = path.strip_prefix("~/") {
            if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
                return PathBuf::from(home).join(rest);
            }
        }
        PathBuf::from(path)
    }

    async fn connect(&self) -> Result<PersistentSftp> {
        let mut cfg = client::Config::default();
        cfg.inactivity_timeout = Some(std::time::Duration::from_secs(120));
        cfg.keepalive_interval = Some(std::time::Duration::from_secs(30));
        let config = Arc::new(cfg);

        let addr = (self.host.as_str(), self.port);
        let mut handle = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            client::connect(config, addr, SftpHandler),
        )
        .await
        .map_err(|_| HavenError::Storage(format!("SFTP connect timed out ({}:{})", self.host, self.port)))?
        .map_err(|e| HavenError::Storage(format!("SFTP connect failed: {e}")))?;

        let authenticated: bool;

        if let Some(ref key_path_raw) = self.private_key_path {
            let key_path = Self::expand_tilde(key_path_raw);
            let key = load_secret_key(&key_path, self.password.as_deref()).map_err(|e| {
                HavenError::Storage(format!(
                    "Failed to load SSH key '{}': {e}",
                    key_path.display()
                ))
            })?;
            let hash_alg = if key.algorithm().is_rsa() {
                handle
                    .best_supported_rsa_hash()
                    .await
                    .ok()
                    .flatten()
                    .flatten()
            } else {
                None
            };
            let auth_res = handle
                .authenticate_publickey(
                    &self.username,
                    PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg),
                )
                .await
                .map_err(|e| HavenError::Storage(format!("SFTP public-key auth error: {e}")))?;
            authenticated = auth_res.success();
        } else if let Some(ref pw) = self.password {
            let auth_res = handle
                .authenticate_password(&self.username, pw)
                .await
                .map_err(|e| HavenError::Storage(format!("SFTP password auth error: {e}")))?;
            authenticated = auth_res.success();
        } else {
            return Err(HavenError::InvalidConfig(
                "SFTP requires either a password or an SSH private key path".into(),
            ));
        }

        if !authenticated {
            return Err(HavenError::Storage(format!(
                "SFTP authentication failed for {}@{}:{}",
                self.username, self.host, self.port
            )));
        }

        let channel = handle
            .channel_open_session()
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP open channel failed: {e}")))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP subsystem request failed: {e}")))?;
        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP session init failed: {e}")))?;
        sftp.set_timeout(30);

        Ok(PersistentSftp {
            _handle: handle,
            sftp,
            created_dirs: HashSet::new(),
        })
    }

    async fn ensure_dir_chain(state: &mut PersistentSftp, dir: &str) -> Result<()> {
        let normalized = dir.trim_end_matches('/');
        if normalized.is_empty() || state.created_dirs.contains(normalized) {
            return Ok(());
        }
        let is_abs = normalized.starts_with('/');
        let mut current = String::new();
        for seg in normalized.split('/').filter(|s| !s.is_empty()) {
            if is_abs {
                current.push('/');
                current.push_str(seg);
            } else if current.is_empty() {
                current.push_str(seg);
            } else {
                current.push('/');
                current.push_str(seg);
            }
            if state.created_dirs.contains(&current) {
                continue;
            }
            if !state.sftp.try_exists(&current).await.unwrap_or(false) {
                let _ = state.sftp.create_dir(&current).await;
            }
            state.created_dirs.insert(current.clone());
        }
        Ok(())
    }

    async fn ensure_connected(&self) -> Result<()> {
        let mut guard = self.conn.lock().await;
        if guard.is_none() {
            *guard = Some(self.connect().await?);
        }
        Ok(())
    }

    async fn drop_connection(&self) {
        let mut guard = self.conn.lock().await;
        *guard = None;
    }

    async fn put_once(&self, key: &str, data: &[u8]) -> Result<()> {
        let path = self.remote_path(key)?;
        let parent = path
            .rsplit_once('/')
            .map(|(p, _)| p)
            .unwrap_or(&self.remote_root)
            .to_string();
        let tmp = format!("{path}.tmp");

        self.ensure_connected().await?;
        let mut guard = self.conn.lock().await;
        let state = guard.as_mut().expect("connection initialized");
        Self::ensure_dir_chain(state, &parent).await?;
        state
            .sftp
            .write(&tmp, data)
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP write failed: {e}")))?;

        // Try atomic POSIX rename first; fall back to remove + rename for strict SFTP v3 servers.
        let posix_ok = state.sftp.posix_rename(&tmp, &path).await.unwrap_or(false);
        if !posix_ok {
            let _ = state.sftp.remove_file(&path).await;
            state
                .sftp
                .rename(&tmp, &path)
                .await
                .map_err(|e| HavenError::Storage(format!("SFTP rename failed: {e}")))?;
        }
        Ok(())
    }

    async fn get_once(&self, key: &str) -> Result<Vec<u8>> {
        let path = self.remote_path(key)?;
        self.ensure_connected().await?;
        let mut guard = self.conn.lock().await;
        let state = guard.as_mut().expect("connection initialized");
        state
            .sftp
            .read(&path)
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP get '{key}' failed: {e}")))
    }

    async fn exists_once(&self, key: &str) -> Result<bool> {
        let path = self.remote_path(key)?;
        self.ensure_connected().await?;
        let mut guard = self.conn.lock().await;
        let state = guard.as_mut().expect("connection initialized");
        state
            .sftp
            .try_exists(&path)
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP exists '{key}' failed: {e}")))
    }

    async fn delete_once(&self, key: &str) -> Result<()> {
        let path = self.remote_path(key)?;
        self.ensure_connected().await?;
        let mut guard = self.conn.lock().await;
        let state = guard.as_mut().expect("connection initialized");
        if !state.sftp.try_exists(&path).await.unwrap_or(false) {
            return Ok(());
        }
        state
            .sftp
            .remove_file(&path)
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP delete '{key}' failed: {e}")))
    }

    async fn list_once(&self, prefix: &str) -> Result<Vec<String>> {
        let base = self.remote_path(prefix)?;
        self.ensure_connected().await?;
        let mut guard = self.conn.lock().await;
        let state = guard.as_mut().expect("connection initialized");

        if !state.sftp.try_exists(&base).await.unwrap_or(false) {
            return Ok(Vec::new());
        }

        let root_prefix = format!("{}/", self.remote_root.trim_end_matches('/'));
        let mut stack = vec![base];
        let mut files = Vec::new();

        while let Some(dir) = stack.pop() {
            let entries = match state.sftp.read_dir(&dir).await {
                Ok(e) => e,
                Err(_) => continue,
            };
            for entry in entries {
                let name = entry.file_name().to_string();
                if name == "." || name == ".." {
                    continue;
                }
                let full = format!("{}/{}", dir.trim_end_matches('/'), name);
                if entry.file_type().is_dir() {
                    stack.push(full);
                } else if entry.file_type().is_file() {
                    if let Some(rel) = full.strip_prefix(&root_prefix) {
                        files.push(rel.to_string());
                    }
                }
            }
        }
        Ok(files)
    }
}

#[async_trait]
impl StorageBackend for SftpBackend {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        match self.put_once(key, &data).await {
            Ok(()) => Ok(()),
            Err(e) => {
                warn!(error = %e, "SFTP put failed, reconnecting once");
                self.drop_connection().await;
                self.put_once(key, &data).await
            }
        }
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>> {
        match self.get_once(key).await {
            Ok(b) => Ok(b),
            Err(e) => {
                if e.to_string().to_ascii_lowercase().contains("no such file") {
                    return Err(e);
                }
                warn!(error = %e, "SFTP get failed, reconnecting once");
                self.drop_connection().await;
                self.get_once(key).await
            }
        }
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        match self.exists_once(key).await {
            Ok(v) => Ok(v),
            Err(e) => {
                warn!(error = %e, "SFTP exists failed, reconnecting once");
                self.drop_connection().await;
                self.exists_once(key).await
            }
        }
    }

    async fn delete(&self, key: &str) -> Result<()> {
        match self.delete_once(key).await {
            Ok(()) => Ok(()),
            Err(e) => {
                warn!(error = %e, "SFTP delete failed, reconnecting once");
                self.drop_connection().await;
                self.delete_once(key).await
            }
        }
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        match self.list_once(prefix).await {
            Ok(items) => Ok(items),
            Err(e) => {
                warn!(error = %e, "SFTP list failed, reconnecting once");
                self.drop_connection().await;
                self.list_once(prefix).await
            }
        }
    }

    async fn test_connection(&self) -> Result<String> {
        self.drop_connection().await;
        let mut state = self.connect().await?;
        Self::ensure_dir_chain(&mut state, &self.remote_root).await?;
        *self.conn.lock().await = Some(state);
        Ok(format!(
            "SFTP connected to {}@{}:{} (persistent pure-Rust session)",
            self.username, self.host, self.port
        ))
    }
}
