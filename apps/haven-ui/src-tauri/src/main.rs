#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use haven_ipc::{send_request, subscribe_events, IpcRequest, IpcResponse};
use std::process::Command;
use tauri::{Emitter, Manager};

/// Apply exact Windows 11 DWM Caption Color & Immersive Dark Mode so the native titlebar
/// seamlessly matches Haven's Light (#eef3f9) or Dark (#10151e) canvas.
fn apply_window_theme(window: &tauri::WebviewWindow, dark: bool) {
    let _ = window.set_theme(Some(if dark {
        tauri::Theme::Dark
    } else {
        tauri::Theme::Light
    }));

    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;
        use windows_sys::Win32::Graphics::Dwm::{
            DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
        };
        if let Ok(hwnd) = window.hwnd() {
            let dark_flag: i32 = if dark { 1 } else { 0 };
            // COLORREF is 0x00BBGGRR:
            // Light #eef3f9 -> 0x00F9F3EE
            // Dark  #10151e -> 0x001E1510
            let caption_color: u32 = if dark { 0x001E_1510 } else { 0x00F9_F3EE };
            unsafe {
                let _ = DwmSetWindowAttribute(
                    hwnd.0 as _,
                    DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                    (&dark_flag as *const i32).cast::<c_void>(),
                    std::mem::size_of::<i32>() as u32,
                );
                let _ = DwmSetWindowAttribute(
                    hwnd.0 as _,
                    DWMWA_CAPTION_COLOR as u32,
                    (&caption_color as *const u32).cast::<c_void>(),
                    std::mem::size_of::<u32>() as u32,
                );
            }
        }
    }
}

#[tauri::command]
fn set_window_theme(window: tauri::WebviewWindow, dark: bool) {
    apply_window_theme(&window, dark);
}

#[tauri::command]
fn show_main_window(window: tauri::WebviewWindow) {
    let _ = window.show();
    let _ = window.set_focus();
}

#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    let target = if path.trim().is_empty() {
        haven_core::default_data_dir()
    } else {
        std::path::PathBuf::from(path)
    };
    let _ = std::fs::create_dir_all(&target);
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("Failed to open Explorer: {e}"))?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        Command::new("xdg-open")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("Failed to open file manager: {e}"))?;
    }
    Ok(())
}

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

    let mut cmd = Command::new(candidate);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn()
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
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.unminimize();
                let _ = win.show();
                let _ = win.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // Safety fallback: ensure window becomes visible even if frontend init stalls
            if let Some(win) = app.get_webview_window("main") {
                let fallback_win = win.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(2200)).await;
                    if !fallback_win.is_visible().unwrap_or(true) {
                        let _ = fallback_win.show();
                    }
                });
            }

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
        .invoke_handler(tauri::generate_handler![
            daemon_request,
            ensure_daemon,
            set_window_theme,
            show_main_window,
            open_folder
        ])
        .run(tauri::generate_context!())
        .expect("error while running Haven UI");
}
