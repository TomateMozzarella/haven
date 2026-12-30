use async_trait::async_trait;
use serde::Deserialize;
use std::process::Stdio;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::error::{HavenError, Result};
use crate::storage::StorageBackend;

/// Universal `rclone` storage bridge unlocking 70+ cloud providers
/// (OneDrive, Google Drive, Dropbox, Box, Mega, pCloud, GCS, Azure, FTP/FTPS, etc.)
/// without increasing `havend` idle RAM.
pub struct RcloneBackend {
    remote: String,
    base_path: String,
    config_path: Option<String>,
    binary_path: String,
}

#[derive(Debug, Deserialize)]
struct RcloneLsEntry {
    #[serde(rename = "Path")]
    path: String,
    #[serde(rename = "IsDir")]
    is_dir: bool,
}

impl RcloneBackend {
    pub fn new(
        remote: &str,
        path: &str,
        config_path: Option<String>,
        binary_path: Option<String>,
    ) -> Result<Self> {
        let remote = remote.trim().trim_end_matches(':').to_string();
        if remote.is_empty() {
            return Err(HavenError::InvalidConfig(
                "rclone remote name cannot be empty (e.g. 'onedrive', 'gdrive', 'dropbox')".into(),
            ));
        }
        let base_path = path.trim().trim_matches('/').to_string();
        let binary_path = binary_path
            .map(|b| b.trim().to_string())
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| "rclone".to_string());
        Ok(Self {
            remote,
            base_path,
            config_path: config_path.filter(|c| !c.trim().is_empty()),
            binary_path,
        })
    }

    pub fn remote_spec(&self, key: &str) -> String {
        let clean = key.trim_start_matches('/');
        if self.base_path.is_empty() {
            if clean.is_empty() {
                format!("{}:", self.remote)
            } else {
                format!("{}:{clean}", self.remote)
            }
        } else if clean.is_empty() {
            format!("{}:{}", self.remote, self.base_path)
        } else {
            format!("{}:{}/{clean}", self.remote, self.base_path)
        }
    }

    fn base_cmd(&self) -> Command {
        let mut cmd = Command::new(&self.binary_path);
        #[cfg(target_os = "windows")]
        {
            cmd.creation_flags(0x0800_0000);
        }
        if let Some(ref cfg) = self.config_path {
            cmd.arg("--config").arg(cfg);
        }
        cmd.arg("--quiet");
        cmd
    }

    async fn run_output(&self, args: &[&str]) -> Result<Vec<u8>> {
        let mut cmd = self.base_cmd();
        cmd.args(args);
        let out = cmd.output().await.map_err(|e| {
            HavenError::Storage(format!(
                "Failed to launch '{}' (install rclone or set custom binary path): {e}",
                self.binary_path
            ))
        })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(HavenError::Storage(format!(
                "rclone {} failed: {}",
                args.first().copied().unwrap_or(""),
                if stderr.is_empty() {
                    format!("exit status {}", out.status)
                } else {
                    stderr
                }
            )));
        }
        Ok(out.stdout)
    }
}

#[async_trait]
impl StorageBackend for RcloneBackend {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        let target = self.remote_spec(key);
        let mut cmd = self.base_cmd();
        cmd.arg("rcat")
            .arg(&target)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|e| {
            HavenError::Storage(format!("Failed to launch rclone rcat: {e}"))
        })?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&data).await?;
            stdin.shutdown().await?;
        }

        let out = child.wait_with_output().await?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(HavenError::Storage(format!(
                "rclone rcat '{target}' failed: {stderr}"
            )));
        }
        Ok(())
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>> {
        let target = self.remote_spec(key);
        let mut cmd = self.base_cmd();
        cmd.arg("cat").arg(&target);
        let out = cmd
            .output()
            .await
            .map_err(|e| HavenError::Storage(format!("rclone cat failed: {e}")))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).to_lowercase();
            if stderr.contains("not found") || stderr.contains("doesn't exist") {
                return Err(HavenError::Storage(format!("Remote object not found: {key}")));
            }
            return Err(HavenError::Storage(format!(
                "rclone cat '{target}' failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        Ok(out.stdout)
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        let target = self.remote_spec(key);
        let mut cmd = self.base_cmd();
        cmd.args(["lsjson", "--stat", &target]);
        let out = cmd.output().await.map_err(|e| {
            HavenError::Storage(format!("Failed to launch rclone lsjson --stat: {e}"))
        })?;
        if out.status.success() {
            return Ok(true);
        }
        let stderr = String::from_utf8_lossy(&out.stderr);
        if is_rclone_not_found(out.status.code(), &stderr, true) {
            Ok(false)
        } else {
            Err(HavenError::Storage(format!(
                "rclone lsjson --stat '{target}' failed ({}): {}",
                out.status,
                stderr.trim()
            )))
        }
    }

    async fn delete(&self, key: &str) -> Result<()> {
        let target = self.remote_spec(key);
        let mut cmd = self.base_cmd();
        cmd.args(["deletefile", &target]);
        let out = cmd.output().await.map_err(|e| {
            HavenError::Storage(format!("Failed to launch rclone deletefile: {e}"))
        })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            if !is_rclone_not_found(out.status.code(), &stderr, true) {
                return Err(HavenError::Storage(format!(
                    "rclone deletefile '{target}' failed: {}",
                    stderr.trim()
                )));
            }
        }
        Ok(())
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let clean_prefix = prefix.trim_matches('/');
        let target = self.remote_spec(clean_prefix);
        let mut cmd = self.base_cmd();
        cmd.args(["lsjson", "-R", "--files-only", "--no-modtime", "--no-mimetype", &target]);
        let out = cmd
            .output()
            .await
            .map_err(|e| HavenError::Storage(format!("Failed to launch rclone lsjson: {e}")))?;

        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            if is_rclone_not_found(out.status.code(), &stderr, false) {
                return Ok(Vec::new());
            }
            return Err(HavenError::Storage(format!(
                "rclone lsjson '{target}' failed: {}",
                stderr.trim()
            )));
        }

        let entries: Vec<RcloneLsEntry> = serde_json::from_slice(&out.stdout).map_err(|e| {
            HavenError::Storage(format!("Malformed rclone lsjson output for '{target}': {e}"))
        })?;
        let mut keys = Vec::new();
        for e in entries {
            if e.is_dir {
                continue;
            }
            let rel = e.path.trim_start_matches('/');
            if clean_prefix.is_empty() {
                keys.push(rel.to_string());
            } else {
                keys.push(format!("{clean_prefix}/{rel}"));
            }
        }
        Ok(keys)
    }

    async fn test_connection(&self) -> Result<String> {
        let root = self.remote_spec("");
        // Ensure target folder exists (works across Drive, OneDrive, Dropbox, S3, SFTP, etc.)
        self.run_output(&["mkdir", &root]).await?;
        let ver = self
            .run_output(&["version", "--check=false"])
            .await
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|s| s.lines().next().map(|l| l.trim().to_string()))
            .unwrap_or_else(|| "rclone".into());
        Ok(format!("Connected via {ver} to {root}"))
    }
}

/// Strictly distinguish true remote object/directory absence from config, auth, or remote errors (S07).
pub(crate) fn is_rclone_not_found(exit_code: Option<i32>, stderr: &str, allow_file_code: bool) -> bool {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("didn't find section")
        || lower.contains("config file")
        || lower.contains("failed to create file system")
        || lower.contains("unknown remote")
        || lower.contains("not found in config")
        || lower.contains("unauthorized")
        || lower.contains("access denied")
        || lower.contains("permission denied")
    {
        return false;
    }
    if exit_code == Some(3) || (allow_file_code && exit_code == Some(4)) {
        return true;
    }
    lower.contains("directory not found")
        || (allow_file_code && lower.contains("object not found"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_rclone_remote_specs_cleanly() {
        let b = RcloneBackend::new("onedrive:", "/Backups/Haven/", None, None).unwrap();
        assert_eq!(b.remote_spec(""), "onedrive:Backups/Haven");
        assert_eq!(b.remote_spec("repo.json"), "onedrive:Backups/Haven/repo.json");
        assert_eq!(b.remote_spec("/packs/01.pack"), "onedrive:Backups/Haven/packs/01.pack");

        let root = RcloneBackend::new("gdrive", "", None, None).unwrap();
        assert_eq!(root.remote_spec(""), "gdrive:");
        assert_eq!(root.remote_spec("repo.json"), "gdrive:repo.json");
    }
}
