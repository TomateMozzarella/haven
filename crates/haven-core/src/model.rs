use chrono::{DateTime, Timelike, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// Backup strategy mode:
/// - `IncrementalForever`: FastCDC global deduplication (every snapshot acts like a full backup).
/// - `Full`: Always writes a complete baseline snapshot.
/// - `Incremental`: Records changes since the immediately preceding snapshot.
/// - `Differential`: Records changes since the last Full baseline snapshot.
/// - `Cdp`: Continuous Data Protection (real-time filesystem watcher with debounced micro-snapshots).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackupMode {
    #[default]
    IncrementalForever,
    Full,
    Incremental,
    Differential,
    Cdp,
}

/// Cipher suite for zero-knowledge end-to-end encryption.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CipherSuite {
    #[default]
    Aes256Gcm,
    XChaCha20Poly1305,
}

/// Post-backup host power action executed after a backup completes with no other jobs running.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PostBackupAction {
    #[default]
    None,
    Sleep,
    Shutdown,
}

/// Supported storage targets: Local/USB, SMB/NAS, SFTP, S3-compatible, and WebDAV.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StorageTarget {
    Local {
        path: String,
        /// Optional USB volume label or serial (e.g. `HAVEN_USB` or `1A2B-3C4D`) for drive-letter-independent resolution.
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
        /// Optional pinned SSH server host key fingerprint (`SHA256:...`).
        #[serde(default)]
        host_key_fingerprint: Option<String>,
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
        /// Optional S3 Object Lock mode (`"GOVERNANCE"` or `"COMPLIANCE"`).
        #[serde(default)]
        object_lock_mode: Option<String>,
        /// Retention period in days for S3 Object Lock (1..=3650).
        #[serde(default)]
        object_lock_retain_days: Option<u32>,
    },
    WebDav {
        url: String,
        #[serde(default)]
        username: Option<String>,
        #[serde(default)]
        password: Option<String>,
    },
    /// Universal `rclone` bridge unlocking 70+ cloud providers (OneDrive, Google Drive, Dropbox, GCS, Box, Mega, FTP, etc.).
    Rclone {
        /// Configured rclone remote name (e.g. `onedrive`, `gdrive`, `dropbox`).
        remote: String,
        /// Remote folder path inside the remote (e.g. `Backups/Haven`).
        #[serde(default)]
        path: String,
        /// Optional custom path to `rclone.conf`.
        #[serde(default)]
        config_path: Option<String>,
        /// Optional custom path to `rclone` executable (defaults to `rclone` on PATH).
        #[serde(default)]
        binary_path: Option<String>,
    },
    /// Native Azure Blob Storage REST backend (supports SAS token or SharedKey HMAC-SHA256).
    AzureBlob {
        account: String,
        container: String,
        #[serde(default)]
        prefix: String,
        #[serde(default)]
        sas_token: Option<String>,
        #[serde(default)]
        shared_key: Option<String>,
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

/// Resource throttling, power awareness & bandwidth time-windows.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PerformanceConfig {
    /// 0 = unlimited. Default upload/write rate limit in KiB/s.
    #[serde(default)]
    pub max_bandwidth_kib_s: u64,
    /// Optional time-window bandwidth cap (e.g. daytime limit while unlimited at night).
    #[serde(default)]
    pub bandwidth_window_enabled: bool,
    #[serde(default = "default_bw_start_hour")]
    pub bandwidth_window_start_hour: u8,
    #[serde(default = "default_bw_end_hour")]
    pub bandwidth_window_end_hour: u8,
    #[serde(default)]
    pub bandwidth_window_limit_kib_s: u64,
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
    #[serde(default)]
    pub pause_on_metered: bool,
    #[serde(default = "default_true")]
    pub low_io_priority: bool,
    #[serde(default = "default_true")]
    pub use_vss: bool,
    /// When true, always read and hash source files instead of fast-skipping by metadata (R10).
    #[serde(default)]
    pub strict_content_verify: bool,
    #[serde(default)]
    pub post_backup_action: PostBackupAction,
}

impl PerformanceConfig {
    /// Compute the effective bandwidth limit in bytes/sec for the current local hour.
    pub fn effective_bandwidth_bps(&self) -> u64 {
        let hour = chrono::Local::now().hour() as u8;
        self.effective_bandwidth_bps_at_hour(hour)
    }

    pub fn effective_bandwidth_bps_at_hour(&self, hour: u8) -> u64 {
        if self.bandwidth_window_enabled {
            let start = self.bandwidth_window_start_hour % 24;
            let end = self.bandwidth_window_end_hour % 24;
            let in_window = if start == end {
                true
            } else if start < end {
                hour >= start && hour < end
            } else {
                // Overnight wrap-around window (e.g. 22:00 -> 06:00)
                hour >= start || hour < end
            };
            if in_window {
                return self.bandwidth_window_limit_kib_s.saturating_mul(1024);
            }
        }
        self.max_bandwidth_kib_s.saturating_mul(1024)
    }
}

fn default_compression_level() -> i32 {
    3
}
fn default_bw_start_hour() -> u8 {
    8
}
fn default_bw_end_hour() -> u8 {
    22
}
fn default_true() -> bool {
    true
}

impl Default for PerformanceConfig {
    fn default() -> Self {
        Self {
            max_bandwidth_kib_s: 0,
            bandwidth_window_enabled: false,
            bandwidth_window_start_hour: 8,
            bandwidth_window_end_hour: 22,
            bandwidth_window_limit_kib_s: 0,
            max_threads: 0,
            compression_level: 3,
            adaptive_compression: true,
            pause_on_battery: true,
            pause_on_metered: false,
            low_io_priority: true,
            use_vss: true,
            strict_content_verify: false,
            post_backup_action: PostBackupAction::None,
        }
    }
}

/// Strategy for handling symbolic links during backup scans.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SymlinkPolicy {
    #[default]
    Skip,
    StoreLink,
    Follow,
}

/// Advanced exclusion & metadata filter rules (v0.4.0).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct AdvancedFilterConfig {
    /// Optional maximum file size in bytes (files larger than this are skipped).
    #[serde(default)]
    pub max_file_size_bytes: Option<u64>,
    /// Optional regular expressions matched against normalized forward-slash paths.
    #[serde(default)]
    pub regex_exclude: Vec<String>,
    /// Skip hidden files/folders (dotfiles on Unix, `FILE_ATTRIBUTE_HIDDEN` on Windows).
    #[serde(default)]
    pub skip_hidden_files: bool,
    /// Skip OS system files (`FILE_ATTRIBUTE_SYSTEM` on Windows).
    #[serde(default)]
    pub skip_system_files: bool,
    /// Symlink handling strategy (`skip`, `store_link`, or `follow`).
    #[serde(default)]
    pub symlink_policy: SymlinkPolicy,
}

fn default_anomaly_threshold() -> u8 {
    50
}

fn default_cdp_debounce() -> u64 {
    30
}

fn default_cdp_compact() -> usize {
    24
}

/// Complete configuration for a backup job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupJob {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub sources: Vec<String>,
    pub target: StorageTarget,
    /// Backup strategy: IncrementalForever (default), Full, Incremental, Differential, or Cdp.
    #[serde(default)]
    pub backup_mode: BackupMode,
    /// For `Incremental` / `Differential`: force a fresh `Full` baseline every N runs (0 = never).
    #[serde(default)]
    pub full_every_n_runs: u32,
    /// For `Cdp`: quiet debounce window in seconds (15..=300, default 30) before triggering micro-snapshot.
    #[serde(default = "default_cdp_debounce")]
    pub cdp_debounce_secs: u64,
    /// For `Cdp`: compact micro-snapshots once this many CDP snapshots accumulate (default 24).
    #[serde(default = "default_cdp_compact")]
    pub cdp_compact_after_count: usize,
    /// Automatically run GFS pruning after each successful backup.
    #[serde(default)]
    pub auto_prune_after_backup: bool,
    /// Random chunk sample percentage (0..=100) verified after each successful backup (0 = disabled).
    #[serde(default)]
    pub verify_sample_percent: u8,
    /// Optional 3-2-1 secondary replication target (e.g., NAS -> S3/WebDAV offsite mirror).
    #[serde(default)]
    pub replication_target: Option<StorageTarget>,
    pub encryption_enabled: bool,
    pub cipher: CipherSuite,
    /// Passphrase stored locally (sealed with OS DPAPI / machine key).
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
    pub advanced_filters: AdvancedFilterConfig,
    /// Enable ransomware / mass-change anomaly detection (suspends auto-prune & alerts).
    #[serde(default = "default_true")]
    pub anomaly_detection_enabled: bool,
    /// Percentage of files changed/deleted that triggers an anomaly alert (default 50%).
    #[serde(default = "default_anomaly_threshold")]
    pub anomaly_change_threshold_pct: u8,
    /// Immutable Append-Only mode: refuses snapshot deletion and pruning for this job.
    #[serde(default)]
    pub append_only: bool,
    /// Explicitly marks an imported disaster-recovery view as read-only (blocks backup/prune/delete) (N06).
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub performance: PerformanceConfig,
    #[serde(default)]
    pub hooks: HookConfig,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub last_run_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_success_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_scheduled_run_at: Option<DateTime<Utc>>,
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
            full_every_n_runs: 0,
            cdp_debounce_secs: 30,
            cdp_compact_after_count: 24,
            auto_prune_after_backup: false,
            verify_sample_percent: 0,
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
            advanced_filters: AdvancedFilterConfig::default(),
            anomaly_detection_enabled: true,
            anomaly_change_threshold_pct: 50,
            append_only: false,
            read_only: false,
            performance: PerformanceConfig::default(),
            hooks: HookConfig::default(),
            created_at: now,
            updated_at: now,
            last_run_at: None,
            last_success_at: None,
            last_scheduled_run_at: None,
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
    pub modified_nsec: u32,
    #[serde(default)]
    pub inode: Option<u64>,
    #[serde(default)]
    pub ctime_unix: Option<i64>,
    #[serde(default)]
    pub ctime_nsec: u32,
    #[serde(default)]
    pub permissions: u32,
    /// Ordered BLAKE3 chunk hashes (hex) composing this file.
    #[serde(default)]
    pub chunks: Vec<String>,
    /// Full file BLAKE3 hash for fast integrity verification.
    #[serde(default)]
    pub file_hash: Option<String>,
    /// Target path if this entry represents a stored symbolic link (`SymlinkPolicy::StoreLink`).
    #[serde(default)]
    pub symlink_target: Option<String>,
}

/// Cached local file metadata used for fast-skip checks with sub-second and inode safety.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedFileEntry {
    pub rel_path: String,
    pub modified_unix: i64,
    #[serde(default)]
    pub modified_nsec: u32,
    #[serde(default)]
    pub inode: Option<u64>,
    #[serde(default)]
    pub ctime_unix: Option<i64>,
    #[serde(default)]
    pub ctime_nsec: u32,
    #[serde(default)]
    pub source_root: Option<String>,
    pub size: u64,
    pub file_hash: String,
    pub chunks: Vec<String>,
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
    pub parent_snapshot_id: Option<String>,
    #[serde(default)]
    pub base_full_snapshot_id: Option<String>,
    /// Maps each snapshot `root_label` back to its original absolute path for 1-click restore.
    #[serde(default)]
    pub source_roots: HashMap<String, String>,
    #[serde(default)]
    pub replicated: bool,
    #[serde(default)]
    pub partial_errors: Vec<String>,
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
    pub parent_snapshot_id: Option<String>,
    #[serde(default)]
    pub base_full_snapshot_id: Option<String>,
    #[serde(default)]
    pub source_roots: HashMap<String, String>,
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
            parent_snapshot_id: s.parent_snapshot_id.clone(),
            base_full_snapshot_id: s.base_full_snapshot_id.clone(),
            source_roots: s.source_roots.clone(),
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
    /// Restore directly to the original recorded source paths (`Snapshot.source_roots`).
    #[serde(default)]
    pub restore_to_original: bool,
}

/// Request to attach an existing remote/local repository on a fresh machine (Disaster Recovery).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportRepositoryRequest {
    pub name: String,
    pub target: StorageTarget,
    pub encryption_enabled: bool,
    pub cipher: CipherSuite,
    #[serde(default)]
    pub passphrase: Option<String>,
}

/// Single historical version of a file across snapshots.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileVersionEntry {
    pub snapshot_id: String,
    pub created_at: DateTime<Utc>,
    pub backup_mode: BackupMode,
    pub size: u64,
    pub modified_unix: i64,
    pub file_hash: Option<String>,
}

/// Sample of an excluded file with the rule that matched it (for transparent dry-run preview).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExcludedFileSample {
    pub path: String,
    pub reason: String,
}

/// Preview report produced by backup dry-run without reading file bodies or writing data.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DryRunBackupReport {
    pub total_files: u64,
    pub files_to_upload: u64,
    pub files_skipped_cached: u64,
    pub total_bytes: u64,
    pub estimated_read_bytes: u64,
    pub excluded_count: u64,
    pub sample_files: Vec<String>,
    #[serde(default)]
    pub excluded_sample: Vec<ExcludedFileSample>,
}

/// Preview report produced by restore dry-run without writing any files.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DryRunRestoreReport {
    pub total_files: u64,
    pub total_bytes: u64,
    pub conflicts_existing: u64,
    pub destination_preview: String,
    pub sample_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyReport {
    pub job_id: String,
    pub snapshots_checked: usize,
    #[serde(default)]
    pub owned_snapshots_checked: usize,
    #[serde(default)]
    pub owned_complete_snapshots: usize,
    #[serde(default)]
    pub partial_snapshots: Vec<String>,
    pub chunks_checked: usize,
    pub chunks_missing: Vec<String>,
    pub chunks_corrupted: Vec<String>,
    #[serde(default)]
    pub corrupt_manifests: Vec<String>,
    #[serde(default)]
    pub file_errors: Vec<String>,
    #[serde(default)]
    pub empty_repository: bool,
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
    #[serde(default)]
    pub deletion_errors: Vec<String>,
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

/// Single daily bucket for 30-day time-series analytics charts (v0.4.0).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DailyMetricPoint {
    /// ISO date string (`YYYY-MM-DD`).
    pub date: String,
    pub original_bytes: u64,
    pub stored_bytes: u64,
    pub avg_throughput_bps: u64,
    pub avg_duration_ms: u64,
    pub dedup_ratio_pct: f32,
    pub runs_ok: u32,
    pub runs_failed: u32,
}

/// Active read-only mounted snapshot handle (v0.4.0).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MountedSnapshotInfo {
    pub snapshot_id: String,
    pub job_id: String,
    pub job_name: String,
    pub mount_point: String,
    pub mounted_at: DateTime<Utc>,
    pub backend_kind: String,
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
    #[serde(default)]
    pub daily_series: Vec<DailyMetricPoint>,
}

/// SMTP email reporting configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SmtpConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_smtp_port")]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default = "default_true")]
    pub starttls: bool,
}

fn default_smtp_port() -> u16 {
    587
}

impl Default for SmtpConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            port: 587,
            username: String::new(),
            password: None,
            from: String::new(),
            to: String::new(),
            starttls: true,
        }
    }
}

/// Global application & daemon settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub autostart_daemon: bool,
    #[serde(default = "default_true")]
    pub run_background_daemon: bool,
    #[serde(default = "default_true")]
    pub autostart_tray: bool,
    pub theme: String,
    pub language: String,
    #[serde(default)]
    pub onboarding_completed: bool,
    pub reduced_motion: bool,
    pub check_updates_automatically: bool,
    #[serde(default = "default_true")]
    pub desktop_notifications: bool,
    pub notify_on_success: bool,
    pub notify_on_failure: bool,
    #[serde(default = "default_true")]
    pub notify_on_target_offline: bool,
    #[serde(default = "default_true")]
    pub notify_on_verify_warning: bool,
    pub notify_on_update: bool,
    #[serde(default)]
    pub webhook_enabled: bool,
    #[serde(default)]
    pub webhook_url: Option<String>,
    #[serde(default)]
    pub ntfy_enabled: bool,
    #[serde(default)]
    pub ntfy_url: Option<String>,
    #[serde(default)]
    pub ntfy_topic: Option<String>,
    #[serde(default)]
    pub gotify_enabled: bool,
    #[serde(default)]
    pub gotify_url: Option<String>,
    #[serde(default)]
    pub gotify_token: Option<String>,
    #[serde(default)]
    pub smtp: SmtpConfig,
    pub default_bandwidth_limit_kib_s: u64,
    pub log_retention_days: u32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            autostart_daemon: true,
            run_background_daemon: true,
            autostart_tray: true,
            theme: "system".into(),
            language: "de".into(),
            onboarding_completed: false,
            reduced_motion: false,
            check_updates_automatically: true,
            desktop_notifications: true,
            notify_on_success: false,
            notify_on_failure: true,
            notify_on_target_offline: true,
            notify_on_verify_warning: true,
            notify_on_update: true,
            webhook_enabled: false,
            webhook_url: None,
            ntfy_enabled: false,
            ntfy_url: Some("https://ntfy.sh".into()),
            ntfy_topic: None,
            gotify_enabled: false,
            gotify_url: None,
            gotify_token: None,
            smtp: SmtpConfig::default(),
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
    #[serde(default = "default_true")]
    pub includes_settings: bool,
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

/// Partition metadata for Bare-Metal Disk / Partition Imaging (v0.6.0).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartitionInfo {
    pub id: String,
    pub number: u32,
    pub label: String,
    pub mount_point: Option<String>,
    pub filesystem: String,
    pub size_bytes: u64,
    pub used_bytes: Option<u64>,
    pub offset_bytes: u64,
    pub is_boot: bool,
}

/// Physical disk inventory item (Windows CIM / Linux lsblk).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskInfo {
    pub id: String,
    pub model: String,
    pub serial: String,
    pub size_bytes: u64,
    pub bus_type: String,
    pub partition_style: String,
    pub is_system_disk: bool,
    pub is_removable: bool,
    pub partitions: Vec<PartitionInfo>,
}

/// Disk inventory response including current OS elevation status.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskInventory {
    pub is_elevated: bool,
    pub platform: String,
    pub disks: Vec<DiskInfo>,
}

/// Request to create a sparse-aware deduplicated bare-metal disk or partition image.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskImageRequest {
    pub source_device: String,
    pub destination_dir: String,
    #[serde(default)]
    pub passphrase: String,
    #[serde(default = "default_image_compression")]
    pub compression_level: i32,
    #[serde(default = "default_true")]
    pub skip_zero_blocks: bool,
    #[serde(default = "default_true")]
    pub use_vss: bool,
}

fn default_image_compression() -> i32 {
    3
}

/// Report returned after creating a bare-metal disk/partition image.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskImageReport {
    pub image_id: String,
    pub source_device: String,
    pub destination_dir: String,
    pub total_bytes: u64,
    pub allocated_bytes: u64,
    pub stored_bytes: u64,
    pub zero_blocks_skipped: u64,
    pub chunks_written: u64,
    pub chunks_reused: u64,
    pub blake3_digest: String,
    pub encrypted: bool,
    pub duration_ms: u64,
}

/// Request to restore a bare-metal disk image to a target device or image file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskImageRestoreRequest {
    pub repository_dir: String,
    pub image_id: String,
    pub target_device: String,
    #[serde(default)]
    pub passphrase: String,
    #[serde(default)]
    pub confirm_target_serial: String,
}

/// Request to clone one physical disk or partition directly to another.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskCloneRequest {
    pub source_device: String,
    pub target_device: String,
    #[serde(default)]
    pub confirm_target_serial: String,
    #[serde(default = "default_true")]
    pub verify_after_clone: bool,
    #[serde(default = "default_true")]
    pub skip_zero_blocks: bool,
}

/// Report returned after cloning a disk or restoring a disk image.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskCloneReport {
    pub source_device: String,
    pub target_device: String,
    pub bytes_copied: u64,
    pub zero_blocks_skipped: u64,
    #[serde(default)]
    pub zero_blocks_written: u64,
    pub verified: bool,
    pub blake3_hash: String,
    pub duration_ms: u64,
}

/// Request to generate a bootable Rescue USB kit / WinPE / Linux ISO staging bundle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RescueMediaRequest {
    pub output_dir: String,
    /// `"usb_kit"` | `"winpe_script"` | `"linux_iso"`
    #[serde(default = "default_rescue_mode")]
    pub mode: String,
    #[serde(default = "default_true")]
    pub include_current_config: bool,
}

fn default_rescue_mode() -> String {
    "usb_kit".to_string()
}

/// Report returned after generating a Haven Rescue Media bundle / ISO.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RescueMediaReport {
    pub output_path: String,
    pub mode: String,
    pub files_created: Vec<String>,
    #[serde(default)]
    pub cli_embedded: bool,
    pub winpe_adk_detected: bool,
    pub iso_tool_detected: Option<String>,
    pub notes: String,
}

