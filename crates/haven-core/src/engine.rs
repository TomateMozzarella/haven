use chrono::{Datelike, Utc};
use rand::seq::SliceRandom;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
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
    PruneReport, RestoreRequest, RetentionPolicy, Snapshot, SnapshotSummary, SymlinkPolicy,
    VerifyReport,
};
use crate::pack::{pack_data_key, pack_index_key, ChunkLocation, ChunkStore, PackWriter};
use crate::storage::{create_backend, StorageBackend};
use crate::vss::VssGuard;

const REPO_HEADER_KEY: &str = "repo.json";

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

/// Initialize or unlock a Haven repository on the target backend.
async fn open_or_init_repo(
    backend: &dyn StorageBackend,
    job: &BackupJob,
) -> Result<Option<MasterKey>> {
    if !job.encryption_enabled {
        return Ok(None);
    }
    let passphrase = job
        .passphrase
        .as_deref()
        .filter(|p| !p.is_empty())
        .ok_or_else(|| {
            HavenError::InvalidConfig("Encryption is enabled but no passphrase was provided".into())
        })?;

    if backend.exists(REPO_HEADER_KEY).await? {
        let raw = backend.get(REPO_HEADER_KEY).await?;
        let header: RepoKeyHeader = serde_json::from_slice(&raw)?;
        let key = MasterKey::unlock_repo_header(passphrase, &header)?;
        Ok(Some(key))
    } else {
        let (header, key) = MasterKey::create_repo_header(passphrase, job.cipher)?;
        let raw = serde_json::to_vec_pretty(&header)?;
        backend.put(REPO_HEADER_KEY, raw).await?;
        Ok(Some(key))
    }
}

/// Strictly unlock an existing repository (never initializes a new header).
async fn open_existing_repo(
    backend: &dyn StorageBackend,
    encryption_enabled: bool,
    passphrase: Option<&str>,
) -> Result<Option<MasterKey>> {
    if !backend.exists(REPO_HEADER_KEY).await? {
        // Unencrypted repos created without repo.json still allow reading snapshots.
        if !encryption_enabled && backend.list("snapshots").await.map(|v| !v.is_empty()).unwrap_or(false) {
            return Ok(None);
        }
        return Err(HavenError::RepositoryError(
            "No Haven repository found at the specified target (missing repo.json)".into(),
        ));
    }
    if !encryption_enabled {
        return Ok(None);
    }
    let pass = passphrase
        .filter(|p| !p.is_empty())
        .ok_or_else(|| {
            HavenError::InvalidConfig("Encryption is enabled but no passphrase was provided".into())
        })?;
    let raw = backend.get(REPO_HEADER_KEY).await?;
    let header: RepoKeyHeader = serde_json::from_slice(&raw)?;
    let key = MasterKey::unlock_repo_header(pass, &header)?;
    Ok(Some(key))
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
    is_dir: bool,
    size: u64,
    modified_unix: i64,
    permissions: u32,
    symlink_target: Option<String>,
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
    let started = Instant::now();
    let run_id = Uuid::new_v4().to_string();

    if job.performance.low_io_priority {
        crate::platform::apply_low_priority();
    }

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
    let master_key = open_or_init_repo(backend.as_ref(), job).await?;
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

    // Load unified ChunkStore (modern packfile indices + legacy loose chunks).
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
    let mut total_bytes: u64 = 0;

    for (src_idx, src) in job.sources.iter().enumerate() {
        control.check_point().await?;
        let src_path = PathBuf::from(src);
        if !src_path.exists() {
            warn!(source = %src, "Backup source path does not exist, skipping");
            continue;
        }
        let vss = VssGuard::acquire(&src_path, job.performance.use_vss);
        let root_label = unique_root_label(&src_path, src_idx, &mut used_labels);
        source_roots.insert(root_label.clone(), src_path.to_string_lossy().to_string());

        if src_path.is_file() {
            let meta = std::fs::metadata(&src_path)?;
            let size = meta.len();
            if filter.exclude_reason(&src_path, Some(size)).is_none()
                && filter
                    .exclude_reason(Path::new(&root_label), Some(size))
                    .is_none()
            {
                total_bytes = total_bytes.saturating_add(size);
                discovered.push(DiscoveredFile {
                    abs_path: vss.resolve_path(&src_path),
                    rel_path: root_label,
                    is_dir: false,
                    size,
                    modified_unix: meta_mtime(&meta),
                    permissions: meta_mode(&meta),
                    symlink_target: None,
                });
            }
            _vss_guards.push(vss);
            continue;
        }

        for entry in WalkDir::new(&src_path)
            .follow_links(follow_links)
            .into_iter()
            .flatten()
        {
            let p = entry.path();
            let rel_path_obj = p.strip_prefix(&src_path).unwrap_or(p);
            let is_symlink = entry.path_is_symlink();
            if is_symlink && symlink_policy == SymlinkPolicy::Skip {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let is_dir = meta.is_dir() && !is_symlink;
            let size = if is_dir || is_symlink { 0 } else { meta.len() };
            if !rel_path_obj.as_os_str().is_empty()
                && (filter.exclude_reason(p, (!is_dir).then_some(size)).is_some()
                    || filter
                        .exclude_reason(rel_path_obj, (!is_dir).then_some(size))
                        .is_some())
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
                std::fs::read_link(p)
                    .ok()
                    .map(|t| t.to_string_lossy().to_string())
            } else {
                None
            };
            total_bytes = total_bytes.saturating_add(size);
            discovered.push(DiscoveredFile {
                abs_path: vss.resolve_path(p),
                rel_path: snap_path,
                is_dir,
                size,
                modified_unix: meta_mtime(&meta),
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
    let pool = Arc::new(
        rayon::ThreadPoolBuilder::new()
            .num_threads(worker_threads)
            .build()
            .map_err(|e| HavenError::Io(std::io::Error::other(format!("rayon pool init: {e}"))))?,
    );
    let batch_size = (worker_threads * 2).max(2);

    let files_total = discovered.len() as u64;
    let mut files_done: u64 = 0;
    let mut bytes_done: u64 = 0;
    let mut new_chunks: u64 = 0;
    let mut reused_chunks: u64 = 0;
    let mut entries: Vec<FileEntry> = Vec::with_capacity(discovered.len());
    let mut seen_this_run: HashSet<String> = HashSet::new();

    let comp_level = job.performance.compression_level;
    let adaptive_comp = job.performance.adaptive_compression;
    let use_fast_skip = effective_mode != BackupMode::Full;

    // Phase 2: Fast-skip check OR streaming FastCDC -> parallel hash/compress/encrypt -> PackWriter.
    for item in discovered {
        control.check_point().await?;

        if item.is_dir || item.symlink_target.is_some() {
            entries.push(FileEntry {
                path: item.rel_path,
                is_dir: item.is_dir,
                size: 0,
                modified_unix: item.modified_unix,
                permissions: item.permissions,
                chunks: Vec::new(),
                file_hash: None,
                symlink_target: item.symlink_target,
            });
            files_done += 1;
            continue;
        }

        // Fast-skip unchanged files via SQLite `mtime + size` cache when all chunks exist in repo.
        if use_fast_skip {
            if let Some(cache) = ctx.file_cache {
                if let Some(cached) = cache.get(&item.rel_path) {
                    let all_present = cached
                        .chunks
                        .iter()
                        .all(|h| chunk_store.contains(h) || seen_this_run.contains(h));
                    if cached.modified_unix == item.modified_unix
                        && cached.size == item.size
                        && all_present
                    {
                        reused_chunks = reused_chunks.saturating_add(cached.chunks.len() as u64);
                        bytes_done = bytes_done.saturating_add(item.size);
                        files_done += 1;
                        entries.push(FileEntry {
                            path: item.rel_path.clone(),
                            is_dir: false,
                            size: item.size,
                            modified_unix: item.modified_unix,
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
                                total_bytes,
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
        let mut chunker = match StreamingFileChunker::open(&abs_path) {
            Ok(c) => c,
            Err(err) => {
                warn!(file = %abs_path.display(), error = %err, "Could not open file, skipping");
                files_done += 1;
                continue;
            }
        };

        let skip_comp = adaptive_comp && is_likely_incompressible(&abs_path);
        let mut chunk_hashes: Vec<String> = Vec::new();
        let mut file_failed = false;

        loop {
            control.check_point().await?;
            let raw_batch = match chunker.next_batch(batch_size) {
                Ok(b) => b,
                Err(err) => {
                    warn!(file = %abs_path.display(), error = %err, "Stream read error, skipping file");
                    file_failed = true;
                    break;
                }
            };
            if raw_batch.is_empty() {
                break;
            }

            // Compute BLAKE3 hash for every chunk in parallel first; only compress+encrypt missing chunks.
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
            files_done += 1;
            continue;
        }

        let file_hash = chunker.finish_file_hash();
        bytes_done = bytes_done.saturating_add(item.size);
        files_done += 1;

        entries.push(FileEntry {
            path: item.rel_path.clone(),
            is_dir: false,
            size: item.size,
            modified_unix: item.modified_unix,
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
                total_bytes,
                pack_writer.bytes_uploaded,
                started,
                control.is_paused(),
            );
        }
    }

    // Flush remaining buffered chunks into final packfile + index.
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
        total_files: entries.iter().filter(|e| !e.is_dir).count() as u64,
        total_bytes,
        stored_bytes: pack_writer.bytes_uploaded,
        new_chunks,
        reused_chunks,
        encrypted: job.encryption_enabled,
        cipher: job.cipher,
        files: entries,
    };

    let manifest_raw = serde_json::to_vec(&snapshot)?;
    let manifest_comp = compress_chunk(&manifest_raw, 3, false)?;
    let manifest_payload = if let Some(ref key) = master_key {
        key.encrypt(&manifest_comp)?
    } else {
        manifest_comp
    };
    backend
        .put(&snapshot_storage_key(&snapshot.id), manifest_payload.clone())
        .await?;

    // Optional 3-2-1 Replication: mirror repo header, referenced packs/indices, legacy loose chunks, and snapshot manifest.
    if let Some(ref replica_target) = job.replication_target {
        match create_backend(replica_target) {
            Ok(replica) => {
                if backend.exists(REPO_HEADER_KEY).await.unwrap_or(false)
                    && !replica.exists(REPO_HEADER_KEY).await.unwrap_or(false)
                {
                    if let Ok(hdr) = backend.get(REPO_HEADER_KEY).await {
                        let _ = replica.put(REPO_HEADER_KEY, hdr).await;
                    }
                }
                let mut replicated_ok = true;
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
                            None => {}
                        }
                    }
                }

                for pack_id in needed_packs {
                    let pkey = pack_data_key(&pack_id);
                    let ikey = pack_index_key(&pack_id);
                    if !replica.exists(&pkey).await.unwrap_or(false) {
                        match backend.get(&pkey).await {
                            Ok(blob) => {
                                if replica.put(&pkey, blob).await.is_err() {
                                    replicated_ok = false;
                                }
                            }
                            Err(_) => replicated_ok = false,
                        }
                    }
                    if !replica.exists(&ikey).await.unwrap_or(false) {
                        match backend.get(&ikey).await {
                            Ok(blob) => {
                                if replica.put(&ikey, blob).await.is_err() {
                                    replicated_ok = false;
                                }
                            }
                            Err(_) => replicated_ok = false,
                        }
                    }
                }

                for key in needed_loose {
                    if !replica.exists(&key).await.unwrap_or(false) {
                        match backend.get(&key).await {
                            Ok(blob) => {
                                if replica.put(&key, blob).await.is_err() {
                                    replicated_ok = false;
                                }
                            }
                            Err(_) => replicated_ok = false,
                        }
                    }
                }

                if replica
                    .put(&snapshot_storage_key(&snapshot.id), manifest_payload)
                    .await
                    .is_err()
                {
                    replicated_ok = false;
                }
                snapshot.replicated = replicated_ok;
            }
            Err(e) => warn!(job = %job.name, error = %e, "3-2-1 replication backend init failed"),
        }
    }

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
        "Backup snapshot created"
    );

    Ok(snapshot)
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

/// Preview what a backup run would read/upload/skip without touching file bodies or remote storage.
pub async fn dry_run_backup(
    job: &BackupJob,
    file_cache: Option<&HashMap<String, CachedFileEntry>>,
) -> Result<DryRunBackupReport> {
    let filter = PathFilter::build_with_advanced(
        &job.include_patterns,
        &job.exclude_patterns,
        &job.filter_presets,
        &job.advanced_filters,
    )?;
    let symlink_policy = filter.symlink_policy();
    let follow_links = symlink_policy == SymlinkPolicy::Follow;
    let use_fast_skip = job.backup_mode != BackupMode::Full;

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
        if !src_path.exists() {
            continue;
        }
        let root_label = unique_root_label(&src_path, src_idx, &mut used_labels);
        if src_path.is_file() {
            let meta = std::fs::metadata(&src_path)?;
            let size = meta.len();
            if let Some(reason) = filter
                .exclude_reason(&src_path, Some(size))
                .or_else(|| filter.exclude_reason(Path::new(&root_label), Some(size)))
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
            let mtime = meta_mtime(&meta);
            total_files += 1;
            total_bytes = total_bytes.saturating_add(size);
            let cached_hit = use_fast_skip
                && file_cache
                    .and_then(|c| c.get(&root_label))
                    .is_some_and(|e| e.modified_unix == mtime && e.size == size);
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

        for entry in WalkDir::new(&src_path)
            .follow_links(follow_links)
            .into_iter()
            .flatten()
        {
            let p = entry.path();
            let rel_path_obj = p.strip_prefix(&src_path).unwrap_or(p);
            let rel = rel_path_obj.to_string_lossy().replace('\\', "/");
            let snap_path = if rel.is_empty() {
                root_label.clone()
            } else {
                format!("{root_label}/{rel}")
            };
            if entry.path_is_symlink() && symlink_policy == SymlinkPolicy::Skip {
                excluded_count += 1;
                if excluded_sample.len() < 80 {
                    excluded_sample.push(ExcludedFileSample {
                        path: snap_path,
                        reason: "Symlink (policy: skip)".into(),
                    });
                }
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let is_dir = meta.is_dir();
            let size = if is_dir { 0 } else { meta.len() };
            if !rel_path_obj.as_os_str().is_empty() {
                if let Some(reason) = filter
                    .exclude_reason(p, (!is_dir).then_some(size))
                    .or_else(|| filter.exclude_reason(rel_path_obj, (!is_dir).then_some(size)))
                {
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
            if is_dir {
                continue;
            }
            let mtime = meta_mtime(&meta);
            total_files += 1;
            total_bytes = total_bytes.saturating_add(size);
            let cached_hit = use_fast_skip
                && file_cache
                    .and_then(|c| c.get(&snap_path))
                    .is_some_and(|e| e.modified_unix == mtime && e.size == size);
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
    let master_key = open_existing_repo(
        backend.as_ref(),
        req.encryption_enabled,
        req.passphrase.as_deref(),
    )
    .await?;
    list_repo_snapshots_with_key(backend.as_ref(), master_key.as_ref()).await
}

/// Load a full snapshot manifest (including file tree) from the storage backend.
pub async fn load_snapshot(job: &BackupJob, snapshot_id: &str) -> Result<Snapshot> {
    let backend = create_backend(&job.target)?;
    let master_key = open_or_init_repo(backend.as_ref(), job).await?;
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

async fn list_repo_snapshots_with_key(
    backend: &dyn StorageBackend,
    master_key: Option<&MasterKey>,
) -> Result<Vec<Snapshot>> {
    let keys = backend.list("snapshots").await?;
    let mut snapshots = Vec::new();
    for key in keys {
        if !key.ends_with(".snap") {
            continue;
        }
        let Ok(blob) = backend.get(&key).await else {
            continue;
        };
        let decrypted = match master_key {
            Some(k) => match k.decrypt(&blob) {
                Ok(d) => d,
                Err(_) => continue,
            },
            None => blob,
        };
        if let Ok(raw) = decompress_chunk(&decrypted) {
            if let Ok(snap) = serde_json::from_slice::<Snapshot>(&raw) {
                snapshots.push(snap);
            }
        }
    }
    snapshots.sort_by_key(|s| std::cmp::Reverse(s.created_at));
    Ok(snapshots)
}

/// List all snapshots currently present in the target repository.
pub async fn list_repo_snapshots(job: &BackupJob) -> Result<Vec<Snapshot>> {
    let backend = create_backend(&job.target)?;
    let master_key = open_or_init_repo(backend.as_ref(), job).await?;
    list_repo_snapshots_with_key(backend.as_ref(), master_key.as_ref()).await
}

/// List every historical version of a specific file path across all snapshots of a job.
pub async fn list_file_versions(job: &BackupJob, rel_path: &str) -> Result<Vec<FileVersionEntry>> {
    let snapshots = list_repo_snapshots(job).await?;
    let mut versions = Vec::new();
    for snap in snapshots {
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

fn resolve_restore_target_path(
    snap: &Snapshot,
    entry_path: &str,
    dest_root: &Path,
    restore_to_original: bool,
) -> Result<PathBuf> {
    if !restore_to_original {
        return Ok(dest_root.join(entry_path));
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
    match remainder {
        Some(rem) if !rem.is_empty() => Ok(root_pb.join(rem)),
        _ => Ok(root_pb),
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
        let target_path =
            resolve_restore_target_path(&snap, &entry.path, &dest_root, req.restore_to_original)?;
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

/// Restore selected paths (or entire snapshot) via streaming I/O with integrity checks,
/// optional 1-click original location, `mtime`, and Unix permissions restoration.
pub async fn restore_snapshot(job: &BackupJob, req: &RestoreRequest) -> Result<u64> {
    let backend = create_backend(&job.target)?;
    let master_key = open_or_init_repo(backend.as_ref(), job).await?;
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

        let mut target_path =
            resolve_restore_target_path(&snap, &entry.path, &dest_root, req.restore_to_original)?;
        if entry.is_dir {
            fs::create_dir_all(&target_path).await?;
            continue;
        }

        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).await?;
        }

        if target_path.exists() {
            match req.conflict {
                ConflictStrategy::Skip => continue,
                ConflictStrategy::Overwrite => {}
                ConflictStrategy::Rename => {
                    target_path = unique_renamed_path(&target_path);
                }
            }
        }

        // Stream directly to a sibling temp file, verifying every chunk and the full-file hash.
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

        // Atomic replace on Unix & Windows.
        if target_path.exists() {
            let _ = fs::remove_file(&target_path).await;
        }
        fs::rename(&tmp_path, &target_path).await?;

        // Restore original modification time and Unix permissions.
        if entry.modified_unix > 0 {
            if let Ok(f) = std::fs::File::options().write(true).open(&target_path) {
                let ts = UNIX_EPOCH + Duration::from_secs(entry.modified_unix as u64);
                let _ = f.set_modified(ts);
            }
        }
        #[cfg(unix)]
        if entry.permissions > 0 {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(
                &target_path,
                std::fs::Permissions::from_mode(entry.permissions & 0o7777),
            );
        }

        restored_files += 1;
    }

    Ok(restored_files)
}

fn temp_restore_path(target: &Path) -> PathBuf {
    let fname = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    target.with_file_name(format!(".{fname}.{}.haven-tmp", Uuid::new_v4().simple()))
}

/// Verify integrity of all snapshots and all referenced chunks (packfiles + legacy loose chunks).
pub async fn verify_repository(job: &BackupJob) -> Result<VerifyReport> {
    verify_repository_sample(job, 100).await
}

/// Verify integrity of a random sample (`sample_percent`, 1..=100) of referenced chunks.
pub async fn verify_repository_sample(job: &BackupJob, sample_percent: u8) -> Result<VerifyReport> {
    let started = Instant::now();
    let backend = create_backend(&job.target)?;
    let master_key = open_or_init_repo(backend.as_ref(), job).await?;
    let snapshots = list_repo_snapshots_with_key(backend.as_ref(), master_key.as_ref()).await?;
    let mut chunk_store = ChunkStore::load(backend.as_ref(), master_key.as_ref()).await?;

    let mut needed_chunks: Vec<String> = {
        let mut set = HashSet::new();
        for s in &snapshots {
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
                        }
                    }
                    Err(_) => corrupted.push(hash.clone()),
                }
            }
        }
    }

    let ok = missing.is_empty() && corrupted.is_empty();
    Ok(VerifyReport {
        job_id: job.id.clone(),
        snapshots_checked: snapshots.len(),
        chunks_checked: needed_chunks.len(),
        chunks_missing: missing,
        chunks_corrupted: corrupted,
        ok,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

/// Apply chain-safe GFS retention pruning, garbage-collect unreferenced loose chunks & packfiles,
/// and repack partially-dead packfiles (>50% dead entries).
pub async fn prune_repository(job: &BackupJob) -> Result<PruneReport> {
    if job.append_only {
        return Err(HavenError::InvalidConfig(
            "Repository is in immutable Append-Only mode — pruning is blocked to protect backup history.".into(),
        ));
    }
    let started = Instant::now();
    let backend = create_backend(&job.target)?;
    let master_key = open_or_init_repo(backend.as_ref(), job).await?;
    let snapshots = list_repo_snapshots_with_key(backend.as_ref(), master_key.as_ref()).await?;

    let mut keep_ids = select_retained_snapshots(&snapshots, &job.retention);
    // Chain safety: never delete a Full baseline still referenced by any retained snapshot.
    let by_id: HashMap<&str, &Snapshot> = snapshots.iter().map(|s| (s.id.as_str(), s)).collect();
    let protected_bases: Vec<String> = keep_ids
        .iter()
        .filter_map(|id| by_id.get(id.as_str()))
        .filter_map(|s| s.base_full_snapshot_id.clone())
        .collect();
    for base in protected_bases {
        keep_ids.insert(base);
    }

    let mut removed_snaps = 0usize;
    let mut referenced_chunks: HashSet<String> = HashSet::new();

    for snap in &snapshots {
        if keep_ids.contains(&snap.id) {
            for f in &snap.files {
                for h in &f.chunks {
                    referenced_chunks.insert(h.clone());
                }
            }
        } else {
            backend.delete(&snapshot_storage_key(&snap.id)).await?;
            removed_snaps += 1;
        }
    }

    let mut chunks_removed = 0usize;
    let mut bytes_reclaimed = 0u64;

    // 1. Garbage-collect unreferenced legacy loose chunks.
    let all_chunk_keys = backend.list("chunks").await.unwrap_or_default();
    for key in all_chunk_keys {
        if let Some(hash) = key.rsplit('/').next() {
            if !referenced_chunks.contains(hash) {
                if let Ok(data) = backend.get(&key).await {
                    bytes_reclaimed = bytes_reclaimed.saturating_add(data.len() as u64);
                }
                if backend.delete(&key).await.is_ok() {
                    chunks_removed += 1;
                }
            }
        }
    }

    // 2. Garbage-collect completely dead packfiles and repack packs with >50% dead entries.
    let mut chunk_store = ChunkStore::load(backend.as_ref(), master_key.as_ref()).await?;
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
            // >50% dead: rewrite live entries into a fresh packfile before removing the old pack.
            if let Ok(old_pack_bytes) = chunk_store
                .read_pack_bytes(backend.as_ref(), &index.pack_id)
                .await
            {
                let old_len = old_pack_bytes.len() as u64;
                let mut live_len = 0u64;
                for entry in live_entries {
                    let start = entry.offset as usize;
                    let end = start.saturating_add(entry.length as usize);
                    if end <= old_pack_bytes.len() {
                        let blob = old_pack_bytes[start..end].to_vec();
                        live_len = live_len.saturating_add(blob.len() as u64);
                        repacker
                            .push(
                                entry.hash,
                                blob,
                                backend.as_ref(),
                                master_key.as_ref(),
                                &mut chunk_store,
                                0,
                            )
                            .await?;
                    }
                }
                bytes_reclaimed = bytes_reclaimed.saturating_add(old_len.saturating_sub(live_len));
                chunks_removed += dead_count;
                packs_to_delete.push(index.pack_id);
            }
        }
    }

    repacker
        .finish(backend.as_ref(), master_key.as_ref(), &mut chunk_store, 0)
        .await?;

    for old_id in packs_to_delete {
        let _ = backend.delete(&pack_index_key(&old_id)).await;
        let _ = backend.delete(&pack_data_key(&old_id)).await;
    }

    Ok(PruneReport {
        job_id: job.id.clone(),
        snapshots_removed: removed_snaps,
        snapshots_kept: keep_ids.len(),
        chunks_removed,
        bytes_reclaimed,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

/// Delete a single snapshot from the backend repository.
pub async fn delete_snapshot(job: &BackupJob, snapshot_id: &str) -> Result<()> {
    if job.append_only {
        return Err(HavenError::InvalidConfig(
            "Repository is in immutable Append-Only mode — deleting snapshots is blocked.".into(),
        ));
    }
    let backend = create_backend(&job.target)?;
    backend.delete(&snapshot_storage_key(snapshot_id)).await
}

fn select_retained_snapshots(snapshots: &[Snapshot], policy: &RetentionPolicy) -> HashSet<String> {
    let mut kept = HashSet::new();
    // Always keep newest `keep_last`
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

fn unique_renamed_path(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "restored".into());
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    for i in 1..10_000 {
        let candidate = parent.join(format!("{stem}_restored_{i}{ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem}_{}{ext}", Uuid::new_v4().simple()))
}

fn meta_mtime(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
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
        assert_eq!(meta_mtime(&meta), 1_700_000_000);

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
            files: vec![FileEntry {
                path: "old/hello.txt".into(),
                is_dir: false,
                size: plain.len() as u64,
                modified_unix: 1_650_000_000,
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
