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
    delete_snapshot, dry_run_backup, dry_run_restore, inspect_existing_repo, list_file_versions,
    list_repo_snapshots, load_snapshot, prune_repository, restore_snapshot,
    run_backup_with_context, verify_repository_sample, BackupContext, RunControl,
};
use haven_core::model::{BackupJob, PostBackupAction, RunRecord, RunStatus, UpdateInfo};
use haven_core::platform::trigger_post_backup_power_action;
use haven_core::storage::create_backend;
use haven_core::{default_db_path, APP_VERSION};
use haven_ipc::{
    bind_listener, cleanup_stale_socket, DaemonEvent, DaemonStatusInfo, IpcRequest, IpcResponse,
};
use interprocess::local_socket::traits::tokio::Listener as _;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessesToUpdate, System};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, Notify};
use tracing::{error, info, warn};
use tray::{TrayBridge, TrayVisualState};
use uuid::Uuid;

struct DaemonState {
    db: HavenDb,
    started_at: Instant,
    active_runs: Mutex<HashMap<String, Arc<RunControl>>>,
    latest_update: Mutex<Option<UpdateInfo>>,
    mounts: haven_core::mount::SnapshotMountManager,
    cdp_watchers: Mutex<HashMap<String, haven_core::cdp::CdpWatcherHandle>>,
    events_tx: broadcast::Sender<DaemonEvent>,
    tray_bridge: Arc<TrayBridge>,
    shutdown: Arc<Notify>,
}

impl DaemonState {
    fn new(db: HavenDb) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(256);
        let tray_bridge = TrayBridge::new();
        let state = Arc::new(Self {
            db,
            started_at: Instant::now(),
            active_runs: Mutex::new(HashMap::new()),
            latest_update: Mutex::new(None),
            mounts: haven_core::mount::SnapshotMountManager::new(),
            cdp_watchers: Mutex::new(HashMap::new()),
            events_tx,
            tray_bridge,
            shutdown: Arc::new(Notify::new()),
        });
        state.refresh_tray_jobs();
        state
    }

    /// Reconcile real-time OS filesystem watchers for all enabled CDP jobs.
    fn sync_cdp_watchers(self: &Arc<Self>) {
        // Drop existing watchers cleanly before rebuilding
        {
            let mut map = self.cdp_watchers.lock().unwrap();
            map.clear();
        }
        let Ok(jobs) = self.db.list_jobs() else {
            return;
        };
        let rt = tokio::runtime::Handle::current();
        for job in jobs {
            if !job.enabled || job.backup_mode != haven_core::model::BackupMode::Cdp {
                continue;
            }
            let st = Arc::clone(self);
            let jid = job.id.clone();
            let jname = job.name.clone();
            let pause_battery = job.performance.pause_on_battery;
            let pause_metered = job.performance.pause_on_metered;
            let rt_cb = rt.clone();
            if let Ok(handle) = haven_core::cdp::spawn_cdp_watcher(
                job.id.clone(),
                job.sources.clone(),
                job.cdp_debounce_secs,
                move |changed_count| {
                    if pause_battery && scheduler::is_on_battery() {
                        return;
                    }
                    if pause_metered && scheduler::is_metered_connection() {
                        return;
                    }
                    let st2 = Arc::clone(&st);
                    let jid2 = jid.clone();
                    let jname2 = jname.clone();
                    rt_cb.spawn(async move {
                        let _ = st2.db.add_log(
                            "info",
                            Some(&jid2),
                            &format!(
                                "CDP detected {changed_count} change(s) in '{jname2}' — starting micro-snapshot"
                            ),
                        );
                        let _ = st2.spawn_backup(jid2);
                    });
                },
            ) {
                self.cdp_watchers.lock().unwrap().insert(job.id, handle);
            }
        }
    }

    fn refresh_tray_jobs(&self) {
        if let Ok(jobs) = self.db.list_jobs() {
            let list: Vec<(String, String)> = jobs
                .into_iter()
                .map(|j| (j.id, j.name))
                .collect();
            self.tray_bridge.set_jobs(list);
        }
    }

    fn sync_idle_tray_state(&self, last_failed: bool) {
        let has_active = !self.active_runs.lock().unwrap().is_empty();
        if has_active {
            return;
        }
        if last_failed {
            self.tray_bridge.set_state(TrayVisualState::Error);
            return;
        }
        if let Some(ref upd) = *self.latest_update.lock().unwrap() {
            if upd.update_available {
                self.tray_bridge
                    .set_state(TrayVisualState::Update(upd.latest_version.clone()));
                return;
            }
        }
        self.tray_bridge.set_state(TrayVisualState::Idle);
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
        self.tray_bridge.set_state(TrayVisualState::Active(0));

        let state = Arc::clone(self);
        let run_id = Uuid::new_v4().to_string();
        let run_id_ret = run_id.clone();

        tokio::spawn(async move {
            let started = Utc::now();
            let timer = Instant::now();
            let _ = state
                .db
                .add_log("info", Some(&job.id), &format!("Starting backup '{}'", job.name));

            let file_cache = state.db.load_file_cache(&job.id).ok();
            let prev_snaps = state
                .db
                .list_cached_snapshots(Some(&job.id))
                .unwrap_or_default();

            let tx = state.events_tx.clone();
            let bridge_cb = Arc::clone(&state.tray_bridge);
            let cb = Arc::new(move |prog: haven_core::model::BackupProgress| {
                bridge_cb.set_state(TrayVisualState::Active(prog.percent.round().clamp(0.0, 100.0) as u8));
                let _ = tx.send(DaemonEvent::Progress(prog));
            });

            let result = run_backup_with_context(
                &job,
                BackupContext {
                    file_cache: file_cache.as_ref(),
                    previous_snapshots: &prev_snaps,
                },
                control.clone(),
                Some(cb),
            )
            .await;
            let duration_ms = timer.elapsed().as_millis() as u64;

            let prev_snap_files = if job.anomaly_detection_enabled {
                let prev_id = state
                    .db
                    .list_cached_snapshots(Some(&job.id))
                    .ok()
                    .and_then(|list| list.into_iter().next())
                    .map(|s| s.id);
                if let Some(pid) = prev_id {
                    haven_core::engine::load_snapshot(&job, &pid)
                        .await
                        .map(|s| s.files)
                        .unwrap_or_default()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };

            let mut anomaly_triggered = false;
            let (status, files, orig, stored, snap_id, mut msg) = match result {
                Ok(snap) => {
                    let _ = state.db.cache_snapshot(&snap);
                    let _ = state.db.save_file_cache(&job.id, &snap.files);
                    let mut msg = format!(
                        "Backup completed: {} files ({} bytes stored)",
                        snap.total_files, snap.stored_bytes
                    );
                    let mut run_status = RunStatus::Success;
                    if job.anomaly_detection_enabled && !prev_snap_files.is_empty() {
                        let report = haven_core::anomaly::analyze_snapshot_anomaly(
                            &prev_snap_files,
                            &snap.files,
                            job.anomaly_change_threshold_pct,
                        );
                        if report.triggered {
                            anomaly_triggered = true;
                            run_status = RunStatus::Warning;
                            if let Some(summary) = report.summary {
                                let _ = state.db.add_log("warn", Some(&job.id), &summary);
                                msg.push_str(&format!(" · {summary}"));
                            }
                        }
                    }
                    let _ = state.db.add_log("info", Some(&job.id), &msg);
                    (
                        run_status,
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

            let mut final_status = status;

            // Automatic post-backup maintenance: GFS prune (suspended on anomaly or append-only!) and sample bit-rot verification.
            if final_status == RunStatus::Success || final_status == RunStatus::Warning {
                if job.auto_prune_after_backup && !anomaly_triggered && !job.append_only {
                    match prune_repository(&job).await {
                        Ok(report) => {
                            if let Ok(snaps) = list_repo_snapshots(&job).await {
                                let _ = state.db.replace_cached_snapshots(&job.id, &snaps);
                            }
                            let pm = format!(
                                "Auto-prune: removed {} snapshot(s), reclaimed {} bytes",
                                report.snapshots_removed, report.bytes_reclaimed
                            );
                            let _ = state.db.add_log("info", Some(&job.id), &pm);
                            msg.push_str(&format!(" · {pm}"));
                        }
                        Err(e) => {
                            let _ = state.db.add_log(
                                "warn",
                                Some(&job.id),
                                &format!("Auto-prune failed: {e}"),
                            );
                            final_status = RunStatus::Warning;
                        }
                    }
                }
                if job.verify_sample_percent > 0 {
                    match verify_repository_sample(&job, job.verify_sample_percent).await {
                        Ok(vr) if vr.ok => {
                            let vm = format!(
                                "Sample verify ({}%) OK: {} chunk(s)",
                                job.verify_sample_percent, vr.chunks_checked
                            );
                            let _ = state.db.add_log("info", Some(&job.id), &vm);
                        }
                        Ok(vr) => {
                            let vm = format!(
                                "Sample verify detected integrity issues: {} missing, {} corrupted",
                                vr.chunks_missing.len(),
                                vr.chunks_corrupted.len()
                            );
                            let _ = state.db.add_log("error", Some(&job.id), &vm);
                            msg.push_str(&format!(" · {vm}"));
                            final_status = RunStatus::Warning;
                        }
                        Err(e) => {
                            let _ = state.db.add_log(
                                "warn",
                                Some(&job.id),
                                &format!("Sample verify failed: {e}"),
                            );
                            final_status = RunStatus::Warning;
                        }
                    }
                }
            }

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
                status: final_status,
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
            job.last_status = Some(final_status);
            let _ = state.db.upsert_job(&job);

            let no_other_runs = {
                let mut runs = state.active_runs.lock().unwrap();
                runs.remove(&job.id);
                runs.is_empty()
            };

            let is_err = final_status == RunStatus::Failed || final_status == RunStatus::Warning;
            state.sync_idle_tray_state(final_status == RunStatus::Failed);

            let _ = state.events_tx.send(DaemonEvent::JobFinished {
                job_id: job.id.clone(),
                job_name: job.name.clone(),
                status: final_status,
                message: msg.clone(),
            });

            let settings = state.db.get_settings().unwrap_or_default();
            if (is_err && settings.notify_on_failure) || (!is_err && settings.notify_on_success) {
                let title = if is_err {
                    format!("Haven Warning — {}", job.name)
                } else {
                    format!("Haven — {}", job.name)
                };
                notify::send_desktop(&title, &msg);
                notify::send_external(&settings, &title, &msg, is_err).await;
            }

            if final_status == RunStatus::Success
                && no_other_runs
                && job.performance.post_backup_action != PostBackupAction::None
            {
                let action = job.performance.post_backup_action;
                notify::send_desktop(
                    "Haven — Post-backup action",
                    &format!("Executing {:?} after '{}' completed.", action, job.name),
                );
                trigger_post_backup_power_action(action);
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

        let data_root = haven_core::default_data_dir();
        let mode = if haven_core::is_portable_mode() {
            "Portable".to_string()
        } else {
            "Installed (AppData)".to_string()
        };

        DaemonStatusInfo {
            version: APP_VERSION.to_string(),
            platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            mode,
            data_dir: data_root.join("haven.db").to_string_lossy().to_string(),
            logs_dir: data_root.to_string_lossy().to_string(),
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
        IpcRequest::Ping => {
            IpcResponse::success(serde_json::json!({ "pong": true, "version": APP_VERSION }))
        }
        IpcRequest::DaemonStatus => IpcResponse::success(state.status_info()),
        IpcRequest::ListJobs => match state.db.list_jobs() {
            Ok(jobs) => IpcResponse::success(jobs),
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::UpsertJob(mut job) => {
            job.updated_at = Utc::now();
            match state.db.upsert_job(&job) {
                Ok(()) => {
                    state.refresh_tray_jobs();
                    state.sync_cdp_watchers();
                    let _ = state.db.add_log(
                        "info",
                        Some(&job.id),
                        &format!("Saved backup job '{}'", job.name),
                    );
                    IpcResponse::success(job)
                }
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
        IpcRequest::DeleteJob { job_id } => match state.db.delete_job(&job_id) {
            Ok(()) => {
                state.refresh_tray_jobs();
                    state.sync_cdp_watchers();
                let _ = state.db.add_log("warn", Some(&job_id), "Deleted backup job");
                IpcResponse::success(true)
            }
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::ImportRepository(import_req) => {
            match inspect_existing_repo(&import_req).await {
                Ok(snaps) => {
                    let mut job = BackupJob::new(import_req.name, vec![], import_req.target);
                    job.enabled = false;
                    job.encryption_enabled = import_req.encryption_enabled;
                    job.cipher = import_req.cipher;
                    job.passphrase = import_req.passphrase;
                    if let Err(e) = state.db.upsert_job(&job) {
                        return IpcResponse::err(e.to_string());
                    }
                    // Rewrite cached snapshot job_id to link seamlessly with the newly imported job.
                    let mapped_snaps: Vec<_> = snaps
                        .into_iter()
                        .map(|mut s| {
                            s.job_id = job.id.clone();
                            s.job_name = job.name.clone();
                            s
                        })
                        .collect();
                    let count = mapped_snaps.len();
                    if let Err(e) = state.db.replace_cached_snapshots(&job.id, &mapped_snaps) {
                        return IpcResponse::err(e.to_string());
                    }
                    state.refresh_tray_jobs();
                    state.sync_cdp_watchers();
                    let _ = state.db.add_log(
                        "info",
                        Some(&job.id),
                        &format!(
                            "Disaster recovery import complete: '{}' ({count} snapshot(s) attached)",
                            job.name
                        ),
                    );
                    IpcResponse::success(serde_json::json!({
                        "job": job,
                        "snapshots_imported": count
                    }))
                }
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
        IpcRequest::SyncRepoSnapshots { job_id } => match state.db.get_job(&job_id) {
            Ok(job) => match list_repo_snapshots(&job).await {
                Ok(snaps) => {
                    let mapped: Vec<_> = snaps
                        .into_iter()
                        .map(|mut s| {
                            s.job_id = job.id.clone();
                            s
                        })
                        .collect();
                    let count = mapped.len();
                    if let Err(e) = state.db.replace_cached_snapshots(&job.id, &mapped) {
                        return IpcResponse::err(e.to_string());
                    }
                    IpcResponse::success(serde_json::json!({ "snapshots_synced": count }))
                }
                Err(e) => IpcResponse::err(e.to_string()),
            },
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
        IpcRequest::DryRunBackup { job_id } => match state.db.get_job(&job_id) {
            Ok(job) => {
                let cache = state.db.load_file_cache(&job.id).ok();
                match dry_run_backup(&job, cache.as_ref()).await {
                    Ok(report) => IpcResponse::success(report),
                    Err(e) => IpcResponse::err(e.to_string()),
                }
            }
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
        IpcRequest::ListSnapshots { job_id } => {
            match state.db.list_cached_snapshots(job_id.as_deref()) {
                Ok(snaps) => IpcResponse::success(snaps),
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
        IpcRequest::InspectSnapshot {
            job_id,
            snapshot_id,
        } => match state.db.get_job(&job_id) {
            Ok(job) => match load_snapshot(&job, &snapshot_id).await {
                Ok(snap) => IpcResponse::success(snap),
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::ListFileVersions { job_id, rel_path } => match state.db.get_job(&job_id) {
            Ok(job) => match list_file_versions(&job, &rel_path).await {
                Ok(versions) => IpcResponse::success(versions),
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::DeleteSnapshot {
            job_id,
            snapshot_id,
        } => match state.db.get_job(&job_id) {
            Ok(job) => match delete_snapshot(&job, &snapshot_id).await {
                Ok(()) => {
                    let _ = state.db.delete_cached_snapshot(&snapshot_id);
                    IpcResponse::success(true)
                }
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::DryRunRestore(req) => match state.db.get_job(&req.job_id) {
            Ok(job) => match dry_run_restore(&job, &req).await {
                Ok(report) => IpcResponse::success(report),
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::Restore(req) => match state.db.get_job(&req.job_id) {
            Ok(job) => match restore_snapshot(&job, &req).await {
                Ok(count) => {
                    let target_desc = if req.restore_to_original {
                        "original locations"
                    } else {
                        req.destination.as_str()
                    };
                    let _ = state.db.add_log(
                        "info",
                        Some(&job.id),
                        &format!("Restored {count} file(s) to {target_desc}"),
                    );
                    IpcResponse::success(serde_json::json!({ "restored_files": count }))
                }
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::VerifyJob {
            job_id,
            sample_percent,
        } => match state.db.get_job(&job_id) {
            Ok(job) => {
                let pct = sample_percent.unwrap_or(100);
                match verify_repository_sample(&job, pct).await {
                    Ok(report) => {
                        let _ = state.db.add_log(
                            if report.ok { "info" } else { "error" },
                            Some(&job.id),
                            &format!(
                                "Verify ({pct}%) finished: {} snapshots, {} chunks checked (ok={})",
                                report.snapshots_checked, report.chunks_checked, report.ok
                            ),
                        );
                        IpcResponse::success(report)
                    }
                    Err(e) => IpcResponse::err(e.to_string()),
                }
            }
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::PruneJob { job_id } => match state.db.get_job(&job_id) {
            Ok(job) => match prune_repository(&job).await {
                Ok(report) => {
                    if let Ok(snaps) = list_repo_snapshots(&job).await {
                        let mapped: Vec<_> = snaps
                            .into_iter()
                            .map(|mut s| {
                                s.job_id = job.id.clone();
                                s
                            })
                            .collect();
                        let _ = state.db.replace_cached_snapshots(&job.id, &mapped);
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
        IpcRequest::ListLogs { limit, job_id } => {
            match state.db.list_logs(limit, job_id.as_deref()) {
                Ok(logs) => IpcResponse::success(logs),
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
        IpcRequest::GetSettings => match state.db.get_settings() {
            Ok(s) => IpcResponse::success(s),
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::SaveSettings(settings) => {
            let prev_autostart = state.db.get_settings().ok().map(|s| s.autostart_daemon);
            match state.db.save_settings(&settings) {
                Ok(()) => {
                    if prev_autostart != Some(settings.autostart_daemon) {
                        if let Err(e) = autostart::apply_autostart(
                            settings.autostart_daemon,
                            settings.autostart_tray,
                        ) {
                            warn!(error = %e, "Failed to update OS autostart entries");
                        }
                    }
                    IpcResponse::success(settings)
                }
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
        IpcRequest::TestNotification { channel } => {
            let settings = state.db.get_settings().unwrap_or_default();
            match notify::send_test(&settings, &channel).await {
                Ok(msg) => IpcResponse::success(msg),
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
        IpcRequest::ExportSettings {
            include_secrets,
            include_jobs,
            include_settings,
            passphrase,
        } => match state
            .db
            .export_bundle(include_secrets, include_jobs, include_settings, passphrase.as_deref())
        {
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
                Ok(count) => {
                    state.refresh_tray_jobs();
                    state.sync_cdp_watchers();
                    IpcResponse::success(serde_json::json!({ "imported_jobs": count }))
                }
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(format!("Invalid base64 payload: {e}")),
        },
        IpcRequest::CheckUpdates => match updater::check_github_updates().await {
            Ok(info) => {
                *state.latest_update.lock().unwrap() = Some(info.clone());
                if info.update_available {
                    state.sync_idle_tray_state(false);
                    let _ = state
                        .events_tx
                        .send(DaemonEvent::UpdateAvailable(info.clone()));
                }
                IpcResponse::success(info)
            }
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::InstallUpdate => {
            let cached = state.latest_update.lock().unwrap().clone();
            let info = match cached {
                Some(i) if i.update_available => i,
                _ => match updater::check_github_updates().await {
                    Ok(fresh) => {
                        *state.latest_update.lock().unwrap() = Some(fresh.clone());
                        fresh
                    }
                    Err(e) => return IpcResponse::err(e.to_string()),
                },
            };
            if !info.update_available {
                return IpcResponse::success(serde_json::json!({
                    "message": format!("Already running the latest version (v{}).", info.current_version),
                    "started": false
                }));
            }
            match updater::install_update(
                &info,
                Arc::clone(&state.shutdown),
                state.events_tx.clone(),
            )
            .await
            {
                Ok(msg) => IpcResponse::success(serde_json::json!({
                    "message": msg,
                    "started": true
                })),
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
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
        IpcRequest::MountSnapshot {
            job_id,
            snapshot_id,
            mount_point,
        } => match state.db.get_job(&job_id) {
            Ok(job) => match state.mounts.prepare_staging_dir(&snapshot_id) {
                Ok(staging) => {
                    let req = haven_core::model::RestoreRequest {
                        job_id: job.id.clone(),
                        snapshot_id: snapshot_id.clone(),
                        paths: Vec::new(),
                        destination: staging.to_string_lossy().to_string(),
                        conflict: haven_core::model::ConflictStrategy::Overwrite,
                        restore_to_original: false,
                    };
                    match restore_snapshot(&job, &req).await {
                        Ok(_) => match state.mounts.register_mount(
                            snapshot_id.clone(),
                            job.id.clone(),
                            job.name.clone(),
                            staging,
                            mount_point.as_deref(),
                        ) {
                            Ok(info) => {
                                let _ = state.db.add_log(
                                    "info",
                                    Some(&job.id),
                                    &format!(
                                        "Mounted snapshot {} read-only at {}",
                                        &snapshot_id[..snapshot_id.len().min(8)],
                                        info.mount_point
                                    ),
                                );
                                IpcResponse::success(info)
                            }
                            Err(e) => IpcResponse::err(e.to_string()),
                        },
                        Err(e) => IpcResponse::err(e.to_string()),
                    }
                }
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::UnmountSnapshot { mount_point } => match state.mounts.unmount(&mount_point) {
            Ok(ok) => {
                let _ = state
                    .db
                    .add_log("info", None, &format!("Unmounted snapshot at {mount_point}"));
                IpcResponse::success(ok)
            }
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::ListMounts => IpcResponse::success(state.mounts.list()),
        IpcRequest::ListDisks => match tokio::task::spawn_blocking(haven_core::disks::get_disk_inventory).await {
            Ok(Ok(inv)) => IpcResponse::success(inv),
            Ok(Err(e)) => IpcResponse::err(e.to_string()),
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::CreateDiskImage(req) => {
            let src = req.source_device.clone();
            match tokio::task::spawn_blocking(move || haven_core::disks::create_disk_image(&req)).await {
                Ok(Ok(rep)) => {
                    let _ = state.db.add_log(
                        "info",
                        None,
                        &format!(
                            "Created bare-metal image {} from {} ({} bytes stored)",
                            rep.image_id, src, rep.stored_bytes
                        ),
                    );
                    IpcResponse::success(rep)
                }
                Ok(Err(e)) => IpcResponse::err(e.to_string()),
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
        IpcRequest::RestoreDiskImage(req) => {
            let dst = req.target_device.clone();
            match tokio::task::spawn_blocking(move || haven_core::disks::restore_disk_image(&req)).await {
                Ok(Ok(rep)) => {
                    let _ = state.db.add_log(
                        "info",
                        None,
                        &format!("Restored bare-metal image to {dst} (verified={})", rep.verified),
                    );
                    IpcResponse::success(rep)
                }
                Ok(Err(e)) => IpcResponse::err(e.to_string()),
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
        IpcRequest::CloneDisk(req) => {
            let src = req.source_device.clone();
            let dst = req.target_device.clone();
            match tokio::task::spawn_blocking(move || haven_core::disks::clone_disk(&req)).await {
                Ok(Ok(rep)) => {
                    let _ = state.db.add_log(
                        "info",
                        None,
                        &format!("Cloned {src} -> {dst} ({} bytes, verified={})", rep.bytes_copied, rep.verified),
                    );
                    IpcResponse::success(rep)
                }
                Ok(Err(e)) => IpcResponse::err(e.to_string()),
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
        IpcRequest::BuildRescueMedia(req) => {
            let jobs_ref = if req.include_current_config {
                state.db.list_jobs().ok().and_then(|jobs| {
                    let sanitized: Vec<serde_json::Value> = jobs
                        .into_iter()
                        .map(|j| {
                            serde_json::json!({
                                "id": j.id,
                                "name": j.name,
                                "sources": j.sources,
                                "backup_mode": j.backup_mode,
                                "encryption_enabled": j.encryption_enabled,
                            })
                        })
                        .collect();
                    serde_json::to_string_pretty(&sanitized).ok()
                })
            } else {
                None
            };
            match tokio::task::spawn_blocking(move || {
                haven_core::disks::build_rescue_media(&req, jobs_ref.as_deref())
            })
            .await
            {
                Ok(Ok(rep)) => {
                    let _ = state.db.add_log(
                        "info",
                        None,
                        &format!("Built Haven Rescue Media at {}", rep.output_path),
                    );
                    IpcResponse::success(rep)
                }
                Ok(Err(e)) => IpcResponse::err(e.to_string()),
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
        IpcRequest::Shutdown => {
            state.shutdown.notify_one();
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
    state.sync_cdp_watchers();
    info!(version = APP_VERSION, db = %db_path.display(), "Haven daemon (havend) starting");

    // Background scheduler loop (checks every 30s, ultra-low CPU)
    {
        let sched_state = Arc::clone(&state);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(30));
            loop {
                ticker.tick().await;
                let on_battery = scheduler::is_on_battery();
                let metered = scheduler::is_metered_connection();
                if let Ok(jobs) = sched_state.db.list_jobs() {
                    for job in jobs {
                        if on_battery && job.performance.pause_on_battery {
                            continue;
                        }
                        if metered && job.performance.pause_on_metered {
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

    // Spawn embedded dynamic native system tray (single background process in Task Manager)
    let no_tray = std::env::args().any(|a| a == "--no-tray");
    if !no_tray {
        let s_run = Arc::clone(&state);
        let s_pause = Arc::clone(&state);
        let s_resume = Arc::clone(&state);
        let s_upd = Arc::clone(&state);
        let rt_run = tokio::runtime::Handle::current();
        let rt_upd = tokio::runtime::Handle::current();
        tray::spawn_embedded_tray(
            Arc::clone(&state.tray_bridge),
            Arc::new(move |job_id| {
                let st = Arc::clone(&s_run);
                rt_run.spawn(async move {
                    let _ = st.spawn_backup(job_id);
                });
            }),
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
                rt_upd.spawn(async move {
                    if let Ok(info) = updater::check_github_updates().await {
                        *st.latest_update.lock().unwrap() = Some(info.clone());
                        if info.update_available {
                            st.sync_idle_tray_state(false);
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
                    if info.update_available {
                        upd_state.sync_idle_tray_state(false);
                        if settings.notify_on_update {
                            notify::send_desktop(
                                "Haven Update Available",
                                &format!(
                                    "Version v{} is available (current: v{}).",
                                    info.latest_version, info.current_version
                                ),
                            );
                        }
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
                            let (read_half, mut write_half) = tokio::io::split(stream);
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

    state.cdp_watchers.lock().unwrap().clear();
    state.mounts.unmount_all();
    cleanup_stale_socket();
    std::process::exit(0);
}
