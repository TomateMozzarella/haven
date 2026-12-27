use anyhow::Result;
use haven_core::is_portable_mode;
use tracing::info;

/// Synchronize OS autostart for the unified `havend` background daemon (+ embedded tray).
/// In Portable Mode, never modifies the Windows Registry or Linux XDG autostart directory.
pub fn apply_autostart(autostart_daemon: bool, _autostart_tray: bool) -> Result<()> {
    if is_portable_mode() {
        info!("Portable mode active — skipping OS autostart registration");
        return Ok(());
    }

    let current_exe = std::env::current_exe()?;
    let bin_dir = current_exe
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));

    #[cfg(target_os = "windows")]
    {
        let daemon_exe = bin_dir.join("havend.exe");
        set_windows_run_key("HavenDaemon", &daemon_exe, autostart_daemon)?;
        // Clean up legacy separate tray Run key if present from v0.1.0
        set_windows_run_key("HavenTray", &daemon_exe, false)?;
    }

    #[cfg(not(target_os = "windows"))]
    {
        let daemon_exe = bin_dir.join("havend");
        set_linux_autostart("havend", "Haven Backup Daemon", &daemon_exe, autostart_daemon)?;
    }

    info!(autostart_daemon, "Updated OS autostart configuration");
    Ok(())
}

#[cfg(target_os = "windows")]
fn set_windows_run_key(name: &str, exe: &std::path::Path, enable: bool) -> Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    if enable {
        let _ = Command::new("reg")
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "add",
                key,
                "/v",
                name,
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{}\"", exe.display()),
                "/f",
            ])
            .status()?;
    } else {
        let _ = Command::new("reg")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["delete", key, "/v", name, "/f"])
            .status();
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn set_linux_autostart(
    id: &str,
    display_name: &str,
    exe: &std::path::Path,
    enable: bool,
) -> Result<()> {
    let config_home = std::env::var("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
            std::path::PathBuf::from(home).join(".config")
        });
    let autostart_dir = config_home.join("autostart");
    let desktop_file = autostart_dir.join(format!("{id}.desktop"));

    if enable {
        std::fs::create_dir_all(&autostart_dir)?;
        let content = format!(
            "[Desktop Entry]\nType=Application\nName={display_name}\nExec=\"{}\"\nHidden=false\nNoDisplay=false\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        std::fs::write(&desktop_file, content)?;
    } else if desktop_file.exists() {
        let _ = std::fs::remove_file(&desktop_file);
    }
    Ok(())
}
