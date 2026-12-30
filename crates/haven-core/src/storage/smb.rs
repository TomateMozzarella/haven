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
            if let Some(ref user) = self.username {
                let share = self.share_path.clone();
                let full_user = match &self.domain {
                    Some(d) if !d.is_empty() => format!("{d}\\{user}"),
                    _ => user.clone(),
                };
                let pass_opt = self.password.clone();
                tokio::task::spawn_blocking(move || -> Result<()> {
                    use std::os::windows::ffi::OsStrExt;
                    use windows_sys::Win32::Foundation::{
                        ERROR_ALREADY_ASSIGNED, ERROR_DEVICE_ALREADY_REMEMBERED, NO_ERROR,
                    };
                    use windows_sys::Win32::NetworkManagement::WNet::{
                        WNetAddConnection2W, NETRESOURCEW, RESOURCETYPE_DISK,
                    };

                    let mut remote_w: Vec<u16> = std::ffi::OsStr::new(&share)
                        .encode_wide()
                        .chain(std::iter::once(0))
                        .collect();
                    let user_w: Vec<u16> = std::ffi::OsStr::new(&full_user)
                        .encode_wide()
                        .chain(std::iter::once(0))
                        .collect();
                    let pass_w: Option<Vec<u16>> = pass_opt.map(|p| {
                        std::ffi::OsStr::new(&p)
                            .encode_wide()
                            .chain(std::iter::once(0))
                            .collect()
                    });

                    let nr = NETRESOURCEW {
                        dwScope: 0,
                        dwType: RESOURCETYPE_DISK,
                        dwDisplayType: 0,
                        dwUsage: 0,
                        lpLocalName: std::ptr::null_mut(),
                        lpRemoteName: remote_w.as_mut_ptr(),
                        lpComment: std::ptr::null_mut(),
                        lpProvider: std::ptr::null_mut(),
                    };

                    let rc = unsafe {
                        WNetAddConnection2W(
                            &nr,
                            pass_w
                                .as_ref()
                                .map(|v| v.as_ptr())
                                .unwrap_or(std::ptr::null()),
                            user_w.as_ptr(),
                            0,
                        )
                    };
                    if rc == NO_ERROR
                        || rc == ERROR_ALREADY_ASSIGNED
                        || rc == ERROR_DEVICE_ALREADY_REMEMBERED
                    {
                        Ok(())
                    } else {
                        Err(HavenError::Storage(format!(
                            "SMB authentication failed for '{share}' (Win32 error {rc})"
                        )))
                    }
                })
                .await
                .map_err(|e| HavenError::Storage(format!("SMB connect task failed: {e}")))??;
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
