use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// Backup strategy mode:
/// - `IncrementalForever`: FastCDC global deduplication (every snapshot acts like a full backup).
/// - `Full`: Always writes a complete baseline snapshot.
/// - `Incremental`: Records changes since the immediately preceding snapshot.
/// - `Differential`: Records changes since the last Full baseline snapshot.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackupMode {
    #[default]
    IncrementalForever,
    Full,
    Incremental,
    Differential,
}

/// Cipher suite for zero-knowledge end-to-end encryption.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CipherSuite {
    #[default]
    Aes256Gcm,
    XChaCha20Poly1305,
}

/// Supported storage targets: Local/USB, SMB/NAS, SFTP, S3-compatible, and WebDAV.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StorageTarget {
    Local {
        path: String,
        /// Optional USB volume label or serial for auto-triggering when drive connects.
        #[serde(default)]
        usb_volume_label: Option<String>,
        #[serde(default)]
        trigger_on_connect: bool,
    },
    Smb {
        /// UNC path on Windows (`\\nas\backups\haven`) or mount path / SMB URL on Linux.
        share_path: String,
        #[serde(default)]
        username: Option<String>,
        #[serde(default)]
        password: Option<String>,
        #[serde(default)]
        domain: Option<String>,
    },
    Sftp {
        host: String,
        #[serde(default = "default_sftp_port")]
        port: u16,
        username: String,
        #[serde(default)]
        password: Option<String>,
        #[serde(default)]
        private_key_path: Option<String>,
        remote_path: String,
    },
    S3 {
        endpoint: String,
        region: String,
        bucket: String,
        #[serde(default)]
        prefix: String,
        access_key_id: String,
        secret_access_key: String,
        #[serde(default)]
        force_path_style: bool,
    },
    WebDav {
        url: String,
        #[serde(default)]
        username: Option<String>,
        #[serde(default)]
        password: Option<String>,
    },
}

fn default_sftp_port() -> u16 {
    22
}

/// Schedule configuration for a backup job.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Schedule {
    Manual,
    Interval {
        every_minutes: u64,
    },
    Daily {
        hour: u8,
        minute: u8,
    },
    Weekly {
        /// 0 = Monday .. 6 = Sunday
        days: Vec<u8>,
        hour: u8,
        minute: u8,
    },
    Cron {
        expression: String,
    },
}

impl Default for Schedule {
    fn default() -> Self {
        Self::Daily { hour: 20, minute: 0 }
    }
}

/// Grandfather-Father-Son (GFS) retention policy for automatic pruning.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RetentionPolicy {
    pub keep_last: usize,
    pub keep_daily: usize,
    pub keep_weekly: usize,
    pub keep_monthly: usize,
    pub keep_yearly: usize,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            keep_last: 5,
            keep_daily: 7,
            keep_weekly: 4,
            keep_monthly: 12,
            keep_yearly: 2,
        }
    }
}

/// Pre/post backup hooks.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct HookConfig {
    #[serde(default)]
    pub pre_backup_cmd: Option<String>,
    #[serde(default)]
    pub post_backup_cmd: Option<String>,
    #[serde(default)]
    pub abort_on_pre_failure: bool,
}

/// Resource throttling & power awareness.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PerformanceConfig {
    /// 0 = unlimited. Upload/write rate limit in KiB/s.
    #[serde(default)]
    pub max_bandwidth_kib_s: u64,
    /// 0 = auto (half of logical cores, min 1).
    #[serde(default)]
    pub max_threads: usize,
    /// Zstd compression level (1..=19, 0 = disabled, default 3).
    #[serde(default = "default_compression_level")]
    pub compression_level: i32,
    #[serde(default = "default_true")]
    pub adaptive_compression: bool,
    #[serde(default = "default_true")]
    pub pause_on_battery: bool,
    #[serde(default = "default_true")]
    pub low_io_priority: bool,
    #[serde(default = "default_true")]
    pub use_vss: bool,
}

fn default_compression_level() -> i32 {
    3
}
fn default_true() -> bool {
    true
}

impl Default for PerformanceConfig {
    fn default() -> Self {
        Self {
            max_bandwidth_kib_s: 0,
            max_threads: 0,
            compression_level: 3,
            adaptive_compression: true,
            pause_on_battery: true,
            low_io_priority: true,
            use_vss: true,
        }
    }
}

/// Complete configuration for a backup job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupJob {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub sources: Vec<String>,
    pub target: StorageTarget,
    /// Backup strategy: IncrementalForever (default), Full, Incremental, or Differential.
    #[serde(default)]
    pub backup_mode: BackupMode,
    /// Optional 3-2-1 secondary replication target (e.g., NAS -> S3/WebDAV offsite mirror).
    #[serde(default)]
    pub replication_target: Option<StorageTarget>,
    pub encryption_enabled: bool,
    pub cipher: CipherSuite,
    /// Passphrase stored locally (protected in OS keyring / local config).
    #[serde(default)]
    pub passphrase: Option<String>,
    pub schedule: Schedule,
    #[serde(default = "default_true")]
    pub catch_up_missed: bool,
    #[serde(default)]
    pub retention: RetentionPolicy,
    #[serde(default)]
    pub include_patterns: Vec<String>,
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
    #[serde(default)]
    pub filter_presets: Vec<String>,
    #[serde(default)]
    pub performance: PerformanceConfig,
    #[serde(default)]
    pub hooks: HookConfig,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub last_run_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_status: Option<RunStatus>,
}

impl BackupJob {
    pub fn new(name: impl Into<String>, sources: Vec<String>, target: StorageTarget) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            enabled: true,
            sources,
            target,
            backup_mode: BackupMode::IncrementalForever,
            replication_target: None,
            encryption_enabled: true,
            cipher: CipherSuite::Aes256Gcm,
            passphrase: None,
            schedule: Schedule::default(),
            catch_up_missed: true,
            retention: RetentionPolicy::default(),
            include_patterns: Vec::new(),
            exclude_patterns: Vec::new(),
            filter_presets: vec!["system_temp".into(), "dev_caches".into()],
            performance: PerformanceConfig::default(),
            hooks: HookConfig::default(),
            created_at: now,
            updated_at: now,
            last_run_at: None,
            last_status: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    Paused,
    Success,
    Warning,
    Failed,
    Cancelled,
}

/// Entry representing a single file/dir/symlink inside a snapshot manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    /// Relative normalized forward-slash path inside the snapshot.
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_unix: i64,
    #[serde(default)]
    pub permissions: u32,
    /// Ordered BLAKE3 chunk hashes (hex) composing this file.
    #[serde(default)]
    pub chunks: Vec<String>,
    /// Full file BLAKE3 hash for fast integrity verification.
    #[serde(default)]
    pub file_hash: Option<String>,
}

/// Immutable snapshot metadata stored both in the repository and cached locally.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub id: String,
    pub job_id: String,
    pub job_name: String,
    pub hostname: String,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub backup_mode: BackupMode,
    #[serde(default)]
    pub replicated: bool,
    pub total_files: u64,
    pub total_bytes: u64,
    pub stored_bytes: u64,
    pub new_chunks: u64,
    pub reused_chunks: u64,
    pub encrypted: bool,
    pub cipher: CipherSuite,
    pub files: Vec<FileEntry>,
}

/// Summary of a snapshot without the full file list (lightweight for IPC).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotSummary {
    pub id: String,
    pub job_id: String,
    pub job_name: String,
    pub hostname: String,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub backup_mode: BackupMode,
    #[serde(default)]
    pub replicated: bool,
    pub total_files: u64,
    pub total_bytes: u64,
    pub stored_bytes: u64,
    pub new_chunks: u64,
    pub reused_chunks: u64,
    pub encrypted: bool,
}

impl From<&Snapshot> for SnapshotSummary {
    fn from(s: &Snapshot) -> Self {
        Self {
            id: s.id.clone(),
            job_id: s.job_id.clone(),
            job_name: s.job_name.clone(),
            hostname: s.hostname.clone(),
            created_at: s.created_at,
            backup_mode: s.backup_mode,
            replicated: s.replicated,
            total_files: s.total_files,
            total_bytes: s.total_bytes,
            stored_bytes: s.stored_bytes,
            new_chunks: s.new_chunks,
            reused_chunks: s.reused_chunks,
            encrypted: s.encrypted,
        }
    }
}

/// Historical record of a backup/restore/verify/prune run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: String,
    pub job_id: String,
    pub job_name: String,
    pub action: String,
    pub status: RunStatus,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub duration_ms: u64,
    pub files_processed: u64,
    pub bytes_original: u64,
    pub bytes_stored: u64,
    pub throughput_bps: u64,
    pub snapshot_id: Option<String>,
    pub message: Option<String>,
}

/// Live progress event streamed from daemon to UI/Tray.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupProgress {
    pub job_id: String,
    pub run_id: String,
    pub phase: String,
    pub current_file: String,
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub bytes_stored: u64,
    pub speed_bps: u64,
    pub eta_seconds: Option<u64>,
    pub percent: f32,
    pub paused: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConflictStrategy {
    Overwrite,
    Skip,
    Rename,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreRequest {
    pub job_id: String,
    pub snapshot_id: String,
    /// Empty means restore entire snapshot.
    pub paths: Vec<String>,
    pub destination: String,
    pub conflict: ConflictStrategy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyReport {
    pub job_id: String,
    pub snapshots_checked: usize,
    pub chunks_checked: usize,
    pub chunks_missing: Vec<String>,
    pub chunks_corrupted: Vec<String>,
    pub ok: bool,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PruneReport {
    pub job_id: String,
    pub snapshots_removed: usize,
    pub snapshots_kept: usize,
    pub chunks_removed: usize,
    pub bytes_reclaimed: u64,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub id: i64,
    pub timestamp: DateTime<Utc>,
    pub level: String,
    pub job_id: Option<String>,
    pub message: String,
}

/// Aggregated statistics for the Analytics dashboard.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DashboardStats {
    pub total_jobs: usize,
    pub active_jobs: usize,
    pub total_snapshots: usize,
    pub total_original_bytes: u64,
    pub total_stored_bytes: u64,
    pub dedup_savings_bytes: u64,
    pub dedup_savings_percent: f32,
    pub success_rate_percent: f32,
    pub total_runs: usize,
    pub failed_runs: usize,
    pub avg_throughput_bps: u64,
    pub recent_runs: Vec<RunRecord>,
    pub storage_by_job: HashMap<String, (u64, u64)>,
}

/// Global application & daemon settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub autostart_daemon: bool,
    #[serde(default = "default_true")]
    pub autostart_tray: bool,
    pub theme: String,
    pub language: String,
    #[serde(default)]
    pub onboarding_completed: bool,
    pub reduced_motion: bool,
    pub check_updates_automatically: bool,
    pub notify_on_success: bool,
    pub notify_on_failure: bool,
    pub notify_on_update: bool,
    #[serde(default)]
    pub webhook_url: Option<String>,
    #[serde(default)]
    pub ntfy_url: Option<String>,
    #[serde(default)]
    pub ntfy_topic: Option<String>,
    pub default_bandwidth_limit_kib_s: u64,
    pub log_retention_days: u32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            autostart_daemon: true,
            autostart_tray: true,
            theme: "system".into(),
            language: "de".into(),
            onboarding_completed: false,
            reduced_motion: false,
            check_updates_automatically: true,
            notify_on_success: true,
            notify_on_failure: true,
            notify_on_update: true,
            webhook_url: None,
            ntfy_url: Some("https://ntfy.sh".into()),
            ntfy_topic: None,
            default_bandwidth_limit_kib_s: 0,
            log_retention_days: 30,
        }
    }
}

/// Portable settings export/import container.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsExportBundle {
    pub format_version: u32,
    pub app_version: String,
    pub exported_at: DateTime<Utc>,
    pub includes_secrets: bool,
    pub settings: AppSettings,
    pub jobs: Vec<BackupJob>,
}

/// Update availability info from GitHub Releases.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    pub release_notes: String,
    pub published_at: Option<String>,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
}
