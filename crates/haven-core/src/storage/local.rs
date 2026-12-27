use async_trait::async_trait;
use std::path::{Path, PathBuf};
use tokio::fs;
use uuid::Uuid;

use crate::error::{HavenError, Result};
use crate::storage::StorageBackend;

/// Local disk & removable USB drive storage backend with atomic temp-file writes.
pub struct LocalBackend {
    root: PathBuf,
}

impl LocalBackend {
    pub fn new(root: impl AsRef<Path>) -> Result<Self> {
        let p = root.as_ref().to_path_buf();
        if p.as_os_str().is_empty() {
            return Err(HavenError::InvalidConfig("Local path cannot be empty".into()));
        }
        Ok(Self { root: p })
    }

    fn resolve(&self, key: &str) -> Result<PathBuf> {
        let clean = key.trim_start_matches('/');
        if clean.contains("..") {
            return Err(HavenError::Storage(format!("Invalid storage key: {key}")));
        }
        Ok(self.root.join(clean))
    }
}

#[async_trait]
impl StorageBackend for LocalBackend {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        let target = self.resolve(key)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).await?;
        }
        let tmp = target.with_extension(format!("tmp-{}", Uuid::new_v4().simple()));
        fs::write(&tmp, data).await?;
        fs::rename(&tmp, &target).await?;
        Ok(())
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>> {
        let target = self.resolve(key)?;
        fs::read(&target)
            .await
            .map_err(|e| HavenError::Storage(format!("Read '{key}' failed: {e}")))
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        let target = self.resolve(key)?;
        Ok(fs::try_exists(&target).await.unwrap_or(false))
    }

    async fn delete(&self, key: &str) -> Result<()> {
        let target = self.resolve(key)?;
        if fs::try_exists(&target).await.unwrap_or(false) {
            fs::remove_file(&target).await?;
        }
        Ok(())
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let base = self.resolve(prefix)?;
        if !fs::try_exists(&base).await.unwrap_or(false) {
            return Ok(Vec::new());
        }
        let root = self.root.clone();
        let out = tokio::task::spawn_blocking(move || {
            let mut results = Vec::new();
            for entry in walkdir::WalkDir::new(&base).into_iter().flatten() {
                if entry.file_type().is_file() {
                    if let Ok(rel) = entry.path().strip_prefix(&root) {
                        results.push(rel.to_string_lossy().replace('\\', "/"));
                    }
                }
            }
            results
        })
        .await
        .map_err(|e| HavenError::Storage(e.to_string()))?;
        Ok(out)
    }

    async fn test_connection(&self) -> Result<String> {
        fs::create_dir_all(&self.root).await?;
        let probe = self.root.join(format!(".haven-probe-{}", Uuid::new_v4().simple()));
        fs::write(&probe, b"ok").await?;
        let _ = fs::remove_file(&probe).await;
        Ok(format!("Local storage ready at {}", self.root.display()))
    }
}
