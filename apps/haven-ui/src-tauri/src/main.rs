#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use haven_ipc::{send_request, subscribe_events, IpcRequest, IpcResponse};
use std::process::Command;
use tauri::Emitter;

/// Forward any IPC request from the React frontend to the standalone `havend` background daemon.
#[tauri::command]
async fn daemon_request(request: IpcRequest) -> Result<IpcResponse, String> {
    send_request(&request).await.map_err(|e| e.to_string())
}

/// Ensure the standalone background daemon (`havend`) is running when the UI opens.
#[tauri::command]
async fn ensure_daemon() -> Result<bool, String> {
    if send_request(&IpcRequest::Ping).await.is_ok() {
        return Ok(true);
    }
    let daemon_bin = if cfg!(target_os = "windows") {
        "havend.exe"
    } else {
        "havend"
    };
    let candidate = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(daemon_bin)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| std::path::PathBuf::from(daemon_bin));

    Command::new(candidate)
        .spawn()
        .map_err(|e| format!("Failed to start havend: {e}"))?;

    for _ in 0..20 {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        if send_request(&IpcRequest::Ping).await.is_ok() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    let h = handle.clone();
                    let _ = subscribe_events(move |evt| {
                        let _ = h.emit("haven-daemon-event", evt);
                    })
                    .await;
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![daemon_request, ensure_daemon])
        .run(tauri::generate_context!())
        .expect("error while running Haven UI");
}
