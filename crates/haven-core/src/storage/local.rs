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
        let write_res: Result<()> = async {
            use tokio::io::AsyncWriteExt;
            let mut file = fs::File::create(&tmp).await?;
            file.write_all(&data).await?;
            file.sync_all().await?;
            Ok(())
        }
        .await;
        if let Err(e) = write_res {
            let _ = fs::remove_file(&tmp).await;
            return Err(e);
        }
        let tmp_clone = tmp.clone();
        let target_clone = target.clone();
        let rename_res = tokio::task::spawn_blocking(move || atomic_replace(&tmp_clone, &target_clone))
            .await
            .map_err(|e| HavenError::Storage(format!("Atomic replace join error: {e}")))?;
        if let Err(e) = rename_res {
            let _ = fs::remove_file(&tmp).await;
            return Err(e);
        }
        Ok(())
    }

    async fn put_if_absent(&self, key: &str, data: Vec<u8>) -> Result<bool> {
        let target = self.resolve(key)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).await?;
        }
        tokio::task::spawn_blocking(move || -> Result<bool> {
            use std::io::Write;
            match std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&target)
            {
                Ok(mut f) => {
                    if let Err(e) = f.write_all(&data).and_then(|_| f.sync_all()) {
                        drop(f);
                        let _ = std::fs::remove_file(&target);
                        return Err(HavenError::Io(e));
                    }
                    Ok(true)
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
                Err(e) => Err(HavenError::Io(e)),
            }
        })
        .await
        .map_err(|e| HavenError::Storage(format!("put_if_absent join error: {e}")))?
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>> {
        let target = self.resolve(key)?;
        fs::read(&target)
            .await
            .map_err(|e| HavenError::Storage(format!("Read '{key}' failed: {e}")))
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        let target = self.resolve(key)?;
        fs::try_exists(&target)
            .await
            .map_err(|e| HavenError::Storage(format!("Stat '{key}' failed: {e}")))
    }

    async fn delete(&self, key: &str) -> Result<()> {
        let target = self.resolve(key)?;
        match fs::remove_file(&target).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(HavenError::Storage(format!("Delete '{key}' failed: {e}"))),
        }
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let base = self.resolve(prefix)?;
        let exists = fs::try_exists(&base)
            .await
            .map_err(|e| HavenError::Storage(format!("Stat prefix '{prefix}' failed: {e}")))?;
        if !exists {
            return Ok(Vec::new());
        }
        let root = self.root.clone();
        let prefix_owned = prefix.to_string();
        let out = tokio::task::spawn_blocking(move || -> Result<Vec<String>> {
            let mut results = Vec::new();
            for entry_res in walkdir::WalkDir::new(&base) {
                let entry = entry_res.map_err(|e| {
                    HavenError::Storage(format!("List prefix '{prefix_owned}' walk error: {e}"))
                })?;
                if entry.file_type().is_file() {
                    let rel = entry.path().strip_prefix(&root).map_err(|e| {
                        HavenError::Storage(format!("List prefix strip error: {e}"))
                    })?;
                    results.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
            Ok(results)
        })
        .await
        .map_err(|e| HavenError::Storage(e.to_string()))??;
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

pub(crate) fn atomic_replace(tmp: &Path, target: &Path) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let src_w: Vec<u16> = tmp.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let dst_w: Vec<u16> = target.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let ok = unsafe {
            MoveFileExW(
                src_w.as_ptr(),
                dst_w.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok == 0 {
            return Err(HavenError::Io(std::io::Error::last_os_error()));
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::fs::rename(tmp, target)?;
        Ok(())
    }
}
