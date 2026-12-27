#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod autostart;
mod notify;
mod scheduler;
mod tray;
mod updater;

use anyhow::Result;
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chrono::Utc;
use haven_core::db::HavenDb;
use haven_core::engine::{
    delete_snapshot, list_repo_snapshots, load_snapshot, prune_repository, restore_snapshot,
    run_backup, verify_repository, RunControl,
};
use haven_core::model::{RunRecord, RunStatus, UpdateInfo};
use haven_core::storage::create_backend;
use haven_core::{default_db_path, APP_VERSION};
use haven_ipc::{bind_listener, cleanup_stale_socket, DaemonEvent, DaemonStatusInfo, IpcRequest, IpcResponse};
use interprocess::local_socket::tokio::prelude::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessesToUpdate, System};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, Notify};
use tracing::{error, info, warn};
use uuid::Uuid;

struct DaemonState {
    db: HavenDb,
    started_at: Instant,
    active_runs: Mutex<HashMap<String, Arc<RunControl>>>,
    latest_update: Mutex<Option<UpdateInfo>>,
    events_tx: broadcast::Sender<DaemonEvent>,
    shutdown: Arc<Notify>,
}

impl DaemonState {
    fn new(db: HavenDb) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(256);
        Arc::new(Self {
            db,
            started_at: Instant::now(),
            active_runs: Mutex::new(HashMap::new()),
            latest_update: Mutex::new(None),
            events_tx,
            shutdown: Arc::new(Notify::new()),
        })
    }

    fn spawn_backup(self: &Arc<Self>, job_id: String) -> Result<String> {
        let mut job = self.db.get_job(&job_id)?;
        {
            let runs = self.active_runs.lock().unwrap();
            if runs.contains_key(&job_id) {
                return Err(anyhow::anyhow!("Job '{}' is already running", job.name));
            }
        }

        let control = RunControl::new();
        {
            let mut runs = self.active_runs.lock().unwrap();
            runs.insert(job_id.clone(), control.clone());
        }

        let state = Arc::clone(self);
        let run_id = Uuid::new_v4().to_string();
        let run_id_ret = run_id.clone();

        tokio::spawn(async move {
            let started = Utc::now();
            let timer = Instant::now();
            let _ = state.db.add_log("info", Some(&job.id), &format!("Starting backup '{}'", job.name));

            let tx = state.events_tx.clone();
            let cb = Arc::new(move |prog| {
                let _ = tx.send(DaemonEvent::Progress(prog));
            });

            let result = run_backup(&job, control.clone(), Some(cb)).await;
            let duration_ms = timer.elapsed().as_millis() as u64;

            let (status, files, orig, stored, snap_id, msg) = match result {
                Ok(snap) => {
                    let _ = state.db.cache_snapshot(&snap);
                    let msg = format!(
                        "Backup completed: {} files ({} bytes stored)",
                        snap.total_files, snap.stored_bytes
                    );
                    let _ = state.db.add_log("info", Some(&job.id), &msg);
                    (
                        RunStatus::Success,
                        snap.total_files,
                        snap.total_bytes,
                        snap.stored_bytes,
                        Some(snap.id),
                        msg,
                    )
                }
                Err(haven_core::error::HavenError::Cancelled) => {
                    let msg = "Backup cancelled by user".to_string();
                    let _ = state.db.add_log("warn", Some(&job.id), &msg);
                    (RunStatus::Cancelled, 0, 0, 0, None, msg)
                }
                Err(e) => {
                    let msg = format!("Backup failed: {e}");
                    let _ = state.db.add_log("error", Some(&job.id), &msg);
                    (RunStatus::Failed, 0, 0, 0, None, msg)
                }
            };

            let throughput = if duration_ms > 0 {
                (orig as f64 / (duration_ms as f64 / 1000.0)) as u64
            } else {
                0
            };

            let rec = RunRecord {
                id: run_id,
                job_id: job.id.clone(),
                job_name: job.name.clone(),
                action: "backup".into(),
                status,
                started_at: started,
                finished_at: Some(Utc::now()),
                duration_ms,
                files_processed: files,
                bytes_original: orig,
                bytes_stored: stored,
                throughput_bps: throughput,
                snapshot_id: snap_id,
                message: Some(msg.clone()),
            };
            let _ = state.db.record_run(&rec);

            job.last_run_at = Some(Utc::now());
            job.last_status = Some(status);
            let _ = state.db.upsert_job(&job);

            {
                let mut runs = state.active_runs.lock().unwrap();
                runs.remove(&job.id);
            }

            let _ = state.events_tx.send(DaemonEvent::JobFinished {
                job_id: job.id.clone(),
                job_name: job.name.clone(),
                status,
                message: msg.clone(),
            });

            let settings = state.db.get_settings().unwrap_or_default();
            let is_err = status == RunStatus::Failed;
            if (is_err && settings.notify_on_failure) || (!is_err && settings.notify_on_success) {
                let title = if is_err {
                    format!("Haven Error — {}", job.name)
                } else {
                    format!("Haven — {}", job.name)
                };
                notify::send_desktop(&title, &msg);
                notify::send_external(&settings, &title, &msg, is_err).await;
            }
        });

        Ok(run_id_ret)
    }

    fn status_info(&self) -> DaemonStatusInfo {
        let runs = self.active_runs.lock().unwrap();
        let active_jobs: Vec<String> = runs.keys().cloned().collect();
        let paused_jobs: Vec<String> = runs
            .iter()
            .filter(|(_, c)| c.is_paused())
            .map(|(k, _)| k.clone())
            .collect();
        drop(runs);

        let mut sys = System::new();
        let pid = Pid::from_u32(std::process::id());
        sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
        let memory_bytes = sys.process(pid).map(|p| p.memory()).unwrap_or(0);
        let settings = self.db.get_settings().unwrap_or_default();

        DaemonStatusInfo {
            version: APP_VERSION.to_string(),
            platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            uptime_seconds: self.started_at.elapsed().as_secs(),
            memory_bytes,
            active_jobs,
            paused_jobs,
            autostart_daemon: settings.autostart_daemon,
            update_info: self.latest_update.lock().unwrap().clone(),
        }
    }
}

async fn handle_request(state: Arc<DaemonState>, req: IpcRequest) -> IpcResponse {
    match req {
        IpcRequest::Ping => IpcResponse::success(serde_json::json!({ "pong": true, "version": APP_VERSION })),
        IpcRequest::DaemonStatus => IpcResponse::success(state.status_info()),
        IpcRequest::ListJobs => match state.db.list_jobs() {
            Ok(jobs) => IpcResponse::success(jobs),
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::UpsertJob(mut job) => {
            job.updated_at = Utc::now();
            match state.db.upsert_job(&job) {
                Ok(()) => {
                    let _ = state.db.add_log("info", Some(&job.id), &format!("Saved backup job '{}'", job.name));
                    IpcResponse::success(job)
                }
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
        IpcRequest::DeleteJob { job_id } => match state.db.delete_job(&job_id) {
            Ok(()) => {
                let _ = state.db.add_log("warn", Some(&job_id), "Deleted backup job");
                IpcResponse::success(true)
            }
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::TestTarget(target) => match create_backend(&target) {
            Ok(backend) => match backend.test_connection().await {
                Ok(msg) => IpcResponse::success(msg),
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::RunBackup { job_id } => match state.spawn_backup(job_id) {
            Ok(run_id) => IpcResponse::success(serde_json::json!({ "run_id": run_id })),
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::PauseJob { job_id } => {
            let runs = state.active_runs.lock().unwrap();
            if let Some(ctrl) = runs.get(&job_id) {
                ctrl.pause();
                IpcResponse::success(true)
            } else {
                IpcResponse::err("Job is not currently running")
            }
        }
        IpcRequest::ResumeJob { job_id } => {
            let runs = state.active_runs.lock().unwrap();
            if let Some(ctrl) = runs.get(&job_id) {
                ctrl.resume();
                IpcResponse::success(true)
            } else {
                IpcResponse::err("Job is not currently running")
            }
        }
        IpcRequest::CancelJob { job_id } => {
            let runs = state.active_runs.lock().unwrap();
            if let Some(ctrl) = runs.get(&job_id) {
                ctrl.cancel();
                IpcResponse::success(true)
            } else {
                IpcResponse::err("Job is not currently running")
            }
        }
        IpcRequest::PauseAll => {
            let runs = state.active_runs.lock().unwrap();
            for ctrl in runs.values() {
                ctrl.pause();
            }
            IpcResponse::success(runs.len())
        }
        IpcRequest::ResumeAll => {
            let runs = state.active_runs.lock().unwrap();
            for ctrl in runs.values() {
                ctrl.resume();
            }
            IpcResponse::success(runs.len())
        }
        IpcRequest::ListSnapshots { job_id } => match state.db.list_cached_snapshots(job_id.as_deref()) {
            Ok(snaps) => IpcResponse::success(snaps),
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::InspectSnapshot { job_id, snapshot_id } => match state.db.get_job(&job_id) {
            Ok(job) => match load_snapshot(&job, &snapshot_id).await {
                Ok(snap) => IpcResponse::success(snap),
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::DeleteSnapshot { job_id, snapshot_id } => match state.db.get_job(&job_id) {
            Ok(job) => match delete_snapshot(&job, &snapshot_id).await {
                Ok(()) => {
                    let _ = state.db.delete_cached_snapshot(&snapshot_id);
                    IpcResponse::success(true)
                }
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::Restore(req) => match state.db.get_job(&req.job_id) {
            Ok(job) => match restore_snapshot(&job, &req).await {
                Ok(count) => {
                    let _ = state.db.add_log(
                        "info",
                        Some(&job.id),
                        &format!("Restored {count} file(s) to {}", req.destination),
                    );
                    IpcResponse::success(serde_json::json!({ "restored_files": count }))
                }
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::VerifyJob { job_id } => match state.db.get_job(&job_id) {
            Ok(job) => match verify_repository(&job).await {
                Ok(report) => {
                    let _ = state.db.add_log(
                        if report.ok { "info" } else { "error" },
                        Some(&job.id),
                        &format!(
                            "Verify finished: {} snapshots, {} chunks checked (ok={})",
                            report.snapshots_checked, report.chunks_checked, report.ok
                        ),
                    );
                    IpcResponse::success(report)
                }
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::PruneJob { job_id } => match state.db.get_job(&job_id) {
            Ok(job) => match prune_repository(&job).await {
                Ok(report) => {
                    if let Ok(snaps) = list_repo_snapshots(&job).await {
                        for s in &snaps {
                            let _ = state.db.cache_snapshot(s);
                        }
                    }
                    let _ = state.db.add_log(
                        "info",
                        Some(&job.id),
                        &format!(
                            "Prune complete: removed {} snapshots, reclaimed {} bytes",
                            report.snapshots_removed, report.bytes_reclaimed
                        ),
                    );
                    IpcResponse::success(report)
                }
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::GetStats => match state.db.compute_stats() {
            Ok(stats) => IpcResponse::success(stats),
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::ListLogs { limit, job_id } => match state.db.list_logs(limit, job_id.as_deref()) {
            Ok(logs) => IpcResponse::success(logs),
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::GetSettings => match state.db.get_settings() {
            Ok(s) => IpcResponse::success(s),
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::SaveSettings(settings) => match state.db.save_settings(&settings) {
            Ok(()) => {
                if let Err(e) = autostart::apply_autostart(settings.autostart_daemon, settings.autostart_tray) {
                    warn!(error = %e, "Failed to update OS autostart entries");
                }
                IpcResponse::success(settings)
            }
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::ExportSettings {
            include_secrets,
            passphrase,
        } => match state.db.export_bundle(include_secrets, passphrase.as_deref()) {
            Ok(bytes) => IpcResponse::success(serde_json::json!({
                "payload_b64": B64.encode(bytes),
                "encrypted": passphrase.as_deref().map(|p| !p.is_empty()).unwrap_or(false),
            })),
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::ImportSettings {
            payload_b64,
            passphrase,
        } => match B64.decode(&payload_b64) {
            Ok(bytes) => match state.db.import_bundle(&bytes, passphrase.as_deref()) {
                Ok(count) => IpcResponse::success(serde_json::json!({ "imported_jobs": count })),
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(format!("Invalid base64 payload: {e}")),
        },
        IpcRequest::CheckUpdates => match updater::check_github_updates().await {
            Ok(info) => {
                *state.latest_update.lock().unwrap() = Some(info.clone());
                if info.update_available {
                    let _ = state.events_tx.send(DaemonEvent::UpdateAvailable(info.clone()));
                }
                IpcResponse::success(info)
            }
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::ExportDiagnostics => {
            let status = state.status_info();
            let stats = state.db.compute_stats().unwrap_or_default();
            let logs = state.db.list_logs(100, None).unwrap_or_default();
            IpcResponse::success(serde_json::json!({
                "generated_at": Utc::now().to_rfc3339(),
                "status": status,
                "stats": stats,
                "recent_logs": logs,
            }))
        }
        IpcRequest::Shutdown => {
            state.shutdown.notify_waiters();
            IpcResponse::success(true)
        }
        IpcRequest::SubscribeEvents => IpcResponse::err("Handled at transport layer"),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "haven_daemon=info,haven_core=info".into()),
        )
        .init();

    let db_path = std::env::var("HAVEN_DB_PATH")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| default_db_path());

    let db = HavenDb::open(&db_path)?;
    let state = DaemonState::new(db);
    info!(version = APP_VERSION, db = %db_path.display(), "Haven daemon (havend) starting");

    // Background scheduler loop (checks every 30s, ultra-low CPU)
    {
        let sched_state = Arc::clone(&state);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(30));
            loop {
                ticker.tick().await;
                let on_battery = scheduler::is_on_battery();
                if let Ok(jobs) = sched_state.db.list_jobs() {
                    for job in jobs {
                        if on_battery && job.performance.pause_on_battery {
                            continue;
                        }
                        if scheduler::is_job_due(&job) {
                            let _ = sched_state.spawn_backup(job.id);
                        }
                    }
                }
            }
        });
    }

    // Spawn embedded native system tray (single background process in Task Manager)
    // Pass `--no-tray` on headless servers or in automated tests.
    let no_tray = std::env::args().any(|a| a == "--no-tray");
    if !no_tray {
        let s_pause = Arc::clone(&state);
        let s_resume = Arc::clone(&state);
        let s_upd = Arc::clone(&state);
        let rt_handle = tokio::runtime::Handle::current();
        tray::spawn_embedded_tray(
            Arc::new(move || {
                let runs = s_pause.active_runs.lock().unwrap();
                for c in runs.values() {
                    c.pause();
                }
            }),
            Arc::new(move || {
                let runs = s_resume.active_runs.lock().unwrap();
                for c in runs.values() {
                    c.resume();
                }
            }),
            Arc::new(move || {
                let st = Arc::clone(&s_upd);
                rt_handle.spawn(async move {
                    if let Ok(info) = updater::check_github_updates().await {
                        *st.latest_update.lock().unwrap() = Some(info.clone());
                        if info.update_available {
                            notify::send_desktop(
                                "Haven Update Available",
                                &format!("Version v{} is ready to install.", info.latest_version),
                            );
                            let _ = st.events_tx.send(DaemonEvent::UpdateAvailable(info));
                        }
                    }
                });
            }),
            Arc::clone(&state.shutdown),
        );
    }

    // Background GitHub update checker (checks at startup + every 6 hours)
    {
        let upd_state = Arc::clone(&state);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(6 * 3600));
            loop {
                ticker.tick().await;
                let settings = upd_state.db.get_settings().unwrap_or_default();
                if !settings.check_updates_automatically {
                    continue;
                }
                if let Ok(info) = updater::check_github_updates().await {
                    *upd_state.latest_update.lock().unwrap() = Some(info.clone());
                    if info.update_available && settings.notify_on_update {
                        notify::send_desktop(
                            "Haven Update Available",
                            &format!(
                                "Version v{} is available (current: v{}).",
                                info.latest_version, info.current_version
                            ),
                        );
                        let _ = upd_state
                            .events_tx
                            .send(DaemonEvent::UpdateAvailable(info));
                    }
                }
            }
        });
    }

    let listener = bind_listener()?;
    info!("Haven IPC listener ready");

    loop {
        tokio::select! {
            _ = state.shutdown.notified() => {
                info!("Shutdown requested via IPC");
                break;
            }
            _ = tokio::signal::ctrl_c() => {
                info!("Received Ctrl-C, stopping havend");
                break;
            }
            conn = listener.accept() => {
                match conn {
                    Ok(stream) => {
                        let st = Arc::clone(&state);
                        tokio::spawn(async move {
                            let (read_half, mut write_half) = stream.split();
                            let mut reader = BufReader::new(read_half);
                            let mut line = String::new();
                            if let Ok(n) = reader.read_line(&mut line).await {
                                if n == 0 {
                                    return;
                                }
                                match serde_json::from_str::<IpcRequest>(line.trim()) {
                                    Ok(IpcRequest::SubscribeEvents) => {
                                        let mut rx = st.events_tx.subscribe();
                                        while let Ok(evt) = rx.recv().await {
                                            if let Ok(mut raw) = serde_json::to_string(&evt) {
                                                raw.push('\n');
                                                if write_half.write_all(raw.as_bytes()).await.is_err() {
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                    Ok(req) => {
                                        let resp = handle_request(st, req).await;
                                        if let Ok(mut raw) = serde_json::to_string(&resp) {
                                            raw.push('\n');
                                            let _ = write_half.write_all(raw.as_bytes()).await;
                                            let _ = write_half.flush().await;
                                        }
                                    }
                                    Err(e) => {
                                        let resp = IpcResponse::err(format!("Malformed IPC request: {e}"));
                                        if let Ok(mut raw) = serde_json::to_string(&resp) {
                                            raw.push('\n');
                                            let _ = write_half.write_all(raw.as_bytes()).await;
                                        }
                                    }
                                }
                            }
                        });
                    }
                    Err(e) => error!(error = %e, "IPC accept error"),
                }
            }
        }
    }

    cleanup_stale_socket();
    Ok(())
}
