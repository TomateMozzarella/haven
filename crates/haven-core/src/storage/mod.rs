pub mod azure;
pub mod local;
pub mod rclone;
pub mod retry;
pub mod s3;
pub mod sftp;
pub mod smb;
pub mod webdav;

use async_trait::async_trait;
use std::sync::Arc;

use crate::error::Result;
use crate::model::StorageTarget;
use crate::platform::resolve_usb_target_path;

/// Uniform async storage backend interface for Local/USB, SMB/NAS, SFTP, S3, WebDAV, Azure Blob, and Rclone targets.
#[async_trait]
pub trait StorageBackend: Send + Sync {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()>;
    /// Atomically create `key` only if it does not already exist. Returns `Ok(true)` if created,
    /// `Ok(false)` if it already exists. Backends with native conditional creation override this (S01).
    async fn put_if_absent(&self, key: &str, data: Vec<u8>) -> Result<bool> {
        if self.exists(key).await? {
            return Ok(false);
        }
        self.put(key, data).await?;
        Ok(true)
    }
    async fn get(&self, key: &str) -> Result<Vec<u8>>;
    async fn exists(&self, key: &str) -> Result<bool>;
    async fn delete(&self, key: &str) -> Result<()>;
    async fn list(&self, prefix: &str) -> Result<Vec<String>>;
    async fn test_connection(&self) -> Result<String>;
}

pub fn create_backend(target: &StorageTarget) -> Result<Arc<dyn StorageBackend>> {
    match target {
        StorageTarget::Local {
            path,
            usb_volume_label,
            ..
        } => {
            let trimmed_label = usb_volume_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let resolved = if let Some(label) = trimmed_label {
                resolve_usb_target_path(path, Some(label))
                    .map(|p| p.to_string_lossy().to_string())
                    .ok_or_else(|| {
                        crate::error::HavenError::Storage(format!(
                            "Configured USB volume '{label}' is not connected or mounted"
                        ))
                    })?
            } else {
                resolve_usb_target_path(path, None)
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.clone())
            };
            Ok(Arc::new(local::LocalBackend::new(resolved)?))
        }
        StorageTarget::Smb {
            share_path,
            username,
            password,
            domain,
        } => Ok(Arc::new(retry::RetryingBackend::new(
            Arc::new(smb::SmbBackend::new(
                share_path,
                username.clone(),
                password.clone(),
                domain.clone(),
            )?),
            3,
        ))),
        StorageTarget::Sftp {
            host,
            port,
            username,
            password,
            private_key_path,
            remote_path,
            host_key_fingerprint,
        } => Ok(Arc::new(retry::RetryingBackend::new(
            Arc::new(sftp::SftpBackend::new(
                host,
                *port,
                username,
                password.clone(),
                private_key_path.clone(),
                remote_path,
                host_key_fingerprint.clone(),
            )?),
            3,
        ))),
        StorageTarget::S3 {
            endpoint,
            region,
            bucket,
            prefix,
            access_key_id,
            secret_access_key,
            force_path_style,
            object_lock_mode,
            object_lock_retain_days,
        } => Ok(Arc::new(retry::RetryingBackend::new(
            Arc::new(s3::S3Backend::new(
                endpoint,
                region,
                bucket,
                prefix,
                access_key_id,
                secret_access_key,
                *force_path_style,
                object_lock_mode.clone(),
                *object_lock_retain_days,
            )?),
            3,
        ))),
        StorageTarget::WebDav {
            url,
            username,
            password,
        } => Ok(Arc::new(retry::RetryingBackend::new(
            Arc::new(webdav::WebDavBackend::new(
                url,
                username.clone(),
                password.clone(),
            )?),
            3,
        ))),
        StorageTarget::Rclone {
            remote,
            path,
            config_path,
            binary_path,
        } => Ok(Arc::new(retry::RetryingBackend::new(
            Arc::new(rclone::RcloneBackend::new(
                remote,
                path,
                config_path.clone(),
                binary_path.clone(),
            )?),
            3,
        ))),
        StorageTarget::AzureBlob {
            account,
            container,
            prefix,
            sas_token,
            shared_key,
        } => Ok(Arc::new(retry::RetryingBackend::new(
            Arc::new(azure::AzureBlobBackend::new(
                account,
                container,
                prefix,
                sas_token.clone(),
                shared_key.clone(),
            )?),
            3,
        ))),
    }
}
