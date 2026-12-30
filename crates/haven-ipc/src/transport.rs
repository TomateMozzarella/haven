use anyhow::{anyhow, Context, Result};
use interprocess::local_socket::{
    tokio::{Listener, Stream},
    traits::tokio::Stream as _,
    ListenerOptions, Name,
};
#[cfg(target_os = "windows")]
use interprocess::local_socket::{GenericNamespaced, ToNsName};
#[cfg(not(target_os = "windows"))]
use interprocess::local_socket::{GenericFilePath, ToFsName};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::protocol::{DaemonEvent, IpcRequest, IpcResponse};

/// Maximum single IPC JSON line size (8 MiB) to guard against unbounded allocations (H28).
pub const MAX_IPC_LINE_BYTES: usize = 8 * 1024 * 1024;

/// Compute a deterministic, user-scoped Windows Named Pipe name (`haven-daemon-<12 hex>`).
pub fn scoped_windows_pipe_name(domain: &str, username: &str) -> String {
    let key = format!(
        "{}|{}",
        domain.trim().to_ascii_lowercase(),
        username.trim().to_ascii_lowercase()
    );
    let digest = Sha256::digest(key.as_bytes());
    format!("haven-daemon-{}", &hex::encode(digest)[..12])
}

#[cfg(not(target_os = "windows"))]
fn current_unix_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").ok().map(|m| m.uid())
}

#[cfg(not(target_os = "windows"))]
fn unix_socket_dir() -> std::path::PathBuf {
    if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return std::path::PathBuf::from(trimmed).join("haven");
        }
    }
    let suffix = current_unix_uid()
        .map(|u| u.to_string())
        .or_else(|| std::env::var("USER").ok())
        .unwrap_or_else(|| "user".to_string());
    std::path::PathBuf::from(format!("/tmp/haven-{suffix}"))
}

#[cfg(not(target_os = "windows"))]
fn unix_socket_path() -> std::path::PathBuf {
    unix_socket_dir().join("haven-daemon.sock")
}

#[cfg(not(target_os = "windows"))]
fn ensure_private_unix_socket_dir(dir: &std::path::Path) -> Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if !dir.exists() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("Failed to create IPC directory '{}'", dir.display()))?;
    }
    let meta = std::fs::symlink_metadata(dir)
        .with_context(|| format!("Failed to stat IPC directory '{}'", dir.display()))?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(anyhow!(
            "Refusing to use non-directory/symlink IPC path '{}'",
            dir.display()
        ));
    }
    if let Some(uid) = current_unix_uid() {
        if meta.uid() != uid {
            return Err(anyhow!(
                "IPC directory '{}' is owned by uid {}, expected {uid}",
                dir.display(),
                meta.uid()
            ));
        }
    }
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .with_context(|| format!("Failed to set 0700 on IPC directory '{}'", dir.display()))?;
    Ok(())
}

/// Resolve the OS-native, user-scoped IPC socket name:
/// - Windows: Named Pipe `\\.\pipe\haven-daemon-<sha256(domain|user)[..12]>`
/// - Linux/Unix: `$XDG_RUNTIME_DIR/haven/haven-daemon.sock` (or `/tmp/haven-<uid>/haven-daemon.sock`)
pub fn ipc_socket_name() -> Result<Name<'static>> {
    #[cfg(target_os = "windows")]
    {
        let domain = std::env::var("USERDOMAIN").unwrap_or_default();
        let username = std::env::var("USERNAME").unwrap_or_default();
        let pipe = scoped_windows_pipe_name(&domain, &username);
        pipe.to_ns_name::<GenericNamespaced>()
            .map_err(|e| anyhow!("Failed to create Windows pipe name: {e}"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let path = unix_socket_path();
        path.to_string_lossy()
            .into_owned()
            .to_fs_name::<GenericFilePath>()
            .map_err(|e| anyhow!("Failed to create Unix socket path: {e}"))
    }
}

/// Clean up stale Unix socket files before binding.
pub fn cleanup_stale_socket() {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = std::fs::remove_file(unix_socket_path());
    }
}

pub fn bind_listener() -> Result<Listener> {
    #[cfg(not(target_os = "windows"))]
    {
        ensure_private_unix_socket_dir(&unix_socket_dir())?;
    }
    cleanup_stale_socket();
    let name = ipc_socket_name()?;
    let listener = ListenerOptions::new()
        .name(name)
        .create_tokio()
        .context("Failed to bind Haven IPC listener")?;
    #[cfg(not(target_os = "windows"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let sock = unix_socket_path();
        if sock.exists() {
            std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600))
                .with_context(|| format!("Failed to set 0600 on socket '{}'", sock.display()))?;
        }
    }
    Ok(listener)
}

/// Send a single request to the running `havend` daemon and await its JSON response.
pub async fn send_request(req: &IpcRequest) -> Result<IpcResponse> {
    let name = ipc_socket_name()?;
    let stream = Arc::new(
        Stream::connect(name)
            .await
            .context("Could not connect to Haven daemon (is havend running?)")?,
    );

    let mut payload = serde_json::to_string(req)?;
    payload.push('\n');
    let mut writer = Arc::clone(&stream);
    (&*writer).write_all(payload.as_bytes()).await?;
    (&*writer).flush().await?;
    let _ = &mut writer;

    let mut reader = BufReader::new(&*stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line).await?;
    if n == 0 {
        return Err(anyhow!("Daemon closed IPC connection unexpectedly"));
    }
    let resp: IpcResponse = serde_json::from_str(line.trim())?;
    Ok(resp)
}

/// Open a long-lived subscription stream for real-time `DaemonEvent` updates.
pub async fn subscribe_events<F>(mut on_event: F) -> Result<()>
where
    F: FnMut(DaemonEvent),
{
    let name = ipc_socket_name()?;
    let stream = Arc::new(
        Stream::connect(name)
            .await
            .context("Could not subscribe to Haven daemon events")?,
    );

    let mut payload = serde_json::to_string(&IpcRequest::SubscribeEvents)?;
    payload.push('\n');
    (&*stream).write_all(payload.as_bytes()).await?;
    (&*stream).flush().await?;

    let mut reader = BufReader::new(&*stream);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).await?;
        if n == 0 {
            break;
        }
        if let Ok(evt) = serde_json::from_str::<DaemonEvent>(line.trim()) {
            on_event(evt);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_pipe_name_is_user_scoped_and_case_insensitive() {
        let a = scoped_windows_pipe_name("WORKGROUP", "Alice");
        let a2 = scoped_windows_pipe_name("workgroup", "alice");
        let b = scoped_windows_pipe_name("WORKGROUP", "Bob");
        assert!(a.starts_with("haven-daemon-"));
        assert_eq!(a, a2);
        assert_ne!(a, b);
        assert_eq!(a.len(), "haven-daemon-".len() + 12);
    }
}
