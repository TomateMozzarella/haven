use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::crypto::{decrypt_with_passphrase, encrypt_with_passphrase};
use crate::error::{HavenError, Result};
use crate::model::{
    AppSettings, BackupJob, CachedFileEntry, DailyMetricPoint, DashboardStats, FileEntry, LogEntry,
    RunRecord, RunStatus, SettingsExportBundle, Snapshot, SnapshotSummary,
};
use crate::secrets;

/// Thread-safe SQLite store for jobs, run history, snapshot cache, file fast-skip cache, logs, and settings.
pub struct HavenDb {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl HavenDb {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS jobs (
                id TEXT PRIMARY KEY,
                json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS runs (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL,
                job_name TEXT NOT NULL,
                action TEXT NOT NULL,
                status TEXT NOT NULL,
                started_at TEXT NOT NULL,
                finished_at TEXT,
                duration_ms INTEGER NOT NULL,
                files_processed INTEGER NOT NULL,
                bytes_original INTEGER NOT NULL,
                bytes_stored INTEGER NOT NULL,
                throughput_bps INTEGER NOT NULL,
                snapshot_id TEXT,
                message TEXT
            );

            CREATE TABLE IF NOT EXISTS snapshots (
                id TEXT NOT NULL,
                job_id TEXT NOT NULL,
                created_at TEXT NOT NULL,
                total_files INTEGER NOT NULL,
                total_bytes INTEGER NOT NULL,
                stored_bytes INTEGER NOT NULL,
                summary_json TEXT NOT NULL,
                PRIMARY KEY (job_id, id)
            );

            CREATE TABLE IF NOT EXISTS file_cache (
                job_id TEXT NOT NULL,
                rel_path TEXT NOT NULL,
                modified_unix INTEGER NOT NULL,
                modified_nsec INTEGER NOT NULL DEFAULT 0,
                inode INTEGER,
                ctime_unix INTEGER,
                ctime_nsec INTEGER NOT NULL DEFAULT 0,
                source_root TEXT,
                size INTEGER NOT NULL,
                file_hash TEXT NOT NULL,
                chunks_json TEXT NOT NULL,
                PRIMARY KEY (job_id, rel_path)
            );

            CREATE TABLE IF NOT EXISTS logs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                timestamp TEXT NOT NULL,
                level TEXT NOT NULL,
                job_id TEXT,
                message TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS kv_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )?;

        // S09: Inspect existing columns via PRAGMA before running ALTER TABLE so genuine migration
        // errors are propagated instead of silently ignored.
        let existing_fc_cols: std::collections::HashSet<String> = conn
            .prepare("PRAGMA table_info(file_cache)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<std::result::Result<_, _>>()?;
        for (col, ddl) in [
            (
                "modified_nsec",
                "ALTER TABLE file_cache ADD COLUMN modified_nsec INTEGER NOT NULL DEFAULT 0",
            ),
            ("inode", "ALTER TABLE file_cache ADD COLUMN inode INTEGER"),
            (
                "ctime_unix",
                "ALTER TABLE file_cache ADD COLUMN ctime_unix INTEGER",
            ),
            (
                "ctime_nsec",
                "ALTER TABLE file_cache ADD COLUMN ctime_nsec INTEGER NOT NULL DEFAULT 0",
            ),
            (
                "source_root",
                "ALTER TABLE file_cache ADD COLUMN source_root TEXT",
            ),
        ] {
            if !existing_fc_cols.contains(col) {
                conn.execute(ddl, [])?;
            }
        }

        // Migrate legacy single-PK `snapshots (id PRIMARY KEY)` table to composite PK `(job_id, id)` (H05, S09).
        let snap_pk_count = conn
            .prepare("PRAGMA table_info(snapshots)")?
            .query_map([], |r| Ok((r.get::<_, String>(1)?, r.get::<_, i64>(5)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|(_, pk)| *pk > 0)
            .count();
        if snap_pk_count < 2 {
            conn.execute_batch(
                "
                BEGIN;
                CREATE TABLE IF NOT EXISTS snapshots_v2 (
                    id TEXT NOT NULL,
                    job_id TEXT NOT NULL,
                    created_at TEXT NOT NULL,
                    total_files INTEGER NOT NULL,
                    total_bytes INTEGER NOT NULL,
                    stored_bytes INTEGER NOT NULL,
                    summary_json TEXT NOT NULL,
                    PRIMARY KEY (job_id, id)
                );
                INSERT OR IGNORE INTO snapshots_v2 (id, job_id, created_at, total_files, total_bytes, stored_bytes, summary_json)
                    SELECT id, job_id, created_at, total_files, total_bytes, stored_bytes, summary_json FROM snapshots;
                DROP TABLE snapshots;
                ALTER TABLE snapshots_v2 RENAME TO snapshots;
                COMMIT;
                ",
            )?;
        }

        Ok(Self {
            conn: Mutex::new(conn),
            path,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn upsert_job(&self, job: &BackupJob) -> Result<()> {
        let sealed = secrets::seal_job(job)?;
        let json = serde_json::to_string(&sealed)?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO jobs (id, json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
            params![sealed.id, json, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    /// Atomically update ONLY run state fields on an existing job so concurrent edits or
    /// deletions made while a backup was running are never overwritten or resurrected (H34, H36, R04).
    /// Only a full `RunStatus::Success` advances `last_success_at` and `last_scheduled_run_at`.
    pub fn update_job_run_state(
        &self,
        job_id: &str,
        attempt_at: DateTime<Utc>,
        status: RunStatus,
        is_scheduled: bool,
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        let row: rusqlite::Result<String> =
            tx.query_row("SELECT json FROM jobs WHERE id = ?1", params![job_id], |r| {
                r.get(0)
            });
        let Ok(json) = row else {
            return Ok(false);
        };
        let mut job: BackupJob = serde_json::from_str(&json)?;
        job.last_run_at = Some(attempt_at);
        job.last_status = Some(status);
        if status == RunStatus::Success {
            job.last_success_at = Some(attempt_at);
            if is_scheduled {
                job.last_scheduled_run_at = Some(attempt_at);
            }
        }
        let updated = serde_json::to_string(&job)?;
        tx.execute(
            "UPDATE jobs SET json = ?1, updated_at = ?2 WHERE id = ?3",
            params![updated, Utc::now().to_rfc3339(), job_id],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn list_jobs(&self) -> Result<Vec<BackupJob>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT json FROM jobs ORDER BY updated_at DESC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut jobs = Vec::new();
        for row in rows {
            let json = row?;
            let job: BackupJob = serde_json::from_str(&json)?;
            jobs.push(secrets::unseal_job(&job)?);
        }
        Ok(jobs)
    }

    /// Resiliently load all valid jobs while reporting any corrupt/unreadable job rows without
    /// aborting healthy jobs (used by scheduler and daemon startup, S09).
    pub fn list_jobs_resilient(&self) -> Result<(Vec<BackupJob>, Vec<String>)> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id, json FROM jobs ORDER BY updated_at DESC")?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
        let mut jobs = Vec::new();
        let mut errors = Vec::new();
        for row in rows {
            let (id, json) = row?;
            match serde_json::from_str::<BackupJob>(&json) {
                Ok(job) => match secrets::unseal_job(&job) {
                    Ok(unsealed) => jobs.push(unsealed),
                    Err(e) => errors.push(format!("job '{id}' unseal failed: {e}")),
                },
                Err(e) => errors.push(format!("job '{id}' JSON parse failed: {e}")),
            }
        }
        Ok((jobs, errors))
    }

    pub fn get_job(&self, id: &str) -> Result<BackupJob> {
        let conn = self.conn.lock().unwrap();
        let json: String = conn
            .query_row("SELECT json FROM jobs WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .map_err(|_| HavenError::JobNotFound(id.to_string()))?;
        let job: BackupJob = serde_json::from_str(&json)?;
        secrets::unseal_job(&job)
    }

    pub fn delete_job(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM jobs WHERE id = ?1", params![id])?;
        conn.execute("DELETE FROM snapshots WHERE job_id = ?1", params![id])?;
        conn.execute("DELETE FROM file_cache WHERE job_id = ?1", params![id])?;
        Ok(())
    }

    pub fn record_run(&self, run: &RunRecord) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let status = serde_json::to_string(&run.status)?;
        conn.execute(
            "INSERT OR REPLACE INTO runs
             (id, job_id, job_name, action, status, started_at, finished_at, duration_ms,
              files_processed, bytes_original, bytes_stored, throughput_bps, snapshot_id, message)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            params![
                run.id,
                run.job_id,
                run.job_name,
                run.action,
                status,
                run.started_at.to_rfc3339(),
                run.finished_at.map(|t| t.to_rfc3339()),
                run.duration_ms as i64,
                run.files_processed as i64,
                run.bytes_original as i64,
                run.bytes_stored as i64,
                run.throughput_bps as i64,
                run.snapshot_id,
                run.message,
            ],
        )?;
        Ok(())
    }

    pub fn list_runs(&self, limit: usize) -> Result<Vec<RunRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, job_id, job_name, action, status, started_at, finished_at, duration_ms,
                    files_processed, bytes_original, bytes_stored, throughput_bps, snapshot_id, message
             FROM runs ORDER BY started_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            let status_s: String = r.get(4)?;
            let started_s: String = r.get(5)?;
            let finished_s: Option<String> = r.get(6)?;
            Ok(RunRecord {
                id: r.get(0)?,
                job_id: r.get(1)?,
                job_name: r.get(2)?,
                action: r.get(3)?,
                status: serde_json::from_str(&status_s).unwrap_or(RunStatus::Failed),
                started_at: DateTime::parse_from_rfc3339(&started_s)
                    .map(|d| d.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now()),
                finished_at: finished_s.and_then(|s| {
                    DateTime::parse_from_rfc3339(&s)
                        .ok()
                        .map(|d| d.with_timezone(&Utc))
                }),
                duration_ms: r.get::<_, i64>(7)? as u64,
                files_processed: r.get::<_, i64>(8)? as u64,
                bytes_original: r.get::<_, i64>(9)? as u64,
                bytes_stored: r.get::<_, i64>(10)? as u64,
                throughput_bps: r.get::<_, i64>(11)? as u64,
                snapshot_id: r.get(12)?,
                message: r.get(13)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn cache_snapshot(&self, snap: &Snapshot) -> Result<()> {
        let summary = SnapshotSummary::from(snap);
        let json = serde_json::to_string(&summary)?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO snapshots
             (id, job_id, created_at, total_files, total_bytes, stored_bytes, summary_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                snap.id,
                snap.job_id,
                snap.created_at.to_rfc3339(),
                snap.total_files as i64,
                snap.total_bytes as i64,
                snap.stored_bytes as i64,
                json
            ],
        )?;
        Ok(())
    }

    pub fn delete_cached_snapshot(&self, job_id: &str, snapshot_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM snapshots WHERE job_id = ?1 AND id = ?2",
            params![job_id, snapshot_id],
        )?;
        Ok(())
    }

    pub fn list_cached_snapshots(&self, job_id: Option<&str>) -> Result<Vec<SnapshotSummary>> {
        let conn = self.conn.lock().unwrap();
        let mut out = Vec::new();
        if let Some(jid) = job_id {
            let mut stmt = conn.prepare(
                "SELECT summary_json FROM snapshots WHERE job_id = ?1 ORDER BY created_at DESC",
            )?;
            let rows = stmt.query_map(params![jid], |r| r.get::<_, String>(0))?;
            for row in rows {
                if let Ok(s) = serde_json::from_str::<SnapshotSummary>(&row?) {
                    out.push(s);
                }
            }
        } else {
            let mut stmt =
                conn.prepare("SELECT summary_json FROM snapshots ORDER BY created_at DESC")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            for row in rows {
                if let Ok(s) = serde_json::from_str::<SnapshotSummary>(&row?) {
                    out.push(s);
                }
            }
        }
        Ok(out)
    }

    pub fn replace_cached_snapshots(&self, job_id: &str, snaps: &[Snapshot]) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        tx.execute("DELETE FROM snapshots WHERE job_id = ?1", params![job_id])?;
        for snap in snaps {
            let summary = SnapshotSummary::from(snap);
            let json = serde_json::to_string(&summary)?;
            tx.execute(
                "INSERT OR REPLACE INTO snapshots
                 (id, job_id, created_at, total_files, total_bytes, stored_bytes, summary_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    snap.id,
                    snap.job_id,
                    snap.created_at.to_rfc3339(),
                    snap.total_files as i64,
                    snap.total_bytes as i64,
                    snap.stored_bytes as i64,
                    json
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_file_cache(&self, job_id: &str) -> Result<HashMap<String, CachedFileEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT rel_path, modified_unix, modified_nsec, inode, ctime_unix, ctime_nsec, source_root, size, file_hash, chunks_json
             FROM file_cache WHERE job_id = ?1",
        )?;
        let rows = stmt.query_map(params![job_id], |r| {
            let rel_path: String = r.get(0)?;
            let modified_unix: i64 = r.get(1)?;
            let modified_nsec: i64 = r.get::<_, Option<i64>>(2)?.unwrap_or(0);
            let inode: Option<i64> = r.get(3)?;
            let ctime_unix: Option<i64> = r.get(4)?;
            let ctime_nsec: i64 = r.get::<_, Option<i64>>(5)?.unwrap_or(0);
            let source_root: Option<String> = r.get(6)?;
            let size: i64 = r.get(7)?;
            let file_hash: String = r.get(8)?;
            let chunks_json: String = r.get(9)?;
            Ok((
                rel_path,
                modified_unix,
                modified_nsec,
                inode,
                ctime_unix,
                ctime_nsec,
                source_root,
                size,
                file_hash,
                chunks_json,
            ))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (
                rel_path,
                modified_unix,
                modified_nsec,
                inode,
                ctime_unix,
                ctime_nsec,
                source_root,
                size,
                file_hash,
                chunks_json,
            ) = row?;
            if let Ok(chunks) = serde_json::from_str::<Vec<String>>(&chunks_json) {
                out.insert(
                    rel_path.clone(),
                    CachedFileEntry {
                        rel_path,
                        modified_unix,
                        modified_nsec: modified_nsec.max(0) as u32,
                        inode: inode.map(|v| v as u64),
                        ctime_unix,
                        ctime_nsec: ctime_nsec.max(0) as u32,
                        source_root,
                        size: size.max(0) as u64,
                        file_hash,
                        chunks,
                    },
                );
            }
        }
        Ok(out)
    }

    pub fn save_file_cache(&self, job_id: &str, entries: &[FileEntry]) -> Result<()> {
        self.save_file_cache_with_roots(job_id, entries, &HashMap::new())
    }

    pub fn save_file_cache_with_roots(
        &self,
        job_id: &str,
        entries: &[FileEntry],
        source_roots: &HashMap<String, String>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        tx.execute("DELETE FROM file_cache WHERE job_id = ?1", params![job_id])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO file_cache
                 (job_id, rel_path, modified_unix, modified_nsec, inode, ctime_unix, ctime_nsec, source_root, size, file_hash, chunks_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?;
            for e in entries {
                if e.is_dir {
                    continue;
                }
                if let Some(ref hash) = e.file_hash {
                    let root_label = e
                        .path
                        .split_once('/')
                        .map(|(r, _)| r)
                        .unwrap_or(e.path.as_str());
                    // R16: Store normalized canonical source root so dry-run & backup match consistently across platforms.
                    let source_root = source_roots
                        .get(root_label)
                        .map(|r| crate::engine::normalize_source_root(Path::new(r)));
                    let chunks_json = serde_json::to_string(&e.chunks)?;
                    stmt.execute(params![
                        job_id,
                        e.path,
                        e.modified_unix,
                        i64::from(e.modified_nsec),
                        e.inode.map(|v| v as i64),
                        e.ctime_unix,
                        i64::from(e.ctime_nsec),
                        source_root.as_deref(),
                        e.size as i64,
                        hash,
                        chunks_json
                    ])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn clear_file_cache(&self, job_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM file_cache WHERE job_id = ?1", params![job_id])?;
        Ok(())
    }

    pub fn add_log(&self, level: &str, job_id: Option<&str>, message: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO logs (timestamp, level, job_id, message) VALUES (?1, ?2, ?3, ?4)",
            params![Utc::now().to_rfc3339(), level, job_id, message],
        )?;
        Ok(())
    }

    pub fn list_logs(&self, limit: usize, job_id: Option<&str>) -> Result<Vec<LogEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut out = Vec::new();
        if let Some(jid) = job_id {
            let mut stmt = conn.prepare(
                "SELECT id, timestamp, level, job_id, message FROM logs
                 WHERE job_id = ?1 ORDER BY id DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![jid, limit as i64], map_log)?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, timestamp, level, job_id, message FROM logs ORDER BY id DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit as i64], map_log)?;
            for r in rows {
                out.push(r?);
            }
        }
        Ok(out)
    }

    pub fn get_settings(&self) -> Result<AppSettings> {
        let conn = self.conn.lock().unwrap();
        let res: rusqlite::Result<String> = conn.query_row(
            "SELECT value FROM kv_settings WHERE key = 'app_settings'",
            [],
            |r| r.get(0),
        );
        match res {
            Ok(json) => {
                let s: AppSettings = serde_json::from_str(&json)?;
                secrets::unseal_settings(&s)
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(AppSettings::default()),
            Err(e) => Err(HavenError::Database(e)),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let sealed = secrets::seal_settings(settings)?;
        let json = serde_json::to_string(&sealed)?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO kv_settings (key, value) VALUES ('app_settings', ?1)",
            params![json],
        )?;
        Ok(())
    }

    pub fn compute_stats(&self) -> Result<DashboardStats> {
        let jobs = self.list_jobs()?;
        let snapshots = self.list_cached_snapshots(None)?;
        let runs = self.list_runs(50)?;

        let mut total_original: u64 = 0;
        let mut total_stored: u64 = 0;
        let mut storage_by_job: HashMap<String, (u64, u64)> = HashMap::new();

        for s in &snapshots {
            total_original = total_original.saturating_add(s.total_bytes);
            total_stored = total_stored.saturating_add(s.stored_bytes);
            let entry = storage_by_job.entry(s.job_name.clone()).or_insert((0, 0));
            entry.0 = entry.0.saturating_add(s.total_bytes);
            entry.1 = entry.1.saturating_add(s.stored_bytes);
        }

        let savings = total_original.saturating_sub(total_stored);
        let savings_pct = if total_original > 0 {
            (savings as f64 / total_original as f64 * 100.0) as f32
        } else {
            0.0
        };

        let total_runs = runs.len();
        let failed_runs = runs
            .iter()
            .filter(|r| r.status == RunStatus::Failed)
            .count();
        let ok_runs = runs
            .iter()
            .filter(|r| r.status == RunStatus::Success || r.status == RunStatus::Warning)
            .count();
        let success_rate = if total_runs > 0 {
            (ok_runs as f32 / total_runs as f32) * 100.0
        } else {
            100.0
        };

        let throughput_samples: Vec<u64> = runs
            .iter()
            .filter(|r| r.throughput_bps > 0)
            .map(|r| r.throughput_bps)
            .collect();
        let avg_throughput = if throughput_samples.is_empty() {
            0
        } else {
            throughput_samples.iter().sum::<u64>() / throughput_samples.len() as u64
        };

        // Build 30-day time-series buckets (oldest -> newest)
        #[derive(Default)]
        struct DayBucket {
            orig: u64,
            stored: u64,
            tp_sum: u64,
            tp_cnt: u64,
            dur_sum: u64,
            ok_cnt: u32,
            fail_cnt: u32,
        }
        let today = Utc::now().date_naive();
        let mut day_buckets: HashMap<String, DayBucket> = HashMap::new();
        for s in &snapshots {
            let d = s.created_at.date_naive().format("%Y-%m-%d").to_string();
            let b = day_buckets.entry(d).or_default();
            b.orig = b.orig.saturating_add(s.total_bytes);
            b.stored = b.stored.saturating_add(s.stored_bytes);
        }
        for r in &runs {
            let d = r.started_at.date_naive().format("%Y-%m-%d").to_string();
            let b = day_buckets.entry(d).or_default();
            if r.throughput_bps > 0 {
                b.tp_sum = b.tp_sum.saturating_add(r.throughput_bps);
                b.tp_cnt = b.tp_cnt.saturating_add(1);
            }
            b.dur_sum = b.dur_sum.saturating_add(r.duration_ms);
            if r.status == RunStatus::Failed {
                b.fail_cnt = b.fail_cnt.saturating_add(1);
            } else if r.status == RunStatus::Success || r.status == RunStatus::Warning {
                b.ok_cnt = b.ok_cnt.saturating_add(1);
            }
        }

        let mut daily_series = Vec::with_capacity(30);
        for offset in (0..30).rev() {
            let date = (today - chrono::Duration::days(offset))
                .format("%Y-%m-%d")
                .to_string();
            let b = day_buckets.remove(&date).unwrap_or_default();
            let total_day_runs = u64::from(b.ok_cnt + b.fail_cnt);
            let avg_tp = b.tp_sum.checked_div(b.tp_cnt).unwrap_or(0);
            let avg_dur = b.dur_sum.checked_div(total_day_runs).unwrap_or(0);
            let dedup_pct = if b.orig > 0 {
                (b.orig.saturating_sub(b.stored) as f64 / b.orig as f64 * 100.0) as f32
            } else {
                0.0
            };
            daily_series.push(DailyMetricPoint {
                date,
                original_bytes: b.orig,
                stored_bytes: b.stored,
                avg_throughput_bps: avg_tp,
                avg_duration_ms: avg_dur,
                dedup_ratio_pct: dedup_pct,
                runs_ok: b.ok_cnt,
                runs_failed: b.fail_cnt,
            });
        }

        Ok(DashboardStats {
            total_jobs: jobs.len(),
            active_jobs: jobs.iter().filter(|j| j.enabled).count(),
            total_snapshots: snapshots.len(),
            total_original_bytes: total_original,
            total_stored_bytes: total_stored,
            dedup_savings_bytes: savings,
            dedup_savings_percent: savings_pct,
            success_rate_percent: success_rate,
            total_runs,
            failed_runs,
            avg_throughput_bps: avg_throughput,
            recent_runs: runs.into_iter().take(20).collect(),
            storage_by_job,
            daily_series,
        })
    }

    /// Export settings and jobs either as readable JSON (all secrets stripped) or encrypted bundle.
    pub fn export_bundle(
        &self,
        include_secrets: bool,
        include_jobs: bool,
        include_settings: bool,
        passphrase: Option<&str>,
    ) -> Result<Vec<u8>> {
        let non_empty_pass = passphrase.map(str::trim).filter(|p| !p.is_empty());
        if include_secrets && non_empty_pass.is_none() {
            return Err(HavenError::InvalidConfig(
                "Exporting secrets requires a non-empty encryption passphrase".into(),
            ));
        }

        let mut settings = if include_settings {
            self.get_settings()?
        } else {
            AppSettings::default()
        };
        let mut jobs = if include_jobs {
            self.list_jobs()?
        } else {
            Vec::new()
        };
        if !include_secrets {
            settings.smtp.password = None;
            settings.gotify_token = None;
            settings.webhook_url = None;
            for j in &mut jobs {
                j.passphrase = None;
                strip_target_secrets(&mut j.target);
                if let Some(ref mut rep) = j.replication_target {
                    strip_target_secrets(rep);
                }
            }
        }
        let bundle = SettingsExportBundle {
            format_version: 1,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            exported_at: Utc::now(),
            includes_secrets: include_secrets,
            includes_settings: include_settings,
            settings,
            jobs,
        };
        let raw = serde_json::to_vec_pretty(&bundle)?;
        if let Some(pass) = non_empty_pass {
            encrypt_with_passphrase(pass, &raw)
        } else {
            Ok(raw)
        }
    }

    /// Strictly validate and transactionally import a settings/jobs bundle.
    /// Imported jobs are quarantined (`enabled = false`, shell hooks cleared) until explicitly reviewed & enabled (H32).
    pub fn import_bundle(&self, data: &[u8], passphrase: Option<&str>) -> Result<usize> {
        let raw = if let Some(pass) = passphrase.filter(|p| !p.is_empty()) {
            decrypt_with_passphrase(pass, data)?
        } else {
            data.to_vec()
        };
        let bundle: SettingsExportBundle = serde_json::from_slice(&raw)?;
        if bundle.format_version != 1 {
            return Err(HavenError::InvalidConfig(format!(
                "Unsupported export bundle format version {}",
                bundle.format_version
            )));
        }

        // Pre-validate every job before opening the write transaction.
        let mut prepared_jobs: Vec<BackupJob> = Vec::with_capacity(bundle.jobs.len());
        let mut hooks_cleared = 0usize;
        for job in &bundle.jobs {
            if job.id.trim().is_empty() || job.name.trim().is_empty() {
                return Err(HavenError::InvalidConfig(
                    "Imported backup job has empty id or name".into(),
                ));
            }
            crate::engine::validate_target_source_overlap(job)?;
            let mut sanitized = job.clone();
            sanitized.enabled = false;
            if sanitized
                .hooks
                .pre_backup_cmd
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            {
                sanitized.hooks.pre_backup_cmd = None;
                hooks_cleared += 1;
            }
            if sanitized
                .hooks
                .post_backup_cmd
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            {
                sanitized.hooks.post_backup_cmd = None;
                hooks_cleared += 1;
            }
            let sealed = secrets::seal_job(&sanitized)?;
            prepared_jobs.push(sealed);
        }

        let sealed_settings = if bundle.includes_settings {
            Some(secrets::seal_settings(&bundle.settings)?)
        } else {
            None
        };

        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        if let Some(ref s) = sealed_settings {
            let json = serde_json::to_string(s)?;
            tx.execute(
                "INSERT OR REPLACE INTO kv_settings (key, value) VALUES ('app_settings', ?1)",
                params![json],
            )?;
        }
        let now = Utc::now().to_rfc3339();
        let mut renamed_collisions = 0usize;
        for sealed in &prepared_jobs {
            let mut to_insert = sealed.clone();
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM jobs WHERE id = ?1)",
                    params![to_insert.id],
                    |r| r.get::<_, i64>(0),
                )
                .map(|v| v != 0)?;
            // S13: Never silently overwrite an existing active job on ID collision; import as a new quarantined copy.
            if exists {
                to_insert.id = uuid::Uuid::new_v4().to_string();
                to_insert.name = format!("{} (Imported)", to_insert.name);
                renamed_collisions += 1;
            }
            let json = serde_json::to_string(&to_insert)?;
            tx.execute(
                "INSERT INTO jobs (id, json, updated_at) VALUES (?1, ?2, ?3)",
                params![to_insert.id, json, now],
            )?;
        }
        let count = prepared_jobs.len();
        let mut log_msg = if hooks_cleared > 0 {
            format!("Imported settings and {count} job(s) (quarantined disabled; {hooks_cleared} shell hook(s) cleared for safety)")
        } else {
            format!("Imported settings and {count} job(s) (quarantined disabled for review)")
        };
        if renamed_collisions > 0 {
            log_msg.push_str(&format!(
                "; {renamed_collisions} colliding job ID(s) imported as new copies to protect existing jobs"
            ));
        }
        tx.execute(
            "INSERT INTO logs (timestamp, level, job_id, message) VALUES (?1, ?2, ?3, ?4)",
            params![now, if hooks_cleared > 0 || renamed_collisions > 0 { "warn" } else { "info" }, Option::<String>::None, log_msg],
        )?;
        tx.commit()?;
        Ok(count)
    }
}

fn strip_target_secrets(target: &mut crate::model::StorageTarget) {
    match target {
        crate::model::StorageTarget::Smb { password, .. }
        | crate::model::StorageTarget::Sftp { password, .. }
        | crate::model::StorageTarget::WebDav { password, .. } => *password = None,
        crate::model::StorageTarget::S3 {
            secret_access_key, ..
        } => *secret_access_key = String::new(),
        crate::model::StorageTarget::AzureBlob {
            sas_token,
            shared_key,
            ..
        } => {
            *sas_token = None;
            *shared_key = None;
        }
        crate::model::StorageTarget::Local { .. }
        | crate::model::StorageTarget::Rclone { .. } => {}
    }
}

fn map_log(r: &rusqlite::Row<'_>) -> rusqlite::Result<LogEntry> {
    let ts: String = r.get(1)?;
    Ok(LogEntry {
        id: r.get(0)?,
        timestamp: DateTime::parse_from_rfc3339(&ts)
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now()),
        level: r.get(2)?,
        job_id: r.get(3)?,
        message: r.get(4)?,
    })
}
