use anyhow::Result;
use tracing::{info, warn};

/// Synchronize OS autostart entries for `havend` and `haven-tray` on Windows 11 and Linux.
pub fn apply_autostart(autostart_daemon: bool, autostart_tray: bool) -> Result<()> {
    let current_exe = std::env::current_exe()?;
    let bin_dir = current_exe
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));

    #[cfg(target_os = "windows")]
    {
        let daemon_exe = bin_dir.join("havend.exe");
        let tray_exe = bin_dir.join("haven-tray.exe");
        set_windows_run_key("HavenDaemon", &daemon_exe, autostart_daemon)?;
        set_windows_run_key("HavenTray", &tray_exe, autostart_tray)?;
    }

    #[cfg(not(target_os = "windows"))]
    {
        let daemon_exe = bin_dir.join("havend");
        let tray_exe = bin_dir.join("haven-tray");
        set_linux_autostart("havend", "Haven Backup Daemon", &daemon_exe, autostart_daemon)?;
        set_linux_autostart("haven-tray", "Haven System Tray", &tray_exe, autostart_tray)?;
    }

    info!(
        autostart_daemon,
        autostart_tray, "Updated OS autostart configuration"
    );
    Ok(())
}

#[cfg(target_os = "windows")]
fn set_windows_run_key(name: &str, exe: &std::path::Path, enable: bool) -> Result<()> {
    use std::process::Command;
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    if enable {
        let status = Command::new("reg")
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
        if !status.success() {
            warn!(name, "Failed to register Windows Run key");
        }
    } else {
        let _ = Command::new("reg")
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
        if let Err(e) = std::fs::remove_file(&desktop_file) {
            warn!(path = %desktop_file.display(), error = %e, "Failed to remove Linux autostart file");
        }
    }
    Ok(())
}
