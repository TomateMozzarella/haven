export type BackupMode = "incremental_forever" | "full" | "incremental" | "differential" | "cdp";
export type CipherSuite = "aes256_gcm" | "x_cha_cha20_poly1305";
export type PostBackupAction = "none" | "sleep" | "shutdown";
export type RunStatus = "running" | "paused" | "success" | "warning" | "failed" | "cancelled";
export type ConflictStrategy = "overwrite" | "skip" | "rename";

export type SymlinkPolicy = "skip" | "store_link" | "follow";

export interface AdvancedFilterConfig {
  max_file_size_bytes?: number | null;
  regex_exclude: string[];
  skip_hidden_files: boolean;
  skip_system_files: boolean;
  symlink_policy: SymlinkPolicy;
}

export type StorageTarget =
  | {
      kind: "local";
      path: string;
      usb_volume_label?: string | null;
      trigger_on_connect: boolean;
    }
  | {
      kind: "smb";
      share_path: string;
      username?: string | null;
      password?: string | null;
      domain?: string | null;
    }
  | {
      kind: "sftp";
      host: string;
      port: number;
      username: string;
      password?: string | null;
      private_key_path?: string | null;
      remote_path: string;
      host_key_fingerprint?: string | null;
    }
  | {
      kind: "s3";
      endpoint: string;
      region: string;
      bucket: string;
      prefix: string;
      access_key_id: string;
      secret_access_key: string;
      force_path_style: boolean;
      object_lock_mode?: string | null;
      object_lock_retain_days?: number | null;
    }
  | {
      kind: "web_dav";
      url: string;
      username?: string | null;
      password?: string | null;
    }
  | {
      kind: "rclone";
      remote: string;
      path: string;
      config_path?: string | null;
      binary_path?: string | null;
    }
  | {
      kind: "azure_blob";
      account: string;
      container: string;
      prefix: string;
      sas_token?: string | null;
      shared_key?: string | null;
    };

export type Schedule =
  | { mode: "manual" }
  | { mode: "interval"; every_minutes: number }
  | { mode: "daily"; hour: number; minute: number }
  | { mode: "weekly"; days: number[]; hour: number; minute: number }
  | { mode: "cron"; expression: string };

export interface RetentionPolicy {
  keep_last: number;
  keep_daily: number;
  keep_weekly: number;
  keep_monthly: number;
  keep_yearly: number;
}

export interface PerformanceConfig {
  max_bandwidth_kib_s: number;
  bandwidth_window_enabled: boolean;
  bandwidth_window_start_hour: number;
  bandwidth_window_end_hour: number;
  bandwidth_window_limit_kib_s: number;
  max_threads: number;
  compression_level: number;
  adaptive_compression: boolean;
  pause_on_battery: boolean;
  pause_on_metered: boolean;
  low_io_priority: boolean;
  use_vss: boolean;
  post_backup_action: PostBackupAction;
}

export interface HookConfig {
  pre_backup_cmd?: string | null;
  post_backup_cmd?: string | null;
  abort_on_pre_failure: boolean;
}

export interface BackupJob {
  id: string;
  name: string;
  enabled: boolean;
  sources: string[];
  target: StorageTarget;
  backup_mode: BackupMode;
  full_every_n_runs: number;
  cdp_debounce_secs?: number;
  cdp_compact_after_count?: number;
  auto_prune_after_backup: boolean;
  verify_sample_percent: number;
  replication_target?: StorageTarget | null;
  encryption_enabled: boolean;
  cipher: CipherSuite;
  passphrase?: string | null;
  schedule: Schedule;
  catch_up_missed: boolean;
  retention: RetentionPolicy;
  include_patterns: string[];
  exclude_patterns: string[];
  filter_presets: string[];
  advanced_filters?: AdvancedFilterConfig;
  anomaly_detection_enabled?: boolean;
  anomaly_change_threshold_pct?: number;
  append_only?: boolean;
  performance: PerformanceConfig;
  hooks: HookConfig;
  created_at: string;
  updated_at: string;
  last_run_at?: string | null;
  last_success_at?: string | null;
  last_scheduled_run_at?: string | null;
  last_status?: RunStatus | null;
}

export interface FileEntry {
  path: string;
  is_dir: boolean;
  size: number;
  modified_unix: number;
  permissions: number;
  chunks: string[];
  file_hash?: string | null;
  symlink_target?: string | null;
}

export interface SnapshotSummary {
  id: string;
  job_id: string;
  job_name: string;
  hostname: string;
  created_at: string;
  backup_mode?: BackupMode;
  parent_snapshot_id?: string | null;
  base_full_snapshot_id?: string | null;
  source_roots?: Record<string, string>;
  replicated?: boolean;
  total_files: number;
  total_bytes: number;
  stored_bytes: number;
  new_chunks: number;
  reused_chunks: number;
  encrypted: boolean;
}

export interface Snapshot extends SnapshotSummary {
  cipher: CipherSuite;
  partial_errors?: string[];
  files: FileEntry[];
}

export interface ImportRepositoryRequest {
  name: string;
  target: StorageTarget;
  encryption_enabled: boolean;
  cipher: CipherSuite;
  passphrase?: string | null;
}

export interface FileVersionEntry {
  snapshot_id: string;
  created_at: string;
  backup_mode: BackupMode;
  size: number;
  modified_unix: number;
  file_hash?: string | null;
}

export interface ExcludedFileSample {
  path: string;
  reason: string;
}

export interface DryRunBackupReport {
  total_files: number;
  files_to_upload: number;
  files_skipped_cached: number;
  total_bytes: number;
  estimated_read_bytes: number;
  excluded_count: number;
  sample_files: string[];
  excluded_sample?: ExcludedFileSample[];
}

export interface DryRunRestoreReport {
  total_files: number;
  total_bytes: number;
  conflicts_existing: number;
  destination_preview: string;
  sample_files: string[];
}

export interface RunRecord {
  id: string;
  job_id: string;
  job_name: string;
  action: string;
  status: RunStatus;
  started_at: string;
  finished_at?: string | null;
  duration_ms: number;
  files_processed: number;
  bytes_original: number;
  bytes_stored: number;
  throughput_bps: number;
  snapshot_id?: string | null;
  message?: string | null;
}

export interface BackupProgress {
  job_id: string;
  run_id: string;
  phase: string;
  current_file: string;
  files_done: number;
  files_total: number;
  bytes_done: number;
  bytes_total: number;
  bytes_stored: number;
  speed_bps: number;
  eta_seconds?: number | null;
  percent: number;
  paused: boolean;
}

export interface UpdateProgressEvent {
  phase: "downloading" | "verifying" | "installing" | string;
  downloaded_bytes: number;
  total_bytes?: number | null;
  percent: number;
}

export interface UpdateInfo {
  current_version: string;
  latest_version: string;
  update_available: boolean;
  release_url: string;
  release_notes: string;
  published_at?: string | null;
  download_url?: string | null;
  sha256?: string | null;
}

export interface DaemonStatusInfo {
  version: string;
  platform: string;
  mode?: string;
  data_dir?: string;
  logs_dir?: string;
  uptime_seconds: number;
  memory_bytes: number;
  active_jobs: string[];
  paused_jobs: string[];
  autostart_daemon: boolean;
  update_info?: UpdateInfo | null;
}

export interface DailyMetricPoint {
  date: string;
  original_bytes: number;
  stored_bytes: number;
  avg_throughput_bps: number;
  avg_duration_ms: number;
  dedup_ratio_pct: number;
  runs_ok: number;
  runs_failed: number;
}

export interface MountedSnapshotInfo {
  snapshot_id: string;
  job_id: string;
  job_name: string;
  mount_point: string;
  mounted_at: string;
  backend_kind: string;
}

export interface DashboardStats {
  total_jobs: number;
  active_jobs: number;
  total_snapshots: number;
  total_original_bytes: number;
  total_stored_bytes: number;
  dedup_savings_bytes: number;
  dedup_savings_percent: number;
  success_rate_percent: number;
  total_runs: number;
  failed_runs: number;
  avg_throughput_bps: number;
  recent_runs: RunRecord[];
  storage_by_job: Record<string, [number, number]>;
  daily_series?: DailyMetricPoint[];
}

export interface LogEntry {
  id: number;
  timestamp: string;
  level: string;
  job_id?: string | null;
  message: string;
}

export interface SmtpConfig {
  enabled: boolean;
  host: string;
  port: number;
  username: string;
  password?: string | null;
  from: string;
  to: string;
  starttls: boolean;
}

export interface AppSettings {
  autostart_daemon: boolean;
  run_background_daemon?: boolean;
  autostart_tray: boolean;
  theme: "system" | "dark" | "light";
  language: string;
  onboarding_completed: boolean;
  reduced_motion: boolean;
  check_updates_automatically: boolean;
  desktop_notifications: boolean;
  notify_on_success: boolean;
  notify_on_failure: boolean;
  notify_on_target_offline: boolean;
  notify_on_verify_warning: boolean;
  notify_on_update: boolean;
  webhook_enabled: boolean;
  webhook_url?: string | null;
  ntfy_enabled: boolean;
  ntfy_url?: string | null;
  ntfy_topic?: string | null;
  gotify_enabled: boolean;
  gotify_url?: string | null;
  gotify_token?: string | null;
  smtp: SmtpConfig;
  default_bandwidth_limit_kib_s: number;
  log_retention_days: number;
}

export interface PartitionInfo {
  id: string;
  number: number;
  label: string;
  mount_point?: string | null;
  filesystem: string;
  size_bytes: number;
  used_bytes?: number | null;
  offset_bytes: number;
  is_boot: boolean;
}

export interface DiskInfo {
  id: string;
  model: string;
  serial: string;
  size_bytes: number;
  bus_type: string;
  partition_style: string;
  is_system_disk: boolean;
  is_removable: boolean;
  partitions: PartitionInfo[];
}

export interface DiskInventory {
  is_elevated: boolean;
  platform: string;
  disks: DiskInfo[];
}

export interface DiskImageRequest {
  source_device: string;
  destination_dir: string;
  passphrase: string;
  compression_level: number;
  skip_zero_blocks: boolean;
  use_vss: boolean;
}

export interface DiskImageReport {
  image_id: string;
  source_device: string;
  destination_dir: string;
  total_bytes: number;
  allocated_bytes: number;
  stored_bytes: number;
  zero_blocks_skipped: number;
  chunks_written: number;
  chunks_reused: number;
  blake3_digest: string;
  encrypted: boolean;
  duration_ms: number;
}

export interface DiskImageRestoreRequest {
  repository_dir: string;
  image_id: string;
  target_device: string;
  passphrase: string;
  confirm_target_serial: string;
}

export interface DiskCloneRequest {
  source_device: string;
  target_device: string;
  confirm_target_serial: string;
  verify_after_clone: boolean;
  skip_zero_blocks: boolean;
}

export interface DiskCloneReport {
  source_device: string;
  target_device: string;
  bytes_copied: number;
  zero_blocks_skipped: number;
  zero_blocks_written?: number;
  verified: boolean;
  blake3_hash: string;
  duration_ms: number;
}

export interface RescueMediaRequest {
  output_dir: string;
  mode: "usb_kit" | "winpe_script" | "linux_iso";
  include_current_config: boolean;
}

export interface RescueMediaReport {
  output_path: string;
  mode: string;
  files_created: string[];
  cli_embedded?: boolean;
  winpe_adk_detected: boolean;
  iso_tool_detected?: string | null;
  notes: string;
}

