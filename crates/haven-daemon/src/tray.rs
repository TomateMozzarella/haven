use haven_core::APP_VERSION;
use std::process::Command;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tracing::{info, warn};

const ICON_IDLE: &[u8] = include_bytes!("../assets/icon-idle.png");
const ICON_ACTIVE: &[u8] = include_bytes!("../assets/icon-active.png");
const ICON_ERROR: &[u8] = include_bytes!("../assets/icon-error.png");
const ICON_UPDATE: &[u8] = include_bytes!("../assets/icon-update.png");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayVisualState {
    Idle,
    Active(u8),
    Error,
    Update(String),
}

struct TrayShared {
    state: TrayVisualState,
    jobs: Vec<(String, String)>,
    generation: u64,
}

/// Thread-safe handle allowing `havend` to update the embedded tray icon, tooltip, and Run-Job submenu live.
pub struct TrayBridge {
    inner: Mutex<TrayShared>,
}

impl TrayBridge {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(TrayShared {
                state: TrayVisualState::Idle,
                jobs: Vec::new(),
                generation: 0,
            }),
        })
    }

    pub fn set_state(&self, state: TrayVisualState) {
        if let Ok(mut g) = self.inner.lock() {
            if g.state != state {
                g.state = state;
                g.generation = g.generation.wrapping_add(1);
            }
        }
    }

    pub fn set_jobs(&self, jobs: Vec<(String, String)>) {
        if let Ok(mut g) = self.inner.lock() {
            if g.jobs != jobs {
                g.jobs = jobs;
                g.generation = g.generation.wrapping_add(1);
            }
        }
    }

    fn snapshot(&self) -> (u64, TrayVisualState, Vec<(String, String)>) {
        let g = self.inner.lock().unwrap();
        (g.generation, g.state.clone(), g.jobs.clone())
    }
}

#[cfg(target_os = "windows")]
fn state_icon_bytes(state: &TrayVisualState) -> &'static [u8] {
    match state {
        TrayVisualState::Idle => ICON_IDLE,
        TrayVisualState::Active(_) => ICON_ACTIVE,
        TrayVisualState::Error => ICON_ERROR,
        TrayVisualState::Update(_) => ICON_UPDATE,
    }
}

fn state_tooltip(state: &TrayVisualState) -> String {
    match state {
        TrayVisualState::Idle => format!("Haven v{APP_VERSION} — Running in background"),
        TrayVisualState::Active(pct) => format!("Haven v{APP_VERSION} — Backing up ({pct}%)"),
        TrayVisualState::Error => format!("Haven v{APP_VERSION} — Last backup encountered an error"),
        TrayVisualState::Update(ver) => format!("Haven v{APP_VERSION} — Update v{ver} available"),
    }
}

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
    bridge: Arc<TrayBridge>,
    on_run_job: Arc<dyn Fn(String) + Send + Sync>,
    on_pause_all: Arc<dyn Fn() + Send + Sync>,
    on_resume_all: Arc<dyn Fn() + Send + Sync>,
    on_check_updates: Arc<dyn Fn() + Send + Sync>,
    shutdown: Arc<Notify>,
) {
    std::thread::Builder::new()
        .name("haven-tray".into())
        .spawn(move || {
            info!("Starting embedded Haven dynamic system tray");
            #[cfg(target_os = "windows")]
            if let Err(e) = run_windows_tray(
                bridge,
                on_run_job,
                on_pause_all,
                on_resume_all,
                on_check_updates,
                shutdown,
            ) {
                warn!(error = %e, "Windows tray exited");
            }
            #[cfg(target_os = "linux")]
            if let Err(e) = run_linux_tray(
                bridge,
                on_run_job,
                on_pause_all,
                on_resume_all,
                on_check_updates,
                shutdown,
            ) {
                warn!(error = %e, "Linux tray exited");
            }
        })
        .ok();
}

#[cfg(target_os = "windows")]
fn load_win_icon(png_bytes: &[u8]) -> anyhow::Result<tray_icon::Icon> {
    let img = image::load_from_memory(png_bytes)?.into_rgba8();
    let (w, h) = img.dimensions();
    Ok(tray_icon::Icon::from_rgba(img.into_raw(), w, h)?)
}

#[cfg(target_os = "windows")]
fn build_win_menu(
    jobs: &[(String, String)],
) -> anyhow::Result<(
    tray_icon::menu::Menu,
    tray_icon::menu::MenuItem,
    tray_icon::menu::MenuItem,
    tray_icon::menu::MenuItem,
    tray_icon::menu::MenuItem,
    tray_icon::menu::MenuItem,
    Vec<(tray_icon::menu::MenuId, String)>,
)> {
    use tray_icon::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};

    let menu = Menu::new();
    let item_open = MenuItem::new("Open Haven", true, None);
    let run_sub = Submenu::new("Run job now", !jobs.is_empty());
    let mut job_ids = Vec::with_capacity(jobs.len());
    for (id, name) in jobs {
        let mi = MenuItem::new(name, true, None);
        job_ids.push((mi.id().clone(), id.clone()));
        run_sub.append(&mi)?;
    }

    let item_pause = MenuItem::new("Pause all backups", true, None);
    let item_resume = MenuItem::new("Resume all backups", true, None);
    let item_update = MenuItem::new("Check for updates", true, None);
    let item_quit = MenuItem::new("Exit Haven Daemon", true, None);

    menu.append_items(&[
        &item_open,
        &run_sub,
        &PredefinedMenuItem::separator(),
        &item_pause,
        &item_resume,
        &PredefinedMenuItem::separator(),
        &item_update,
        &PredefinedMenuItem::separator(),
        &item_quit,
    ])?;

    Ok((menu, item_open, item_pause, item_resume, item_update, item_quit, job_ids))
}

#[cfg(target_os = "windows")]
fn run_windows_tray(
    bridge: Arc<TrayBridge>,
    on_run_job: Arc<dyn Fn(String) + Send + Sync>,
    on_pause_all: Arc<dyn Fn() + Send + Sync>,
    on_resume_all: Arc<dyn Fn() + Send + Sync>,
    on_check_updates: Arc<dyn Fn() + Send + Sync>,
    shutdown: Arc<Notify>,
) -> anyhow::Result<()> {
    use tray_icon::{
        menu::MenuEvent, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
    };

    let (mut last_gen, mut last_state, mut last_jobs) = bridge.snapshot();
    let (menu, mut item_open, mut item_pause, mut item_resume, mut item_update, mut item_quit, mut job_ids) =
        build_win_menu(&last_jobs)?;

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip(state_tooltip(&last_state))
        .with_icon(load_win_icon(state_icon_bytes(&last_state))?)
        .build()?;

    let menu_rx = MenuEvent::receiver();
    let tray_rx = TrayIconEvent::receiver();

    loop {
        let (cur_gen, cur_state, cur_jobs) = bridge.snapshot();
        if cur_gen != last_gen {
            if cur_state != last_state {
                let _ = tray.set_tooltip(Some(state_tooltip(&cur_state)));
                if let Ok(ic) = load_win_icon(state_icon_bytes(&cur_state)) {
                    let _ = tray.set_icon(Some(ic));
                }
                last_state = cur_state;
            }
            if cur_jobs != last_jobs {
                if let Ok((m, open, pause, resume, upd, quit, jids)) = build_win_menu(&cur_jobs) {
                    tray.set_menu(Some(Box::new(m)));
                    item_open = open;
                    item_pause = pause;
                    item_resume = resume;
                    item_update = upd;
                    item_quit = quit;
                    job_ids = jids;
                    last_jobs = cur_jobs;
                }
            }
            last_gen = cur_gen;
        }

        if let Ok(evt) = tray_rx.try_recv() {
            match evt {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => {
                    launch_ui();
                }
                _ => {}
            }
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
                drop(tray);
                shutdown.notify_one();
                shutdown.notify_waiters();
                break;
            } else if let Some((_, jid)) = job_ids.iter().find(|(mid, _)| *mid == event.id) {
                on_run_job(jid.clone());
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
fn png_to_ksni_icon(png_bytes: &[u8]) -> anyhow::Result<ksni::Icon> {
    let img = image::load_from_memory(png_bytes)?.into_rgba8();
    let (w, h) = img.dimensions();
    let mut argb = Vec::with_capacity((w * h * 4) as usize);
    for px in img.pixels() {
        argb.push(px[3]);
        argb.push(px[0]);
        argb.push(px[1]);
        argb.push(px[2]);
    }
    Ok(ksni::Icon {
        width: w as i32,
        height: h as i32,
        data: argb,
    })
}

#[cfg(target_os = "linux")]
fn run_linux_tray(
    bridge: Arc<TrayBridge>,
    on_run_job: Arc<dyn Fn(String) + Send + Sync>,
    on_pause_all: Arc<dyn Fn() + Send + Sync>,
    on_resume_all: Arc<dyn Fn() + Send + Sync>,
    on_check_updates: Arc<dyn Fn() + Send + Sync>,
    shutdown: Arc<Notify>,
) -> anyhow::Result<()> {
    use ksni::menu::*;

    struct HavenKsni {
        bridge: Arc<TrayBridge>,
        icon_idle: ksni::Icon,
        icon_active: ksni::Icon,
        icon_error: ksni::Icon,
        icon_update: ksni::Icon,
        on_run_job: Arc<dyn Fn(String) + Send + Sync>,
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
            let (_, state, _) = self.bridge.snapshot();
            state_tooltip(&state)
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let (_, state, _) = self.bridge.snapshot();
            let ic = match state {
                TrayVisualState::Idle => &self.icon_idle,
                TrayVisualState::Active(_) => &self.icon_active,
                TrayVisualState::Error => &self.icon_error,
                TrayVisualState::Update(_) => &self.icon_update,
            };
            vec![ic.clone()]
        }
        fn activate(&mut self, _x: i32, _y: i32) {
            launch_ui();
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            let (_, _, jobs) = self.bridge.snapshot();
            let run_items: Vec<ksni::MenuItem<Self>> = jobs
                .into_iter()
                .map(|(jid, jname)| {
                    StandardItem {
                        label: jname,
                        activate: Box::new(move |this: &mut Self| (this.on_run_job)(jid.clone())),
                        ..Default::default()
                    }
                    .into()
                })
                .collect();

            let mut items = vec![
                StandardItem {
                    label: "Open Haven".into(),
                    activate: Box::new(|_| launch_ui()),
                    ..Default::default()
                }
                .into(),
                SubMenu {
                    label: "Run job now".into(),
                    enabled: !run_items.is_empty(),
                    submenu: run_items,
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
                    activate: Box::new(|this: &mut Self| {
                        this.shutdown.notify_one();
                        this.shutdown.notify_waiters();
                    }),
                    ..Default::default()
                }
                .into(),
            ];
            let _ = &mut items;
            items
        }
    }

    let service = ksni::TrayService::new(HavenKsni {
        bridge: Arc::clone(&bridge),
        icon_idle: png_to_ksni_icon(ICON_IDLE)?,
        icon_active: png_to_ksni_icon(ICON_ACTIVE)?,
        icon_error: png_to_ksni_icon(ICON_ERROR)?,
        icon_update: png_to_ksni_icon(ICON_UPDATE)?,
        on_run_job,
        on_pause_all,
        on_resume_all,
        on_check_updates,
        shutdown,
    });
    let handle = service.handle();
    let bridge_poll = Arc::clone(&bridge);
    std::thread::spawn(move || {
        let mut seen = bridge_poll.snapshot().0;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let now = bridge_poll.snapshot().0;
            if now != seen {
                seen = now;
                handle.update(|_| {});
            }
        }
    });
    let _ = service.run();
    Ok(())
}
