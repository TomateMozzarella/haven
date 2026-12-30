use chrono::Utc;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;

use crate::error::{HavenError, Result};
use crate::model::MountedSnapshotInfo;

/// Cross-platform read-only snapshot mount manager.
/// Uses isolated private per-mount staging directories (`<data_dir>/mounts/mount-<uuid>`) so
/// double-mounting never collides, validates free disk space beforehand, enforces read-only
/// permissions strictly, and guarantees cleanup on unmount or daemon shutdown (H22).
pub struct SnapshotMountManager {
    active: Mutex<HashMap<String, ActiveMount>>,
}

struct ActiveMount {
    info: MountedSnapshotInfo,
    staging_dir: PathBuf,
    #[cfg(target_os = "windows")]
    drive_letter: Option<String>,
}

impl Default for SnapshotMountManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SnapshotMountManager {
    pub fn new() -> Self {
        Self {
            active: Mutex::new(HashMap::new()),
        }
    }

    pub fn list(&self) -> Vec<MountedSnapshotInfo> {
        self.active
            .lock()
            .unwrap()
            .values()
            .map(|m| m.info.clone())
            .collect()
    }

    /// Allocate a unique, private staging directory under Haven's data directory.
    /// Note: Mounting writes a temporary decrypted read-only copy until unmounted.
    pub fn prepare_staging_dir(&self, _snapshot_id: &str) -> Result<PathBuf> {
        let base = crate::default_data_dir().join("mounts");
        std::fs::create_dir_all(&base)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700));
        }
        let dir = base.join(format!("mount-{}", Uuid::new_v4().simple()));
        std::fs::create_dir(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(dir)
    }

    /// Clean up an unregistered staging directory if restore or registration fails.
    pub fn discard_staging_dir(&self, staging_dir: &Path) {
        if staging_dir.exists() {
            let _ = make_tree_writable(staging_dir);
            let _ = std::fs::remove_dir_all(staging_dir);
        }
    }

    /// Check that the filesystem backing `dir` has at least `required_bytes + 64 MiB` free.
    pub fn check_available_space(dir: &Path, required_bytes: u64) -> Result<()> {
        let needed = required_bytes.saturating_add(64 * 1024 * 1024);
        if let Some(avail) = available_space_bytes(dir) {
            if avail < needed {
                return Err(HavenError::Storage(format!(
                    "Insufficient disk space to mount snapshot (need {} bytes including headroom, {} bytes available)",
                    needed, avail
                )));
            }
        }
        Ok(())
    }

    /// Finalize a populated staging directory as a read-only mounted snapshot.
    pub fn register_mount(
        &self,
        snapshot_id: String,
        job_id: String,
        job_name: String,
        staging_dir: PathBuf,
        preferred_mount: Option<&str>,
    ) -> Result<MountedSnapshotInfo> {
        if let Err(e) = make_tree_readonly(&staging_dir) {
            self.discard_staging_dir(&staging_dir);
            return Err(HavenError::Storage(format!(
                "Failed to enforce read-only permissions on mount staging dir: {e}"
            )));
        }

        #[cfg(target_os = "windows")]
        let (mount_point, drive_letter, backend_kind) = {
            let drive = pick_free_windows_drive(preferred_mount);
            if let Some(ref drv) = drive {
                use std::os::windows::process::CommandExt;
                let status = std::process::Command::new("subst")
                    .arg(drv)
                    .arg(&staging_dir)
                    .creation_flags(0x0800_0000)
                    .status();
                if status.map(|s| s.success()).unwrap_or(false) {
                    (format!("{drv}\\"), Some(drv.clone()), "Windows Virtual Drive (Temp Decrypted Copy)".to_string())
                } else {
                    (
                        staging_dir.to_string_lossy().to_string(),
                        None,
                        "Read-Only Virtual Folder (Temp Decrypted Copy)".to_string(),
                    )
                }
            } else {
                (
                    staging_dir.to_string_lossy().to_string(),
                    None,
                    "Read-Only Virtual Folder (Temp Decrypted Copy)".to_string(),
                )
            }
        };

        #[cfg(not(target_os = "windows"))]
        let (mount_point, backend_kind) = {
            let _ = preferred_mount;
            (
                staging_dir.to_string_lossy().to_string(),
                "Read-Only Virtual Folder (Temp Decrypted Copy)".to_string(),
            )
        };

        let info = MountedSnapshotInfo {
            snapshot_id,
            job_id,
            job_name,
            mount_point: mount_point.clone(),
            mounted_at: Utc::now(),
            backend_kind,
        };

        let entry = ActiveMount {
            info: info.clone(),
            staging_dir,
            #[cfg(target_os = "windows")]
            drive_letter,
        };

        self.active.lock().unwrap().insert(mount_point, entry);
        Ok(info)
    }

    pub fn unmount(&self, mount_point: &str) -> Result<bool> {
        let removed = self.active.lock().unwrap().remove(mount_point);
        let Some(entry) = removed else {
            return Err(HavenError::Storage(format!(
                "No active mount at '{mount_point}'"
            )));
        };
        cleanup_mount(entry)?;
        Ok(true)
    }

    pub fn unmount_all(&self) {
        let entries: Vec<ActiveMount> = self
            .active
            .lock()
            .unwrap()
            .drain()
            .map(|(_, v)| v)
            .collect();
        for entry in entries {
            let _ = cleanup_mount(entry);
        }
    }

    /// Scan `<data_dir>/mounts/mount-*` on daemon startup and securely remove any orphaned
    /// temporary decrypted copies left behind after a crash or power loss (S11).
    pub fn cleanup_orphaned_mounts_in(base: &Path) -> Result<usize> {
        if !base.exists() {
            return Ok(0);
        }
        let mut cleaned = 0usize;
        for entry_res in std::fs::read_dir(base)? {
            let entry = entry_res?;
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("mount-") && entry.path().is_dir() {
                let path = entry.path();
                let _ = make_tree_writable(&path);
                std::fs::remove_dir_all(&path)?;
                cleaned += 1;
            }
        }
        Ok(cleaned)
    }

    pub fn cleanup_orphaned_mounts(&self) -> Result<usize> {
        let base = crate::default_data_dir().join("mounts");
        Self::cleanup_orphaned_mounts_in(&base)
    }
}

fn cleanup_mount(entry: ActiveMount) -> Result<()> {
    #[cfg(target_os = "windows")]
    if let Some(drv) = entry.drive_letter {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("subst")
            .args([&drv, "/D"])
            .creation_flags(0x0800_0000)
            .status();
    }
    if entry.staging_dir.exists() {
        make_tree_writable(&entry.staging_dir).map_err(|e| {
            HavenError::Storage(format!(
                "Failed to restore write permissions before mount cleanup '{}': {e}",
                entry.staging_dir.display()
            ))
        })?;
        std::fs::remove_dir_all(&entry.staging_dir).map_err(|e| {
            HavenError::Storage(format!(
                "Failed to remove temporary decrypted mount directory '{}': {e}",
                entry.staging_dir.display()
            ))
        })?;
    }
    Ok(())
}

#[cfg(unix)]
fn available_space_bytes(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let cpath = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(cpath.as_ptr(), &mut stat) };
    if rc == 0 {
        Some((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn available_space_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut free_avail: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_avail,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok != 0 {
        Some(free_avail)
    } else {
        None
    }
}

#[cfg(not(any(unix, target_os = "windows")))]
fn available_space_bytes(_path: &Path) -> Option<u64> {
    None
}

#[cfg(target_os = "windows")]
fn pick_free_windows_drive(preferred: Option<&str>) -> Option<String> {
    if let Some(pref) = preferred {
        let clean = pref.trim().trim_end_matches('\\').to_uppercase();
        if clean.len() == 2 && clean.ends_with(':') {
            let root = format!("{clean}\\");
            if !Path::new(&root).exists() {
                return Some(clean);
            }
        }
    }
    for letter in ['H', 'I', 'J', 'K', 'L', 'M', 'N', 'O', 'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z'] {
        let root = format!("{letter}:\\");
        if !Path::new(&root).exists() {
            return Some(format!("{letter}:"));
        }
    }
    None
}

fn make_tree_readonly(root: &Path) -> std::io::Result<()> {
    for entry_res in walkdir::WalkDir::new(root) {
        let entry = entry_res.map_err(std::io::Error::other)?;
        if entry.file_type().is_file() {
            let meta = entry.metadata()?;
            let mut perms = meta.permissions();
            perms.set_readonly(true);
            std::fs::set_permissions(entry.path(), perms)?;
        }
    }
    Ok(())
}

fn make_tree_writable(root: &Path) -> std::io::Result<()> {
    for entry_res in walkdir::WalkDir::new(root) {
        let entry = entry_res.map_err(std::io::Error::other)?;
        let meta = entry.metadata()?;
        let mut perms = meta.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(entry.path(), perms)?;
    }
    Ok(())
}
