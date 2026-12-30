use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::model::PostBackupAction;

/// Detect whether the host is currently running on battery power (zero subprocess overhead).
pub fn is_on_battery() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        unsafe {
            let mut status: SYSTEM_POWER_STATUS = std::mem::zeroed();
            if GetSystemPowerStatus(&mut status) != 0 {
                // ACLineStatus: 0 = Offline (battery), 1 = Online (AC), 255 = Unknown
                return status.ACLineStatus == 0;
            }
        }
        false
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
            for entry in entries.flatten() {
                let status_path = entry.path().join("status");
                if let Ok(status) = std::fs::read_to_string(status_path) {
                    if status.trim().eq_ignore_ascii_case("Discharging") {
                        return true;
                    }
                }
            }
        }
        false
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        false
    }
}

/// Best-effort metered-connection detection cached for 60 seconds so it never blocks the scheduler.
pub fn is_metered_connection() -> bool {
    static CACHE: OnceLock<Mutex<Option<(Instant, bool)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((checked_at, val)) = *guard {
            if checked_at.elapsed() < Duration::from_secs(60) {
                return val;
            }
        }
    }

    let result = probe_metered_connection();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), result));
    }
    result
}

fn probe_metered_connection() -> bool {
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = std::process::Command::new("nmcli")
            .args(["-t", "-f", "GENERAL.METERED", "dev", "show"])
            .output()
        {
            if out.status.success() {
                let txt = String::from_utf8_lossy(&out.stdout);
                return txt
                    .lines()
                    .any(|l| l.to_ascii_lowercase().contains("yes"));
            }
        }
        false
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // Fast non-blocking check via netsh WLAN cost when available.
        // Returns false on wired/unknown networks to avoid stalling backups.
        let out = std::process::Command::new("netsh")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["wlan", "show", "interfaces"])
            .output();
        if let Ok(out) = out {
            if out.status.success() {
                let txt = String::from_utf8_lossy(&out.stdout);
                let connected_ssid = txt.lines().find_map(|line| {
                    let trimmed = line.trim();
                    if let Some(rest) = trimmed.strip_prefix("Profile") {
                        rest.split(':').nth(1).map(|s| s.trim().to_string())
                    } else {
                        None
                    }
                });
                if let Some(profile) = connected_ssid.filter(|s| !s.is_empty()) {
                    if let Ok(p_out) = std::process::Command::new("netsh")
                        .creation_flags(CREATE_NO_WINDOW)
                        .args(["wlan", "show", "profile", &format!("name={profile}")])
                        .output()
                    {
                        if p_out.status.success() {
                            let p_txt = String::from_utf8_lossy(&p_out.stdout).to_ascii_lowercase();
                            return p_txt.contains("cost")
                                && (p_txt.contains("fixed") || p_txt.contains("variable"));
                        }
                    }
                }
            }
        }
        false
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        false
    }
}

/// Lower the current process CPU scheduling priority for background backup friendliness.
pub fn apply_low_priority() {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS,
        };
        unsafe {
            let _ = SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
        }
    }
    #[cfg(unix)]
    {
        unsafe {
            let _ = libc::setpriority(libc::PRIO_PROCESS, 0, 10);
        }
    }
}

/// Lower ONLY the current worker thread's scheduling priority so the daemon control plane stays responsive.
pub fn apply_low_thread_priority() {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
    }
}

/// Resolve a local/USB repository path, matching volume label or serial number so backups survive
/// mount-point or drive-letter changes. When `volume_label` is configured, NEVER falls back to an
/// unverified arbitrary path if the volume does not match (H37).
pub fn resolve_usb_target_path(
    configured_path: &str,
    volume_label: Option<&str>,
) -> Option<PathBuf> {
    let trimmed_label = volume_label.map(str::trim).filter(|s| !s.is_empty());

    if let Some(label) = trimmed_label {
        #[cfg(target_os = "windows")]
        {
            if let Some(root) = find_windows_volume_root(label) {
                let sub = strip_windows_drive_prefix(configured_path);
                let resolved = if sub.is_empty() {
                    PathBuf::from(root)
                } else {
                    PathBuf::from(root).join(sub)
                };
                return Some(resolved);
            }
            return None;
        }

        #[cfg(target_os = "linux")]
        {
            if let Some(mount_root) = find_linux_volume_mount(label) {
                let sub = extract_linux_relative_subpath(configured_path, label);
                return Some(if sub.is_empty() {
                    mount_root
                } else {
                    mount_root.join(sub)
                });
            }
            return None;
        }

        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            let _ = label;
            return None;
        }
    }

    if !configured_path.is_empty() && Path::new(configured_path).exists() {
        return Some(PathBuf::from(configured_path));
    }
    None
}

#[cfg(target_os = "linux")]
fn find_linux_volume_mount(label_or_uuid: &str) -> Option<PathBuf> {
    // 1. Check udev by-label / by-uuid links against /proc/mounts.
    for dir in ["/dev/disk/by-label", "/dev/disk/by-uuid"] {
        let link = Path::new(dir).join(label_or_uuid);
        if let Ok(target_dev) = std::fs::canonicalize(&link) {
            let target_str = target_dev.to_string_lossy();
            if let Ok(mounts) = std::fs::read_to_string("/proc/mounts") {
                for line in mounts.lines() {
                    let mut parts = line.split_whitespace();
                    let dev = parts.next().unwrap_or("");
                    let mnt = parts.next().unwrap_or("");
                    if !mnt.is_empty() && dev == target_str.as_ref() {
                        return Some(PathBuf::from(mnt.replace("\\040", " ")));
                    }
                }
            }
        }
    }

    // 2. Fallback: exact standard mount directory name matching the volume label.
    let user = std::env::var("USER").unwrap_or_default();
    let candidates = [
        format!("/media/{user}/{label_or_uuid}"),
        format!("/run/media/{user}/{label_or_uuid}"),
        format!("/mnt/{label_or_uuid}"),
    ];
    for cand in candidates {
        let p = Path::new(&cand);
        if p.exists() {
            return Some(p.to_path_buf());
        }
    }
    None
}

#[cfg(target_os = "linux")]
pub fn extract_linux_relative_subpath(configured_path: &str, label: &str) -> PathBuf {
    let trimmed = configured_path.trim();
    if trimmed.is_empty() {
        return PathBuf::new();
    }
    // Strip standard removable mount prefix (`/media/<user>/<vol>/...`, `/run/media/<user>/<vol>/...`, `/mnt/<vol>/...`)
    // preserving ALL nested relative path components.
    let comps: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    if comps.len() >= 4 && comps[0] == "run" && comps[1] == "media" {
        return comps[4..].iter().collect();
    }
    if comps.len() >= 3 && comps[0] == "media" {
        return comps[3..].iter().collect();
    }
    if comps.len() >= 2 && comps[0] == "mnt" {
        return comps[2..].iter().collect();
    }
    // If path contains the label segment directly, keep everything after it.
    if let Some(pos) = comps.iter().position(|c| c.eq_ignore_ascii_case(label)) {
        return comps[pos + 1..].iter().collect();
    }
    PathBuf::new()
}

#[cfg(target_os = "windows")]
fn strip_windows_drive_prefix(path: &str) -> &str {
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        path[2..].trim_start_matches(['\\', '/'])
    } else {
        path.trim_start_matches(['\\', '/'])
    }
}

#[cfg(target_os = "windows")]
fn find_windows_volume_root(target_label_or_serial: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetLogicalDrives, GetVolumeInformationW};

    let needle = target_label_or_serial.trim().to_ascii_lowercase();
    let needle_compact = needle.replace('-', "");
    let mask = unsafe { GetLogicalDrives() };
    for idx in 0u32..26u32 {
        if (mask & (1 << idx)) == 0 {
            continue;
        }
        let letter = (b'A' + idx as u8) as char;
        let root = format!("{letter}:\\");
        let wide_root: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        let mut vol_name = [0u16; 261];
        let mut serial: u32 = 0;
        let mut max_comp: u32 = 0;
        let mut flags: u32 = 0;
        let mut fs_name = [0u16; 261];
        let ok = unsafe {
            GetVolumeInformationW(
                wide_root.as_ptr(),
                vol_name.as_mut_ptr(),
                vol_name.len() as u32,
                &mut serial,
                &mut max_comp,
                &mut flags,
                fs_name.as_mut_ptr(),
                fs_name.len() as u32,
            )
        };
        if ok == 0 {
            continue;
        }
        let end = vol_name.iter().position(|&c| c == 0).unwrap_or(vol_name.len());
        let label = String::from_utf16_lossy(&vol_name[..end]).to_ascii_lowercase();
        let serial_dash = format!("{:04x}-{:04x}", (serial >> 16) & 0xFFFF, serial & 0xFFFF);
        let serial_compact = format!("{serial:08x}");
        if (!label.is_empty() && label == needle)
            || serial_dash == needle
            || serial_compact == needle_compact
        {
            return Some(root);
        }
    }
    None
}

/// Trigger an optional post-backup host sleep or shutdown.
pub fn trigger_post_backup_power_action(action: PostBackupAction) {
    match action {
        PostBackupAction::None => {}
        PostBackupAction::Sleep => {
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                let _ = std::process::Command::new("rundll32.exe")
                    .creation_flags(CREATE_NO_WINDOW)
                    .args(["powrprof.dll,SetSuspendState", "0,1,0"])
                    .spawn();
            }
            #[cfg(target_os = "linux")]
            {
                let _ = std::process::Command::new("systemctl")
                    .arg("suspend")
                    .spawn();
            }
        }
        PostBackupAction::Shutdown => {
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                let _ = std::process::Command::new("shutdown")
                    .creation_flags(CREATE_NO_WINDOW)
                    .args(["/s", "/t", "30", "/c", "Haven backup completed"])
                    .spawn();
            }
            #[cfg(target_os = "linux")]
            {
                let _ = std::process::Command::new("systemctl")
                    .arg("poweroff")
                    .spawn();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_existing_local_path() {
        let dir = tempfile::tempdir().unwrap();
        let path_str = dir.path().to_string_lossy().to_string();
        assert_eq!(
            resolve_usb_target_path(&path_str, None),
            Some(dir.path().to_path_buf())
        );
    }

    #[test]
    fn bandwidth_window_supports_daytime_and_overnight() {
        let mut cfg = crate::model::PerformanceConfig {
            max_bandwidth_kib_s: 0,
            bandwidth_window_enabled: true,
            bandwidth_window_start_hour: 8,
            bandwidth_window_end_hour: 22,
            bandwidth_window_limit_kib_s: 5120,
            ..Default::default()
        };

        assert_eq!(cfg.effective_bandwidth_bps_at_hour(12), 5120 * 1024);
        assert_eq!(cfg.effective_bandwidth_bps_at_hour(23), 0);

        cfg.bandwidth_window_start_hour = 22;
        cfg.bandwidth_window_end_hour = 6;
        assert_eq!(cfg.effective_bandwidth_bps_at_hour(23), 5120 * 1024);
        assert_eq!(cfg.effective_bandwidth_bps_at_hour(3), 5120 * 1024);
        assert_eq!(cfg.effective_bandwidth_bps_at_hour(12), 0);
    }
}
