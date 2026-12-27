pub mod local;
pub mod s3;
pub mod sftp;
pub mod smb;
pub mod webdav;

use async_trait::async_trait;
use std::sync::Arc;

use crate::error::Result;
use crate::model::StorageTarget;

/// Uniform async storage backend interface for Local/USB, SMB/NAS, SFTP, S3, and WebDAV targets.
#[async_trait]
pub trait StorageBackend: Send + Sync {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()>;
    async fn get(&self, key: &str) -> Result<Vec<u8>>;
    async fn exists(&self, key: &str) -> Result<bool>;
    async fn delete(&self, key: &str) -> Result<()>;
    async fn list(&self, prefix: &str) -> Result<Vec<String>>;
    async fn test_connection(&self) -> Result<String>;
}

pub fn create_backend(target: &StorageTarget) -> Result<Arc<dyn StorageBackend>> {
    match target {
        StorageTarget::Local { path, .. } => Ok(Arc::new(local::LocalBackend::new(path)?)),
        StorageTarget::Smb {
            share_path,
            username,
            password,
            domain,
        } => Ok(Arc::new(smb::SmbBackend::new(
            share_path,
            username.clone(),
            password.clone(),
            domain.clone(),
        )?)),
        StorageTarget::Sftp {
            host,
            port,
            username,
            password,
            private_key_path,
            remote_path,
        } => Ok(Arc::new(sftp::SftpBackend::new(
            host,
            *port,
            username,
            password.clone(),
            private_key_path.clone(),
            remote_path,
        )?)),
        StorageTarget::S3 {
            endpoint,
            region,
            bucket,
            prefix,
            access_key_id,
            secret_access_key,
            force_path_style,
        } => Ok(Arc::new(s3::S3Backend::new(
            endpoint,
            region,
            bucket,
            prefix,
            access_key_id,
            secret_access_key,
            *force_path_style,
        )?)),
        StorageTarget::WebDav {
            url,
            username,
            password,
        } => Ok(Arc::new(webdav::WebDavBackend::new(
            url,
            username.clone(),
            password.clone(),
        )?)),
    }
}
