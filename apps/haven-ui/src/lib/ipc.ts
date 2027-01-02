import type {
  AppSettings,
  BackupJob,
  BackupProgress,
  ConflictStrategy,
  DaemonStatusInfo,
  DashboardStats,
  DiskCloneReport,
  DiskCloneRequest,
  DiskImageReport,
  DiskImageRequest,
  DiskImageRestoreRequest,
  DiskInventory,
  DryRunBackupReport,
  DryRunRestoreReport,
  FileVersionEntry,
  ImportRepositoryRequest,
  LogEntry,
  MountedSnapshotInfo,
  RescueMediaReport,
  RescueMediaRequest,
  Snapshot,
  SnapshotSummary,
  StorageTarget,
  UpdateInfo,
} from "../types";

interface IpcResponse<T = unknown> {
  ok: boolean;
  data?: T;
  error?: string;
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

async function rawInvoke<T>(method: string, params?: unknown): Promise<T> {
  if (!isTauriRuntime()) {
    return mockDaemonCall<T>(method, params);
  }
  const { invoke } = await import("@tauri-apps/api/core");
  const payload = params === undefined ? { method } : { method, params };
  const resp = await invoke<IpcResponse<T>>("daemon_request", { request: payload });
  if (!resp.ok) {
    throw new Error(resp.error ?? `IPC call '${method}' failed`);
  }
  return resp.data as T;
}

export const havenApi = {
  ensureDaemon: async (): Promise<boolean> => {
    if (!isTauriRuntime()) return true;
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<boolean>("ensure_daemon");
  },
  status: () => rawInvoke<DaemonStatusInfo>("daemon_status"),
  listJobs: () => rawInvoke<BackupJob[]>("list_jobs"),
  upsertJob: (job: BackupJob) => rawInvoke<BackupJob>("upsert_job", job),
  deleteJob: (job_id: string) => rawInvoke<boolean>("delete_job", { job_id }),
  importRepository: (req: ImportRepositoryRequest) =>
    rawInvoke<{ job: BackupJob; snapshots_imported: number }>("import_repository", req),
  syncRepoSnapshots: (job_id: string) =>
    rawInvoke<{ snapshots_synced: number }>("sync_repo_snapshots", { job_id }),
  testTarget: (target: StorageTarget) => rawInvoke<string>("test_target", target),
  runBackup: (job_id: string) => rawInvoke<{ run_id: string }>("run_backup", { job_id }),
  dryRunBackup: (job_id: string) => rawInvoke<DryRunBackupReport>("dry_run_backup", { job_id }),
  pauseJob: (job_id: string) => rawInvoke<boolean>("pause_job", { job_id }),
  resumeJob: (job_id: string) => rawInvoke<boolean>("resume_job", { job_id }),
  cancelJob: (job_id: string) => rawInvoke<boolean>("cancel_job", { job_id }),
  listSnapshots: (job_id?: string) =>
    rawInvoke<SnapshotSummary[]>("list_snapshots", { job_id: job_id ?? null }),
  inspectSnapshot: (job_id: string, snapshot_id: string) =>
    rawInvoke<Snapshot>("inspect_snapshot", { job_id, snapshot_id }),
  listFileVersions: (job_id: string, rel_path: string) =>
    rawInvoke<FileVersionEntry[]>("list_file_versions", { job_id, rel_path }),
  deleteSnapshot: (job_id: string, snapshot_id: string) =>
    rawInvoke<boolean>("delete_snapshot", { job_id, snapshot_id }),
  dryRunRestore: (req: {
    job_id: string;
    snapshot_id: string;
    paths: string[];
    destination: string;
    conflict: ConflictStrategy;
    restore_to_original?: boolean;
  }) =>
    rawInvoke<DryRunRestoreReport>("dry_run_restore", {
      ...req,
      restore_to_original: req.restore_to_original ?? false,
    }),
  restore: (req: {
    job_id: string;
    snapshot_id: string;
    paths: string[];
    destination: string;
    conflict: ConflictStrategy;
    restore_to_original?: boolean;
  }) =>
    rawInvoke<{ restored_files: number }>("restore", {
      ...req,
      restore_to_original: req.restore_to_original ?? false,
    }),
  verifyJob: (job_id: string, sample_percent?: number) =>
    rawInvoke<{
      ok: boolean;
      snapshots_checked: number;
      owned_snapshots_checked?: number;
      owned_complete_snapshots?: number;
      partial_snapshots?: string[];
      chunks_checked: number;
      duration_ms: number;
      empty_repository?: boolean;
    }>("verify_job", { job_id, sample_percent: sample_percent ?? null }),
  pruneJob: (job_id: string) =>
    rawInvoke<{
      snapshots_removed: number;
      snapshots_kept: number;
      bytes_reclaimed: number;
      deletion_errors?: string[];
    }>("prune_job", { job_id }),
  getStats: () => rawInvoke<DashboardStats>("get_stats"),
  listLogs: (limit = 150, job_id?: string) =>
    rawInvoke<LogEntry[]>("list_logs", { limit, job_id: job_id ?? null }),
  getSettings: () => rawInvoke<AppSettings>("get_settings"),
  saveSettings: (settings: AppSettings) => rawInvoke<AppSettings>("save_settings", settings),
  testNotification: (channel: "desktop" | "webhook" | "ntfy" | "gotify" | "smtp") =>
    rawInvoke<string>("test_notification", { channel }),
  exportSettings: (
    include_secrets: boolean,
    passphrase?: string,
    include_jobs = true,
    include_settings = true
  ) =>
    rawInvoke<{ payload_b64: string; encrypted: boolean }>("export_settings", {
      include_secrets,
      include_jobs,
      include_settings,
      passphrase: passphrase || null,
    }),
  importSettings: (payload_b64: string, passphrase?: string) =>
    rawInvoke<{ imported_jobs: number }>("import_settings", {
      payload_b64,
      passphrase: passphrase || null,
    }),
  checkUpdates: () => rawInvoke<UpdateInfo>("check_updates"),
  installUpdate: () => rawInvoke<{ message: string; started: boolean }>("install_update"),
  exportDiagnostics: () => rawInvoke<Record<string, unknown>>("export_diagnostics"),
  mountSnapshot: (job_id: string, snapshot_id: string, mount_point?: string) =>
    rawInvoke<MountedSnapshotInfo>("mount_snapshot", {
      job_id,
      snapshot_id,
      mount_point: mount_point || null,
    }),
  unmountSnapshot: (mount_point: string) =>
    rawInvoke<boolean>("unmount_snapshot", { mount_point }),
  listMounts: () => rawInvoke<MountedSnapshotInfo[]>("list_mounts"),
  listDisks: () => rawInvoke<DiskInventory>("list_disks"),
  createDiskImage: (req: DiskImageRequest) =>
    rawInvoke<DiskImageReport>("create_disk_image", req),
  restoreDiskImage: (req: DiskImageRestoreRequest) =>
    rawInvoke<DiskCloneReport>("restore_disk_image", req),
  cloneDisk: (req: DiskCloneRequest) => rawInvoke<DiskCloneReport>("clone_disk", req),
  buildRescueMedia: (req: RescueMediaRequest) =>
    rawInvoke<RescueMediaReport>("build_rescue_media", req),
  setWindowTheme: async (dark: boolean) => {
    if (isTauriRuntime()) {
      const { invoke } = await import("@tauri-apps/api/core");
      await invoke("set_window_theme", { dark });
    }
  },
  showMainWindow: async () => {
    if (isTauriRuntime()) {
      const { invoke } = await import("@tauri-apps/api/core");
      await invoke("show_main_window");
    }
  },
  openFolder: async (path: string) => {
    if (isTauriRuntime()) {
      const { invoke } = await import("@tauri-apps/api/core");
      await invoke("open_folder", { path });
    }
  },
  openExternal: async (url: string) => {
    if (isTauriRuntime()) {
      const { openUrl } = await import("@tauri-apps/plugin-opener");
      await openUrl(url);
    } else {
      window.open(url, "_blank", "noopener,noreferrer");
    }
  },
  subscribeEvents: async (
    onEvent: (evt: { event: string; payload: unknown }) => void
  ): Promise<() => void> => {
    if (!isTauriRuntime()) {
      return () => {};
    }
    const { listen } = await import("@tauri-apps/api/event");
    const unlisten = await listen<{ event: string; payload: unknown }>(
      "haven-daemon-event",
      (e) => onEvent(e.payload)
    );
    return unlisten;
  },
};

/* --- Interactive Browser Fallback Store (when previewed outside Tauri) --- */
let mockSettings: AppSettings = {
  autostart_daemon: true,
  run_background_daemon: true,
  autostart_tray: true,
  theme: "system",
  language: "de",
  onboarding_completed: true,
  reduced_motion: false,
  check_updates_automatically: true,
  desktop_notifications: true,
  notify_on_success: false,
  notify_on_failure: true,
  notify_on_target_offline: true,
  notify_on_verify_warning: true,
  notify_on_update: true,
  webhook_enabled: false,
  webhook_url: "",
  ntfy_enabled: false,
  ntfy_url: "https://ntfy.sh",
  ntfy_topic: "",
  gotify_enabled: false,
  gotify_url: "",
  gotify_token: "",
  smtp: {
    enabled: false,
    host: "",
    port: 587,
    username: "",
    password: "",
    from: "",
    to: "",
    starttls: true,
  },
  default_bandwidth_limit_kib_s: 0,
  log_retention_days: 30,
};

let mockJobs: BackupJob[] = [
  {
    id: "job-docs-nas",
    name: "Dokumente & Projekte → NAS",
    enabled: true,
    sources: ["C:\\Users\\Tom\\Documents", "C:\\Users\\Tom\\Projects"],
    target: { kind: "smb", share_path: "\\\\nas.local\\backups\\haven-docs" },
    backup_mode: "incremental_forever",
    full_every_n_runs: 0,
    auto_prune_after_backup: true,
    verify_sample_percent: 5,
    replication_target: null,
    encryption_enabled: true,
    cipher: "aes256_gcm",
    schedule: { mode: "daily", hour: 20, minute: 0 },
    catch_up_missed: true,
    retention: { keep_last: 5, keep_daily: 7, keep_weekly: 4, keep_monthly: 12, keep_yearly: 2 },
    include_patterns: [],
    exclude_patterns: ["**/*.log"],
    filter_presets: ["system_temp", "dev_caches"],
    performance: {
      max_bandwidth_kib_s: 0,
      bandwidth_window_enabled: false,
      bandwidth_window_start_hour: 8,
      bandwidth_window_end_hour: 22,
      bandwidth_window_limit_kib_s: 5120,
      max_threads: 0,
      compression_level: 3,
      adaptive_compression: true,
      pause_on_battery: true,
      pause_on_metered: false,
      low_io_priority: true,
      use_vss: true,
      post_backup_action: "none",
    },
    hooks: { abort_on_pre_failure: false },
    created_at: new Date(Date.now() - 86400_000 * 14).toISOString(),
    updated_at: new Date(Date.now() - 3600_000 * 4).toISOString(),
    last_run_at: new Date(Date.now() - 3600_000 * 4).toISOString(),
    last_status: "success",
  },
  {
    id: "job-photos-usb",
    name: "Fotos & RAW-Archiv → USB-Platte",
    enabled: true,
    sources: ["D:\\Photos"],
    target: {
      kind: "local",
      path: "E:\\HavenBackups\\Photos",
      usb_volume_label: "HAVEN_USB",
      trigger_on_connect: true,
    },
    backup_mode: "differential",
    full_every_n_runs: 10,
    auto_prune_after_backup: false,
    verify_sample_percent: 5,
    replication_target: null,
    encryption_enabled: true,
    cipher: "x_cha_cha20_poly1305",
    schedule: { mode: "weekly", days: [6], hour: 18, minute: 30 },
    catch_up_missed: true,
    retention: { keep_last: 3, keep_daily: 5, keep_weekly: 8, keep_monthly: 12, keep_yearly: 3 },
    include_patterns: [],
    exclude_patterns: [],
    filter_presets: ["os_junk"],
    performance: {
      max_bandwidth_kib_s: 0,
      bandwidth_window_enabled: false,
      bandwidth_window_start_hour: 8,
      bandwidth_window_end_hour: 22,
      bandwidth_window_limit_kib_s: 0,
      max_threads: 4,
      compression_level: 3,
      adaptive_compression: true,
      pause_on_battery: true,
      pause_on_metered: false,
      low_io_priority: true,
      use_vss: true,
      post_backup_action: "none",
    },
    hooks: { abort_on_pre_failure: false },
    created_at: new Date(Date.now() - 86400_000 * 30).toISOString(),
    updated_at: new Date(Date.now() - 86400_000 * 2).toISOString(),
    last_run_at: new Date(Date.now() - 86400_000 * 2).toISOString(),
    last_status: "success",
  },
];

let mockSnapshots: SnapshotSummary[] = [
  {
    id: "snap-a1b2c3d4",
    job_id: "job-docs-nas",
    job_name: "Dokumente & Projekte → NAS",
    hostname: "WIN11-WORKSTATION",
    created_at: new Date(Date.now() - 3600_000 * 4).toISOString(),
    backup_mode: "incremental_forever",
    source_roots: {
      Documents: "C:\\Users\\Tom\\Documents",
      Projects: "C:\\Users\\Tom\\Projects",
    },
    total_files: 14820,
    total_bytes: 18_420_000_000,
    stored_bytes: 4_120_000_000,
    new_chunks: 184,
    reused_chunks: 16210,
    encrypted: true,
  },
  {
    id: "snap-e5f6g7h8",
    job_id: "job-photos-usb",
    job_name: "Fotos & RAW-Archiv → USB-Platte",
    hostname: "WIN11-WORKSTATION",
    created_at: new Date(Date.now() - 86400_000 * 2).toISOString(),
    backup_mode: "differential",
    source_roots: { Photos: "D:\\Photos" },
    total_files: 6412,
    total_bytes: 64_800_000_000,
    stored_bytes: 41_200_000_000,
    new_chunks: 412,
    reused_chunks: 58900,
    encrypted: true,
  },
];

async function mockDaemonCall<T>(method: string, params?: unknown): Promise<T> {
  await new Promise((r) => setTimeout(r, 100));
  switch (method) {
    case "daemon_status":
      return {
        version: "0.8.1",
        platform: "windows-x86_64 (Preview)",
        uptime_seconds: 14820,
        memory_bytes: 11_400_000,
        active_jobs: [],
        paused_jobs: [],
        autostart_daemon: mockSettings.autostart_daemon,
        update_info: null,
      } as T;
    case "list_jobs":
      return [...mockJobs] as T;
    case "upsert_job": {
      const job = params as BackupJob;
      const idx = mockJobs.findIndex((j) => j.id === job.id);
      if (idx >= 0) mockJobs[idx] = job;
      else mockJobs = [job, ...mockJobs];
      return job as T;
    }
    case "delete_job": {
      const { job_id } = params as { job_id: string };
      mockJobs = mockJobs.filter((j) => j.id !== job_id);
      return true as T;
    }
    case "import_repository": {
      const req = params as ImportRepositoryRequest;
      const imported: BackupJob = {
        ...mockJobs[0],
        id: crypto.randomUUID(),
        name: req.name,
        enabled: false,
        sources: [],
        target: req.target,
        encryption_enabled: req.encryption_enabled,
        cipher: req.cipher,
      };
      mockJobs = [imported, ...mockJobs];
      return { job: imported, snapshots_imported: 2 } as T;
    }
    case "sync_repo_snapshots":
      return { snapshots_synced: mockSnapshots.length } as T;
    case "test_target":
      return "Connection verified (preview mode)" as T;
    case "run_backup":
      return { run_id: crypto.randomUUID() } as T;
    case "dry_run_backup":
      return {
        total_files: 14820,
        files_to_upload: 42,
        files_skipped_cached: 14778,
        total_bytes: 18_420_000_000,
        estimated_read_bytes: 128_000_000,
        excluded_count: 312,
        sample_files: ["Documents/Report_2026.pdf", "Projects/haven/src/main.rs"],
      } as T;
    case "list_snapshots":
      return [...mockSnapshots] as T;
    case "inspect_snapshot": {
      const { snapshot_id } = params as { snapshot_id: string };
      const base = mockSnapshots.find((s) => s.id === snapshot_id) ?? mockSnapshots[0];
      return {
        ...base,
        cipher: "aes256_gcm",
        files: [
          { path: "Documents/Steuer_2026.pdf", is_dir: false, size: 2_410_000, modified_unix: 1735200000, permissions: 420, chunks: ["a1"] },
          { path: "Documents/Vertraege/Mietvertrag.pdf", is_dir: false, size: 1_120_000, modified_unix: 1735100000, permissions: 420, chunks: ["b2"] },
          { path: "Projects/haven/Cargo.toml", is_dir: false, size: 1840, modified_unix: 1735280000, permissions: 420, chunks: ["c3"] },
          { path: "Projects/haven/src/main.rs", is_dir: false, size: 14_200, modified_unix: 1735281000, permissions: 420, chunks: ["d4"] },
        ],
      } as T;
    }
    case "list_file_versions":
      return [
        { snapshot_id: "snap-a1b2c3d4", created_at: new Date(Date.now() - 3600_000 * 4).toISOString(), backup_mode: "incremental_forever", size: 2_410_000, modified_unix: 1735200000, file_hash: "a91f3b2c" },
        { snapshot_id: "snap-e5f6g7h8", created_at: new Date(Date.now() - 86400_000 * 2).toISOString(), backup_mode: "differential", size: 2_380_000, modified_unix: 1735000000, file_hash: "77d1c0ef" },
      ] as T;
    case "delete_snapshot": {
      const { snapshot_id } = params as { snapshot_id: string };
      mockSnapshots = mockSnapshots.filter((s) => s.id !== snapshot_id);
      return true as T;
    }
    case "dry_run_restore":
      return {
        total_files: 4,
        total_bytes: 3_546_040,
        conflicts_existing: 1,
        destination_preview: (params as { destination: string; restore_to_original?: boolean }).restore_to_original
          ? "C:\\Users\\Tom\\Documents, C:\\Users\\Tom\\Projects"
          : (params as { destination: string }).destination,
        sample_files: ["Documents/Steuer_2026.pdf", "Projects/haven/Cargo.toml"],
      } as T;
    case "restore":
      return { restored_files: 4 } as T;
    case "verify_job":
      return { ok: true, snapshots_checked: 2, chunks_checked: 1840, duration_ms: 420 } as T;
    case "prune_job":
      return { snapshots_removed: 1, snapshots_kept: 2, bytes_reclaimed: 480_000_000 } as T;
    case "test_notification":
      return `Test notification dispatched via ${(params as { channel: string }).channel} (preview)` as T;
    case "install_update":
      return { message: "Preview mode: no installer launched.", started: false } as T;
    case "get_stats":
      return {
        total_jobs: mockJobs.length,
        active_jobs: mockJobs.filter((j) => j.enabled).length,
        total_snapshots: mockSnapshots.length,
        total_original_bytes: 83_220_000_000,
        total_stored_bytes: 45_320_000_000,
        dedup_savings_bytes: 37_900_000_000,
        dedup_savings_percent: 45.5,
        success_rate_percent: 100,
        total_runs: 18,
        failed_runs: 0,
        avg_throughput_bps: 186_000_000,
        recent_runs: [
          {
            id: "r1",
            job_id: "job-docs-nas",
            job_name: "Dokumente & Projekte → NAS",
            action: "backup",
            status: "success",
            started_at: new Date(Date.now() - 3600_000 * 4).toISOString(),
            finished_at: new Date(Date.now() - 3600_000 * 4 + 42_000).toISOString(),
            duration_ms: 42_000,
            files_processed: 14820,
            bytes_original: 18_420_000_000,
            bytes_stored: 420_000_000,
            throughput_bps: 210_000_000,
            snapshot_id: "snap-a1b2c3d4",
            message: "Incremental backup succeeded (98.9% deduplicated)",
          },
        ],
        storage_by_job: {
          "Dokumente & Projekte → NAS": [18_420_000_000, 4_120_000_000],
          "Fotos & RAW-Archiv → USB-Platte": [64_800_000_000, 41_200_000_000],
        },
        daily_series: Array.from({ length: 30 }, (_, idx) => {
          const d = new Date(Date.now() - (29 - idx) * 86_400_000);
          const date = d.toISOString().slice(0, 10);
          const orig = Math.round((58 + idx * 0.85) * 1_000_000_000);
          const stored = Math.round((33 + idx * 0.42) * 1_000_000_000);
          const tp = Math.round((145 + Math.sin(idx * 0.6) * 32 + idx * 0.9) * 1_000_000);
          return {
            date,
            original_bytes: orig,
            stored_bytes: stored,
            avg_throughput_bps: tp,
            avg_duration_ms: 28_000 + (idx % 5) * 6_500,
            dedup_ratio_pct: Number((((orig - stored) / orig) * 100).toFixed(1)),
            runs_ok: idx % 3 === 0 ? 2 : 1,
            runs_failed: 0,
          };
        }),
      } as T;
    case "list_logs":
      return [
        { id: 3, timestamp: new Date(Date.now() - 3600_000 * 4).toISOString(), level: "info", job_id: "job-docs-nas", message: "Backup completed: 14,820 files (184 new chunks packed & encrypted)" },
        { id: 2, timestamp: new Date(Date.now() - 3600_000 * 6).toISOString(), level: "info", job_id: null, message: "Haven Daemon v0.8.1 ready (IPC Named Pipe active, RAM: 10.9 MiB)" },
        { id: 1, timestamp: new Date(Date.now() - 86400_000).toISOString(), level: "info", job_id: "job-photos-usb", message: "USB volume 'HAVEN_USB' detected — auto-backup started" },
      ] as T;
    case "get_settings":
      return { ...mockSettings } as T;
    case "save_settings":
      mockSettings = params as AppSettings;
      return { ...mockSettings } as T;
    case "export_settings":
      return {
        payload_b64: btoa(JSON.stringify({ settings: mockSettings, jobs: mockJobs }, null, 2)),
        encrypted: Boolean((params as { passphrase?: string })?.passphrase),
      } as T;
    case "import_settings":
      return { imported_jobs: mockJobs.length } as T;
    case "check_updates":
      return {
        current_version: "0.8.1",
        latest_version: "0.8.1",
        update_available: false,
        release_url: "https://github.com/TomateMozzarella/haven/releases",
        release_notes: "You are running the latest version of Haven.",
      } as T;
    case "export_diagnostics":
      return { generated_at: new Date().toISOString(), version: "0.8.1", mode: "preview" } as T;
    case "list_mounts":
      return [] as T;
    case "mount_snapshot": {
      const p = params as { job_id: string; snapshot_id: string };
      return {
        snapshot_id: p.snapshot_id,
        job_id: p.job_id,
        job_name: "Preview Snapshot",
        mount_point: "H:\\",
        mounted_at: new Date().toISOString(),
        backend_kind: "Windows Virtual Drive",
      } as T;
    }
    case "unmount_snapshot":
      return true as T;
    case "list_disks":
      return {
        is_elevated: true,
        platform: "windows (Preview)",
        disks: [
          {
            id: "\\\\.\\PhysicalDrive0",
            model: "Samsung SSD 990 PRO 2TB",
            serial: "S73WNX0W104821A",
            size_bytes: 2_000_398_934_016,
            bus_type: "NVMe",
            partition_style: "GPT",
            is_system_disk: true,
            is_removable: false,
            partitions: [
              {
                id: "\\\\.\\C:",
                number: 3,
                label: "Windows",
                mount_point: "C:\\",
                filesystem: "NTFS",
                size_bytes: 1_998_000_000_000,
                used_bytes: 642_000_000_000,
                offset_bytes: 134_217_728,
                is_boot: true,
              },
            ],
          },
          {
            id: "\\\\.\\PhysicalDrive1",
            model: "WD Elements 4TB USB",
            serial: "WX42D93H2819",
            size_bytes: 4_000_787_030_016,
            bus_type: "USB",
            partition_style: "GPT",
            is_system_disk: false,
            is_removable: true,
            partitions: [
              {
                id: "\\\\.\\E:",
                number: 1,
                label: "HAVEN_USB",
                mount_point: "E:\\",
                filesystem: "NTFS",
                size_bytes: 4_000_500_000_000,
                used_bytes: 1_120_000_000_000,
                offset_bytes: 1_048_576,
                is_boot: false,
              },
            ],
          },
        ],
      } as T;
    case "create_disk_image": {
      const req = params as DiskImageRequest;
      return {
        image_id: "img-preview060",
        source_device: req.source_device,
        destination_dir: req.destination_dir,
        total_bytes: 64_000_000_000,
        allocated_bytes: 28_400_000_000,
        stored_bytes: 14_200_000_000,
        zero_blocks_skipped: 8900,
        chunks_written: 7100,
        chunks_reused: 0,
        blake3_digest: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
        encrypted: Boolean(req.passphrase),
        duration_ms: 42_500,
      } as T;
    }
    case "clone_disk": {
      const req = params as DiskCloneRequest;
      return {
        source_device: req.source_device,
        target_device: req.target_device,
        bytes_copied: 128_000_000_000,
        zero_blocks_skipped: 12_400,
        verified: req.verify_after_clone,
        blake3_hash: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        duration_ms: 95_000,
      } as T;
    }
    case "build_rescue_media": {
      const req = params as RescueMediaRequest;
      return {
        output_path: `${req.output_dir}/Haven-Rescue`,
        mode: req.mode,
        files_created: [
          `${req.output_dir}/Haven-Rescue/haven.exe`,
          `${req.output_dir}/Haven-Rescue/README-RESCUE.txt`,
          `${req.output_dir}/Haven-Rescue/haven-recover.ps1`,
          `${req.output_dir}/Haven-Rescue/haven-recover.sh`,
          `${req.output_dir}/Haven-Rescue/build-winpe-iso.ps1`,
        ],
        winpe_adk_detected: false,
        iso_tool_detected: null,
        notes: "Preview Rescue Kit generated.",
      } as T;
    }
    default:
      return null as T;
  }
}

export type { BackupProgress };
