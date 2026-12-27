pub mod chunker;
pub mod crypto;
pub mod db;
pub mod engine;
pub mod error;
pub mod filter;
pub mod model;
pub mod storage;
pub mod vss;

use directories::ProjectDirs;
use std::path::PathBuf;

pub const APP_NAME: &str = "Haven";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_REPO: &str = "TomateMozzarella/haven";

/// Resolve the platform-standard Haven data directory:
/// - Windows: `%APPDATA%\TomateMozzarella\Haven\data`
/// - Linux: `~/.local/share/haven`
pub fn default_data_dir() -> PathBuf {
    if let Some(proj) = ProjectDirs::from("io.github", "TomateMozzarella", "haven") {
        proj.data_local_dir().to_path_buf()
    } else {
        PathBuf::from(".haven-data")
    }
}

pub fn default_db_path() -> PathBuf {
    default_data_dir().join("haven.db")
}
