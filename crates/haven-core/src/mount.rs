use chrono::Utc;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::error::{HavenError, Result};
use crate::model::MountedSnapshotInfo;

/// Cross-platform read-only snapshot mount manager.
/// - On Windows: maps a clean read-only virtual drive letter (e.g. `H:\`) via `subst` (zero third-party kernel drivers required) backed by an isolated read-only staging tree.
/// - On Linux/Unix: mounts a read-only directory under `<temp>/haven-mounts/<snap_short>` with read-only permissions.
///
/// All mounts are cleanly unmounted and wiped on `unmount()` or daemon shutdown.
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

    /// Allocate a clean staging directory for restoring a snapshot read-only.
    pub fn prepare_staging_dir(&self, snapshot_id: &str) -> Result<PathBuf> {
        let short = &snapshot_id[..snapshot_id.len().min(10)];
        let dir = std::env::temp_dir()
            .join("haven-mounts")
            .join(format!("snap-{short}"));
        if dir.exists() {
            let _ = make_tree_writable(&dir);
            let _ = std::fs::remove_dir_all(&dir);
        }
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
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
        let _ = make_tree_readonly(&staging_dir);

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
                    (format!("{drv}\\"), Some(drv.clone()), "Windows Virtual Drive".to_string())
                } else {
                    (
                        staging_dir.to_string_lossy().to_string(),
                        None,
                        "Read-Only Virtual Folder".to_string(),
                    )
                }
            } else {
                (
                    staging_dir.to_string_lossy().to_string(),
                    None,
                    "Read-Only Virtual Folder".to_string(),
                )
            }
        };

        #[cfg(not(target_os = "windows"))]
        let (mount_point, backend_kind) = {
            let _ = preferred_mount;
            (
                staging_dir.to_string_lossy().to_string(),
                "Read-Only Virtual Folder".to_string(),
            )
        };

        let info = MountedSnapshotInfo {
            snapshot_id: snapshot_id.clone(),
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
        cleanup_mount(entry);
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
            cleanup_mount(entry);
        }
    }
}

fn cleanup_mount(entry: ActiveMount) {
    #[cfg(target_os = "windows")]
    if let Some(drv) = entry.drive_letter {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("subst")
            .args([&drv, "/D"])
            .creation_flags(0x0800_0000)
            .status();
    }
    let _ = make_tree_writable(&entry.staging_dir);
    let _ = std::fs::remove_dir_all(&entry.staging_dir);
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
    for entry in walkdir::WalkDir::new(root).into_iter().flatten() {
        if entry.file_type().is_file() {
            if let Ok(meta) = entry.metadata() {
                let mut perms = meta.permissions();
                perms.set_readonly(true);
                let _ = std::fs::set_permissions(entry.path(), perms);
            }
        }
    }
    Ok(())
}

fn make_tree_writable(root: &Path) -> std::io::Result<()> {
    for entry in walkdir::WalkDir::new(root).into_iter().flatten() {
        if let Ok(meta) = entry.metadata() {
            let mut perms = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(entry.path(), perms);
        }
    }
    Ok(())
}
