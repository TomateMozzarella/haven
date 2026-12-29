export type BackupMode = "incremental_forever" | "full" | "incremental" | "differential";
export type CipherSuite = "aes256_gcm" | "x_cha_cha20_poly1305";
export type PostBackupAction = "none" | "sleep" | "shutdown";
export type RunStatus = "running" | "paused" | "success" | "warning" | "failed" | "cancelled";
export type ConflictStrategy = "overwrite" | "skip" | "rename";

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
    }
  | {
      kind: "web_dav";
      url: string;
      username?: string | null;
      password?: string | null;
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
  performance: PerformanceConfig;
  hooks: HookConfig;
  created_at: string;
  updated_at: string;
  last_run_at?: string | null;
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

export interface DryRunBackupReport {
  total_files: number;
  files_to_upload: number;
  files_skipped_cached: number;
  total_bytes: number;
  estimated_read_bytes: number;
  excluded_count: number;
  sample_files: string[];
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
