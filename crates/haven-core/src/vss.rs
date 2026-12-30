use std::path::{Path, PathBuf};
#[cfg(target_os = "windows")]
use tracing::{info, warn};

/// Cross-platform abstraction for Volume Shadow Copy Service (Windows VSS)
/// so locked files (browser profiles, Outlook PSTs, SQLite DBs) can be backed up consistently.
pub struct VssGuard {
    #[cfg(target_os = "windows")]
    shadow_id: Option<String>,
    mapped_root: Option<PathBuf>,
}

impl VssGuard {
    /// Attempt to create a VSS shadow copy on Windows if enabled and elevated.
    /// Gracefully falls back to direct file reads when non-elevated or on Linux.
    pub fn acquire(source: &Path, enabled: bool) -> Self {
        if !enabled {
            return Self::noop();
        }

        #[cfg(target_os = "windows")]
        {
            if let Some(drive) = extract_windows_drive(source) {
                match create_windows_shadow(&drive) {
                    Ok((shadow_id, device_path)) => {
                        info!(drive = %drive, shadow = %shadow_id, "Acquired Windows VSS snapshot");
                        return Self {
                            shadow_id: Some(shadow_id),
                            mapped_root: Some(PathBuf::from(device_path)),
                        };
                    }
                    Err(err) => {
                        warn!(drive = %drive, error = %err, "VSS unavailable (running without admin?); falling back to live reads");
                    }
                }
            }
            Self::noop()
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = source;
            Self::noop()
        }
    }

    fn noop() -> Self {
        Self {
            #[cfg(target_os = "windows")]
            shadow_id: None,
            mapped_root: None,
        }
    }

    pub fn is_active(&self) -> bool {
        self.mapped_root.is_some()
    }

    pub fn shadow_device(&self) -> Option<&Path> {
        self.mapped_root.as_deref()
    }

    pub fn resolve_path(&self, original: &Path) -> PathBuf {
        let Some(ref root) = self.mapped_root else {
            return original.to_path_buf();
        };
        let s = original.to_string_lossy();
        if s.len() >= 3 && &s[1..3] == ":\\" {
            let candidate = root.join(&s[3..]);
            if candidate.exists() {
                return candidate;
            }
        }
        original.to_path_buf()
    }
}

impl Drop for VssGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        if let Some(ref id) = self.shadow_id {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = std::process::Command::new("vssadmin")
                .creation_flags(CREATE_NO_WINDOW)
                .args(["delete", "shadows", &format!("/Shadow={id}"), "/Quiet"])
                .status();
            info!(shadow = %id, "Released Windows VSS snapshot");
        }
    }
}

#[cfg(target_os = "windows")]
fn extract_windows_drive(path: &Path) -> Option<String> {
    let s = path.to_string_lossy();
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        Some(format!("{}:\\", bytes[0] as char))
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn create_windows_shadow(drive: &str) -> Result<(String, String), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Use PowerShell WMI Win32_ShadowCopy for reliable, zero-C-dependency VSS creation on Windows 11.
    let ps = format!(
        "$r = (Get-WmiObject -List Win32_ShadowCopy).Create('{}', 'ClientAccessible'); \
         if ($r.ReturnValue -ne 0) {{ exit $r.ReturnValue }}; \
         $s = Get-WmiObject Win32_ShadowCopy | Where-Object {{ $_.ID -eq $r.ShadowID }}; \
         Write-Output \"$($s.ID)|$($s.DeviceObject)\"",
        drive
    );
    let output = Command::new("powershell")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let mut parts = stdout.splitn(2, '|');
    let id = parts.next().ok_or("Missing shadow ID")?.to_string();
    let dev = parts.next().ok_or("Missing device object")?.to_string();
    Ok((id, dev))
}
