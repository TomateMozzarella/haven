use async_trait::async_trait;
use std::process::Stdio;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::error::{HavenError, Result};
use crate::storage::StorageBackend;

/// SFTP/SSH storage backend using the platform's built-in OpenSSH client (Windows 11 & Linux).
/// Zero C-library build friction, supports Ed25519/RSA keys, SSH agent, and custom ports.
pub struct SftpBackend {
    host: String,
    port: u16,
    username: String,
    private_key_path: Option<String>,
    remote_root: String,
}

impl SftpBackend {
    pub fn new(
        host: impl Into<String>,
        port: u16,
        username: impl Into<String>,
        _password: Option<String>,
        private_key_path: Option<String>,
        remote_root: impl Into<String>,
    ) -> Result<Self> {
        let host = host.into();
        let username = username.into();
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
            private_key_path,
            remote_root,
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

    fn build_ssh(&self, remote_cmd: &str) -> Command {
        let mut cmd = Command::new("ssh");
        cmd.args([
            "-p",
            &self.port.to_string(),
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=accept-new",
            "-o",
            "ConnectTimeout=15",
        ]);
        if let Some(ref key) = self.private_key_path {
            if !key.is_empty() {
                cmd.args(["-i", key]);
            }
        }
        cmd.arg(format!("{}@{}", self.username, self.host));
        cmd.arg(remote_cmd);
        cmd
    }
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[async_trait]
impl StorageBackend for SftpBackend {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        let path = self.remote_path(key)?;
        let parent = path.rsplit_once('/').map(|(p, _)| p).unwrap_or(&self.remote_root);
        let tmp = format!("{path}.tmp");
        let script = format!(
            "mkdir -p {} && cat > {} && mv -f {} {}",
            sh_quote(parent),
            sh_quote(&tmp),
            sh_quote(&tmp),
            sh_quote(&path)
        );
        let mut child = self
            .build_ssh(&script)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| HavenError::Storage(format!("Failed to launch ssh: {e}")))?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&data).await?;
            stdin.shutdown().await?;
        }
        let output = child.wait_with_output().await?;
        if !output.status.success() {
            return Err(HavenError::Storage(format!(
                "SFTP put failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(())
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>> {
        let path = self.remote_path(key)?;
        let output = self
            .build_ssh(&format!("cat {}", sh_quote(&path)))
            .output()
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP get failed: {e}")))?;
        if !output.status.success() {
            return Err(HavenError::Storage(format!(
                "SFTP get '{}' failed: {}",
                key,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(output.stdout)
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        let path = self.remote_path(key)?;
        let status = self
            .build_ssh(&format!("test -f {}", sh_quote(&path)))
            .status()
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP exists failed: {e}")))?;
        Ok(status.success())
    }

    async fn delete(&self, key: &str) -> Result<()> {
        let path = self.remote_path(key)?;
        let status = self
            .build_ssh(&format!("rm -f {}", sh_quote(&path)))
            .status()
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP delete failed: {e}")))?;
        if !status.success() {
            return Err(HavenError::Storage(format!("SFTP delete '{key}' failed")));
        }
        Ok(())
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let base = self.remote_path(prefix)?;
        let script = format!(
            "if [ -d {b} ]; then find {b} -type f; fi",
            b = sh_quote(&base)
        );
        let output = self
            .build_ssh(&script)
            .output()
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP list failed: {e}")))?;
        if !output.status.success() {
            return Ok(Vec::new());
        }
        let root_prefix = format!("{}/", self.remote_root.trim_end_matches('/'));
        let items = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.strip_prefix(&root_prefix).map(|s| s.to_string()))
            .collect();
        Ok(items)
    }

    async fn test_connection(&self) -> Result<String> {
        let output = self
            .build_ssh(&format!("mkdir -p {} && echo ok", sh_quote(&self.remote_root)))
            .output()
            .await
            .map_err(|e| HavenError::Storage(format!("SFTP test failed: {e}")))?;
        if !output.status.success() {
            return Err(HavenError::Storage(format!(
                "SFTP connection failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(format!(
            "SFTP connected to {}@{}:{}",
            self.username, self.host, self.port
        ))
    }
}
