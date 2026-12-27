use haven_core::model::{
    AppSettings, BackupJob, BackupProgress, RestoreRequest, RunStatus, StorageTarget, UpdateInfo,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStatusInfo {
    pub version: String,
    pub platform: String,
    pub uptime_seconds: u64,
    pub memory_bytes: u64,
    pub active_jobs: Vec<String>,
    pub paused_jobs: Vec<String>,
    pub autostart_daemon: bool,
    pub update_info: Option<UpdateInfo>,
}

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
    TestTarget(StorageTarget),
    RunBackup {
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
    DeleteSnapshot {
        job_id: String,
        snapshot_id: String,
    },
    Restore(RestoreRequest),
    VerifyJob {
        job_id: String,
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
    ExportSettings {
        include_secrets: bool,
        passphrase: Option<String>,
    },
    ImportSettings {
        payload_b64: String,
        passphrase: Option<String>,
    },
    CheckUpdates,
    ExportDiagnostics,
    SubscribeEvents,
    Shutdown,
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
    Notice {
        level: String,
        title: String,
        body: String,
    },
}
