use async_trait::async_trait;
use std::path::PathBuf;

use crate::error::{HavenError, Result};
use crate::storage::local::LocalBackend;
use crate::storage::StorageBackend;

/// SMB / NAS storage backend.
/// On Windows 11, supports UNC paths (`\\nas\backups\haven`) directly and optionally mounts
/// credentials via `net use`. On Linux, operates on mounted CIFS/SMB paths (`/mnt/nas/haven`).
pub struct SmbBackend {
    share_path: String,
    username: Option<String>,
    password: Option<String>,
    domain: Option<String>,
    inner: LocalBackend,
}

impl SmbBackend {
    pub fn new(
        share_path: impl Into<String>,
        username: Option<String>,
        password: Option<String>,
        domain: Option<String>,
    ) -> Result<Self> {
        let share_path = share_path.into();
        if share_path.trim().is_empty() {
            return Err(HavenError::InvalidConfig("SMB share path cannot be empty".into()));
        }
        let inner = LocalBackend::new(PathBuf::from(&share_path))?;
        Ok(Self {
            share_path,
            username,
            password,
            domain,
            inner,
        })
    }

    async fn ensure_connected(&self) -> Result<()> {
        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            if let Some(ref user) = self.username {
                let full_user = match &self.domain {
                    Some(d) if !d.is_empty() => format!("{d}\\{user}"),
                    _ => user.clone(),
                };
                let mut cmd = tokio::process::Command::new("net");
                cmd.creation_flags(CREATE_NO_WINDOW);
                cmd.args(["use", &self.share_path]);
                if let Some(ref pass) = self.password {
                    cmd.arg(pass);
                }
                cmd.arg(format!("/user:{full_user}"));
                cmd.arg("/persistent:no");
                let _ = cmd.output().await;
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (&self.username, &self.password, &self.domain);
        }
        Ok(())
    }
}

#[async_trait]
impl StorageBackend for SmbBackend {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        self.ensure_connected().await?;
        self.inner.put(key, data).await
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>> {
        self.ensure_connected().await?;
        self.inner.get(key).await
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        self.ensure_connected().await?;
        self.inner.exists(key).await
    }

    async fn delete(&self, key: &str) -> Result<()> {
        self.ensure_connected().await?;
        self.inner.delete(key).await
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        self.ensure_connected().await?;
        self.inner.list(prefix).await
    }

    async fn test_connection(&self) -> Result<String> {
        self.ensure_connected().await?;
        self.inner.test_connection().await?;
        Ok(format!("SMB/NAS share reachable at {}", self.share_path))
    }
}
