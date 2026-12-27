use haven_core::APP_VERSION;
use std::process::Command;
use std::sync::Arc;
use tokio::sync::Notify;
use tracing::{info, warn};

const ICON_PNG: &[u8] = include_bytes!("../assets/icon-idle.png");

pub fn launch_ui() {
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

/// Spawn the native system tray on a dedicated OS thread inside `havend`
/// so only a single lightweight background process runs in Task Manager.
pub fn spawn_embedded_tray(
    on_pause_all: Arc<dyn Fn() + Send + Sync>,
    on_resume_all: Arc<dyn Fn() + Send + Sync>,
    on_check_updates: Arc<dyn Fn() + Send + Sync>,
    shutdown: Arc<Notify>,
) {
    std::thread::Builder::new()
        .name("haven-tray".into())
        .spawn(move || {
            info!("Starting embedded Haven system tray");
            #[cfg(target_os = "windows")]
            if let Err(e) =
                run_windows_tray(on_pause_all, on_resume_all, on_check_updates, shutdown)
            {
                warn!(error = %e, "Windows tray exited");
            }
            #[cfg(target_os = "linux")]
            if let Err(e) = run_linux_tray(on_pause_all, on_resume_all, on_check_updates, shutdown)
            {
                warn!(error = %e, "Linux tray exited");
            }
        })
        .ok();
}

#[cfg(target_os = "windows")]
fn run_windows_tray(
    on_pause_all: Arc<dyn Fn() + Send + Sync>,
    on_resume_all: Arc<dyn Fn() + Send + Sync>,
    on_check_updates: Arc<dyn Fn() + Send + Sync>,
    shutdown: Arc<Notify>,
) -> anyhow::Result<()> {
    use tray_icon::{
        menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
        Icon, TrayIconBuilder, TrayIconEvent, MouseButton,
    };

    let img = image::load_from_memory(ICON_PNG)?.into_rgba8();
    let (w, h) = img.dimensions();
    let icon = Icon::from_rgba(img.into_raw(), w, h)?;

    let menu = Menu::new();
    let item_open = MenuItem::new("Open Haven / Haven öffnen", true, None);
    let item_pause = MenuItem::new("Pause all backups", true, None);
    let item_resume = MenuItem::new("Resume all backups", true, None);
    let item_update = MenuItem::new("Check for updates", true, None);
    let item_quit = MenuItem::new("Exit Haven Daemon", true, None);

    menu.append_items(&[
        &item_open,
        &PredefinedMenuItem::separator(),
        &item_pause,
        &item_resume,
        &PredefinedMenuItem::separator(),
        &item_update,
        &PredefinedMenuItem::separator(),
        &item_quit,
    ])?;

    let _tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(format!("Haven v{APP_VERSION} — Running in background"))
        .with_icon(icon)
        .build()?;

    let menu_rx = MenuEvent::receiver();
    let tray_rx = TrayIconEvent::receiver();

    loop {
        if let Ok(TrayIconEvent::DoubleClick {
            button: MouseButton::Left,
            ..
        }) = tray_rx.try_recv()
        {
            launch_ui();
        }
        if let Ok(event) = menu_rx.try_recv() {
            if event.id == item_open.id() {
                launch_ui();
            } else if event.id == item_pause.id() {
                on_pause_all();
            } else if event.id == item_resume.id() {
                on_resume_all();
            } else if event.id == item_update.id() {
                on_check_updates();
            } else if event.id == item_quit.id() {
                shutdown.notify_waiters();
                break;
            }
        }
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
fn run_linux_tray(
    on_pause_all: Arc<dyn Fn() + Send + Sync>,
    on_resume_all: Arc<dyn Fn() + Send + Sync>,
    on_check_updates: Arc<dyn Fn() + Send + Sync>,
    shutdown: Arc<Notify>,
) -> anyhow::Result<()> {
    use ksni::menu::*;

    struct HavenKsni {
        icon_argb: Vec<u8>,
        width: i32,
        height: i32,
        on_pause_all: Arc<dyn Fn() + Send + Sync>,
        on_resume_all: Arc<dyn Fn() + Send + Sync>,
        on_check_updates: Arc<dyn Fn() + Send + Sync>,
        shutdown: Arc<Notify>,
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
                    label: "Open Haven".into(),
                    activate: Box::new(|_| launch_ui()),
                    ..Default::default()
                }
                .into(),
                ksni::MenuItem::Separator,
                StandardItem {
                    label: "Pause all backups".into(),
                    activate: Box::new(|this: &mut Self| (this.on_pause_all)()),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Resume all backups".into(),
                    activate: Box::new(|this: &mut Self| (this.on_resume_all)()),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Check for updates".into(),
                    activate: Box::new(|this: &mut Self| (this.on_check_updates)()),
                    ..Default::default()
                }
                .into(),
                ksni::MenuItem::Separator,
                StandardItem {
                    label: "Exit Haven Daemon".into(),
                    activate: Box::new(|this: &mut Self| this.shutdown.notify_waiters()),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    let img = image::load_from_memory(ICON_PNG)?.into_rgba8();
    let (w, h) = img.dimensions();
    let mut argb = Vec::with_capacity((w * h * 4) as usize);
    for px in img.pixels() {
        argb.push(px[3]);
        argb.push(px[0]);
        argb.push(px[1]);
        argb.push(px[2]);
    }

    let service = ksni::TrayService::new(HavenKsni {
        icon_argb: argb,
        width: w as i32,
        height: h as i32,
        on_pause_all,
        on_resume_all,
        on_check_updates,
        shutdown,
    });
    let _ = service.run();
    Ok(())
}
