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
use crate::pack::{pack_data_key, pack_index_key, ChunkLocation, ChunkStore, PackWriter};
use crate::storage::{create_backend, StorageBackend};
use crate::vss::VssGuard;

const REPO_HEADER_KEY: &str = "repo.json";
const REPO_POLICY_KEY: &str = "repo_policy.json";
const LOCK_STALE_SECS: i64 = 6 * 3600;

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
}

/// Cooperative cross-process repository lock guard (H13).
struct RepoLockGuard {
    backend: Arc<dyn StorageBackend>,
    key: String,
}

impl RepoLockGuard {
    async fn acquire(backend: Arc<dyn StorageBackend>, exclusive: bool) -> Result<Self> {
        let now = Utc::now();
        let existing = backend.list("locks").await?;
        for lock_key in existing {
            if !lock_key.ends_with(".lock") {
                continue;
            }
            let Ok(raw) = backend.get(&lock_key).await else {
                continue;
            };
            let Ok(info) = serde_json::from_slice::<RepoLockInfo>(&raw) else {
                continue;
            };
            let age_secs = now.signed_duration_since(info.created_at).num_seconds();
            if age_secs > LOCK_STALE_SECS {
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
        };
        backend.put(&key, serde_json::to_vec(&info)?).await?;
        Ok(Self { backend, key })
    }
}

impl Drop for RepoLockGuard {
    fn drop(&mut self) {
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

fn paths_overlap(source: &Path, target: &Path) -> bool {
    let s = source.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_string();
    let t = target.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_string();
    #[cfg(windows)]
    let (s, t) = (s.to_ascii_lowercase(), t.to_ascii_lowercase());
    t == s || t.starts_with(&format!("{s}/"))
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

/// Open an existing repository or exclusively initialize a new empty repository header (H09, H33).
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
        backend.put(REPO_HEADER_KEY, raw).await?;
        Some(key)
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
    is_dir: bool,
    size: u64,
    modified_unix: i64,
    modified_nsec: u32,
    inode: Option<u64>,
    ctime_unix: Option<i64>,
    permissions: u32,
    symlink_target: Option<String>,
}

fn can_fast_skip(
    cached: &CachedFileEntry,
    size: u64,
    modified_unix: i64,
    modified_nsec: u32,
    inode: Option<u64>,
    ctime_unix: Option<i64>,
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
        if cached_root != source_root {
            return false;
        }
    }
    if let (Some(old_ino), Some(new_ino)) = (cached.inode, inode) {
        if old_ino != new_ino {
            return false;
        }
    }
    if let (Some(old_ct), Some(new_ct)) = (cached.ctime_unix, ctime_unix) {
        if old_ct != new_ct {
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
    let _repo_lock = RepoLockGuard::acquire(Arc::clone(&backend), false).await?;
    let master_key = open_or_init_repo_for_write(backend.as_ref(), job).await?;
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
    let mut chunk_store = ChunkStore::load(backend.as_ref(), master_key.as_ref()).await?;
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
        let src_canon_str = std::fs::canonicalize(&src_path)
            .unwrap_or_else(|_| src_path.clone())
            .to_string_lossy()
            .to_string();
        let vss = VssGuard::acquire(&src_path, job.performance.use_vss);
        let walk_root = if vss.is_active() {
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
            if filter
                .exclude_reason_for(&walk_root, Path::new(&root_label), Some(size))
                .is_none()
            {
                scan_bytes = scan_bytes.saturating_add(size);
                discovered.push(DiscoveredFile {
                    abs_path: walk_root,
                    rel_path: root_label,
                    source_root: src_canon_str,
                    is_dir: false,
                    size,
                    modified_unix,
                    modified_nsec,
                    inode: meta_inode(&meta),
                    ctime_unix: meta_ctime(&meta),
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
            scan_bytes = scan_bytes.saturating_add(size);
            discovered.push(DiscoveredFile {
                abs_path: p.to_path_buf(),
                rel_path: snap_path,
                source_root: src_canon_str.clone(),
                is_dir,
                size,
                modified_unix,
                modified_nsec,
                inode: meta_inode(&meta),
                ctime_unix: meta_ctime(&meta),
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

    let comp_level = job.performance.compression_level;
    let adaptive_comp = job.performance.adaptive_compression;
    let use_fast_skip = effective_mode != BackupMode::Full;
    let has_vss_active = _vss_guards.iter().any(|g| g.is_active());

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
                    let all_present = cached
                        .chunks
                        .iter()
                        .all(|h| chunk_store.contains(h) || seen_this_run.contains(h));
                    if all_present
                        && can_fast_skip(
                            cached,
                            item.size,
                            item.modified_unix,
                            item.modified_nsec,
                            item.inode,
                            item.ctime_unix,
                            &item.source_root,
                        )
                    {
                        reused_chunks = reused_chunks.saturating_add(cached.chunks.len() as u64);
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

        let abs_path = item.abs_path.clone();
        let skip_comp = adaptive_comp && is_likely_incompressible(&abs_path);

        // Live-file consistency without VSS: retry once if size or mtime changed during read (H21).
        let mut attempt_result: Option<(Vec<String>, String, u64, i64, u32)> = None;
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

                let pool_ref = Arc::clone(&pool);
                let known_hashes: HashSet<String> = raw_batch
                    .iter()
                    .map(|b| blake3::hash(b).to_hex().to_string())
                    .filter(|h| chunk_store.contains(h) || seen_this_run.contains(h))
                    .collect();
                let mk_opt = master_key.clone();

                let processed: Result<Vec<(String, Option<Vec<u8>>)>> =
                    tokio::task::spawn_blocking(move || {
                        pool_ref.install(|| {
                            raw_batch
                                .into_par_iter()
                                .map(|raw| {
                                    let hash = blake3::hash(&raw).to_hex().to_string();
                                    if known_hashes.contains(&hash) {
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
                    if chunk_store.contains(&hash) || seen_this_run.contains(&hash) {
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
                                backend.as_ref(),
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

            if !has_vss_active {
                if let Ok(after_meta) = std::fs::metadata(&abs_path) {
                    let (am, an) = meta_mtime_parts(&after_meta);
                    let changed = after_meta.len() != actual_len
                        || am != item.modified_unix
                        || an != item.modified_nsec;
                    if changed {
                        if read_try == 0 {
                            continue;
                        }
                        partial_errors.push(format!(
                            "File changed while reading (live backup without VSS): '{}'",
                            item.rel_path
                        ));
                    }
                    attempt_result = Some((chunk_hashes, file_hash, actual_len, am, an));
                    break;
                }
            }
            attempt_result = Some((
                chunk_hashes,
                file_hash,
                actual_len,
                item.modified_unix,
                item.modified_nsec,
            ));
            break;
        }

        let Some((chunk_hashes, file_hash, actual_len, final_mtime, final_nsec)) = attempt_result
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
            inode: item.inode,
            ctime_unix: item.ctime_unix,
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
        .finish(backend.as_ref(), master_key.as_ref(), &mut chunk_store, bw_limit)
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
    // persisted to primary storage accurately reflects whether all replica data + manifest succeeded (H11).
    control.check_point().await?;
    if let Some(ref replica_target) = job.replication_target {
        let rep_ok = replicate_snapshot(
            backend.as_ref(),
            replica_target,
            master_key.as_ref(),
            &chunk_store,
            &mut snapshot,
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
    chunk_store: &ChunkStore,
    snapshot: &mut Snapshot,
    control: &Arc<RunControl>,
) -> Result<bool> {
    let replica = create_backend(replica_target)?;
    let _rep_lock = RepoLockGuard::acquire(Arc::clone(&replica), false).await?;

    // Validate replica repo header identity before writing any object (H11).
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
            replica.put(REPO_HEADER_KEY, p_hdr).await?;
        }
    } else if replica_has_hdr {
        return Err(HavenError::RepositoryError(
            "Primary is unencrypted but replica has an encrypted repo.json".into(),
        ));
    }

    let mut needed_packs: HashSet<String> = HashSet::new();
    let mut needed_loose: HashSet<String> = HashSet::new();
    for f in &snapshot.files {
        for h in &f.chunks {
            match chunk_store.get_location(h) {
                Some(ChunkLocation::Packed { pack_id, .. }) => {
                    needed_packs.insert(pack_id.clone());
                }
                Some(ChunkLocation::Loose(key)) => {
                    needed_loose.insert(key.clone());
                }
                None => return Ok(false),
            }
        }
    }

    for pack_id in needed_packs {
        control.check_point().await?;
        let pkey = pack_data_key(&pack_id);
        let ikey = pack_index_key(&pack_id);
        if !replica.exists(&pkey).await? {
            let blob = primary.get(&pkey).await?;
            replica.put(&pkey, blob).await?;
        }
        if !replica.exists(&ikey).await? {
            let blob = primary.get(&ikey).await?;
            replica.put(&ikey, blob).await?;
        }
    }

    for key in needed_loose {
        control.check_point().await?;
        if !replica.exists(&key).await? {
            let blob = primary.get(&key).await?;
            replica.put(&key, blob).await?;
        }
    }

    control.check_point().await?;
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

/// Preview what a backup run would read/upload/skip using the SAME chain resolution, overlap check,
/// directory subtree filtering, and high-res fast-skip check as `run_backup_with_context` (H12).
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

    // Resolve effective chain read-only so periodic full backups are accurately predicted (H12).
    let prev_snaps: Vec<SnapshotSummary> = match create_backend(&job.target) {
        Ok(backend) => match open_repo_read_only(
            backend.as_ref(),
            job.encryption_enabled,
            job.passphrase.as_deref(),
        )
        .await
        {
            Ok(key) => load_manifest_inventory(backend.as_ref(), key.as_ref())
                .await
                .map(|inv| {
                    inv.snapshots
                        .iter()
                        .filter(|s| s.job_id == job.id)
                        .map(SnapshotSummary::from)
                        .collect()
                })
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        },
        Err(_) => Vec::new(),
    };
    let (effective_mode, _, _) = resolve_backup_chain(job, &prev_snaps);
    let use_fast_skip = effective_mode != BackupMode::Full;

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
        let src_canon_str = std::fs::canonicalize(&src_path)
            .unwrap_or_else(|_| src_path.clone())
            .to_string_lossy()
            .to_string();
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
            total_files += 1;
            total_bytes = total_bytes.saturating_add(size);
            let cached_hit = use_fast_skip
                && file_cache.and_then(|c| c.get(&root_label)).is_some_and(|e| {
                    can_fast_skip(
                        e,
                        size,
                        mtime,
                        nsec,
                        meta_inode(&meta),
                        meta_ctime(&meta),
                        &src_canon_str,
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
            total_files += 1;
            total_bytes = total_bytes.saturating_add(size);
            let cached_hit = use_fast_skip
                && file_cache.and_then(|c| c.get(&snap_path)).is_some_and(|e| {
                    can_fast_skip(
                        e,
                        size,
                        mtime,
                        nsec,
                        meta_inode(&meta),
                        meta_ctime(&meta),
                        &src_canon_str,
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

/// Disaster Recovery: validate credentials against an existing repository and read all remote snapshots.
pub async fn inspect_existing_repo(req: &ImportRepositoryRequest) -> Result<Vec<Snapshot>> {
    let backend = create_backend(&req.target)?;
    let _ = backend.test_connection().await?;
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

/// Load a full snapshot manifest (including file tree) strictly read-only from the storage backend.
pub async fn load_snapshot(job: &BackupJob, snapshot_id: &str) -> Result<Snapshot> {
    let backend = create_backend(&job.target)?;
    let master_key = open_repo_read_only(
        backend.as_ref(),
        job.encryption_enabled,
        job.passphrase.as_deref(),
    )
    .await?;
    let blob = backend.get(&snapshot_storage_key(snapshot_id)).await?;
    let decrypted = if let Some(ref key) = master_key {
        key.decrypt(&blob)?
    } else {
        blob
    };
    let raw = decompress_chunk(&decrypted)?;
    let snap: Snapshot = serde_json::from_slice(&raw)?;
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
            Ok(snap) => snapshots.push(snap),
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

/// Publish a fully fsynced temp file without ever removing an existing target before replacement (H16).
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
                // Fallback for filesystems without hard links: check non-existence and rename.
                if target.exists() {
                    let _ = std::fs::remove_file(tmp);
                    return Ok(None);
                }
                std::fs::rename(tmp, target)?;
                Ok(Some(target.to_path_buf()))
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
                    Err(_) => {
                        if !candidate.exists() {
                            std::fs::rename(tmp, &candidate)?;
                            return Ok(Some(candidate));
                        }
                    }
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
/// atomic replacement, symlink restoration, high-res mtime, and safe permissions (H09, H15, H16, H18).
pub async fn restore_snapshot(job: &BackupJob, req: &RestoreRequest) -> Result<u64> {
    let backend = create_backend(&job.target)?;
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

        // Restore stored symbolic links as real links after verifying they stay confined inside root (H18).
        if let Some(ref link_target) = entry.symlink_target {
            validate_safe_symlink_target(&root_bound, &target_path, link_target)?;
            if target_path.symlink_metadata().is_ok() {
                match req.conflict {
                    ConflictStrategy::Skip => continue,
                    ConflictStrategy::Overwrite => {
                        let _ = std::fs::remove_file(&target_path);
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

        let stream_res: Result<()> = async {
            for chunk_hash in &entry.chunks {
                let blob = chunk_store.read_chunk_blob(backend.as_ref(), chunk_hash).await?;
                let decrypted = if let Some(ref key) = master_key {
                    key.decrypt(&blob)?
                } else {
                    blob
                };
                let plain = decompress_chunk(&decrypted)?;
                let actual_hash = blake3::hash(&plain).to_hex().to_string();
                if actual_hash != *chunk_hash {
                    return Err(HavenError::IntegrityFailed(format!(
                        "Chunk hash mismatch for {chunk_hash}"
                    )));
                }
                file_hasher.update(&plain);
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

/// Verify integrity of all snapshots, manifests, indices, chunks, and full file reconstructions (H01, H08, H09).
pub async fn verify_repository(job: &BackupJob) -> Result<VerifyReport> {
    verify_repository_sample(job, 100).await
}

/// Verify integrity of a random sample (`sample_percent`, 1..=100) of referenced chunks,
/// strictly read-only, reporting every unreadable manifest/index and verifying full file hashes at 100%.
pub async fn verify_repository_sample(job: &BackupJob, sample_percent: u8) -> Result<VerifyReport> {
    let started = Instant::now();
    let backend = create_backend(&job.target)?;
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
        match chunk_store.read_chunk_blob(backend.as_ref(), hash).await {
            Err(_) => missing.push(hash.clone()),
            Ok(blob) => {
                let dec = match master_key {
                    Some(ref k) => k.decrypt(&blob),
                    None => Ok(blob),
                };
                match dec.and_then(|d| decompress_chunk(&d)) {
                    Ok(plain) => {
                        let actual = blake3::hash(&plain).to_hex().to_string();
                        if actual != *hash {
                            corrupted.push(hash.clone());
                        } else {
                            verified_chunk_hashes.insert(hash.clone());
                        }
                    }
                    Err(_) => corrupted.push(hash.clone()),
                }
            }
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
                    let Ok(blob) = chunk_store.read_chunk_blob(backend.as_ref(), h).await else {
                        failed = true;
                        break;
                    };
                    let dec = match master_key {
                        Some(ref k) => k.decrypt(&blob),
                        None => Ok(blob),
                    };
                    let Ok(plain) = dec.and_then(|d| decompress_chunk(&d)) else {
                        failed = true;
                        break;
                    };
                    total_len = total_len.saturating_add(plain.len() as u64);
                    hasher.update(&plain);
                }
                if failed {
                    file_errors.push(format!("{}:{} read failed during reconstruction", snap.id, entry.path));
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

    let empty_repository = inv.snapshots.is_empty() && corrupt_manifests.is_empty();
    let ok = missing.is_empty()
        && corrupted.is_empty()
        && corrupt_manifests.is_empty()
        && file_errors.is_empty();

    Ok(VerifyReport {
        job_id: job.id.clone(),
        snapshots_checked: inv.snapshots.len(),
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

/// Apply owner-isolated, chain-safe, image-safe GFS retention pruning and verified packfile repacking
/// (H02, H04, H05, H09, H10, H13, H17, H33).
pub async fn prune_repository(job: &BackupJob) -> Result<PruneReport> {
    let started = Instant::now();
    let backend = create_backend(&job.target)?;
    enforce_repo_not_append_only(backend.as_ref(), job, "pruning").await?;
    let _repo_lock = RepoLockGuard::acquire(Arc::clone(&backend), true).await?;

    let master_key = open_repo_read_only(
        backend.as_ref(),
        job.encryption_enabled,
        job.passphrase.as_deref(),
    )
    .await?;
    let inv = load_manifest_inventory(backend.as_ref(), master_key.as_ref()).await?;
    if !inv.corrupt_manifests.is_empty() {
        let names: Vec<String> = inv.corrupt_manifests.iter().map(|(k, _)| k.clone()).collect();
        return Err(HavenError::IntegrityFailed(format!(
            "Aborting prune (0 deletions): unreadable snapshot manifest(s) detected: {}",
            names.join(", ")
        )));
    }

    let mut chunk_store = ChunkStore::load(backend.as_ref(), master_key.as_ref()).await?;
    if !chunk_store.corrupt_indices.is_empty() {
        return Err(HavenError::IntegrityFailed(format!(
            "Aborting prune (0 deletions): corrupt pack index(es) detected: {}",
            chunk_store.corrupt_indices.join(", ")
        )));
    }

    // Protect any legacy bare-metal disk image chunks sharing the same directory (H04).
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
        let val: serde_json::Value = serde_json::from_slice(&raw).map_err(|e| {
            HavenError::IntegrityFailed(format!(
                "Aborting prune (0 deletions): corrupt image manifest '{ikey}': {e}"
            ))
        })?;
        if let Some(extents) = val.get("extents").and_then(|v| v.as_array()) {
            for ext in extents {
                if let Some(hash) = ext.get("hash").and_then(|h| h.as_str()) {
                    protected_image_chunks.insert(hash.to_string());
                }
            }
        }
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

    let mut keep_owned_ids = select_retained_snapshots_refs(&owned, &job.retention);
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
    for snap in &owned {
        if keep_owned_ids.contains(&snap.id) {
            for f in &snap.files {
                for h in &f.chunks {
                    referenced_chunks.insert(h.clone());
                }
            }
        } else {
            snaps_to_delete.push(snap.id.clone());
        }
    }

    let mut deletion_errors = Vec::new();
    let mut removed_snaps = 0usize;
    for sid in snaps_to_delete {
        match backend.delete(&snapshot_storage_key(&sid)).await {
            Ok(()) => removed_snaps += 1,
            Err(e) => deletion_errors.push(format!("snapshot {sid}: {e}")),
        }
    }

    let mut chunks_removed = 0usize;
    let mut bytes_reclaimed = 0u64;

    // 1. Garbage-collect unreferenced legacy loose chunks.
    let all_chunk_keys = backend.list("chunks").await?;
    for key in all_chunk_keys {
        if let Some(hash) = key.rsplit('/').next() {
            if !referenced_chunks.contains(hash) {
                if let Ok(data) = backend.get(&key).await {
                    bytes_reclaimed = bytes_reclaimed.saturating_add(data.len() as u64);
                }
                match backend.delete(&key).await {
                    Ok(()) => chunks_removed += 1,
                    Err(e) => deletion_errors.push(format!("chunk {key}: {e}")),
                }
            }
        }
    }

    // 2. Garbage-collect completely dead packfiles and safely repack packs with >50% dead entries (H17).
    let pack_indices: Vec<_> = chunk_store.packs.values().cloned().collect();
    let mut repacker = PackWriter::new();
    let mut packs_to_delete: Vec<String> = Vec::new();

    for index in pack_indices {
        let total = index.entries.len();
        if total == 0 {
            packs_to_delete.push(index.pack_id);
            continue;
        }
        let live_entries: Vec<_> = index
            .entries
            .iter()
            .filter(|e| referenced_chunks.contains(&e.hash))
            .cloned()
            .collect();
        let dead_count = total - live_entries.len();
        if dead_count == 0 {
            continue;
        }
        if live_entries.is_empty() {
            if let Ok(data) = backend.get(&pack_data_key(&index.pack_id)).await {
                bytes_reclaimed = bytes_reclaimed.saturating_add(data.len() as u64);
            }
            chunks_removed += total;
            packs_to_delete.push(index.pack_id);
        } else if dead_count * 2 > total {
            let old_pack_bytes = chunk_store
                .read_pack_bytes(backend.as_ref(), &index.pack_id)
                .await
                .map_err(|e| {
                    HavenError::IntegrityFailed(format!(
                        "Aborting repack (old pack '{}' preserved): read failed: {e}",
                        index.pack_id
                    ))
                })?;
            let old_len = old_pack_bytes.len() as u64;
            let mut live_len = 0u64;
            let mut verified_blobs: Vec<(String, Vec<u8>)> = Vec::with_capacity(live_entries.len());

            // Verify EVERY live entry bounds + decrypt + decompress + BLAKE3 hash BEFORE writing or deleting!
            for entry in &live_entries {
                let start = entry.offset as usize;
                let end = start.saturating_add(entry.length as usize);
                if end > old_pack_bytes.len() {
                    return Err(HavenError::IntegrityFailed(format!(
                        "Aborting repack (old pack '{}' preserved): live entry '{}' out of bounds",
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
                        "Aborting repack (old pack '{}' preserved): live chunk '{}' hash mismatch",
                        index.pack_id, entry.hash
                    )));
                }
                live_len = live_len.saturating_add(blob.len() as u64);
                verified_blobs.push((entry.hash.clone(), blob));
            }

            for (hash, blob) in verified_blobs {
                repacker
                    .push(
                        hash,
                        blob,
                        backend.as_ref(),
                        master_key.as_ref(),
                        &mut chunk_store,
                        0,
                    )
                    .await?;
            }
            bytes_reclaimed = bytes_reclaimed.saturating_add(old_len.saturating_sub(live_len));
            chunks_removed += dead_count;
            packs_to_delete.push(index.pack_id);
        }
    }

    repacker
        .finish(backend.as_ref(), master_key.as_ref(), &mut chunk_store, 0)
        .await?;

    // Confirm every newly created pack & index exists before removing any old pack/index (H17).
    for new_pid in &repacker.touched_packs {
        if !backend.exists(&pack_data_key(new_pid)).await?
            || !backend.exists(&pack_index_key(new_pid)).await?
        {
            return Err(HavenError::IntegrityFailed(format!(
                "Aborting old pack deletion: newly repacked '{new_pid}' missing on backend"
            )));
        }
    }

    for old_id in packs_to_delete {
        if let Err(e) = backend.delete(&pack_index_key(&old_id)).await {
            deletion_errors.push(format!("index {old_id}: {e}"));
        }
        if let Err(e) = backend.delete(&pack_data_key(&old_id)).await {
            deletion_errors.push(format!("pack {old_id}: {e}"));
        }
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

/// Delete a single snapshot from the backend repository (blocked by Append-Only policy across all jobs).
pub async fn delete_snapshot(job: &BackupJob, snapshot_id: &str) -> Result<()> {
    let backend = create_backend(&job.target)?;
    enforce_repo_not_append_only(backend.as_ref(), job, "deleting snapshots").await?;
    let _repo_lock = RepoLockGuard::acquire(Arc::clone(&backend), true).await?;
    backend.delete(&snapshot_storage_key(snapshot_id)).await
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

fn meta_inode(meta: &std::fs::Metadata) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(meta.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

fn meta_ctime(meta: &std::fs::Metadata) -> Option<i64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(meta.ctime())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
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
