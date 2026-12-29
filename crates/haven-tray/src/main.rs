#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use anyhow::Result;
use haven_core::model::RunStatus;
use haven_core::APP_VERSION;
use haven_ipc::{send_request, subscribe_events, DaemonEvent, IpcRequest};
use std::process::Command;
use std::sync::Arc;
use tokio::runtime::Runtime;
use tracing::{info, warn};

const ICON_PNG: &[u8] = include_bytes!("../assets/icon-idle.png");

fn launch_ui() {
    let exe = std::env::current_exe().ok();
    let ui_name = if cfg!(target_os = "windows") {
        "haven-ui.exe"
    } else {
        "haven-ui"
    };
    let candidate = exe
        .as_deref()
        .and_then(|p| p.parent())
        .map(|d| d.join(ui_name))
        .filter(|p| p.exists())
        .unwrap_or_else(|| std::path::PathBuf::from(ui_name));

    if let Err(e) = Command::new(&candidate).spawn() {
        warn!(path = %candidate.display(), error = %e, "Failed to launch Haven UI");
    }
}

fn ensure_daemon_running(rt: &Runtime) {
    let alive = rt.block_on(async { send_request(&IpcRequest::Ping).await.is_ok() });
    if alive {
        return;
    }
    let exe = std::env::current_exe().ok();
    let daemon_name = if cfg!(target_os = "windows") {
        "havend.exe"
    } else {
        "havend"
    };
    let candidate = exe
        .as_deref()
        .and_then(|p| p.parent())
        .map(|d| d.join(daemon_name))
        .filter(|p| p.exists())
        .unwrap_or_else(|| std::path::PathBuf::from(daemon_name));

    let _ = Command::new(&candidate).spawn();
}

fn send_os_notification(title: &str, body: &str) {
    let _ = notify_rust::Notification::new()
        .summary(title)
        .body(body)
        .appname("Haven")
        .show();
}

fn spawn_event_listener(rt: Arc<Runtime>) {
    rt.spawn(async move {
        loop {
            let res = subscribe_events(|evt| match evt {
                DaemonEvent::JobFinished {
                    job_name,
                    status,
                    message,
                    ..
                } => match status {
                    RunStatus::Success => {
                        send_os_notification(&format!("Haven — {job_name}"), &message);
                    }
                    RunStatus::Failed => {
                        send_os_notification(&format!("Haven Fehler — {job_name}"), &message);
                    }
                    _ => {}
                },
                DaemonEvent::UpdateAvailable(info) => {
                    send_os_notification(
                        "Haven Update verfügbar",
                        &format!(
                            "Version {} ist verfügbar (aktuell: {}). Öffne Haven zum Aktualisieren.",
                            info.latest_version, info.current_version
                        ),
                    );
                }
                DaemonEvent::Notice { title, body, .. } => {
                    send_os_notification(&title, &body);
                }
                DaemonEvent::Progress(_) | DaemonEvent::UpdateProgress(_) => {}
            })
            .await;

            if let Err(e) = res {
                warn!(error = %e, "Tray IPC event stream disconnected; retrying in 5s");
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });
}

#[cfg(target_os = "windows")]
fn run_platform_tray(rt: Arc<Runtime>) -> Result<()> {
    use tray_icon::{
        menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
        Icon, TrayIconBuilder,
    };

    let img = image::load_from_memory(ICON_PNG)?.into_rgba8();
    let (w, h) = img.dimensions();
    let icon = Icon::from_rgba(img.into_raw(), w, h)?;

    let menu = Menu::new();
    let item_open = MenuItem::new("Haven öffnen", true, None);
    let item_pause = MenuItem::new("Alle Backups pausieren", true, None);
    let item_resume = MenuItem::new("Alle fortsetzen", true, None);
    let item_update = MenuItem::new("Nach Updates suchen", true, None);
    let item_quit_daemon = MenuItem::new("Daemon & Tray beenden", true, None);
    let item_quit = MenuItem::new("Tray schließen", true, None);

    menu.append_items(&[
        &item_open,
        &PredefinedMenuItem::separator(),
        &item_pause,
        &item_resume,
        &PredefinedMenuItem::separator(),
        &item_update,
        &PredefinedMenuItem::separator(),
        &item_quit,
        &item_quit_daemon,
    ])?;

    let _tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(format!("Haven v{APP_VERSION} — Aktiv im Hintergrund"))
        .with_icon(icon)
        .build()?;

    let rx = MenuEvent::receiver();
    loop {
        if let Ok(event) = rx.try_recv() {
            if event.id == item_open.id() {
                launch_ui();
            } else if event.id == item_pause.id() {
                let _ = rt.block_on(send_request(&IpcRequest::PauseAll));
            } else if event.id == item_resume.id() {
                let _ = rt.block_on(send_request(&IpcRequest::ResumeAll));
            } else if event.id == item_update.id() {
                let _ = rt.block_on(send_request(&IpcRequest::CheckUpdates));
            } else if event.id == item_quit_daemon.id() {
                let _ = rt.block_on(send_request(&IpcRequest::Shutdown));
                break;
            } else if event.id == item_quit.id() {
                break;
            }
        }
        // Pump Win32 message queue for tray responsiveness
        unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
            };
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn run_platform_tray(rt: Arc<Runtime>) -> Result<()> {
    use ksni::menu::*;

    struct HavenKsni {
        rt: Arc<Runtime>,
        icon_argb: Vec<u8>,
        width: i32,
        height: i32,
    }

    impl ksni::Tray for HavenKsni {
        fn id(&self) -> String {
            "io.github.tomatemozzarella.haven".into()
        }
        fn title(&self) -> String {
            format!("Haven v{APP_VERSION}")
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            vec![ksni::Icon {
                width: self.width,
                height: self.height,
                data: self.icon_argb.clone(),
            }]
        }
        fn activate(&mut self, _x: i32, _y: i32) {
            launch_ui();
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            vec![
                StandardItem {
                    label: "Haven öffnen".into(),
                    activate: Box::new(|_| launch_ui()),
                    ..Default::default()
                }
                .into(),
                ksni::MenuItem::Separator,
                StandardItem {
                    label: "Alle Backups pausieren".into(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.rt.block_on(send_request(&IpcRequest::PauseAll));
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Alle fortsetzen".into(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.rt.block_on(send_request(&IpcRequest::ResumeAll));
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Nach Updates suchen".into(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.rt.block_on(send_request(&IpcRequest::CheckUpdates));
                    }),
                    ..Default::default()
                }
                .into(),
                ksni::MenuItem::Separator,
                StandardItem {
                    label: "Tray schließen".into(),
                    activate: Box::new(|_| std::process::exit(0)),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Daemon & Tray beenden".into(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.rt.block_on(send_request(&IpcRequest::Shutdown));
                        std::process::exit(0);
                    }),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    let img = image::load_from_memory(ICON_PNG)?.into_rgba8();
    let (w, h) = img.dimensions();
    // Convert RGBA -> ARGB32 (network byte order expected by StatusNotifierItem)
    let mut argb = Vec::with_capacity((w * h * 4) as usize);
    for px in img.pixels() {
        argb.push(px[3]);
        argb.push(px[0]);
        argb.push(px[1]);
        argb.push(px[2]);
    }

    let service = ksni::TrayService::new(HavenKsni {
        rt,
        icon_argb: argb,
        width: w as i32,
        height: h as i32,
    });
    let _ = service.run();
    Ok(())
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter("haven_tray=info")
        .init();

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?,
    );

    info!(version = APP_VERSION, "Haven tray starting");
    ensure_daemon_running(&rt);
    spawn_event_listener(Arc::clone(&rt));
    run_platform_tray(rt)
}
