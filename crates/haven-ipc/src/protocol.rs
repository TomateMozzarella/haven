use haven_core::model::{
    AppSettings, BackupJob, BackupProgress, DiskCloneRequest, DiskImageRequest,
    DiskImageRestoreRequest, ImportRepositoryRequest, RescueMediaRequest, RestoreRequest,
    RunStatus, StorageTarget, UpdateInfo,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStatusInfo {
    pub version: String,
    pub platform: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub data_dir: String,
    #[serde(default)]
    pub logs_dir: String,
    pub uptime_seconds: u64,
    pub memory_bytes: u64,
    pub active_jobs: Vec<String>,
    pub paused_jobs: Vec<String>,
    pub autostart_daemon: bool,
    pub update_info: Option<UpdateInfo>,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum IpcRequest {
    Ping,
    DaemonStatus,
    ListJobs,
    UpsertJob(BackupJob),
    DeleteJob {
        job_id: String,
    },
    ImportRepository(ImportRepositoryRequest),
    SyncRepoSnapshots {
        job_id: String,
    },
    TestTarget(StorageTarget),
    RunBackup {
        job_id: String,
    },
    DryRunBackup {
        job_id: String,
    },
    PauseJob {
        job_id: String,
    },
    ResumeJob {
        job_id: String,
    },
    CancelJob {
        job_id: String,
    },
    PauseAll,
    ResumeAll,
    ListSnapshots {
        job_id: Option<String>,
    },
    InspectSnapshot {
        job_id: String,
        snapshot_id: String,
    },
    ListFileVersions {
        job_id: String,
        rel_path: String,
    },
    DeleteSnapshot {
        job_id: String,
        snapshot_id: String,
    },
    DryRunRestore(RestoreRequest),
    Restore(RestoreRequest),
    VerifyJob {
        job_id: String,
        #[serde(default)]
        sample_percent: Option<u8>,
    },
    PruneJob {
        job_id: String,
    },
    GetStats,
    ListLogs {
        limit: usize,
        job_id: Option<String>,
    },
    GetSettings,
    SaveSettings(AppSettings),
    TestNotification {
        channel: String,
    },
    ExportSettings {
        include_secrets: bool,
        #[serde(default = "default_export_true")]
        include_jobs: bool,
        #[serde(default = "default_export_true")]
        include_settings: bool,
        passphrase: Option<String>,
    },
    ImportSettings {
        payload_b64: String,
        passphrase: Option<String>,
    },
    CheckUpdates,
    InstallUpdate,
    ExportDiagnostics,
    MountSnapshot {
        job_id: String,
        snapshot_id: String,
        #[serde(default)]
        mount_point: Option<String>,
    },
    UnmountSnapshot {
        mount_point: String,
    },
    ListMounts,
    ListDisks,
    CreateDiskImage(DiskImageRequest),
    RestoreDiskImage(DiskImageRestoreRequest),
    CloneDisk(DiskCloneRequest),
    BuildRescueMedia(RescueMediaRequest),
    SubscribeEvents,
    Shutdown,
}

fn default_export_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl IpcResponse {
    pub fn success<T: Serialize>(value: T) -> Self {
        match serde_json::to_value(value) {
            Ok(v) => Self {
                ok: true,
                data: Some(v),
                error: None,
            },
            Err(e) => Self::err(e.to_string()),
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(msg.into()),
        }
    }
}

/// Live download/verify/install progress streamed from `havend` during self-update.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProgressEvent {
    pub phase: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: u8,
}

/// Real-time events broadcast from `havend` to connected UI and Tray clients.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", content = "payload", rename_all = "snake_case")]
pub enum DaemonEvent {
    Progress(BackupProgress),
    JobFinished {
        job_id: String,
        job_name: String,
        status: RunStatus,
        message: String,
    },
    UpdateAvailable(UpdateInfo),
    UpdateProgress(UpdateProgressEvent),
    Notice {
        level: String,
        title: String,
        body: String,
    },
}
