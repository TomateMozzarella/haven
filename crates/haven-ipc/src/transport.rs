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
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::protocol::{DaemonEvent, IpcRequest, IpcResponse};

/// Resolve the OS-native IPC socket name:
/// - Windows: Named Pipe `\\.\pipe\haven-daemon`
/// - Linux/Unix: `$XDG_RUNTIME_DIR/haven-daemon.sock` (or `/tmp/haven-daemon.sock`)
pub fn ipc_socket_name() -> Result<Name<'static>> {
    #[cfg(target_os = "windows")]
    {
        "haven-daemon"
            .to_ns_name::<GenericNamespaced>()
            .map_err(|e| anyhow!("Failed to create Windows pipe name: {e}"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
        let path = format!("{dir}/haven-daemon.sock");
        path.to_fs_name::<GenericFilePath>()
            .map_err(|e| anyhow!("Failed to create Unix socket path: {e}"))
    }
}

/// Clean up stale Unix socket files before binding.
pub fn cleanup_stale_socket() {
    #[cfg(not(target_os = "windows"))]
    {
        let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
        let path = format!("{dir}/haven-daemon.sock");
        let _ = std::fs::remove_file(path);
    }
}

pub fn bind_listener() -> Result<Listener> {
    cleanup_stale_socket();
    let name = ipc_socket_name()?;
    let listener = ListenerOptions::new()
        .name(name)
        .create_tokio()
        .context("Failed to bind Haven IPC listener")?;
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
