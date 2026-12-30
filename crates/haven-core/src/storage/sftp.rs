use async_trait::async_trait;
use russh::client;
use russh::keys::{load_secret_key, HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh_sftp::client::SftpSession;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::warn;

use crate::error::{HavenError, Result};
use crate::storage::StorageBackend;

/// Persistent known-hosts store path under Haven's data directory.
fn known_hosts_path() -> PathBuf {
    crate::default_data_dir().join("known_hosts.json")
}

/// Verify an SSH server host key fingerprint against an optional explicitly configured
/// fingerprint or the persistent `known_hosts.json` store.
///
/// - If `expected_fp` is `Some(exp)` (non-empty), `presented_fp` must match it (case-insensitive).
/// - Else if `host_port` is already pinned in `known_hosts.json`, `presented_fp` must match it.
/// - Else if `allow_tofu_pin` is `true` (used strictly by `test_connection()`), pin it and allow.
/// - Otherwise reject unseen hosts until verified via `Test Connection` or explicit pinning.
pub fn verify_host_key(
    store_path: &Path,
    host_port: &str,
    presented_fp: &str,
    expected_fp: Option<&str>,
    allow_tofu_pin: bool,
) -> Result<()> {
    let presented = presented_fp.trim();
    if presented.is_empty() {
        return Err(HavenError::Storage(format!(
            "SFTP server '{host_port}' presented an empty host key fingerprint"
        )));
    }

    if let Some(exp) = expected_fp.map(str::trim).filter(|s| !s.is_empty()) {
        if !presented.eq_ignore_ascii_case(exp) {
            return Err(HavenError::Storage(format!(
                "SFTP host key mismatch for '{host_port}': expected '{exp}', server presented '{presented}'"
            )));
        }
        return Ok(());
    }

    let mut known: HashMap<String, String> = if store_path.exists() {
        let raw = std::fs::read_to_string(store_path).map_err(|e| {
            HavenError::Storage(format!("Failed to read SFTP known_hosts store: {e}"))
        })?;
        serde_json::from_str(&raw).map_err(|e| {
            HavenError::Storage(format!("Corrupt SFTP known_hosts store: {e}"))
        })?
    } else {
        HashMap::new()
    };

    if let Some(pinned) = known.get(host_port) {
        if !presented.eq_ignore_ascii_case(pinned) {
            return Err(HavenError::Storage(format!(
                "SFTP host key CHANGED for '{host_port}' (possible MITM attack!): pinned '{pinned}', server presented '{presented}'"
            )));
        }
        return Ok(());
    }

    if allow_tofu_pin {
        if let Some(parent) = store_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                HavenError::Storage(format!("Failed to create known_hosts directory: {e}"))
            })?;
        }
        known.insert(host_port.to_string(), presented.to_string());
        let raw = serde_json::to_vec_pretty(&known)?;
        let tmp = store_path.with_extension("json.tmp");
        std::fs::write(&tmp, raw)?;
        crate::storage::local::atomic_replace(&tmp, store_path)?;
        return Ok(());
    }

    Err(HavenError::Storage(format!(
        "Unrecognized SFTP host key for '{host_port}' ({presented}). Run 'Test Connection' once to trust and pin this host, or enter the SHA256 fingerprint in the job settings."
    )))
}

struct SftpHandler {
    host_port: String,
    expected_fp: Option<String>,
    allow_tofu_pin: bool,
    store_path: PathBuf,
    last_error: Arc<std::sync::Mutex<Option<String>>>,
}

impl client::Handler for SftpHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        let presented = server_public_key
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string();
        match verify_host_key(
            &self.store_path,
            &self.host_port,
            &presented,
            self.expected_fp.as_deref(),
            self.allow_tofu_pin,
        ) {
            Ok(()) => Ok(true),
            Err(e) => {
                if let Ok(mut guard) = self.last_error.lock() {
                    *guard = Some(e.to_string());
                }
                Ok(false)
            }
        }
    }
}

struct PersistentSftp {
    _handle: client::Handle<SftpHandler>,
    sftp: SftpSession,
    created_dirs: HashSet<String>,
}

/// Persistent pure-Rust SFTP storage backend using `russh` + `russh-sftp`.
/// Enforces pinned SSH host-key verification and propagates remote directory/stat errors.
pub struct SftpBackend {
    host: String,
    port: u16,
    username: String,
    password: Option<String>,
    private_key_path: Option<String>,
    remote_root: String,
    host_key_fingerprint: Option<String>,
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
        host_key_fingerprint: Option<String>,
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
            host_key_fingerprint: host_key_fingerprint.filter(|f| !f.trim().is_empty()),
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

    async fn connect(&self, allow_tofu_pin: bool) -> Result<PersistentSftp> {
        let mut cfg = client::Config::default();
        cfg.inactivity_timeout = Some(std::time::Duration::from_secs(120));
        cfg.keepalive_interval = Some(std::time::Duration::from_secs(30));
        let config = Arc::new(cfg);

        let last_key_err: Arc<std::sync::Mutex<Option<String>>> =
            Arc::new(std::sync::Mutex::new(None));
        let handler = SftpHandler {
            host_port: format!("{}:{}", self.host, self.port),
            expected_fp: self.host_key_fingerprint.clone(),
            allow_tofu_pin,
            store_path: known_hosts_path(),
            last_error: Arc::clone(&last_key_err),
        };

        let addr = (self.host.as_str(), self.port);
        let mut handle = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            client::connect(config, addr, handler),
        )
        .await
        .map_err(|_| {
            HavenError::Storage(format!("SFTP connect timed out ({}:{})", self.host, self.port))
        })?
        .map_err(|e| {
            if let Ok(g) = last_key_err.lock() {
                if let Some(ref msg) = *g {
                    return HavenError::Storage(msg.clone());
                }
            }
            HavenError::Storage(format!("SFTP connect failed: {e}"))
        })?;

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
            let exists = state
                .sftp
                .try_exists(&current)
                .await
                .map_err(|e| HavenError::Storage(format!("SFTP stat '{current}' failed: {e}")))?;
            if !exists {
                state.sftp.create_dir(&current).await.map_err(|e| {
                    HavenError::Storage(format!("SFTP mkdir '{current}' failed: {e}"))
                })?;
            }
            state.created_dirs.insert(current.clone());
        }
        Ok(())
    }

    async fn ensure_connected(&self) -> Result<()> {
        let mut guard = self.conn.lock().await;
        if guard.is_none() {
            *guard = Some(self.connect(false).await?);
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

        let posix_ok = state.sftp.posix_rename(&tmp, &path).await.unwrap_or(false);
        if !posix_ok {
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
        let exists = state
            .sftp
            .try_exists(&path)
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP stat '{key}' failed: {e}")))?;
        if !exists {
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

        let exists = state
            .sftp
            .try_exists(&base)
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP stat prefix '{prefix}' failed: {e}")))?;
        if !exists {
            return Ok(Vec::new());
        }

        let root_prefix = format!("{}/", self.remote_root.trim_end_matches('/'));
        let mut stack = vec![base];
        let mut files = Vec::new();

        while let Some(dir) = stack.pop() {
            let entries = state
                .sftp
                .read_dir(&dir)
                .await
                .map_err(|e| HavenError::Storage(format!("SFTP read_dir '{dir}' failed: {e}")))?;
            for entry in entries {
                let name = entry.file_name().to_string();
                if name == "." || name == ".." {
                    continue;
                }
                let full = format!("{}/{}", dir.trim_end_matches('/'), name);
                if entry.file_type().is_dir() {
                    stack.push(full);
                } else if entry.file_type().is_file() {
                    let rel = full.strip_prefix(&root_prefix).ok_or_else(|| {
                        HavenError::Storage(format!("Unexpected SFTP path '{full}'"))
                    })?;
                    files.push(rel.to_string());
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
            Err(e) if is_host_key_error(&e) => Err(e),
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
            Err(e) if is_host_key_error(&e) => Err(e),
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
            Err(e) if is_host_key_error(&e) => Err(e),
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
            Err(e) if is_host_key_error(&e) => Err(e),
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
            Err(e) if is_host_key_error(&e) => Err(e),
            Err(e) => {
                warn!(error = %e, "SFTP list failed, reconnecting once");
                self.drop_connection().await;
                self.list_once(prefix).await
            }
        }
    }

    async fn test_connection(&self) -> Result<String> {
        self.drop_connection().await;
        // Allow explicit TOFU host-key pinning only during manual connection test.
        let mut state = self.connect(true).await?;
        Self::ensure_dir_chain(&mut state, &self.remote_root).await?;
        *self.conn.lock().await = Some(state);
        Ok(format!(
            "SFTP connected to {}@{}:{} (host key verified & pinned)",
            self.username, self.host, self.port
        ))
    }
}

fn is_host_key_error(err: &HavenError) -> bool {
    let s = err.to_string().to_ascii_lowercase();
    s.contains("host key")
}
