use chrono::{Datelike, Utc};
use rand::seq::SliceRandom;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::fs;
use tokio::io::AsyncWriteExt;
use tracing::{info, warn};
use uuid::Uuid;
use walkdir::WalkDir;

use crate::chunker::{
    compress_chunk, decompress_chunk, is_likely_incompressible, StreamingFileChunker,
};
use crate::crypto::{MasterKey, RepoKeyHeader};
use crate::error::{HavenError, Result};
use crate::filter::PathFilter;
use crate::model::{
    BackupJob, BackupMode, BackupProgress, CachedFileEntry, ConflictStrategy, DryRunBackupReport,
    DryRunRestoreReport, ExcludedFileSample, FileEntry, FileVersionEntry, ImportRepositoryRequest,
    PruneReport, RestoreRequest, RetentionPolicy, Snapshot, SnapshotSummary, StorageTarget,
    SymlinkPolicy, VerifyReport,
};
use crate::pack::{pack_data_key, pack_index_key, ChunkStore, PackWriter};
use crate::storage::{create_backend, StorageBackend};
use crate::vss::VssGuard;

const REPO_HEADER_KEY: &str = "repo.json";
const REPO_POLICY_KEY: &str = "repo_policy.json";
const LOCK_ACQUIRE_KEY: &str = "locks/_acquire.lock";
const LOCK_LEASE_STALE_SECS: i64 = 10 * 60;
const LOCK_RENEW_INTERVAL_SECS: u64 = 60;
const ACQUIRE_LOCK_STALE_SECS: i64 = 60;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct RepoPolicy {
    #[serde(default)]
    append_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RepoLockInfo {
    kind: String,
    owner: String,
    created_at: chrono::DateTime<Utc>,
    #[serde(default)]
    updated_at: Option<chrono::DateTime<Utc>>,
}

impl RepoLockInfo {
    fn last_heartbeat(&self) -> chrono::DateTime<Utc> {
        self.updated_at.unwrap_or(self.created_at)
    }
}

/// Strictly read-only check that no active exclusive lock is held on the repository (S01).
/// Never writes or creates any file/directory on the backend.
async fn ensure_no_exclusive_lock_read_only(backend: &dyn StorageBackend) -> Result<()> {
    let now = Utc::now();
    let existing = backend.list("locks").await?;
    for lock_key in existing {
        if !lock_key.ends_with(".lock") || lock_key == LOCK_ACQUIRE_KEY {
            continue;
        }
        let raw = backend.get(&lock_key).await.map_err(|e| {
            HavenError::RepositoryError(format!(
                "Cannot read active repository lock '{lock_key}': {e}"
            ))
        })?;
        let info: RepoLockInfo = serde_json::from_slice(&raw).map_err(|e| {
            HavenError::RepositoryError(format!(
                "Unreadable/corrupt repository lock '{lock_key}' (refusing to ignore): {e}"
            ))
        })?;
        let age_secs = now.signed_duration_since(info.last_heartbeat()).num_seconds();
        if age_secs > LOCK_LEASE_STALE_SECS {
            continue;
        }
        if info.kind == "exclusive" {
            return Err(HavenError::RepositoryError(format!(
                "Repository is currently locked by an exclusive operation (lock: {lock_key})"
            )));
        }
    }
    Ok(())
}

/// Atomic cross-process repository lock guard with renewable lease heartbeat and explicit release (S01, K01).
struct RepoLockGuard {
    backend: Arc<dyn StorageBackend>,
    key: String,
    released: Arc<AtomicBool>,
    lease_lost: Arc<AtomicBool>,
    heartbeat: Option<tokio::task::JoinHandle<()>>,
}

impl RepoLockGuard {
    fn check_lease(&self) -> Result<()> {
        if self.lease_lost.load(Ordering::SeqCst) {
            return Err(HavenError::RepositoryError(format!(
                "Repository lock lease '{}' was lost during operation; aborting to prevent concurrent corruption",
                self.key
            )));
        }
        Ok(())
    }

    async fn acquire(backend: Arc<dyn StorageBackend>, exclusive: bool) -> Result<Self> {
        let acquire_payload = serde_json::to_vec(&RepoLockInfo {
            kind: "acquire".into(),
            owner: format!("pid-{}", std::process::id()),
            created_at: Utc::now(),
            updated_at: Some(Utc::now()),
        })?;
        let mut acquired_gate = false;
        for attempt in 0..40 {
            if backend.put_if_absent(LOCK_ACQUIRE_KEY, acquire_payload.clone()).await? {
                acquired_gate = true;
                break;
            }
            if let Ok(raw) = backend.get(LOCK_ACQUIRE_KEY).await {
                if let Ok(info) = serde_json::from_slice::<RepoLockInfo>(&raw) {
                    if Utc::now()
                        .signed_duration_since(info.last_heartbeat())
                        .num_seconds()
                        > ACQUIRE_LOCK_STALE_SECS
                    {
                        let _ = backend.delete(LOCK_ACQUIRE_KEY).await;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(25 + (attempt % 5) * 15)).await;
        }
        if !acquired_gate {
            return Err(HavenError::RepositoryError(
                "Timed out waiting for atomic repository lock gate".into(),
            ));
        }

        let result: Result<(String, RepoLockInfo)> = async {
            let now = Utc::now();
            let existing = backend.list("locks").await?;
            for lock_key in existing {
                if !lock_key.ends_with(".lock") || lock_key == LOCK_ACQUIRE_KEY {
                    continue;
                }
                let raw = backend.get(&lock_key).await.map_err(|e| {
                    HavenError::RepositoryError(format!(
                        "Cannot inspect repository lock '{lock_key}': {e}"
                    ))
                })?;
                let info: RepoLockInfo = serde_json::from_slice(&raw).map_err(|e| {
                    HavenError::RepositoryError(format!(
                        "Corrupt repository lock '{lock_key}' (fail-closed): {e}"
                    ))
                })?;
                let age_secs = now.signed_duration_since(info.last_heartbeat()).num_seconds();
                if age_secs > LOCK_LEASE_STALE_SECS {
                    let _ = backend.delete(&lock_key).await;
                    continue;
                }
                if exclusive || info.kind == "exclusive" {
                    return Err(HavenError::RepositoryError(format!(
                        "Repository is currently locked by another {} operation (lock: {lock_key})",
                        info.kind
                    )));
                }
            }
            let kind = if exclusive { "exclusive" } else { "writer" };
            let key = format!("locks/{kind}-{}.lock", Uuid::new_v4().simple());
            let info = RepoLockInfo {
                kind: kind.to_string(),
                owner: format!("pid-{}", std::process::id()),
                created_at: now,
                updated_at: Some(now),
            };
            let created = backend.put_if_absent(&key, serde_json::to_vec(&info)?).await?;
            if !created {
                return Err(HavenError::RepositoryError(format!(
                    "Lock file collision for '{key}'"
                )));
            }
            Ok((key, info))
        }
        .await;

        let _ = backend.delete(LOCK_ACQUIRE_KEY).await;
        let (key, info) = result?;

        let released = Arc::new(AtomicBool::new(false));
        let lease_lost = Arc::new(AtomicBool::new(false));
        let hb_backend = Arc::clone(&backend);
        let hb_key = key.clone();
        let hb_released = Arc::clone(&released);
        let hb_lease_lost = Arc::clone(&lease_lost);
        let heartbeat = tokio::spawn(async move {
            let mut info = info;
            let mut interval = tokio::time::interval(Duration::from_secs(LOCK_RENEW_INTERVAL_SECS));
            interval.tick().await;
            loop {
                interval.tick().await;
                if hb_released.load(Ordering::SeqCst) {
                    break;
                }
                info.updated_at = Some(Utc::now());
                match serde_json::to_vec(&info) {
                    Ok(raw) => {
                        if let Err(e) = hb_backend.put(&hb_key, raw).await {
                            warn!(lock = %hb_key, error = %e, "Repository lock lease renewal failed");
                            hb_lease_lost.store(true, Ordering::SeqCst);
                            break;
                        }
                    }
                    Err(_) => {
                        hb_lease_lost.store(true, Ordering::SeqCst);
                        break;
                    }
                }
            }
        });

        Ok(Self {
            backend,
            key,
            released,
            lease_lost,
            heartbeat: Some(heartbeat),
        })
    }

    async fn release(mut self) {
        self.released.store(true, Ordering::SeqCst);
        if let Some(hb) = self.heartbeat.take() {
            hb.abort();
        }
        let _ = self.backend.delete(&self.key).await;
    }
}

impl Drop for RepoLockGuard {
    fn drop(&mut self) {
        let already = self.released.swap(true, Ordering::SeqCst);
        if let Some(hb) = self.heartbeat.take() {
            hb.abort();
        }
        if already {
            return;
        }
        let backend = Arc::clone(&self.backend);
        let key = self.key.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = backend.delete(&key).await;
            });
        }
    }
}

/// Cooperative pause/resume/cancel handle for active backup & restore operations.
#[derive(Debug, Default)]
pub struct RunControl {
    paused: AtomicBool,
    cancelled: AtomicBool,
}

impl RunControl {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    async fn check_point(&self) -> Result<()> {
        if self.is_cancelled() {
            return Err(HavenError::Cancelled);
        }
        while self.is_paused() {
            if self.is_cancelled() {
                return Err(HavenError::Cancelled);
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        Ok(())
    }
}

pub type ProgressCallback = Arc<dyn Fn(BackupProgress) + Send + Sync>;

/// Optional context supplied by the daemon for fast-skip caching and backup chain tracking.
#[derive(Default)]
pub struct BackupContext<'a> {
    pub file_cache: Option<&'a HashMap<String, CachedFileEntry>>,
    pub previous_snapshots: &'a [SnapshotSummary],
}

fn snapshot_storage_key(id: &str) -> String {
    format!("snapshots/{id}.snap")
}

/// Validate that a job's local/SMB target (or replication target) does not overlap with any source
/// directory, and that primary and replication targets are distinct (H20).
pub fn validate_target_source_overlap(job: &BackupJob) -> Result<()> {
    let target_path = target_fs_path(&job.target);
    let replica_path = job.replication_target.as_ref().and_then(target_fs_path);

    if let (Some(ref tp), Some(ref rp)) = (&target_path, &replica_path) {
        let nt = normalize_for_overlap(tp);
        let nr = normalize_for_overlap(rp);
        if nt == nr || paths_overlap(&nt, &nr) {
            return Err(HavenError::InvalidConfig(
                "Primary target and 3-2-1 replication target must not overlap".into(),
            ));
        }
    }

    for src in &job.sources {
        let trimmed = src.trim();
        if trimmed.is_empty() {
            continue;
        }
        let ns = normalize_for_overlap(Path::new(trimmed));
        if let Some(ref tp) = target_path {
            let nt = normalize_for_overlap(tp);
            if paths_overlap(&ns, &nt) {
                return Err(HavenError::InvalidConfig(format!(
                    "Backup target '{}' must not overlap with source '{trimmed}'",
                    tp.display()
                )));
            }
        }
        if let Some(ref rp) = replica_path {
            let nr = normalize_for_overlap(rp);
            if paths_overlap(&ns, &nr) {
                return Err(HavenError::InvalidConfig(format!(
                    "Replication target '{}' must not overlap with source '{trimmed}'",
                    rp.display()
                )));
            }
        }
    }
    Ok(())
}

fn target_fs_path(target: &StorageTarget) -> Option<PathBuf> {
    match target {
        StorageTarget::Local {
            path,
            usb_volume_label,
            ..
        } => crate::platform::resolve_usb_target_path(path, usb_volume_label.as_deref())
            .or_else(|| (!path.trim().is_empty()).then(|| PathBuf::from(path))),
        StorageTarget::Smb { share_path, .. } => {
            (!share_path.trim().is_empty()).then(|| PathBuf::from(share_path))
        }
        _ => None,
    }
}

fn normalize_for_overlap(path: &Path) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(path) {
        return c;
    }
    // Walk up until an existing ancestor can be canonicalized so symlinks & non-existent targets normalize cleanly.
    let mut suffix = Vec::new();
    let mut cur = path;
    while !cur.exists() {
        if let Some(name) = cur.file_name() {
            suffix.push(name.to_os_string());
        } else {
            break;
        }
        match cur.parent() {
            Some(p) if !p.as_os_str().is_empty() => cur = p,
            _ => break,
        }
    }
    let mut base = std::fs::canonicalize(cur).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(cur))
                .unwrap_or_else(|_| cur.to_path_buf())
        }
    });
    for comp in suffix.into_iter().rev() {
        base.push(comp);
    }
    base
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    let sa = normalize_path_key(a);
    let sb = normalize_path_key(b);
    sa == sb
        || sb.starts_with(&format!("{sa}/"))
        || sa.starts_with(&format!("{sb}/"))
}

pub(crate) fn normalize_source_root(path: &Path) -> String {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    normalize_path_key(&canon)
}

fn normalize_path_key(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let stripped = raw
        .strip_prefix("//?/UNC/")
        .map(|rest| format!("//{rest}"))
        .or_else(|| raw.strip_prefix("//?/").map(str::to_string))
        .unwrap_or(raw);
    let trimmed = stripped.trim_end_matches('/').to_string();
    #[cfg(windows)]
    {
        trimmed.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        trimmed
    }
}

/// Strictly read-only repository open — NEVER creates or modifies `repo.json` (H09).
async fn open_repo_read_only(
    backend: &dyn StorageBackend,
    encryption_enabled: bool,
    passphrase: Option<&str>,
) -> Result<Option<MasterKey>> {
    let has_header = backend.exists(REPO_HEADER_KEY).await?;
    if has_header {
        if !encryption_enabled {
            return Err(HavenError::InvalidConfig(
                "Repository is encrypted (repo.json present), but encryption is disabled on this job"
                    .into(),
            ));
        }
        let pass = passphrase.filter(|p| !p.is_empty()).ok_or_else(|| {
            HavenError::InvalidConfig("Encryption is enabled but no passphrase was provided".into())
        })?;
        let raw = backend.get(REPO_HEADER_KEY).await?;
        let header: RepoKeyHeader = serde_json::from_slice(&raw)?;
        let key = MasterKey::unlock_repo_header(pass, &header)?;
        return Ok(Some(key));
    }

    if encryption_enabled {
        return Err(HavenError::RepositoryError(
            "No Haven repository found at the specified target (missing repo.json)".into(),
        ));
    }
    Ok(None)
}

/// Open an existing repository or exclusively initialize a new empty repository header (H09, H33, S01).
async fn open_or_init_repo_for_write(
    backend: &dyn StorageBackend,
    job: &BackupJob,
) -> Result<Option<MasterKey>> {
    let has_header = backend.exists(REPO_HEADER_KEY).await?;
    let key = if has_header {
        if !job.encryption_enabled {
            return Err(HavenError::InvalidConfig(
                "Repository is encrypted (repo.json present); cannot write unencrypted backups into it"
                    .into(),
            ));
        }
        let passphrase = job
            .passphrase
            .as_deref()
            .filter(|p| !p.is_empty())
            .ok_or_else(|| {
                HavenError::InvalidConfig(
                    "Encryption is enabled but no passphrase was provided".into(),
                )
            })?;
        let raw = backend.get(REPO_HEADER_KEY).await?;
        let header: RepoKeyHeader = serde_json::from_slice(&raw)?;
        Some(MasterKey::unlock_repo_header(passphrase, &header)?)
    } else if job.encryption_enabled {
        let passphrase = job
            .passphrase
            .as_deref()
            .filter(|p| !p.is_empty())
            .ok_or_else(|| {
                HavenError::InvalidConfig(
                    "Encryption is enabled but no passphrase was provided".into(),
                )
            })?;
        // Refuse to invent a brand-new encryption key on a non-empty repository missing `repo.json`.
        let existing_snaps = backend.list("snapshots").await?;
        let existing_packs = backend.list("packs").await?;
        let existing_indices = backend.list("index").await?;
        if !existing_snaps.is_empty() || !existing_packs.is_empty() || !existing_indices.is_empty()
        {
            return Err(HavenError::RepositoryError(
                "Missing repo.json in non-empty repository — refusing to generate a new encryption key"
                    .into(),
            ));
        }
        let (header, key) = MasterKey::create_repo_header(passphrase, job.cipher)?;
        let raw = serde_json::to_vec_pretty(&header)?;
        // S01: Use conditional `put_if_absent` so concurrent writers can never overwrite `repo.json`.
        if backend.put_if_absent(REPO_HEADER_KEY, raw).await? {
            Some(key)
        } else {
            let existing_raw = backend.get(REPO_HEADER_KEY).await?;
            let existing_hdr: RepoKeyHeader = serde_json::from_slice(&existing_raw)?;
            Some(MasterKey::unlock_repo_header(passphrase, &existing_hdr)?)
        }
    } else {
        None
    };

    if job.append_only {
        let policy = RepoPolicy { append_only: true };
        backend
            .put(REPO_POLICY_KEY, serde_json::to_vec_pretty(&policy)?)
            .await?;
    }
    Ok(key)
}

async fn enforce_repo_not_append_only(
    backend: &dyn StorageBackend,
    job: &BackupJob,
    action: &str,
) -> Result<()> {
    if job.append_only {
        return Err(HavenError::InvalidConfig(format!(
            "Repository is in Append-Only mode — {action} is blocked for this job."
        )));
    }
    if backend.exists(REPO_POLICY_KEY).await? {
        let raw = backend.get(REPO_POLICY_KEY).await?;
        let policy: RepoPolicy = serde_json::from_slice(&raw)?;
        if policy.append_only {
            return Err(HavenError::InvalidConfig(format!(
                "Repository policy (repo_policy.json) enforces Append-Only — {action} is blocked across all jobs sharing this repository."
            )));
        }
    }
    Ok(())
}

async fn run_hook(cmd: &str) -> Result<()> {
    #[cfg(target_os = "windows")]
    let status = tokio::process::Command::new("cmd")
        .creation_flags(0x0800_0000)
        .args(["/C", cmd])
        .status()
        .await?;
    #[cfg(not(target_os = "windows"))]
    let status = tokio::process::Command::new("sh")
        .args(["-c", cmd])
        .status()
        .await?;

    if !status.success() {
        return Err(HavenError::RepositoryError(format!(
            "Hook command failed with exit status {status}"
        )));
    }
    Ok(())
}

/// Resolve backup strategy chain metadata (`effective_mode`, `parent_snapshot_id`, `base_full_snapshot_id`).
fn resolve_backup_chain(
    job: &BackupJob,
    previous_snapshots: &[SnapshotSummary],
) -> (BackupMode, Option<String>, Option<String>) {
    let mut sorted: Vec<&SnapshotSummary> = previous_snapshots.iter().collect();
    sorted.sort_by_key(|s| std::cmp::Reverse(s.created_at));

    let latest = sorted.first().copied();
    let latest_full = sorted
        .iter()
        .find(|s| s.backup_mode == BackupMode::Full)
        .copied();
    let runs_since_full = match latest_full {
        Some(full) => sorted.iter().take_while(|s| s.id != full.id).count() as u32 + 1,
        None => u32::MAX,
    };
    let periodic_full_due = job.full_every_n_runs > 0 && runs_since_full >= job.full_every_n_runs;

    match job.backup_mode {
        BackupMode::Full => (BackupMode::Full, None, None),
        BackupMode::Incremental => match latest {
            None => (BackupMode::Full, None, None),
            Some(_) if periodic_full_due || latest_full.is_none() => (BackupMode::Full, None, None),
            Some(prev) => (
                BackupMode::Incremental,
                Some(prev.id.clone()),
                latest_full.map(|f| f.id.clone()),
            ),
        },
        BackupMode::Differential => match latest_full {
            None => (BackupMode::Full, None, None),
            Some(_) if periodic_full_due => (BackupMode::Full, None, None),
            Some(full) => (
                BackupMode::Differential,
                Some(full.id.clone()),
                Some(full.id.clone()),
            ),
        },
        BackupMode::IncrementalForever => (
            BackupMode::IncrementalForever,
            latest.map(|s| s.id.clone()),
            None,
        ),
        BackupMode::Cdp => (BackupMode::Cdp, latest.map(|s| s.id.clone()), None),
    }
}

fn unique_root_label(src_path: &Path, src_idx: usize, used: &mut HashSet<String>) -> String {
    let base = src_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("source_{src_idx}"));
    if used.insert(base.clone()) {
        return base;
    }
    for n in 2..10_000 {
        let cand = format!("{base}_{n}");
        if used.insert(cand.clone()) {
            return cand;
        }
    }
    let fallback = format!("{base}_{}", Uuid::new_v4().simple());
    used.insert(fallback.clone());
    fallback
}

struct DiscoveredFile {
    abs_path: PathBuf,
    rel_path: String,
    source_root: String,
    vss_active: bool,
    is_dir: bool,
    size: u64,
    modified_unix: i64,
    modified_nsec: u32,
    inode: Option<u64>,
    ctime_unix: Option<i64>,
    ctime_nsec: u32,
    permissions: u32,
    symlink_target: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn can_fast_skip(
    cached: &CachedFileEntry,
    size: u64,
    modified_unix: i64,
    modified_nsec: u32,
    inode: Option<u64>,
    ctime_unix: Option<i64>,
    ctime_nsec: u32,
    source_root: &str,
) -> bool {
    // Racily-clean guard for filesystems with coarse 1-second timestamp resolution.
    let now_unix = Utc::now().timestamp();
    if modified_nsec == 0 && (now_unix - modified_unix).abs() <= 2 {
        return false;
    }
    if cached.size != size
        || cached.modified_unix != modified_unix
        || cached.modified_nsec != modified_nsec
    {
        return false;
    }
    if let Some(ref cached_root) = cached.source_root {
        if normalize_path_key(Path::new(cached_root)) != source_root {
            return false;
        }
    }
    // R10: Require verifiable change-time (Unix ctime+nsec or Windows NTFS 100ns ChangeTime).
    // If either side lacks ctime, refuse fast-skip and re-read content safely.
    let (Some(old_ct), Some(new_ct)) = (cached.ctime_unix, ctime_unix) else {
        return false;
    };
    if old_ct != new_ct || cached.ctime_nsec != ctime_nsec {
        return false;
    }
    if ctime_nsec == 0 && (now_unix - new_ct).abs() <= 2 {
        return false;
    }
    if let (Some(old_ino), Some(new_ino)) = (cached.inode, inode) {
        if old_ino != new_ino {
            return false;
        }
    }
    true
}

/// Convenience wrapper for backups without cached metadata or chain history.
pub async fn run_backup(
    job: &BackupJob,
    control: Arc<RunControl>,
    on_progress: Option<ProgressCallback>,
) -> Result<Snapshot> {
    run_backup_with_context(job, BackupContext::default(), control, on_progress).await
}

/// Execute a streaming, parallel, deduplicated, packfile-bundled, optionally encrypted backup.
pub async fn run_backup_with_context(
    job: &BackupJob,
    ctx: BackupContext<'_>,
    control: Arc<RunControl>,
    on_progress: Option<ProgressCallback>,
) -> Result<Snapshot> {
    run_backup_with_run_id(job, ctx, Uuid::new_v4().to_string(), control, on_progress).await
}

/// Same as `run_backup_with_context`, reusing a caller-supplied `run_id` so IPC start response,
/// progress events, and persisted `RunRecord` all share one correlation ID (H38).
pub async fn run_backup_with_run_id(
    job: &BackupJob,
    ctx: BackupContext<'_>,
    run_id: String,
    control: Arc<RunControl>,
    on_progress: Option<ProgressCallback>,
) -> Result<Snapshot> {
    let started = Instant::now();

    if job.sources.is_empty() {
        return Err(HavenError::InvalidConfig(
            "Backup job has no configured source paths".into(),
        ));
    }
    for src in &job.sources {
        let trimmed = src.trim();
        if trimmed.is_empty() || !Path::new(trimmed).exists() {
            return Err(HavenError::InvalidConfig(format!(
                "Backup source path does not exist: '{src}'"
            )));
        }
    }
    validate_target_source_overlap(job)?;

    if let Some(ref pre) = job.hooks.pre_backup_cmd {
        if !pre.trim().is_empty() {
            if let Err(e) = run_hook(pre).await {
                if job.hooks.abort_on_pre_failure {
                    return Err(e);
                }
                warn!(job = %job.name, error = %e, "Pre-backup hook failed (continuing)");
            }
        }
    }

    let backend = create_backend(&job.target)?;
    let repo_lock = RepoLockGuard::acquire(Arc::clone(&backend), false).await?;
    let res = run_backup_locked(job, ctx, run_id, control, on_progress, backend.as_ref(), started).await;
    repo_lock.release().await;
    res
}

async fn run_backup_locked(
    job: &BackupJob,
    ctx: BackupContext<'_>,
    run_id: String,
    control: Arc<RunControl>,
    on_progress: Option<ProgressCallback>,
    backend: &dyn StorageBackend,
    started: Instant,
) -> Result<Snapshot> {
    let master_key = open_or_init_repo_for_write(backend, job).await?;
    let filter = PathFilter::build_with_advanced(
        &job.include_patterns,
        &job.exclude_patterns,
        &job.filter_presets,
        &job.advanced_filters,
    )?;
    let symlink_policy = filter.symlink_policy();
    let follow_links = symlink_policy == SymlinkPolicy::Follow;

    let (effective_mode, parent_snapshot_id, base_full_snapshot_id) =
        resolve_backup_chain(job, ctx.previous_snapshots);

    // Load unified ChunkStore (ONLY packs whose backing `.pack` file physically exists!).
    let mut chunk_store = ChunkStore::load(backend, master_key.as_ref()).await?;
    let mut pack_writer = PackWriter::new();

    if let Some(ref cb) = on_progress {
        cb(BackupProgress {
            job_id: job.id.clone(),
            run_id: run_id.clone(),
            phase: "scanning".into(),
            current_file: String::new(),
            files_done: 0,
            files_total: 0,
            bytes_done: 0,
            bytes_total: 0,
            bytes_stored: 0,
            speed_bps: 0,
            eta_seconds: None,
            percent: 0.0,
            paused: control.is_paused(),
        });
    }

    let mut discovered: Vec<DiscoveredFile> = Vec::new();
    let mut source_roots: HashMap<String, String> = HashMap::new();
    let mut used_labels: HashSet<String> = HashSet::new();
    let mut _vss_guards: Vec<VssGuard> = Vec::new();
    let mut partial_errors: Vec<String> = Vec::new();
    let mut scan_bytes: u64 = 0;

    for (src_idx, src) in job.sources.iter().enumerate() {
        control.check_point().await?;
        let src_path = PathBuf::from(src);
        let src_norm = normalize_source_root(&src_path);
        let vss = VssGuard::acquire(&src_path, job.performance.use_vss);
        let vss_active = vss.is_active();
        let walk_root = if vss_active {
            vss.resolve_path(&src_path)
        } else {
            src_path.clone()
        };
        let root_label = unique_root_label(&src_path, src_idx, &mut used_labels);
        source_roots.insert(root_label.clone(), src_path.to_string_lossy().to_string());

        if src_path.is_file() {
            let meta = std::fs::metadata(&walk_root)?;
            let size = meta.len();
            let (modified_unix, modified_nsec) = meta_mtime_parts(&meta);
            let (inode, ctime_unix, ctime_nsec) = meta_file_identity(&walk_root, &meta);
            if filter
                .exclude_reason_for(&walk_root, Path::new(&root_label), Some(size))
                .is_none()
            {
                scan_bytes = scan_bytes.saturating_add(size);
                discovered.push(DiscoveredFile {
                    abs_path: walk_root,
                    rel_path: root_label,
                    source_root: src_norm,
                    vss_active,
                    is_dir: false,
                    size,
                    modified_unix,
                    modified_nsec,
                    inode,
                    ctime_unix,
                    ctime_nsec,
                    permissions: meta_mode(&meta),
                    symlink_target: None,
                });
            }
            _vss_guards.push(vss);
            continue;
        }

        let mut it = WalkDir::new(&walk_root)
            .follow_links(follow_links)
            .into_iter();
        while let Some(entry_res) = it.next() {
            let entry = match entry_res {
                Ok(e) => e,
                Err(err) => {
                    let msg = format!("Walk error in '{src}': {err}");
                    warn!("{msg}");
                    if entry_depth_is_root(&err) {
                        return Err(HavenError::Io(std::io::Error::other(msg)));
                    }
                    partial_errors.push(msg);
                    continue;
                }
            };
            let p = entry.path();
            let rel_path_obj = p.strip_prefix(&walk_root).unwrap_or(p);
            let is_symlink = entry.path_is_symlink();
            if is_symlink && symlink_policy == SymlinkPolicy::Skip {
                continue;
            }
            let meta_res = if is_symlink && symlink_policy == SymlinkPolicy::Follow {
                std::fs::metadata(p)
            } else {
                std::fs::symlink_metadata(p)
            };
            let meta = match meta_res {
                Ok(m) => m,
                Err(err) => {
                    partial_errors.push(format!("Stat failed for '{}': {err}", p.display()));
                    continue;
                }
            };
            let is_dir = meta.is_dir() && !(is_symlink && symlink_policy == SymlinkPolicy::StoreLink);
            if is_dir
                && !rel_path_obj.as_os_str().is_empty()
                && filter.exclude_dir_subtree_reason(p, rel_path_obj).is_some()
            {
                it.skip_current_dir();
                continue;
            }
            let size = if is_dir || (is_symlink && symlink_policy == SymlinkPolicy::StoreLink) {
                0
            } else {
                meta.len()
            };
            if !is_dir
                && !rel_path_obj.as_os_str().is_empty()
                && filter
                    .exclude_reason_for(p, rel_path_obj, Some(size))
                    .is_some()
            {
                continue;
            }
            let rel = rel_path_obj.to_string_lossy().replace('\\', "/");
            let snap_path = if rel.is_empty() {
                root_label.clone()
            } else {
                format!("{root_label}/{rel}")
            };
            let symlink_target = if is_symlink && symlink_policy == SymlinkPolicy::StoreLink {
                match std::fs::read_link(p) {
                    Ok(t) => Some(t.to_string_lossy().to_string()),
                    Err(err) => {
                        partial_errors.push(format!("read_link failed for '{}': {err}", p.display()));
                        continue;
                    }
                }
            } else {
                None
            };
            let (modified_unix, modified_nsec) = meta_mtime_parts(&meta);
            let (inode, ctime_unix, ctime_nsec) = if is_dir || symlink_target.is_some() {
                (None, None, 0)
            } else {
                meta_file_identity(p, &meta)
            };
            scan_bytes = scan_bytes.saturating_add(size);
            discovered.push(DiscoveredFile {
                abs_path: p.to_path_buf(),
                rel_path: snap_path,
                source_root: src_norm.clone(),
                vss_active,
                is_dir,
                size,
                modified_unix,
                modified_nsec,
                inode,
                ctime_unix,
                ctime_nsec,
                permissions: meta_mode(&meta),
                symlink_target,
            });
        }
        _vss_guards.push(vss);
    }

    let worker_threads = if job.performance.max_threads > 0 {
        job.performance.max_threads
    } else {
        (std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            / 2)
        .max(1)
    };
    let low_prio = job.performance.low_io_priority;
    let pool = Arc::new(
        rayon::ThreadPoolBuilder::new()
            .num_threads(worker_threads)
            .start_handler(move |_| {
                if low_prio {
                    crate::platform::apply_low_thread_priority();
                }
            })
            .build()
            .map_err(|e| HavenError::Io(std::io::Error::other(format!("rayon pool init: {e}"))))?,
    );
    let batch_size = (worker_threads * 2).max(2);

    let files_total = discovered.len() as u64;
    let mut files_done: u64 = 0;
    let mut bytes_done: u64 = 0;
    let mut actual_total_bytes: u64 = 0;
    let mut new_chunks: u64 = 0;
    let mut reused_chunks: u64 = 0;
    let mut entries: Vec<FileEntry> = Vec::with_capacity(discovered.len());
    let mut seen_this_run: HashSet<String> = HashSet::new();
    let mut verified_existing: HashSet<String> = HashSet::new();

    let comp_level = job.performance.compression_level;
    let adaptive_comp = job.performance.adaptive_compression;
    let use_fast_skip =
        effective_mode != BackupMode::Full && !job.performance.strict_content_verify;

    for item in discovered {
        control.check_point().await?;

        if item.is_dir || item.symlink_target.is_some() {
            entries.push(FileEntry {
                path: item.rel_path,
                is_dir: item.is_dir,
                size: 0,
                modified_unix: item.modified_unix,
                modified_nsec: item.modified_nsec,
                inode: item.inode,
                ctime_unix: item.ctime_unix,
                ctime_nsec: item.ctime_nsec,
                permissions: item.permissions,
                chunks: Vec::new(),
                file_hash: None,
                symlink_target: item.symlink_target,
            });
            files_done += 1;
            continue;
        }

        if use_fast_skip {
            if let Some(cache) = ctx.file_cache {
                if let Some(cached) = cache.get(&item.rel_path) {
                    if can_fast_skip(
                        cached,
                        item.size,
                        item.modified_unix,
                        item.modified_nsec,
                        item.inode,
                        item.ctime_unix,
                        item.ctime_nsec,
                        &item.source_root,
                    ) {
                        // N02: Verify that every cached chunk is not only indexed, but actually
                        // readable & cryptographically valid in storage before fast-skipping!
                        // If any chunk is corrupt, drop it from `chunk_store` and fall through to
                        // read the source file so fresh bytes heal the repository.
                        let mut all_valid = true;
                        for h in &cached.chunks {
                            if seen_this_run.contains(h) || verified_existing.contains(h) {
                                continue;
                            }
                            if !chunk_store.contains(h) {
                                all_valid = false;
                                break;
                            }
                            match read_and_verify_chunk(
                                backend,
                                &mut chunk_store,
                                master_key.as_ref(),
                                h,
                            )
                            .await
                            {
                                Ok(_) => {
                                    verified_existing.insert(h.clone());
                                }
                                Err(e) => {
                                    warn!(chunk = %h, error = %e, "Fast-skip chunk failed verification; falling back to source read to heal");
                                    chunk_store.locations.remove(h);
                                    all_valid = false;
                                    break;
                                }
                            }
                        }
                        if all_valid {
                            reused_chunks =
                                reused_chunks.saturating_add(cached.chunks.len() as u64);
                            bytes_done = bytes_done.saturating_add(item.size);
                            actual_total_bytes = actual_total_bytes.saturating_add(item.size);
                            files_done += 1;
                            entries.push(FileEntry {
                                path: item.rel_path.clone(),
                                is_dir: false,
                                size: item.size,
                                modified_unix: item.modified_unix,
                                modified_nsec: item.modified_nsec,
                                inode: item.inode,
                                ctime_unix: item.ctime_unix,
                                ctime_nsec: item.ctime_nsec,
                                permissions: item.permissions,
                                chunks: cached.chunks.clone(),
                                file_hash: Some(cached.file_hash.clone()),
                                symlink_target: None,
                            });
                            if let Some(ref cb) = on_progress {
                                emit_progress(
                                    cb,
                                    &job.id,
                                    &run_id,
                                    "fast_skip",
                                    item.rel_path,
                                    files_done,
                                    files_total,
                                    bytes_done,
                                    scan_bytes,
                                    pack_writer.bytes_uploaded,
                                    started,
                                    control.is_paused(),
                                );
                            }
                            continue;
                        }
                    }
                }
            }
        }

        let abs_path = item.abs_path.clone();
        let skip_comp = adaptive_comp && is_likely_incompressible(&abs_path);

        // Live-file consistency without VSS: retry once if size or mtime changed during read (H21, S05).
        #[allow(clippy::type_complexity)]
        let mut attempt_result: Option<(Vec<String>, String, u64, i64, u32, Option<u64>, Option<i64>, u32)> = None;
        for read_try in 0..2 {
            let mut chunker = match StreamingFileChunker::open(&abs_path) {
                Ok(c) => c,
                Err(err) => {
                    partial_errors.push(format!("Open failed for '{}': {err}", item.rel_path));
                    break;
                }
            };
            let mut chunk_hashes: Vec<String> = Vec::new();
            let mut file_failed = false;

            loop {
                control.check_point().await?;
                let raw_batch = match chunker.next_batch(batch_size) {
                    Ok(b) => b,
                    Err(err) => {
                        partial_errors.push(format!("Read error in '{}': {err}", item.rel_path));
                        file_failed = true;
                        break;
                    }
                };
                if raw_batch.is_empty() {
                    break;
                }

                // R05, R08, N02: Cryptographically verify existing chunks BEFORE reusing them
                // in ALL backup modes (Full, Incremental, Differential, IncrementalForever, CDP);
                // if corrupt, drop from `chunk_store` so fresh source bytes heal the repository!
                let mut known_hashes: HashSet<String> = HashSet::new();
                for raw in &raw_batch {
                    let h = blake3::hash(raw).to_hex().to_string();
                    if seen_this_run.contains(&h) || verified_existing.contains(&h) {
                        known_hashes.insert(h);
                        continue;
                    }
                    if chunk_store.contains(&h) {
                        match read_and_verify_chunk(backend, &mut chunk_store, master_key.as_ref(), &h).await {
                            Ok(_) => {
                                verified_existing.insert(h.clone());
                                known_hashes.insert(h);
                            }
                            Err(e) => {
                                warn!(chunk = %h, error = %e, "Existing chunk failed verification; rewriting fresh copy from source");
                                chunk_store.locations.remove(&h);
                            }
                        }
                    }
                }

                let pool_ref = Arc::clone(&pool);
                let mk_opt = master_key.clone();
                let known_for_pool = known_hashes.clone();

                let processed: Result<Vec<(String, Option<Vec<u8>>)>> =
                    tokio::task::spawn_blocking(move || {
                        pool_ref.install(|| {
                            raw_batch
                                .into_par_iter()
                                .map(|raw| {
                                    let hash = blake3::hash(&raw).to_hex().to_string();
                                    if known_for_pool.contains(&hash) {
                                        return Ok((hash, None));
                                    }
                                    let compressed = compress_chunk(&raw, comp_level, skip_comp)?;
                                    let payload = if let Some(ref key) = mk_opt {
                                        key.encrypt(&compressed)?
                                    } else {
                                        compressed
                                    };
                                    Ok((hash, Some(payload)))
                                })
                                .collect()
                        })
                    })
                    .await
                    .map_err(|e| HavenError::Io(std::io::Error::other(format!("worker join: {e}"))))?;

                for (hash, maybe_payload) in processed? {
                    if known_hashes.contains(&hash) || seen_this_run.contains(&hash) {
                        reused_chunks = reused_chunks.saturating_add(1);
                        chunk_hashes.push(hash);
                        continue;
                    }
                    if let Some(payload) = maybe_payload {
                        let bw_limit = job.performance.effective_bandwidth_bps();
                        pack_writer
                            .push(
                                hash.clone(),
                                payload,
                                backend,
                                master_key.as_ref(),
                                &mut chunk_store,
                                bw_limit,
                            )
                            .await?;
                        seen_this_run.insert(hash.clone());
                        new_chunks = new_chunks.saturating_add(1);
                        chunk_hashes.push(hash);
                    }
                }
            }

            if file_failed {
                break;
            }
            let actual_len = chunker.bytes_read();
            let file_hash = chunker.finish_file_hash();

            // S05: Check per-file VSS status and record post-read metadata errors instead of silencing them.
            if !item.vss_active {
                match std::fs::metadata(&abs_path) {
                    Ok(after_meta) => {
                        let (am, an) = meta_mtime_parts(&after_meta);
                        let (a_ino, a_ct, a_ct_nsec) = meta_file_identity(&abs_path, &after_meta);
                        let changed = after_meta.len() != actual_len
                            || am != item.modified_unix
                            || an != item.modified_nsec
                            || a_ino != item.inode
                            || a_ct != item.ctime_unix
                            || a_ct_nsec != item.ctime_nsec;
                        if changed {
                            if read_try == 0 {
                                continue;
                            }
                            partial_errors.push(format!(
                                "File changed while reading (live backup without VSS): '{}'",
                                item.rel_path
                            ));
                        }
                        attempt_result = Some((
                            chunk_hashes,
                            file_hash,
                            actual_len,
                            am,
                            an,
                            a_ino,
                            a_ct,
                            a_ct_nsec,
                        ));
                        break;
                    }
                    Err(err) => {
                        partial_errors.push(format!(
                            "Post-read stat failed for '{}' (live backup without VSS): {err}",
                            item.rel_path
                        ));
                        attempt_result = Some((
                            chunk_hashes,
                            file_hash,
                            actual_len,
                            item.modified_unix,
                            item.modified_nsec,
                            item.inode,
                            item.ctime_unix,
                            item.ctime_nsec,
                        ));
                        break;
                    }
                }
            }
            attempt_result = Some((
                chunk_hashes,
                file_hash,
                actual_len,
                item.modified_unix,
                item.modified_nsec,
                item.inode,
                item.ctime_unix,
                item.ctime_nsec,
            ));
            break;
        }

        let Some((
            chunk_hashes,
            file_hash,
            actual_len,
            final_mtime,
            final_nsec,
            final_inode,
            final_ctime,
            final_ctime_nsec,
        )) = attempt_result
        else {
            files_done += 1;
            continue;
        };

        actual_total_bytes = actual_total_bytes.saturating_add(actual_len);
        bytes_done = bytes_done.saturating_add(actual_len);
        files_done += 1;

        entries.push(FileEntry {
            path: item.rel_path.clone(),
            is_dir: false,
            size: actual_len,
            modified_unix: final_mtime,
            modified_nsec: final_nsec,
            inode: final_inode,
            ctime_unix: final_ctime,
            ctime_nsec: final_ctime_nsec,
            permissions: item.permissions,
            chunks: chunk_hashes,
            file_hash: Some(file_hash),
            symlink_target: None,
        });

        if let Some(ref cb) = on_progress {
            emit_progress(
                cb,
                &job.id,
                &run_id,
                "backing_up",
                item.rel_path,
                files_done,
                files_total,
                bytes_done,
                scan_bytes,
                pack_writer.bytes_uploaded,
                started,
                control.is_paused(),
            );
        }
    }

    control.check_point().await?;
    let bw_limit = job.performance.effective_bandwidth_bps();
    pack_writer
        .finish(backend, master_key.as_ref(), &mut chunk_store, bw_limit)
        .await?;

    let hostname = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "haven-host".into());

    let mut snapshot = Snapshot {
        id: Uuid::new_v4().to_string(),
        job_id: job.id.clone(),
        job_name: job.name.clone(),
        hostname,
        created_at: Utc::now(),
        backup_mode: effective_mode,
        parent_snapshot_id,
        base_full_snapshot_id,
        source_roots,
        replicated: false,
        partial_errors,
        total_files: entries.iter().filter(|e| !e.is_dir).count() as u64,
        total_bytes: actual_total_bytes,
        stored_bytes: pack_writer.bytes_uploaded,
        new_chunks,
        reused_chunks,
        encrypted: job.encryption_enabled,
        cipher: job.cipher,
        files: entries,
    };

    // 3-2-1 Replication runs BEFORE serializing the primary manifest so `snapshot.replicated`
    // persisted to primary storage accurately reflects whether all replica data + manifest succeeded (H11, R06, N01, N09).
    control.check_point().await?;
    if let Some(ref replica_target) = job.replication_target {
        let rep_ok = replicate_snapshot(
            backend,
            replica_target,
            master_key.as_ref(),
            &mut chunk_store,
            &mut snapshot,
            job.append_only,
            &control,
        )
        .await;
        match rep_ok {
            Ok(true) => snapshot.replicated = true,
            Ok(false) => {
                snapshot.replicated = false;
                warn!(job = %job.name, "3-2-1 replication did not complete cleanly");
            }
            Err(HavenError::Cancelled) => return Err(HavenError::Cancelled),
            Err(e) => {
                snapshot.replicated = false;
                warn!(job = %job.name, error = %e, "3-2-1 replication failed");
            }
        }
    }

    control.check_point().await?;
    let manifest_payload = encode_manifest(&snapshot, master_key.as_ref())?;
    backend
        .put(&snapshot_storage_key(&snapshot.id), manifest_payload)
        .await?;
    let _ = record_committed_snapshot(backend, &snapshot.id).await;

    if let Some(ref post) = job.hooks.post_backup_cmd {
        if !post.trim().is_empty() {
            if let Err(e) = run_hook(post).await {
                warn!(job = %job.name, error = %e, "Post-backup hook failed");
            }
        }
    }

    info!(
        job = %job.name,
        snapshot = %snapshot.id,
        mode = ?snapshot.backup_mode,
        files = snapshot.total_files,
        bytes = snapshot.total_bytes,
        stored = snapshot.stored_bytes,
        replicated = snapshot.replicated,
        partial_errors = snapshot.partial_errors.len(),
        "Backup snapshot created"
    );

    Ok(snapshot)
}

fn entry_depth_is_root(err: &walkdir::Error) -> bool {
    err.depth() == 0
}

fn encode_manifest(snapshot: &Snapshot, master_key: Option<&MasterKey>) -> Result<Vec<u8>> {
    let manifest_raw = serde_json::to_vec(snapshot)?;
    let manifest_comp = compress_chunk(&manifest_raw, 3, false)?;
    if let Some(key) = master_key {
        key.encrypt(&manifest_comp)
    } else {
        Ok(manifest_comp)
    }
}

async fn replicate_snapshot(
    primary: &dyn StorageBackend,
    replica_target: &StorageTarget,
    master_key: Option<&MasterKey>,
    chunk_store: &mut ChunkStore,
    snapshot: &mut Snapshot,
    append_only: bool,
    control: &Arc<RunControl>,
) -> Result<bool> {
    let replica = create_backend(replica_target)?;
    let rep_lock = RepoLockGuard::acquire(Arc::clone(&replica), false).await?;

    let res = replicate_snapshot_locked(
        primary,
        replica.as_ref(),
        master_key,
        chunk_store,
        snapshot,
        append_only,
        control,
    )
    .await;
    rep_lock.release().await;
    res
}

async fn replicate_snapshot_locked(
    primary: &dyn StorageBackend,
    replica: &dyn StorageBackend,
    master_key: Option<&MasterKey>,
    primary_store: &mut ChunkStore,
    snapshot: &mut Snapshot,
    append_only: bool,
    control: &Arc<RunControl>,
) -> Result<bool> {
    // Validate replica repo header identity before writing any object (H11, K01).
    let primary_has_hdr = primary.exists(REPO_HEADER_KEY).await?;
    let replica_has_hdr = replica.exists(REPO_HEADER_KEY).await?;
    if primary_has_hdr {
        let p_hdr = primary.get(REPO_HEADER_KEY).await?;
        if replica_has_hdr {
            let r_hdr = replica.get(REPO_HEADER_KEY).await?;
            if p_hdr != r_hdr {
                return Err(HavenError::RepositoryError(
                    "Replica repo.json does not match primary repository identity".into(),
                ));
            }
        } else {
            let existing = replica.list("snapshots").await?;
            if !existing.is_empty() {
                return Err(HavenError::RepositoryError(
                    "Replica is non-empty and missing repo.json".into(),
                ));
            }
            if !replica.put_if_absent(REPO_HEADER_KEY, p_hdr.clone()).await? {
                let r_hdr = replica.get(REPO_HEADER_KEY).await?;
                if p_hdr != r_hdr {
                    return Err(HavenError::RepositoryError(
                        "Replica repo.json race: existing header does not match primary".into(),
                    ));
                }
            }
        }
    } else if replica_has_hdr {
        return Err(HavenError::RepositoryError(
            "Primary is unencrypted but replica has an encrypted repo.json".into(),
        ));
    }

    // N09: Propagate Append-Only protection from primary to replica (never downgrading a stricter replica).
    let primary_append_only = if append_only {
        true
    } else if primary.exists(REPO_POLICY_KEY).await? {
        primary
            .get(REPO_POLICY_KEY)
            .await
            .ok()
            .and_then(|raw| serde_json::from_slice::<RepoPolicy>(&raw).ok())
            .map(|p| p.append_only)
            .unwrap_or(false)
    } else {
        false
    };
    if primary_append_only {
        let policy = RepoPolicy { append_only: true };
        replica
            .put(REPO_POLICY_KEY, serde_json::to_vec_pretty(&policy)?)
            .await?;
    }

    // N01: NEVER overwrite an existing packfile on the replica!
    // Load the replica's current ChunkStore, check each chunk referenced by `snapshot`:
    // - If the replica ALREADY has a cryptographically valid copy of `h`, leave existing replica packs untouched.
    // - Otherwise, read and cryptographically verify `h` from primary (decrypt + decompress + BLAKE3) and
    //   write it into a brand-new immutable packfile on the replica via `PackWriter`.
    //   If primary cannot supply a valid chunk, abort WITHOUT touching any existing replica data!
    let mut replica_store = ChunkStore::load(replica, master_key).await?;
    let mut needed_chunks: Vec<String> = Vec::new();
    let mut seen_needed: HashSet<String> = HashSet::new();
    for f in &snapshot.files {
        for h in &f.chunks {
            if seen_needed.insert(h.clone()) {
                needed_chunks.push(h.clone());
            }
        }
    }

    let mut rep_writer = PackWriter::new();
    for h in &needed_chunks {
        control.check_point().await?;
        if replica_store.contains(h)
            && read_and_verify_chunk(replica, &mut replica_store, master_key, h)
                .await
                .is_ok()
        {
            continue;
        }
        // Must obtain a cryptographically verified copy from primary before writing anything to replica.
        let _plain = read_and_verify_chunk(primary, primary_store, master_key, h).await?;
        let raw_blob = primary_store.read_chunk_blob(primary, h).await?;
        rep_writer
            .push(h.clone(), raw_blob, replica, master_key, &mut replica_store, 0)
            .await?;
    }
    rep_writer
        .finish(replica, master_key, &mut replica_store, 0)
        .await?;

    // R06: Verify that the snapshot is fully readable & cryptographically valid directly from replica
    // BEFORE publishing the replica manifest and confirming `replicated = true`!
    control.check_point().await?;
    let mut verify_store = ChunkStore::load(replica, master_key).await?;
    verify_snapshot_readable(replica, &mut verify_store, master_key, snapshot).await?;

    // Publish replica manifest strictly LAST with `replicated = true`; revert if put fails.
    snapshot.replicated = true;
    let rep_manifest = encode_manifest(snapshot, master_key)?;
    if let Err(e) = replica
        .put(&snapshot_storage_key(&snapshot.id), rep_manifest)
        .await
    {
        snapshot.replicated = false;
        return Err(e);
    }
    let _ = record_committed_snapshot(replica, &snapshot.id).await;
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
fn emit_progress(
    cb: &ProgressCallback,
    job_id: &str,
    run_id: &str,
    phase: &str,
    current_file: String,
    files_done: u64,
    files_total: u64,
    bytes_done: u64,
    bytes_total: u64,
    bytes_stored: u64,
    started: Instant,
    paused: bool,
) {
    let elapsed_s = started.elapsed().as_secs_f64().max(0.001);
    let speed_bps = (bytes_done as f64 / elapsed_s) as u64;
    let remaining = bytes_total.saturating_sub(bytes_done);
    let eta_seconds = remaining.checked_div(speed_bps);
    let percent = if bytes_total > 0 {
        (bytes_done as f64 / bytes_total as f64 * 100.0).min(100.0) as f32
    } else if files_total > 0 {
        (files_done as f64 / files_total as f64 * 100.0).min(100.0) as f32
    } else {
        100.0
    };
    cb(BackupProgress {
        job_id: job_id.to_string(),
        run_id: run_id.to_string(),
        phase: phase.to_string(),
        current_file,
        files_done,
        files_total,
        bytes_done,
        bytes_total,
        bytes_stored,
        speed_bps,
        eta_seconds,
        percent,
        paused,
    });
}

/// Preview what a backup run would read/upload/skip using the SAME chain resolution, ChunkStore
/// live-pack availability check, overlap check, subtree filtering, and high-res fast-skip check
/// as `run_backup_with_context` (H12, R10, R16).
pub async fn dry_run_backup(
    job: &BackupJob,
    file_cache: Option<&HashMap<String, CachedFileEntry>>,
) -> Result<DryRunBackupReport> {
    if job.sources.is_empty() {
        return Err(HavenError::InvalidConfig(
            "Backup job has no configured source paths".into(),
        ));
    }
    for src in &job.sources {
        if src.trim().is_empty() || !Path::new(src.trim()).exists() {
            return Err(HavenError::InvalidConfig(format!(
                "Backup source path does not exist: '{src}'"
            )));
        }
    }
    validate_target_source_overlap(job)?;

    // Resolve effective chain AND live ChunkStore read-only so missing packs invalidate cache hits (H12, R16, N11).
    // Propagate wrong-password / corrupt-header errors when the target already contains a repository!
    let (prev_snaps, chunk_store): (Vec<SnapshotSummary>, Option<ChunkStore>) =
        match create_backend(&job.target) {
            Ok(backend) => {
                let has_header = backend.exists(REPO_HEADER_KEY).await.unwrap_or(false);
                match open_repo_read_only(
                    backend.as_ref(),
                    job.encryption_enabled,
                    job.passphrase.as_deref(),
                )
                .await
                {
                    Ok(key) => {
                        let snaps = load_manifest_inventory(backend.as_ref(), key.as_ref())
                            .await
                            .map(|inv| {
                                inv.snapshots
                                    .iter()
                                    .filter(|s| s.job_id == job.id)
                                    .map(SnapshotSummary::from)
                                    .collect()
                            })
                            .unwrap_or_default();
                        let store = ChunkStore::load(backend.as_ref(), key.as_ref()).await.ok();
                        (snaps, store)
                    }
                    Err(e) if has_header => return Err(e),
                    Err(e @ HavenError::Crypto(_)) => return Err(e),
                    Err(_) => (Vec::new(), None),
                }
            }
            Err(_) => (Vec::new(), None),
        };
    let (effective_mode, _, _) = resolve_backup_chain(job, &prev_snaps);
    let use_fast_skip =
        effective_mode != BackupMode::Full && !job.performance.strict_content_verify;

    let filter = PathFilter::build_with_advanced(
        &job.include_patterns,
        &job.exclude_patterns,
        &job.filter_presets,
        &job.advanced_filters,
    )?;
    let symlink_policy = filter.symlink_policy();
    let follow_links = symlink_policy == SymlinkPolicy::Follow;

    let mut total_files = 0u64;
    let mut files_to_upload = 0u64;
    let mut files_skipped_cached = 0u64;
    let mut total_bytes = 0u64;
    let mut estimated_read_bytes = 0u64;
    let mut excluded_count = 0u64;
    let mut sample_files = Vec::new();
    let mut excluded_sample = Vec::new();
    let mut used_labels: HashSet<String> = HashSet::new();

    for (src_idx, src) in job.sources.iter().enumerate() {
        let src_path = PathBuf::from(src);
        let src_norm = normalize_source_root(&src_path);
        let root_label = unique_root_label(&src_path, src_idx, &mut used_labels);
        if src_path.is_file() {
            let meta = std::fs::metadata(&src_path)?;
            let size = meta.len();
            if let Some(reason) =
                filter.exclude_reason_for(&src_path, Path::new(&root_label), Some(size))
            {
                excluded_count += 1;
                if excluded_sample.len() < 80 {
                    excluded_sample.push(ExcludedFileSample {
                        path: root_label,
                        reason,
                    });
                }
                continue;
            }
            let (mtime, nsec) = meta_mtime_parts(&meta);
            let (inode, ctime_unix, ctime_nsec) = meta_file_identity(&src_path, &meta);
            total_files += 1;
            total_bytes = total_bytes.saturating_add(size);
            let cached_hit = use_fast_skip
                && file_cache.and_then(|c| c.get(&root_label)).is_some_and(|e| {
                    let chunks_live = chunk_store
                        .as_ref()
                        .is_some_and(|cs| e.chunks.iter().all(|h| cs.contains(h)));
                    chunks_live
                        && can_fast_skip(
                            e,
                            size,
                            mtime,
                            nsec,
                            inode,
                            ctime_unix,
                            ctime_nsec,
                            &src_norm,
                        )
                });
            if cached_hit {
                files_skipped_cached += 1;
            } else {
                files_to_upload += 1;
                estimated_read_bytes = estimated_read_bytes.saturating_add(size);
                if sample_files.len() < 40 {
                    sample_files.push(root_label);
                }
            }
            continue;
        }

        let mut it = WalkDir::new(&src_path)
            .follow_links(follow_links)
            .into_iter();
        while let Some(entry_res) = it.next() {
            let Ok(entry) = entry_res else {
                continue;
            };
            let p = entry.path();
            let rel_path_obj = p.strip_prefix(&src_path).unwrap_or(p);
            let rel = rel_path_obj.to_string_lossy().replace('\\', "/");
            let snap_path = if rel.is_empty() {
                root_label.clone()
            } else {
                format!("{root_label}/{rel}")
            };
            let is_symlink = entry.path_is_symlink();
            if is_symlink && symlink_policy == SymlinkPolicy::Skip {
                excluded_count += 1;
                if excluded_sample.len() < 80 {
                    excluded_sample.push(ExcludedFileSample {
                        path: snap_path,
                        reason: "Symlink (policy: skip)".into(),
                    });
                }
                continue;
            }
            let meta_res = if is_symlink && symlink_policy == SymlinkPolicy::Follow {
                std::fs::metadata(p)
            } else {
                std::fs::symlink_metadata(p)
            };
            let Ok(meta) = meta_res else {
                continue;
            };
            let is_dir = meta.is_dir() && !(is_symlink && symlink_policy == SymlinkPolicy::StoreLink);
            if is_dir {
                if !rel_path_obj.as_os_str().is_empty() {
                    if let Some(reason) = filter.exclude_dir_subtree_reason(p, rel_path_obj) {
                        excluded_count += 1;
                        if excluded_sample.len() < 80 {
                            excluded_sample.push(ExcludedFileSample {
                                path: snap_path,
                                reason,
                            });
                        }
                        it.skip_current_dir();
                    }
                }
                continue;
            }
            let size = if is_symlink && symlink_policy == SymlinkPolicy::StoreLink {
                0
            } else {
                meta.len()
            };
            if !rel_path_obj.as_os_str().is_empty() {
                if let Some(reason) = filter.exclude_reason_for(p, rel_path_obj, Some(size)) {
                    excluded_count += 1;
                    if excluded_sample.len() < 80 {
                        excluded_sample.push(ExcludedFileSample {
                            path: snap_path,
                            reason,
                        });
                    }
                    continue;
                }
            }
            let (mtime, nsec) = meta_mtime_parts(&meta);
            let (inode, ctime_unix, ctime_nsec) = if is_symlink && symlink_policy == SymlinkPolicy::StoreLink {
                (None, None, 0)
            } else {
                meta_file_identity(p, &meta)
            };
            total_files += 1;
            total_bytes = total_bytes.saturating_add(size);
            let cached_hit = use_fast_skip
                && file_cache.and_then(|c| c.get(&snap_path)).is_some_and(|e| {
                    let chunks_live = chunk_store
                        .as_ref()
                        .is_some_and(|cs| e.chunks.iter().all(|h| cs.contains(h)));
                    chunks_live
                        && can_fast_skip(
                            e,
                            size,
                            mtime,
                            nsec,
                            inode,
                            ctime_unix,
                            ctime_nsec,
                            &src_norm,
                        )
                });
            if cached_hit {
                files_skipped_cached += 1;
            } else {
                files_to_upload += 1;
                estimated_read_bytes = estimated_read_bytes.saturating_add(size);
                if sample_files.len() < 40 {
                    sample_files.push(snap_path);
                }
            }
        }
    }

    Ok(DryRunBackupReport {
        total_files,
        files_to_upload,
        files_skipped_cached,
        total_bytes,
        estimated_read_bytes,
        excluded_count,
        sample_files,
        excluded_sample,
    })
}

/// Disaster Recovery: strictly read-only validation of an existing Haven repository (no write probe,
/// no directory creation, requires existing repository metadata/snapshots) (H09, R14).
pub async fn inspect_existing_repo(req: &ImportRepositoryRequest) -> Result<Vec<Snapshot>> {
    let backend = create_backend(&req.target)?;
    let has_header = backend.exists(REPO_HEADER_KEY).await?;
    let snap_keys = backend.list("snapshots").await?;
    let pack_keys = backend.list("packs").await?;
    let idx_keys = backend.list("index").await?;
    let img_keys = backend.list("images").await?;
    let has_repo_artifacts = has_header
        || snap_keys.iter().any(|k| k.ends_with(".snap"))
        || pack_keys.iter().any(|k| k.ends_with(".pack"))
        || idx_keys.iter().any(|k| k.ends_with(".idx"))
        || img_keys.iter().any(|k| k.ends_with(".manifest.json"));
    if !has_repo_artifacts {
        return Err(HavenError::RepositoryError(
            "No existing Haven repository found at the specified target".into(),
        ));
    }

    let master_key = open_repo_read_only(
        backend.as_ref(),
        req.encryption_enabled,
        req.passphrase.as_deref(),
    )
    .await?;
    let inv = load_manifest_inventory(backend.as_ref(), master_key.as_ref()).await?;
    if !inv.corrupt_manifests.is_empty() {
        let names: Vec<String> = inv.corrupt_manifests.iter().map(|(k, _)| k.clone()).collect();
        return Err(HavenError::IntegrityFailed(format!(
            "Repository contains unreadable snapshot manifest(s): {}",
            names.join(", ")
        )));
    }
    Ok(inv.snapshots)
}

/// Unified snapshot manifest consistency validation used by verify, restore, import, and prune (N07).
fn validate_snapshot_manifest(storage_key: &str, snap: &Snapshot) -> std::result::Result<(), String> {
    let expected_id = storage_key
        .rsplit('/')
        .next()
        .and_then(|f| f.strip_suffix(".snap"))
        .unwrap_or("");
    if snap.id.trim().is_empty() {
        return Err("snapshot id is empty".into());
    }
    if expected_id != snap.id {
        return Err(format!(
            "manifest key '{storage_key}' does not match internal snapshot id '{}'",
            snap.id
        ));
    }
    if snap.job_id.trim().is_empty() {
        return Err(format!("snapshot '{}' has empty job_id", snap.id));
    }
    let actual_files = snap.files.iter().filter(|f| !f.is_dir).count() as u64;
    if actual_files != snap.total_files {
        return Err(format!(
            "snapshot '{}' total_files mismatch (header {}, entries {actual_files})",
            snap.id, snap.total_files
        ));
    }
    let actual_bytes: u64 = snap
        .files
        .iter()
        .filter(|f| !f.is_dir && f.symlink_target.is_none())
        .map(|f| f.size)
        .sum();
    if actual_bytes != snap.total_bytes {
        return Err(format!(
            "snapshot '{}' total_bytes mismatch (header {}, entries {actual_bytes})",
            snap.id, snap.total_bytes
        ));
    }
    Ok(())
}

/// Load a full snapshot manifest (including file tree) strictly read-only from the storage backend.
pub async fn load_snapshot(job: &BackupJob, snapshot_id: &str) -> Result<Snapshot> {
    let backend = create_backend(&job.target)?;
    let master_key = open_repo_read_only(
        backend.as_ref(),
        job.encryption_enabled,
        job.passphrase.as_deref(),
    )
    .await?;
    let key = snapshot_storage_key(snapshot_id);
    let blob = backend.get(&key).await?;
    let decrypted = if let Some(ref mk) = master_key {
        mk.decrypt(&blob)?
    } else {
        blob
    };
    let raw = decompress_chunk(&decrypted)?;
    let snap: Snapshot = serde_json::from_slice(&raw)?;
    validate_snapshot_manifest(&key, &snap).map_err(HavenError::IntegrityFailed)?;
    Ok(snap)
}

struct ManifestInventory {
    snapshots: Vec<Snapshot>,
    corrupt_manifests: Vec<(String, String)>,
}

async fn load_manifest_inventory(
    backend: &dyn StorageBackend,
    master_key: Option<&MasterKey>,
) -> Result<ManifestInventory> {
    let keys = backend.list("snapshots").await?;
    let mut snapshots = Vec::new();
    let mut corrupt_manifests = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();

    for key in keys {
        if !key.ends_with(".snap") {
            continue;
        }
        let blob = match backend.get(&key).await {
            Ok(b) => b,
            Err(e) => {
                corrupt_manifests.push((key, format!("read failed: {e}")));
                continue;
            }
        };
        let decrypted = match master_key {
            Some(k) => match k.decrypt(&blob) {
                Ok(d) => d,
                Err(e) => {
                    corrupt_manifests.push((key, format!("decrypt failed: {e}")));
                    continue;
                }
            },
            None => blob,
        };
        let raw = match decompress_chunk(&decrypted) {
            Ok(r) => r,
            Err(e) => {
                corrupt_manifests.push((key, format!("decompress failed: {e}")));
                continue;
            }
        };
        match serde_json::from_slice::<Snapshot>(&raw) {
            Ok(snap) => {
                if let Err(reason) = validate_snapshot_manifest(&key, &snap) {
                    corrupt_manifests.push((key, reason));
                } else if !seen_ids.insert(snap.id.clone()) {
                    corrupt_manifests.push((key, format!("duplicate snapshot id '{}'", snap.id)));
                } else {
                    snapshots.push(snap);
                }
            }
            Err(e) => corrupt_manifests.push((key, format!("parse failed: {e}"))),
        }
    }
    snapshots.sort_by_key(|s| std::cmp::Reverse(s.created_at));
    Ok(ManifestInventory {
        snapshots,
        corrupt_manifests,
    })
}

/// List all valid snapshots currently present in the target repository (strictly read-only).
pub async fn list_repo_snapshots(job: &BackupJob) -> Result<Vec<Snapshot>> {
    let backend = create_backend(&job.target)?;
    let master_key = open_repo_read_only(
        backend.as_ref(),
        job.encryption_enabled,
        job.passphrase.as_deref(),
    )
    .await?;
    let inv = load_manifest_inventory(backend.as_ref(), master_key.as_ref()).await?;
    if !inv.corrupt_manifests.is_empty() {
        let details: Vec<String> = inv
            .corrupt_manifests
            .iter()
            .map(|(k, e)| format!("{k} ({e})"))
            .collect();
        return Err(HavenError::IntegrityFailed(format!(
            "Corrupt snapshot manifest(s) detected: {}",
            details.join("; ")
        )));
    }
    Ok(inv.snapshots)
}

/// List every historical version of a specific file path across all snapshots of a job.
pub async fn list_file_versions(job: &BackupJob, rel_path: &str) -> Result<Vec<FileVersionEntry>> {
    let snapshots = list_repo_snapshots(job).await?;
    let mut versions = Vec::new();
    for snap in snapshots {
        if !job.sources.is_empty() && snap.job_id != job.id {
            continue;
        }
        if let Some(entry) = snap.files.iter().find(|f| !f.is_dir && f.path == rel_path) {
            versions.push(FileVersionEntry {
                snapshot_id: snap.id,
                created_at: snap.created_at,
                backup_mode: snap.backup_mode,
                size: entry.size,
                modified_unix: entry.modified_unix,
                file_hash: entry.file_hash.clone(),
            });
        }
    }
    versions.sort_by_key(|v| std::cmp::Reverse(v.created_at));
    Ok(versions)
}

/// Reject absolute paths, drive prefixes, NUL bytes, `.`, and `..` in manifest paths (H15).
fn sanitize_relative_path(raw: &str) -> Result<PathBuf> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(HavenError::InvalidConfig(format!(
            "Invalid empty or NUL path in snapshot manifest: '{raw}'"
        )));
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(HavenError::InvalidConfig(format!(
            "Unsafe absolute path in snapshot manifest: '{raw}'"
        )));
    }
    // Reject Windows drive prefixes like `C:...` even when restoring on Unix.
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(HavenError::InvalidConfig(format!(
            "Unsafe drive-prefixed path in snapshot manifest: '{raw}'"
        )));
    }
    let mut clean = PathBuf::new();
    for seg in raw.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(HavenError::InvalidConfig(format!(
                "Path traversal ('..') blocked in snapshot manifest: '{raw}'"
            )));
        }
        let comp_path = Path::new(seg);
        let mut comps = comp_path.components();
        match (comps.next(), comps.next()) {
            (Some(Component::Normal(c)), None) => clean.push(c),
            _ => {
                return Err(HavenError::InvalidConfig(format!(
                    "Unsafe path component '{seg}' in snapshot manifest: '{raw}'"
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(HavenError::InvalidConfig(format!(
            "Normalized empty path in snapshot manifest: '{raw}'"
        )));
    }
    Ok(clean)
}

/// Walk each parent component inside `root` and refuse to traverse symlinks or Windows reparse points (H15).
fn ensure_no_symlink_traversal(root: &Path, rel: &Path, is_final_dir: bool) -> Result<PathBuf> {
    let mut cur = root.to_path_buf();
    let comps: Vec<_> = rel.components().collect();
    for (idx, comp) in comps.iter().enumerate() {
        let Component::Normal(part) = comp else {
            return Err(HavenError::InvalidConfig(format!(
                "Unsafe component in restore path '{}'",
                rel.display()
            )));
        };
        cur.push(part);
        let is_last = idx + 1 == comps.len();
        if is_last && !is_final_dir {
            break;
        }
        if let Ok(meta) = std::fs::symlink_metadata(&cur) {
            let is_reparse = is_windows_reparse_point(&meta);
            if meta.file_type().is_symlink() || is_reparse {
                return Err(HavenError::InvalidConfig(format!(
                    "Refusing to traverse symlink/reparse point inside restore destination: '{}'",
                    cur.display()
                )));
            }
        }
    }
    Ok(cur)
}

#[cfg(target_os = "windows")]
fn is_windows_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(target_os = "windows"))]
fn is_windows_reparse_point(_meta: &std::fs::Metadata) -> bool {
    false
}

fn resolve_restore_target_path(
    job: &BackupJob,
    snap: &Snapshot,
    entry_path: &str,
    dest_root: &Path,
    restore_to_original: bool,
    is_dir: bool,
) -> Result<(PathBuf, PathBuf)> {
    if !restore_to_original {
        let rel = sanitize_relative_path(entry_path)?;
        let target = ensure_no_symlink_traversal(dest_root, &rel, is_dir)?;
        return Ok((dest_root.to_path_buf(), target));
    }

    let (root_label, remainder) = match entry_path.split_once('/') {
        Some((r, rem)) => (r, Some(rem)),
        None => (entry_path, None),
    };
    let orig_root = snap.source_roots.get(root_label).ok_or_else(|| {
        HavenError::InvalidConfig(format!(
            "Original source path for '{root_label}' is not recorded in this snapshot"
        ))
    })?;
    let root_pb = PathBuf::from(orig_root);
    // Confirm the snapshot's recorded original root matches one of this job's configured sources (H15).
    let norm_orig = normalize_for_overlap(&root_pb);
    let root_authorized = job
        .sources
        .iter()
        .any(|s| normalize_for_overlap(Path::new(s)) == norm_orig);
    if !root_authorized {
        return Err(HavenError::InvalidConfig(format!(
            "Refusing restore-to-original: snapshot root '{orig_root}' does not match any locally configured source on this job"
        )));
    }
    match remainder {
        Some(rem) if !rem.is_empty() => {
            let rel = sanitize_relative_path(rem)?;
            let target = ensure_no_symlink_traversal(&root_pb, &rel, is_dir)?;
            Ok((root_pb, target))
        }
        _ => Ok((root_pb.clone(), root_pb)),
    }
}

/// Preview restore file count, byte size, and existing conflicts without writing to disk.
pub async fn dry_run_restore(job: &BackupJob, req: &RestoreRequest) -> Result<DryRunRestoreReport> {
    let snap = load_snapshot(job, &req.snapshot_id).await?;
    let dest_root = PathBuf::from(&req.destination);
    let mut total_files = 0u64;
    let mut total_bytes = 0u64;
    let mut conflicts_existing = 0u64;
    let mut sample_files = Vec::new();

    for entry in &snap.files {
        if entry.is_dir {
            continue;
        }
        if !req.paths.is_empty()
            && !req
                .paths
                .iter()
                .any(|p| entry.path == *p || entry.path.starts_with(&format!("{p}/")))
        {
            continue;
        }
        let (_, target_path) = resolve_restore_target_path(
            job,
            &snap,
            &entry.path,
            &dest_root,
            req.restore_to_original,
            false,
        )?;
        total_files += 1;
        total_bytes = total_bytes.saturating_add(entry.size);
        if target_path.exists() {
            conflicts_existing += 1;
        }
        if sample_files.len() < 40 {
            sample_files.push(target_path.to_string_lossy().to_string());
        }
    }

    let destination_preview = if req.restore_to_original {
        snap.source_roots
            .values()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        req.destination.clone()
    };

    Ok(DryRunRestoreReport {
        total_files,
        total_bytes,
        conflicts_existing,
        destination_preview,
        sample_files,
    })
}

/// Publish a fully fsynced temp file without ever removing an existing target before replacement (H16, S06).
fn publish_temp_file(
    tmp: &Path,
    target: &Path,
    conflict: ConflictStrategy,
) -> Result<Option<PathBuf>> {
    match conflict {
        ConflictStrategy::Overwrite => {
            crate::storage::local::atomic_replace(tmp, target)?;
            Ok(Some(target.to_path_buf()))
        }
        ConflictStrategy::Skip => match std::fs::hard_link(tmp, target) {
            Ok(()) => {
                let _ = std::fs::remove_file(tmp);
                Ok(Some(target.to_path_buf()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let _ = std::fs::remove_file(tmp);
                Ok(None)
            }
            Err(_) => {
                // Atomic fallback for filesystems without hard links: reserve slot with create_new(true) (S06).
                match std::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(target)
                {
                    Ok(reserved) => {
                        drop(reserved);
                        if let Err(e) = crate::storage::local::atomic_replace(tmp, target) {
                            let _ = std::fs::remove_file(target);
                            return Err(e);
                        }
                        Ok(Some(target.to_path_buf()))
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        let _ = std::fs::remove_file(tmp);
                        Ok(None)
                    }
                    Err(e) => Err(HavenError::Io(e)),
                }
            }
        },
        ConflictStrategy::Rename => {
            let mut candidate = target.to_path_buf();
            for i in 0..10_000 {
                if i > 0 {
                    candidate = indexed_renamed_path(target, i);
                }
                match std::fs::hard_link(tmp, &candidate) {
                    Ok(()) => {
                        let _ = std::fs::remove_file(tmp);
                        return Ok(Some(candidate));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(_) => match std::fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(&candidate)
                    {
                        Ok(reserved) => {
                            drop(reserved);
                            if let Err(e) = crate::storage::local::atomic_replace(tmp, &candidate) {
                                let _ = std::fs::remove_file(&candidate);
                                return Err(e);
                            }
                            return Ok(Some(candidate));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                        Err(e) => return Err(HavenError::Io(e)),
                    },
                }
            }
            Err(HavenError::Storage(format!(
                "Could not allocate unique destination filename for '{}'",
                target.display()
            )))
        }
    }
}

/// Restore selected paths (or entire snapshot) strictly read-only from storage with path confinement,
/// atomic replacement, symlink restoration, size+hash verification, high-res mtime, and safe permissions
/// (H09, H15, H16, H18, R12, S01, S06).
pub async fn restore_snapshot(job: &BackupJob, req: &RestoreRequest) -> Result<u64> {
    let backend = create_backend(&job.target)?;
    ensure_no_exclusive_lock_read_only(backend.as_ref()).await?;
    let master_key = open_repo_read_only(
        backend.as_ref(),
        job.encryption_enabled,
        job.passphrase.as_deref(),
    )
    .await?;
    let snap = load_snapshot(job, &req.snapshot_id).await?;
    let mut chunk_store = ChunkStore::load(backend.as_ref(), master_key.as_ref()).await?;
    let dest_root = PathBuf::from(&req.destination);
    if !req.restore_to_original {
        fs::create_dir_all(&dest_root).await?;
    }

    let mut restored_files: u64 = 0;

    for entry in &snap.files {
        if !req.paths.is_empty()
            && !req
                .paths
                .iter()
                .any(|p| entry.path == *p || entry.path.starts_with(&format!("{p}/")))
        {
            continue;
        }

        let (root_bound, target_path) = resolve_restore_target_path(
            job,
            &snap,
            &entry.path,
            &dest_root,
            req.restore_to_original,
            entry.is_dir,
        )?;
        if entry.is_dir {
            fs::create_dir_all(&target_path).await?;
            continue;
        }

        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).await?;
        }

        // Restore stored symbolic links as real links after verifying they stay confined inside root (H18, S06).
        if let Some(ref link_target) = entry.symlink_target {
            validate_safe_symlink_target(&root_bound, &target_path, link_target)?;
            if target_path.symlink_metadata().is_ok() {
                match req.conflict {
                    ConflictStrategy::Skip => continue,
                    ConflictStrategy::Overwrite => {
                        // Create new symlink at temp path first, then atomically replace target so
                        // existing target is never lost if symlink creation fails (S06).
                        let tmp_link = temp_restore_path(&target_path);
                        create_os_symlink(link_target, &tmp_link)?;
                        if let Err(e) = crate::storage::local::atomic_replace(&tmp_link, &target_path) {
                            let _ = std::fs::remove_file(&tmp_link);
                            return Err(e);
                        }
                        restored_files += 1;
                        continue;
                    }
                    ConflictStrategy::Rename => {
                        let alt = unique_renamed_path(&target_path);
                        create_os_symlink(link_target, &alt)?;
                        restored_files += 1;
                        continue;
                    }
                }
            }
            create_os_symlink(link_target, &target_path)?;
            restored_files += 1;
            continue;
        }

        if req.conflict == ConflictStrategy::Skip && target_path.exists() {
            continue;
        }

        let tmp_path = temp_restore_path(&target_path);
        let mut out_file = fs::File::create(&tmp_path).await?;
        let mut file_hasher = blake3::Hasher::new();
        let mut written_bytes: u64 = 0;

        let stream_res: Result<()> = async {
            for chunk_hash in &entry.chunks {
                let plain = read_and_verify_chunk(
                    backend.as_ref(),
                    &mut chunk_store,
                    master_key.as_ref(),
                    chunk_hash,
                )
                .await?;
                file_hasher.update(&plain);
                written_bytes = written_bytes.saturating_add(plain.len() as u64);
                out_file.write_all(&plain).await?;
            }
            out_file.flush().await?;
            out_file.sync_all().await?;
            Ok(())
        }
        .await;

        drop(out_file);
        if let Err(err) = stream_res {
            let _ = fs::remove_file(&tmp_path).await;
            return Err(err);
        }

        // R12: Enforce exact declared file size BEFORE publishing/overwriting destination target!
        if written_bytes != entry.size {
            let _ = fs::remove_file(&tmp_path).await;
            return Err(HavenError::IntegrityFailed(format!(
                "Restored file size mismatch for '{}' (expected {}, got {written_bytes})",
                entry.path, entry.size
            )));
        }

        if let Some(ref expected) = entry.file_hash {
            let actual = file_hasher.finalize().to_hex().to_string();
            if actual != *expected {
                let _ = fs::remove_file(&tmp_path).await;
                return Err(HavenError::IntegrityFailed(format!(
                    "Restored file hash mismatch for {}",
                    entry.path
                )));
            }
        }

        let published = publish_temp_file(&tmp_path, &target_path, req.conflict)?;
        let Some(final_path) = published else {
            continue;
        };

        // Restore original modification time (seconds + nanoseconds) and safe permissions (strip SUID/SGID/sticky!).
        if entry.modified_unix > 0 {
            if let Ok(f) = std::fs::File::options().write(true).open(&final_path) {
                let ts = UNIX_EPOCH
                    + Duration::new(entry.modified_unix as u64, entry.modified_nsec.min(999_999_999));
                let _ = f.set_modified(ts);
            }
        }
        #[cfg(unix)]
        if entry.permissions > 0 {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(
                &final_path,
                std::fs::Permissions::from_mode(entry.permissions & 0o0777),
            );
        }

        restored_files += 1;
    }

    Ok(restored_files)
}

fn validate_safe_symlink_target(
    dest_root: &Path,
    link_path: &Path,
    link_target: &str,
) -> Result<()> {
    let target_pb = Path::new(link_target);
    if target_pb.is_absolute() {
        return Err(HavenError::InvalidConfig(format!(
            "Unsafe absolute symlink target blocked during restore: '{link_target}'"
        )));
    }
    let parent = link_path.parent().unwrap_or(dest_root);
    let mut resolved = parent.to_path_buf();
    for comp in target_pb.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(p) => resolved.push(p),
            Component::ParentDir => {
                if !resolved.pop() {
                    return Err(HavenError::InvalidConfig(format!(
                        "Symlink target escapes destination root: '{link_target}'"
                    )));
                }
            }
            _ => {
                return Err(HavenError::InvalidConfig(format!(
                    "Unsafe symlink target blocked during restore: '{link_target}'"
                )));
            }
        }
    }
    if !resolved.starts_with(dest_root) {
        return Err(HavenError::InvalidConfig(format!(
            "Symlink target '{link_target}' escapes restore destination root"
        )));
    }
    Ok(())
}

fn create_os_symlink(target: &str, link_path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link_path)?;
        Ok(())
    }
    #[cfg(windows)]
    {
        let abs_target = link_path
            .parent()
            .map(|p| p.join(target))
            .unwrap_or_else(|| PathBuf::from(target));
        let res = if abs_target.is_dir() {
            std::os::windows::fs::symlink_dir(target, link_path)
        } else {
            std::os::windows::fs::symlink_file(target, link_path)
        };
        res.map_err(|e| {
            HavenError::Storage(format!(
                "Failed to create symlink '{}' -> '{target}' (Developer Mode or Admin may be required on Windows): {e}",
                link_path.display()
            ))
        })
    }
}

fn temp_restore_path(target: &Path) -> PathBuf {
    let fname = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    target.with_file_name(format!(".{fname}.{}.haven-tmp", Uuid::new_v4().simple()))
}

/// Verify integrity of all snapshots, manifests, indices, chunks, and full file reconstructions (H01, H08, H09, R13).
pub async fn verify_repository(job: &BackupJob) -> Result<VerifyReport> {
    verify_repository_sample(job, 100).await
}

/// Verify integrity of a random sample (`sample_percent`, 1..=100) of referenced chunks,
/// strictly read-only, reporting every unreadable manifest/index and verifying full file hashes at 100%.
/// An empty repository (0 snapshots) returns `empty_repository = true` and `ok = false` (R13).
pub async fn verify_repository_sample(job: &BackupJob, sample_percent: u8) -> Result<VerifyReport> {
    let started = Instant::now();
    let backend = create_backend(&job.target)?;
    ensure_no_exclusive_lock_read_only(backend.as_ref()).await?;
    let master_key = open_repo_read_only(
        backend.as_ref(),
        job.encryption_enabled,
        job.passphrase.as_deref(),
    )
    .await?;
    let inv = load_manifest_inventory(backend.as_ref(), master_key.as_ref()).await?;
    let mut chunk_store = ChunkStore::load(backend.as_ref(), master_key.as_ref()).await?;

    let mut corrupt_manifests: Vec<String> = inv
        .corrupt_manifests
        .iter()
        .map(|(k, e)| format!("{k}: {e}"))
        .collect();
    for idx_key in &chunk_store.corrupt_indices {
        corrupt_manifests.push(format!("{idx_key}: corrupt pack index"));
    }

    let mut needed_chunks: Vec<String> = {
        let mut set = HashSet::new();
        for s in &inv.snapshots {
            for f in &s.files {
                for h in &f.chunks {
                    set.insert(h.clone());
                }
            }
        }
        set.into_iter().collect()
    };

    let pct = sample_percent.clamp(1, 100) as usize;
    if pct < 100 && !needed_chunks.is_empty() {
        needed_chunks.shuffle(&mut rand::thread_rng());
        let target_len = (needed_chunks.len() * pct).div_ceil(100);
        needed_chunks.truncate(target_len.max(1));
    }

    let mut missing = Vec::new();
    let mut corrupted = Vec::new();
    let mut verified_chunk_hashes: HashSet<String> = HashSet::new();

    for hash in &needed_chunks {
        if !chunk_store.contains(hash) {
            missing.push(hash.clone());
            continue;
        }
        match read_and_verify_chunk(backend.as_ref(), &mut chunk_store, master_key.as_ref(), hash).await {
            Ok(_) => {
                verified_chunk_hashes.insert(hash.clone());
            }
            Err(HavenError::Storage(_)) => missing.push(hash.clone()),
            Err(_) => corrupted.push(hash.clone()),
        }
    }

    // At 100% verification, logically reconstruct every regular file in order and verify length + file_hash (H01).
    let mut file_errors = Vec::new();
    if pct == 100 {
        for snap in &inv.snapshots {
            for entry in &snap.files {
                if entry.is_dir || entry.symlink_target.is_some() {
                    continue;
                }
                if entry.chunks.iter().any(|h| !verified_chunk_hashes.contains(h)) {
                    file_errors.push(format!(
                        "{}:{} missing or corrupt chunk(s)",
                        snap.id, entry.path
                    ));
                    continue;
                }
                let mut hasher = blake3::Hasher::new();
                let mut total_len = 0u64;
                let mut failed = false;
                for h in &entry.chunks {
                    let Ok(plain) = read_and_verify_chunk(
                        backend.as_ref(),
                        &mut chunk_store,
                        master_key.as_ref(),
                        h,
                    )
                    .await
                    else {
                        failed = true;
                        break;
                    };
                    total_len = total_len.saturating_add(plain.len() as u64);
                    hasher.update(&plain);
                }
                if failed {
                    file_errors.push(format!(
                        "{}:{} read failed during reconstruction",
                        snap.id, entry.path
                    ));
                    continue;
                }
                if total_len != entry.size {
                    file_errors.push(format!(
                        "{}:{} size mismatch (expected {}, got {total_len})",
                        snap.id, entry.path, entry.size
                    ));
                    continue;
                }
                if let Some(ref expected_hash) = entry.file_hash {
                    let actual = hasher.finalize().to_hex().to_string();
                    if actual != *expected_hash {
                        file_errors.push(format!(
                            "{}:{} file hash mismatch",
                            snap.id, entry.path
                        ));
                    }
                }
            }
        }
    }

    // K01: Re-check that no exclusive lock was acquired concurrently during verification.
    ensure_no_exclusive_lock_read_only(backend.as_ref()).await?;

    let owned_snapshots: Vec<&Snapshot> = inv
        .snapshots
        .iter()
        .filter(|s| s.job_id == job.id)
        .collect();
    let owned_snapshots_checked = owned_snapshots.len();
    let partial_snapshots: Vec<String> = owned_snapshots
        .iter()
        .filter(|s| !s.partial_errors.is_empty())
        .map(|s| s.id.clone())
        .collect();
    let owned_complete_snapshots = owned_snapshots_checked.saturating_sub(partial_snapshots.len());

    let empty_repository = inv.snapshots.is_empty() && corrupt_manifests.is_empty();
    // R13 & N08: An empty target, a job with 0 owned snapshots, or a job with ONLY partial
    // snapshots is NOT a complete verified backup (`ok = false`).
    let ok = !empty_repository
        && owned_complete_snapshots > 0
        && missing.is_empty()
        && corrupted.is_empty()
        && corrupt_manifests.is_empty()
        && file_errors.is_empty();

    Ok(VerifyReport {
        job_id: job.id.clone(),
        snapshots_checked: inv.snapshots.len(),
        owned_snapshots_checked,
        owned_complete_snapshots,
        partial_snapshots,
        chunks_checked: needed_chunks.len(),
        chunks_missing: missing,
        chunks_corrupted: corrupted,
        corrupt_manifests,
        file_errors,
        empty_repository,
        ok,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

/// Shared chunk read + decrypt + decompress + BLAKE3 verify helper used across verify, restore,
/// full-backup healing, replication, and prune pre-flight checks (R01, R05, R06, R12).
async fn read_and_verify_chunk(
    backend: &dyn StorageBackend,
    chunk_store: &mut ChunkStore,
    master_key: Option<&MasterKey>,
    expected_hash: &str,
) -> Result<Vec<u8>> {
    // Try every known copy of the chunk (a healed duplicate may coexist with a corrupt one).
    let mut attempts = 0usize;
    loop {
        match read_and_verify_chunk_once(backend, chunk_store, master_key, expected_hash).await {
            Ok(p) => return Ok(p),
            Err(e) => {
                attempts += 1;
                if attempts > 8 || !chunk_store.rotate_location(expected_hash) {
                    return Err(e);
                }
            }
        }
    }
}

async fn read_and_verify_chunk_once(
    backend: &dyn StorageBackend,
    chunk_store: &mut ChunkStore,
    master_key: Option<&MasterKey>,
    expected_hash: &str,
) -> Result<Vec<u8>> {
    let blob = chunk_store.read_chunk_blob(backend, expected_hash).await?;
    let decrypted = if let Some(key) = master_key {
        key.decrypt(&blob)?
    } else {
        blob
    };
    let plain = decompress_chunk(&decrypted)?;
    let actual = blake3::hash(&plain).to_hex().to_string();
    if actual != expected_hash {
        return Err(HavenError::IntegrityFailed(format!(
            "Chunk hash mismatch for {expected_hash}"
        )));
    }
    Ok(plain)
}

/// Strictly verify that every file in a snapshot can be reconstructed in full (chunks, sizes, file_hash).
async fn verify_snapshot_readable(
    backend: &dyn StorageBackend,
    chunk_store: &mut ChunkStore,
    master_key: Option<&MasterKey>,
    snap: &Snapshot,
) -> Result<()> {
    for entry in &snap.files {
        if entry.is_dir || entry.symlink_target.is_some() {
            continue;
        }
        let mut hasher = blake3::Hasher::new();
        let mut total_len = 0u64;
        for h in &entry.chunks {
            let plain = read_and_verify_chunk(backend, chunk_store, master_key, h).await?;
            total_len = total_len.saturating_add(plain.len() as u64);
            hasher.update(&plain);
        }
        if total_len != entry.size {
            return Err(HavenError::IntegrityFailed(format!(
                "Snapshot {} file '{}' size mismatch (expected {}, got {total_len})",
                snap.id, entry.path, entry.size
            )));
        }
        if let Some(ref expected_hash) = entry.file_hash {
            let actual = hasher.finalize().to_hex().to_string();
            if actual != *expected_hash {
                return Err(HavenError::IntegrityFailed(format!(
                    "Snapshot {} file '{}' hash mismatch",
                    snap.id, entry.path
                )));
            }
        }
    }
    Ok(())
}

/// Strictly validate a disk image manifest by typed schema (`DiskImageManifest`) and collect all referenced chunk hashes (R09).
fn validate_and_collect_image_chunks(
    ikey: &str,
    raw: &[u8],
    out: &mut HashSet<String>,
) -> Result<()> {
    let manifest: crate::disks::DiskImageManifest = serde_json::from_slice(raw).map_err(|e| {
        HavenError::IntegrityFailed(format!(
            "Aborting prune (0 deletions): invalid image manifest schema '{ikey}': {e}"
        ))
    })?;
    if manifest.format_version != 1
        || manifest.image_id.trim().is_empty()
        || manifest.blake3_digest.len() != 64
        || !manifest
            .blake3_digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        return Err(HavenError::IntegrityFailed(format!(
            "Aborting prune (0 deletions): incomplete or unsupported image manifest '{ikey}'"
        )));
    }
    let mut sum_bytes = 0u64;
    for ext in &manifest.extents {
        match ext {
            crate::disks::ImageExtent::Zero { length } => {
                sum_bytes = sum_bytes.saturating_add(*length);
            }
            crate::disks::ImageExtent::Chunk { hash, raw_len } => {
                if *raw_len == 0
                    || hash.len() != 64
                    || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err(HavenError::IntegrityFailed(format!(
                        "Aborting prune (0 deletions): invalid chunk extent in image manifest '{ikey}'"
                    )));
                }
                sum_bytes = sum_bytes.saturating_add(*raw_len);
                out.insert(hash.clone());
            }
        }
    }
    if sum_bytes != manifest.total_bytes {
        return Err(HavenError::IntegrityFailed(format!(
            "Aborting prune (0 deletions): image manifest '{ikey}' extent sum ({sum_bytes}) != total_bytes ({})",
            manifest.total_bytes
        )));
    }
    Ok(())
}

const REPO_INVENTORY_KEY: &str = "repo_inventory.json";

#[derive(Debug, Default, Serialize, Deserialize)]
struct RepoInventoryLedger {
    #[serde(default)]
    known_snapshots: HashSet<String>,
    #[serde(default)]
    reclaimable_chunks: HashSet<String>,
}

async fn load_inventory_ledger(backend: &dyn StorageBackend) -> Result<Option<RepoInventoryLedger>> {
    if !backend.exists(REPO_INVENTORY_KEY).await? {
        return Ok(None);
    }
    let raw = backend.get(REPO_INVENTORY_KEY).await?;
    let ledger: RepoInventoryLedger = serde_json::from_slice(&raw).map_err(|e| {
        HavenError::IntegrityFailed(format!("Corrupt repository inventory ledger: {e}"))
    })?;
    Ok(Some(ledger))
}

async fn save_inventory_ledger(
    backend: &dyn StorageBackend,
    ledger: &RepoInventoryLedger,
) -> Result<()> {
    let raw = serde_json::to_vec_pretty(ledger)?;
    backend.put(REPO_INVENTORY_KEY, raw).await
}

async fn record_committed_snapshot(backend: &dyn StorageBackend, snapshot_id: &str) -> Result<()> {
    let mut ledger = load_inventory_ledger(backend).await?.unwrap_or_default();
    ledger.known_snapshots.insert(snapshot_id.to_string());
    save_inventory_ledger(backend, &ledger).await
}

async fn record_deleted_snapshot(
    backend: &dyn StorageBackend,
    snapshot_id: &str,
    chunk_hashes: impl IntoIterator<Item = String>,
) -> Result<()> {
    let mut ledger = load_inventory_ledger(backend).await?.unwrap_or_default();
    ledger.known_snapshots.remove(snapshot_id);
    for h in chunk_hashes {
        ledger.reclaimable_chunks.insert(h);
    }
    save_inventory_ledger(backend, &ledger).await
}

/// Apply owner-isolated, chain-safe, image-safe GFS retention pruning and verified repack-before-delete
/// (H02, H04, H05, H09, H10, H13, H17, H33, R01–R04, R09, S01–S02, N03–N06, N12, K02).
pub async fn prune_repository(job: &BackupJob) -> Result<PruneReport> {
    if job.read_only || job.sources.is_empty() {
        return Err(HavenError::InvalidConfig(
            "Imported disaster-recovery repository view is read-only; pruning is blocked".into(),
        ));
    }
    let started = Instant::now();
    let backend = create_backend(&job.target)?;
    enforce_repo_not_append_only(backend.as_ref(), job, "pruning").await?;
    let repo_lock = RepoLockGuard::acquire(Arc::clone(&backend), true).await?;

    let res = prune_repository_locked(job, backend.as_ref(), &repo_lock, started).await;
    repo_lock.release().await;
    res
}

async fn prune_repository_locked(
    job: &BackupJob,
    backend: &dyn StorageBackend,
    repo_lock: &RepoLockGuard,
    started: Instant,
) -> Result<PruneReport> {
    let master_key = open_repo_read_only(
        backend,
        job.encryption_enabled,
        job.passphrase.as_deref(),
    )
    .await?;
    let inv = load_manifest_inventory(backend, master_key.as_ref()).await?;
    if !inv.corrupt_manifests.is_empty() {
        let names: Vec<String> = inv.corrupt_manifests.iter().map(|(k, _)| k.clone()).collect();
        return Err(HavenError::IntegrityFailed(format!(
            "Aborting prune (0 deletions): unreadable snapshot manifest(s) detected: {}",
            names.join(", ")
        )));
    }

    // N05: Compare visible snapshot listing against the persistent inventory ledger if present.
    // Any missing previously-committed snapshot manifest aborts prune with zero deletions.
    let mut ledger_opt = load_inventory_ledger(backend).await?;
    if let Some(ref ledger) = ledger_opt {
        let visible_ids: HashSet<&str> = inv.snapshots.iter().map(|s| s.id.as_str()).collect();
        let missing_known: Vec<&str> = ledger
            .known_snapshots
            .iter()
            .filter(|id| !visible_ids.contains(id.as_str()))
            .map(String::as_str)
            .collect();
        if !missing_known.is_empty() {
            return Err(HavenError::IntegrityFailed(format!(
                "Aborting prune (0 deletions): expected snapshot manifest(s) missing from repository listing: {}",
                missing_known.join(", ")
            )));
        }
    }

    let mut chunk_store = ChunkStore::load(backend, master_key.as_ref()).await?;
    if !chunk_store.corrupt_indices.is_empty() {
        return Err(HavenError::IntegrityFailed(format!(
            "Aborting prune (0 deletions): corrupt pack index(es) detected: {}",
            chunk_store.corrupt_indices.join(", ")
        )));
    }

    // N12: If orphaned indices exist (backing `.pack` missing), check whether every snapshot in the
    // repository is already 100% readable via live healed packs. If so, safely quarantine the
    // superseded `.idx` files instead of permanently blocking maintenance; otherwise abort!
    if !chunk_store.missing_packs.is_empty() {
        for s in &inv.snapshots {
            if let Err(e) = verify_snapshot_readable(backend, &mut chunk_store, master_key.as_ref(), s).await {
                return Err(HavenError::IntegrityFailed(format!(
                    "Aborting prune (0 deletions): missing backing packfile(s) detected ({}) and snapshot '{}' is not fully readable: {e}",
                    chunk_store.missing_packs.join(", "),
                    s.id
                )));
            }
        }
        repo_lock.check_lease()?;
        for orphan in &chunk_store.orphaned_indices {
            let idx_key = pack_index_key(&orphan.pack_id);
            let quarantine_key = format!("quarantine/index/{}.idx", orphan.pack_id);
            if let Ok(raw) = backend.get(&idx_key).await {
                backend.put(&quarantine_key, raw).await?;
                backend.delete(&idx_key).await?;
            }
        }
        chunk_store.missing_packs.clear();
        chunk_store.orphaned_indices.clear();
    }

    let all_chunk_keys = backend.list("chunks").await?;
    // R03: Refuse to wipe unindexed packs/chunks when no snapshot manifests are visible (e.g. missing/renamed snapshots dir).
    if inv.snapshots.is_empty()
        && (!chunk_store.packs.is_empty()
            || !chunk_store.missing_packs.is_empty()
            || !all_chunk_keys.is_empty())
    {
        return Err(HavenError::IntegrityFailed(
            "Aborting prune (0 deletions): snapshot inventory is empty while data packs/chunks still exist on storage"
                .into(),
        ));
    }

    // R09: Strictly validate every disk image manifest by typed schema before any deletion.
    let mut protected_image_chunks: HashSet<String> = HashSet::new();
    let image_keys = backend.list("images").await?;
    for ikey in image_keys {
        if !ikey.ends_with(".manifest.json") {
            continue;
        }
        let raw = backend.get(&ikey).await.map_err(|e| {
            HavenError::IntegrityFailed(format!(
                "Aborting prune (0 deletions): cannot read image manifest '{ikey}': {e}"
            ))
        })?;
        validate_and_collect_image_chunks(&ikey, &raw, &mut protected_image_chunks)?;
    }

    // Partition snapshots by owner job_id so one job NEVER deletes another job's snapshots (H05).
    let mut owned: Vec<&Snapshot> = Vec::new();
    let mut foreign: Vec<&Snapshot> = Vec::new();
    for s in &inv.snapshots {
        if s.job_id == job.id {
            owned.push(s);
        } else {
            foreign.push(s);
        }
    }

    // R01, R04, N03, N04:
    // - Transient I/O or storage read errors (e.g. temporarily locked packfile) MUST abort prune with 0 deletions (N03).
    // - Retention policy is evaluated on COMPLETE, VERIFIED-READABLE snapshots so partial/damaged snapshots
    //   never displace the last complete snapshot (R01, R04).
    // - Partial snapshots and damaged snapshots with recoverable files are NEVER silently deleted by retention (N04).
    let mut complete_healthy: Vec<&Snapshot> = Vec::new();
    let mut protected_non_complete: HashSet<String> = HashSet::new();
    for s in &owned {
        match verify_snapshot_readable(backend, &mut chunk_store, master_key.as_ref(), s).await {
            Ok(()) => {
                if s.partial_errors.is_empty() {
                    complete_healthy.push(*s);
                } else {
                    protected_non_complete.insert(s.id.clone());
                }
            }
            Err(HavenError::Io(e)) => {
                return Err(HavenError::IntegrityFailed(format!(
                    "Aborting prune (0 deletions): transient I/O error reading snapshot '{}': {e}",
                    s.id
                )));
            }
            Err(HavenError::Storage(e)) => {
                return Err(HavenError::IntegrityFailed(format!(
                    "Aborting prune (0 deletions): storage read error verifying snapshot '{}': {e}",
                    s.id
                )));
            }
            Err(_) => {
                // Damaged snapshot: preserve its manifest and any still-intact chunks for individual file rescue (N04).
                protected_non_complete.insert(s.id.clone());
            }
        }
    }

    if !owned.is_empty() && complete_healthy.is_empty() {
        return Err(HavenError::IntegrityFailed(
            "Aborting prune (0 deletions): no complete, readable snapshot exists for this job"
                .into(),
        ));
    }

    let mut keep_owned_ids = select_retained_snapshots_refs(&complete_healthy, &job.retention);
    for id in &protected_non_complete {
        keep_owned_ids.insert(id.clone());
    }

    // Double-check every retained complete healthy snapshot is still readable before deleting anything (R01).
    for s in &complete_healthy {
        if keep_owned_ids.contains(&s.id) {
            verify_snapshot_readable(backend, &mut chunk_store, master_key.as_ref(), s)
                .await
                .map_err(|e| {
                    HavenError::IntegrityFailed(format!(
                        "Aborting prune (0 deletions): retained snapshot '{}' failed pre-prune verification: {e}",
                        s.id
                    ))
                })?;
        }
    }

    // Chain safety: never delete a Full baseline still referenced by any retained owned snapshot.
    let by_id: HashMap<&str, &Snapshot> = owned.iter().map(|s| (s.id.as_str(), *s)).collect();
    let protected_bases: Vec<String> = keep_owned_ids
        .iter()
        .filter_map(|id| by_id.get(id.as_str()))
        .filter_map(|s| s.base_full_snapshot_id.clone())
        .collect();
    for base in protected_bases {
        keep_owned_ids.insert(base);
    }

    // Protect all chunks referenced by: kept owned snapshots + ALL foreign snapshots + ALL disk images.
    let mut referenced_chunks: HashSet<String> = protected_image_chunks;
    for snap in &foreign {
        for f in &snap.files {
            for h in &f.chunks {
                referenced_chunks.insert(h.clone());
            }
        }
    }

    let mut snaps_to_delete: Vec<String> = Vec::new();
    // N05: Only chunks explicitly dereferenced by snapshots being deleted in this prune (or
    // tombstoned by a prior explicit `delete_snapshot`) are eligible for reclamation. Unexplained
    // packs or legacy loose chunks (e.g. from temporarily offline manifests/images) are NEVER deleted!
    let mut reclaimable_chunks: HashSet<String> = ledger_opt
        .as_ref()
        .map(|l| l.reclaimable_chunks.clone())
        .unwrap_or_default();
    for snap in &owned {
        if keep_owned_ids.contains(&snap.id) {
            for f in &snap.files {
                for h in &f.chunks {
                    referenced_chunks.insert(h.clone());
                }
            }
        } else {
            snaps_to_delete.push(snap.id.clone());
            for f in &snap.files {
                for h in &f.chunks {
                    reclaimable_chunks.insert(h.clone());
                }
            }
        }
    }
    reclaimable_chunks.retain(|h| !referenced_chunks.contains(h));

    // S02 Phase 1: Plan & execute ALL packfile repacks BEFORE deleting ANY manifest, chunk, or old pack!
    let pack_indices: Vec<_> = chunk_store.packs.values().cloned().collect();
    let mut repacker = PackWriter::new();
    let mut expected_repacked_hashes: HashSet<String> = HashSet::new();
    let mut dead_packs_to_delete: Vec<(String, usize, u64)> = Vec::new();
    let mut repacked_old_packs: Vec<(String, usize, u64)> = Vec::new();

    for index in pack_indices {
        let total = index.entries.len();
        if total == 0 {
            continue;
        }
        // Only treat an entry as dead if it is NOT referenced AND was explicitly dereferenced (N05).
        let live_entries: Vec<_> = index
            .entries
            .iter()
            .filter(|e| referenced_chunks.contains(&e.hash) || !reclaimable_chunks.contains(&e.hash))
            .cloned()
            .collect();
        let dead_count = total - live_entries.len();
        if dead_count == 0 {
            continue;
        }
        if live_entries.is_empty() {
            let sz = backend
                .get(&pack_data_key(&index.pack_id))
                .await
                .map(|d| d.len() as u64)
                .unwrap_or(0);
            dead_packs_to_delete.push((index.pack_id, total, sz));
        } else if dead_count * 2 > total {
            let old_pack_bytes = chunk_store
                .read_pack_bytes(backend, &index.pack_id)
                .await
                .map_err(|e| {
                    HavenError::IntegrityFailed(format!(
                        "Aborting repack (0 deletions, old pack '{}' preserved): read failed: {e}",
                        index.pack_id
                    ))
                })?;
            let old_len = old_pack_bytes.len() as u64;
            let mut live_len = 0u64;
            let mut verified_blobs: Vec<(String, Vec<u8>)> = Vec::with_capacity(live_entries.len());

            for entry in &live_entries {
                let start = entry.offset as usize;
                let end = start.saturating_add(entry.length as usize);
                if end > old_pack_bytes.len() {
                    return Err(HavenError::IntegrityFailed(format!(
                        "Aborting repack (0 deletions, old pack '{}' preserved): live entry '{}' out of bounds",
                        index.pack_id, entry.hash
                    )));
                }
                let blob = old_pack_bytes[start..end].to_vec();
                let dec = match master_key {
                    Some(ref k) => k.decrypt(&blob)?,
                    None => blob.clone(),
                };
                let plain = decompress_chunk(&dec)?;
                let actual = blake3::hash(&plain).to_hex().to_string();
                if actual != entry.hash {
                    return Err(HavenError::IntegrityFailed(format!(
                        "Aborting repack (0 deletions, old pack '{}' preserved): live chunk '{}' hash mismatch",
                        index.pack_id, entry.hash
                    )));
                }
                live_len = live_len.saturating_add(blob.len() as u64);
                verified_blobs.push((entry.hash.clone(), blob));
            }

            for (hash, blob) in verified_blobs {
                expected_repacked_hashes.insert(hash.clone());
                repacker
                    .push(
                        hash,
                        blob,
                        backend,
                        master_key.as_ref(),
                        &mut chunk_store,
                        0,
                    )
                    .await?;
            }
            repacked_old_packs.push((
                index.pack_id,
                dead_count,
                old_len.saturating_sub(live_len),
            ));
        }
    }

    repacker
        .finish(backend, master_key.as_ref(), &mut chunk_store, 0)
        .await?;

    // S02 & K02 Phase 2: Read-back & cryptographically verify EVERY newly repacked `.pack` and `.idx`,
    // AND assert completeness against `expected_repacked_hashes` and `pack_id` before any deletion!
    let mut verified_repacked_hashes: HashSet<String> = HashSet::new();
    for new_pid in &repacker.touched_packs {
        let idx_raw = backend.get(&pack_index_key(new_pid)).await.map_err(|e| {
            HavenError::IntegrityFailed(format!(
                "Aborting prune (0 deletions): cannot read back new pack index '{new_pid}': {e}"
            ))
        })?;
        let idx_dec = match master_key {
            Some(ref k) => k.decrypt(&idx_raw)?,
            None => idx_raw,
        };
        let idx_json = decompress_chunk(&idx_dec)?;
        let new_index: crate::pack::PackIndex = serde_json::from_slice(&idx_json)?;
        if new_index.pack_id != *new_pid {
            return Err(HavenError::IntegrityFailed(format!(
                "Aborting prune (0 deletions): repacked index pack_id '{}' does not match key '{new_pid}'",
                new_index.pack_id
            )));
        }
        let pack_raw = backend.get(&pack_data_key(new_pid)).await.map_err(|e| {
            HavenError::IntegrityFailed(format!(
                "Aborting prune (0 deletions): cannot read back new pack '{new_pid}': {e}"
            ))
        })?;
        for entry in &new_index.entries {
            let start = entry.offset as usize;
            let end = start.saturating_add(entry.length as usize);
            if end > pack_raw.len() {
                return Err(HavenError::IntegrityFailed(format!(
                    "Aborting prune (0 deletions): repacked chunk '{}' out of bounds in '{new_pid}'",
                    entry.hash
                )));
            }
            let blob = &pack_raw[start..end];
            let dec = match master_key {
                Some(ref k) => k.decrypt(blob)?,
                None => blob.to_vec(),
            };
            let plain = decompress_chunk(&dec)?;
            let actual = blake3::hash(&plain).to_hex().to_string();
            if actual != entry.hash {
                return Err(HavenError::IntegrityFailed(format!(
                    "Aborting prune (0 deletions): repacked chunk '{}' failed read-back BLAKE3 check",
                    entry.hash
                )));
            }
            verified_repacked_hashes.insert(entry.hash.clone());
        }
    }
    if !expected_repacked_hashes.is_subset(&verified_repacked_hashes) {
        return Err(HavenError::IntegrityFailed(format!(
            "Aborting prune (0 deletions): repacked indices are missing {} expected chunk(s)",
            expected_repacked_hashes.difference(&verified_repacked_hashes).count()
        )));
    }

    // K01: Verify we still hold a healthy lock lease right before starting deletions.
    repo_lock.check_lease()?;

    // R02 Phase 3: Delete expired manifests FIRST; if ANY manifest deletion fails, STOP immediately
    // before deleting ANY chunk or pack so surviving manifests NEVER lose their backing data!
    let mut deletion_errors = Vec::new();
    let mut removed_snaps = 0usize;
    let mut deleted_snap_ids: Vec<String> = Vec::new();
    for sid in &snaps_to_delete {
        match backend.delete(&snapshot_storage_key(sid)).await {
            Ok(()) => {
                removed_snaps += 1;
                deleted_snap_ids.push(sid.clone());
            }
            Err(e) => {
                deletion_errors.push(format!("snapshot {sid}: {e}"));
                // Update ledger for any manifests already deleted before aborting data deletion.
                if let Some(ref mut ledger) = ledger_opt {
                    for d in &deleted_snap_ids {
                        ledger.known_snapshots.remove(d);
                    }
                    let _ = save_inventory_ledger(backend, ledger).await;
                }
                let _ = load_manifest_inventory(backend, master_key.as_ref()).await;
                return Err(HavenError::Storage(format!(
                    "Prune stopped before deleting data blocks because snapshot manifest deletion failed: {}",
                    deletion_errors.join("; ")
                )));
            }
        }
    }

    // Phase 4: All targeted manifests are confirmed gone — now delete explicitly reclaimable loose chunks
    // and old packs, counting `chunks_removed` and `bytes_reclaimed` ONLY after confirmed successful deletion (R02, N05).
    let mut chunks_removed = 0usize;
    let mut bytes_reclaimed = 0u64;

    for key in all_chunk_keys {
        if let Some(hash) = key.rsplit('/').next() {
            if !referenced_chunks.contains(hash) && reclaimable_chunks.contains(hash) {
                let sz = backend
                    .get(&key)
                    .await
                    .map(|d| d.len() as u64)
                    .unwrap_or(0);
                match backend.delete(&key).await {
                    Ok(()) => {
                        chunks_removed += 1;
                        bytes_reclaimed = bytes_reclaimed.saturating_add(sz);
                    }
                    Err(e) => deletion_errors.push(format!("chunk {key}: {e}")),
                }
            }
        }
    }

    for (old_id, dead_cnt, reclaim_sz) in dead_packs_to_delete
        .into_iter()
        .chain(repacked_old_packs)
    {
        let idx_res = backend.delete(&pack_index_key(&old_id)).await;
        let data_res = backend.delete(&pack_data_key(&old_id)).await;
        match (idx_res, data_res) {
            (Ok(()), Ok(())) => {
                chunks_removed += dead_cnt;
                bytes_reclaimed = bytes_reclaimed.saturating_add(reclaim_sz);
            }
            (r1, r2) => {
                if let Err(e) = r1 {
                    deletion_errors.push(format!("index {old_id}: {e}"));
                }
                if let Err(e) = r2 {
                    deletion_errors.push(format!("pack {old_id}: {e}"));
                }
            }
        }
    }

    if let Some(ref mut ledger) = ledger_opt {
        for d in &deleted_snap_ids {
            ledger.known_snapshots.remove(d);
        }
        if deletion_errors.is_empty() {
            ledger.reclaimable_chunks.clear();
        }
        let _ = save_inventory_ledger(backend, ledger).await;
    }

    Ok(PruneReport {
        job_id: job.id.clone(),
        snapshots_removed: removed_snaps,
        snapshots_kept: keep_owned_ids.len(),
        chunks_removed,
        bytes_reclaimed,
        deletion_errors,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

/// Delete a single snapshot from the backend repository after verifying repository policy,
/// read-only import status, and snapshot ownership (`snap.job_id == job.id`) (R11, H33, N06).
pub async fn delete_snapshot(job: &BackupJob, snapshot_id: &str) -> Result<()> {
    if job.read_only || job.sources.is_empty() {
        return Err(HavenError::InvalidConfig(
            "Imported disaster-recovery repository view is read-only; snapshot deletion is blocked"
                .into(),
        ));
    }
    let backend = create_backend(&job.target)?;
    enforce_repo_not_append_only(backend.as_ref(), job, "deleting snapshots").await?;
    let repo_lock = RepoLockGuard::acquire(Arc::clone(&backend), true).await?;

    let res: Result<()> = async {
        let master_key = open_repo_read_only(
            backend.as_ref(),
            job.encryption_enabled,
            job.passphrase.as_deref(),
        )
        .await?;
        let key = snapshot_storage_key(snapshot_id);
        let blob = backend.get(&key).await?;
        let decrypted = if let Some(ref k) = master_key {
            k.decrypt(&blob)?
        } else {
            blob
        };
        let raw = decompress_chunk(&decrypted)?;
        let snap: Snapshot = serde_json::from_slice(&raw)?;
        if snap.job_id != job.id {
            return Err(HavenError::InvalidConfig(format!(
                "Refusing to delete snapshot '{snapshot_id}': owned by job '{}', not '{}'",
                snap.job_id, job.id
            )));
        }
        let chunks: Vec<String> = snap
            .files
            .iter()
            .flat_map(|f| f.chunks.iter().cloned())
            .collect();
        backend.delete(&key).await?;
        let _ = record_deleted_snapshot(backend.as_ref(), snapshot_id, chunks).await;
        Ok(())
    }
    .await;

    repo_lock.release().await;
    res
}

fn select_retained_snapshots_refs(
    snapshots: &[&Snapshot],
    policy: &RetentionPolicy,
) -> HashSet<String> {
    let mut kept = HashSet::new();
    let all_zero = policy.keep_last == 0
        && policy.keep_daily == 0
        && policy.keep_weekly == 0
        && policy.keep_monthly == 0
        && policy.keep_yearly == 0;
    // Safety floor (H10): an all-zero retention policy NEVER deletes the last remaining snapshot.
    if all_zero {
        if let Some(newest) = snapshots.first() {
            kept.insert(newest.id.clone());
        }
        return kept;
    }

    for s in snapshots.iter().take(policy.keep_last) {
        kept.insert(s.id.clone());
    }

    let mut daily: HashMap<(i32, u32), String> = HashMap::new();
    let mut weekly: HashMap<(i32, u32), String> = HashMap::new();
    let mut monthly: HashMap<(i32, u32), String> = HashMap::new();
    let mut yearly: HashMap<i32, String> = HashMap::new();

    for s in snapshots {
        let dt = s.created_at;
        daily
            .entry((dt.year(), dt.ordinal()))
            .or_insert_with(|| s.id.clone());
        let iso = dt.iso_week();
        weekly
            .entry((iso.year(), iso.week()))
            .or_insert_with(|| s.id.clone());
        monthly
            .entry((dt.year(), dt.month()))
            .or_insert_with(|| s.id.clone());
        yearly.entry(dt.year()).or_insert_with(|| s.id.clone());
    }

    for (_, id) in take_newest(daily, policy.keep_daily) {
        kept.insert(id);
    }
    for (_, id) in take_newest(weekly, policy.keep_weekly) {
        kept.insert(id);
    }
    for (_, id) in take_newest(monthly, policy.keep_monthly) {
        kept.insert(id);
    }
    let mut years: Vec<(i32, String)> = yearly.into_iter().collect();
    years.sort_by_key(|y| std::cmp::Reverse(y.0));
    for (_, id) in years.into_iter().take(policy.keep_yearly) {
        kept.insert(id);
    }

    kept
}

fn take_newest(map: HashMap<(i32, u32), String>, limit: usize) -> Vec<((i32, u32), String)> {
    let mut items: Vec<_> = map.into_iter().collect();
    items.sort_by_key(|item| std::cmp::Reverse(item.0));
    items.into_iter().take(limit).collect()
}

fn indexed_renamed_path(path: &Path, i: usize) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "restored".into());
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!("{stem}_restored_{i}{ext}"))
}

fn unique_renamed_path(path: &Path) -> PathBuf {
    for i in 1..10_000 {
        let candidate = indexed_renamed_path(path, i);
        if candidate.symlink_metadata().is_err() {
            return candidate;
        }
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "restored".into());
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    path.parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("{stem}_{}{ext}", Uuid::new_v4().simple()))
}

fn meta_mtime_parts(meta: &std::fs::Metadata) -> (i64, u32) {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| (d.as_secs() as i64, d.subsec_nanos()))
        .unwrap_or((0, 0))
}

/// Extract stable file identity `(inode, ctime_unix, ctime_nsec)` on both Unix and Windows NTFS (R10).
/// On Windows, uses `GetFileInformationByHandle` + `GetFileInformationByHandleEx(FileBasicInfo)`
/// to obtain the NTFS File Index and 100-nanosecond `ChangeTime` (updated on every write and `SetFileTime`).
fn meta_file_identity(path: &Path, meta: &std::fs::Metadata) -> (Option<u64>, Option<i64>, u32) {
    #[cfg(unix)]
    {
        let _ = path;
        use std::os::unix::fs::MetadataExt;
        (
            Some(meta.ino()),
            Some(meta.ctime()),
            meta.ctime_nsec().clamp(0, 999_999_999) as u32,
        )
    }
    #[cfg(windows)]
    {
        let _ = meta;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
            BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO,
        };
        let Ok(file) = std::fs::File::open(path) else {
            return (None, None, 0);
        };
        let handle = file.as_raw_handle() as _;
        let mut bhfi: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        let inode = if unsafe { GetFileInformationByHandle(handle, &mut bhfi) } != 0 {
            Some(((bhfi.nFileIndexHigh as u64) << 32) | (bhfi.nFileIndexLow as u64))
        } else {
            None
        };
        let mut basic: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileBasicInfo,
                &mut basic as *mut _ as *mut _,
                std::mem::size_of::<FILE_BASIC_INFO>() as u32,
            )
        };
        if ok != 0 && basic.ChangeTime > 0 {
            const WINDOWS_EPOCH_DIFF_100NS: i64 = 116_444_736_000_000_000;
            let unix_100ns = basic.ChangeTime - WINDOWS_EPOCH_DIFF_100NS;
            let secs = unix_100ns.div_euclid(10_000_000);
            let nsec = (unix_100ns.rem_euclid(10_000_000) * 100) as u32;
            (inode, Some(secs), nsec)
        } else {
            (inode, None, 0)
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, meta);
        (None, None, 0)
    }
}

fn meta_mode(meta: &std::fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode()
    }
    #[cfg(not(unix))]
    {
        if meta.permissions().readonly() {
            0o444
        } else {
            0o644
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::HavenDb;
    use crate::model::{CipherSuite, StorageTarget};
    use crate::pack::chunk_storage_key;
    use tempfile::tempdir;

    #[tokio::test]
    async fn full_backup_dedup_restore_verify_prune_cycle() {
        let src = tempdir().unwrap();
        let repo = tempdir().unwrap();
        let restore_dir = tempdir().unwrap();

        let notes_path = src.path().join("notes.txt");
        std::fs::write(&notes_path, b"Hello Haven Backup World!").unwrap();
        let fixed_mtime: std::time::SystemTime = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        std::fs::File::options()
            .write(true)
            .open(&notes_path)
            .unwrap()
            .set_modified(fixed_mtime)
            .unwrap();

        std::fs::create_dir_all(src.path().join("nested")).unwrap();
        let big_payload: Vec<u8> = (0..1_600_000u32)
            .map(|i| (i.wrapping_mul(17) % 251) as u8)
            .collect();
        std::fs::write(src.path().join("nested/data.bin"), &big_payload).unwrap();

        let mut job = BackupJob::new(
            "Test Job",
            vec![src.path().to_string_lossy().to_string()],
            StorageTarget::Local {
                path: repo.path().to_string_lossy().to_string(),
                usb_volume_label: None,
                trigger_on_connect: false,
            },
        );
        job.encryption_enabled = true;
        job.cipher = CipherSuite::XChaCha20Poly1305;
        job.passphrase = Some("haven-test-passphrase".into());
        job.retention.keep_last = 1;
        job.retention.keep_daily = 0;
        job.retention.keep_weekly = 0;
        job.retention.keep_monthly = 0;
        job.retention.keep_yearly = 0;

        // First backup writes packfile + index
        let snap1 = run_backup(&job, RunControl::new(), None).await.unwrap();
        assert_eq!(snap1.total_files, 2);
        assert!(snap1.new_chunks >= 1);
        assert!(repo.path().join("packs").exists());
        assert!(repo.path().join("index").exists());

        // Populate SQLite fast-skip cache & run second backup
        let db_dir = tempdir().unwrap();
        let db = HavenDb::open(db_dir.path().join("test.db")).unwrap();
        db.save_file_cache(&job.id, &snap1.files).unwrap();
        let cache = db.load_file_cache(&job.id).unwrap();

        let dry = dry_run_backup(&job, Some(&cache)).await.unwrap();
        assert_eq!(dry.total_files, 2);
        assert_eq!(dry.files_skipped_cached, 2);
        assert_eq!(dry.files_to_upload, 0);

        let snap2 = run_backup_with_context(
            &job,
            BackupContext {
                file_cache: Some(&cache),
                previous_snapshots: &[SnapshotSummary::from(&snap1)],
            },
            RunControl::new(),
            None,
        )
        .await
        .unwrap();
        assert_eq!(snap2.new_chunks, 0);
        assert_eq!(snap2.reused_chunks, snap1.new_chunks);
        assert_eq!(snap2.stored_bytes, 0);

        // Full and sample verification
        let verify = verify_repository(&job).await.unwrap();
        assert!(verify.ok);
        assert_eq!(verify.snapshots_checked, 2);
        let sample = verify_repository_sample(&job, 50).await.unwrap();
        assert!(sample.ok);
        assert!(sample.chunks_checked >= 1);

        // Restore dry-run & real streaming restore verifying byte equality + mtime preservation
        let r_req = RestoreRequest {
            job_id: job.id.clone(),
            snapshot_id: snap2.id.clone(),
            paths: vec![],
            destination: restore_dir.path().to_string_lossy().to_string(),
            conflict: ConflictStrategy::Overwrite,
            restore_to_original: false,
        };
        let dry_r = dry_run_restore(&job, &r_req).await.unwrap();
        assert_eq!(dry_r.total_files, 2);
        assert_eq!(dry_r.conflicts_existing, 0);

        let count = restore_snapshot(&job, &r_req).await.unwrap();
        assert_eq!(count, 2);
        let root_label = src.path().file_name().unwrap().to_string_lossy();
        let restored_notes = restore_dir.path().join(root_label.as_ref()).join("notes.txt");
        let restored_big = restore_dir
            .path()
            .join(root_label.as_ref())
            .join("nested/data.bin");
        assert_eq!(std::fs::read(&restored_big).unwrap(), big_payload);
        let meta = std::fs::metadata(&restored_notes).unwrap();
        assert_eq!(meta_mtime_parts(&meta).0, 1_700_000_000);

        // 1-click restore to original location
        std::fs::remove_file(&notes_path).unwrap();
        let orig_count = restore_snapshot(
            &job,
            &RestoreRequest {
                job_id: job.id.clone(),
                snapshot_id: snap2.id.clone(),
                paths: vec![format!("{root_label}/notes.txt")],
                destination: String::new(),
                conflict: ConflictStrategy::Overwrite,
                restore_to_original: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(orig_count, 1);
        assert_eq!(std::fs::read(&notes_path).unwrap(), b"Hello Haven Backup World!");

        // Disaster recovery import check (rejects bad passphrase, recovers valid repo)
        let bad = inspect_existing_repo(&ImportRepositoryRequest {
            name: "DR Bad".into(),
            target: job.target.clone(),
            encryption_enabled: true,
            cipher: job.cipher,
            passphrase: Some("wrong-password".into()),
        })
        .await;
        assert!(bad.is_err());

        let recovered = inspect_existing_repo(&ImportRepositoryRequest {
            name: "DR Good".into(),
            target: job.target.clone(),
            encryption_enabled: true,
            cipher: job.cipher,
            passphrase: job.passphrase.clone(),
        })
        .await
        .unwrap();
        assert_eq!(recovered.len(), 2);

        // Prune (keep_last = 1 -> removes 1 snapshot)
        let prune = prune_repository(&job).await.unwrap();
        assert_eq!(prune.snapshots_kept, 1);
        assert_eq!(prune.snapshots_removed, 1);
    }

    #[tokio::test]
    async fn backup_chains_protect_base_full_and_list_versions() {
        let src = tempdir().unwrap();
        let repo = tempdir().unwrap();
        let fpath = src.path().join("doc.txt");
        std::fs::write(&fpath, b"version-1").unwrap();

        let mut job = BackupJob::new(
            "Chain Job",
            vec![src.path().to_string_lossy().to_string()],
            StorageTarget::Local {
                path: repo.path().to_string_lossy().to_string(),
                usb_volume_label: None,
                trigger_on_connect: false,
            },
        );
        job.encryption_enabled = false;
        job.backup_mode = BackupMode::Differential;
        job.full_every_n_runs = 5;
        job.retention.keep_last = 1;
        job.retention.keep_daily = 0;
        job.retention.keep_weekly = 0;
        job.retention.keep_monthly = 0;
        job.retention.keep_yearly = 0;

        // First run promoted to Full
        let s1 = run_backup(&job, RunControl::new(), None).await.unwrap();
        assert_eq!(s1.backup_mode, BackupMode::Full);

        // Second run is Differential anchored to s1
        std::fs::write(&fpath, b"version-2-longer").unwrap();
        let s2 = run_backup_with_context(
            &job,
            BackupContext {
                file_cache: None,
                previous_snapshots: &[SnapshotSummary::from(&s1)],
            },
            RunControl::new(),
            None,
        )
        .await
        .unwrap();
        assert_eq!(s2.backup_mode, BackupMode::Differential);
        assert_eq!(s2.base_full_snapshot_id.as_deref(), Some(s1.id.as_str()));

        // File versions timeline returns both snapshots
        let root_label = src.path().file_name().unwrap().to_string_lossy();
        let versions = list_file_versions(&job, &format!("{root_label}/doc.txt"))
            .await
            .unwrap();
        assert_eq!(versions.len(), 2);

        // Chain-safe prune keeps s1 (base full) even though keep_last = 1!
        let prune = prune_repository(&job).await.unwrap();
        assert_eq!(prune.snapshots_kept, 2);
        assert_eq!(prune.snapshots_removed, 0);
    }

    #[tokio::test]
    async fn backward_compat_reads_legacy_loose_chunks() {
        let repo = tempdir().unwrap();
        let restore_dir = tempdir().unwrap();
        let backend = create_backend(&StorageTarget::Local {
            path: repo.path().to_string_lossy().to_string(),
            usb_volume_label: None,
            trigger_on_connect: false,
        })
        .unwrap();

        let plain = b"legacy v0.2 chunk content";
        let hash = blake3::hash(plain).to_hex().to_string();
        let comp = compress_chunk(plain, 3, false).unwrap();
        backend.put(&chunk_storage_key(&hash), comp).await.unwrap();

        let snap = Snapshot {
            id: "legacy-snap".into(),
            job_id: "j1".into(),
            job_name: "Legacy".into(),
            hostname: "old-pc".into(),
            created_at: Utc::now(),
            backup_mode: BackupMode::IncrementalForever,
            parent_snapshot_id: None,
            base_full_snapshot_id: None,
            source_roots: HashMap::new(),
            replicated: false,
            total_files: 1,
            total_bytes: plain.len() as u64,
            stored_bytes: plain.len() as u64,
            new_chunks: 1,
            reused_chunks: 0,
            encrypted: false,
            cipher: CipherSuite::Aes256Gcm,
            partial_errors: Vec::new(),
            files: vec![FileEntry {
                path: "old/hello.txt".into(),
                is_dir: false,
                size: plain.len() as u64,
                modified_unix: 1_650_000_000,
                modified_nsec: 0,
                inode: None,
                ctime_unix: None,
                ctime_nsec: 0,
                permissions: 0o644,
                chunks: vec![hash],
                file_hash: Some(blake3::hash(plain).to_hex().to_string()),
                symlink_target: None,
            }],
        };
        let manifest = compress_chunk(&serde_json::to_vec(&snap).unwrap(), 3, false).unwrap();
        backend
            .put(&snapshot_storage_key(&snap.id), manifest)
            .await
            .unwrap();

        let job = BackupJob::new(
            "Legacy",
            vec![],
            StorageTarget::Local {
                path: repo.path().to_string_lossy().to_string(),
                usb_volume_label: None,
                trigger_on_connect: false,
            },
        );
        let mut job = job;
        job.encryption_enabled = false;

        let count = restore_snapshot(
            &job,
            &RestoreRequest {
                job_id: job.id.clone(),
                snapshot_id: "legacy-snap".into(),
                paths: vec![],
                destination: restore_dir.path().to_string_lossy().to_string(),
                conflict: ConflictStrategy::Overwrite,
                restore_to_original: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(count, 1);
        assert_eq!(
            std::fs::read(restore_dir.path().join("old/hello.txt")).unwrap(),
            plain
        );
    }
}
