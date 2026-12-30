pub mod anomaly;
pub mod cdp;
pub mod chunker;
pub mod crypto;
pub mod db;
pub mod disks;
pub mod engine;
pub mod error;
pub mod filter;
pub mod model;
pub mod mount;
pub mod pack;
pub mod platform;
pub mod secrets;
pub mod storage;
pub mod vss;

use directories::ProjectDirs;
use std::path::PathBuf;

pub const APP_NAME: &str = "Haven";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_REPO: &str = "TomateMozzarella/haven";

/// Detect whether Haven is running in Portable Mode (either via `HAVEN_PORTABLE=1`,
/// `--portable`, or a `portable.flag` file sitting next to the executable).
pub fn is_portable_mode() -> bool {
    if std::env::var("HAVEN_PORTABLE").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")) {
        return true;
    }
    if std::env::args().any(|a| a == "--portable") {
        return true;
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("portable.flag").exists() {
                return true;
            }
        }
    }
    false
}

/// Resolve the Haven data directory:
/// - Portable mode: `<exe_dir>/data`
/// - Windows installed: `%LOCALAPPDATA%\TomateMozzarella\haven\data`
/// - Linux installed: `~/.local/share/haven`
pub fn default_data_dir() -> PathBuf {
    if is_portable_mode() {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                return dir.join("data");
            }
        }
        return PathBuf::from("data");
    }
    if let Some(proj) = ProjectDirs::from("io.github", "TomateMozzarella", "haven") {
        proj.data_local_dir().to_path_buf()
    } else {
        PathBuf::from(".haven-data")
    }
}

pub fn default_db_path() -> PathBuf {
    default_data_dir().join("haven.db")
}
