use chrono::{Datelike, Utc};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::fs;
use tracing::{info, warn};
use uuid::Uuid;
use walkdir::WalkDir;

use crate::chunker::{chunk_bytes, compress_chunk, decompress_chunk, is_likely_incompressible};
use crate::crypto::{MasterKey, RepoKeyHeader};
use crate::error::{HavenError, Result};
use crate::filter::PathFilter;
use crate::model::{
    BackupJob, BackupProgress, ConflictStrategy, FileEntry, PruneReport, RestoreRequest,
    RetentionPolicy, Snapshot, VerifyReport,
};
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

fn chunk_storage_key(hash: &str) -> String {
    let prefix = &hash[..2.min(hash.len())];
    format!("chunks/{prefix}/{hash}")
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

async fn run_hook(cmd: &str) -> Result<()> {
    #[cfg(target_os = "windows")]
    let status = tokio::process::Command::new("cmd")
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

/// Execute a full incremental-forever, deduplicated, optionally encrypted backup for `job`.
pub async fn run_backup(
    job: &BackupJob,
    control: Arc<RunControl>,
    on_progress: Option<ProgressCallback>,
) -> Result<Snapshot> {
    let started = Instant::now();
    let run_id = Uuid::new_v4().to_string();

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
    let filter = PathFilter::build(
        &job.include_patterns,
        &job.exclude_patterns,
        &job.filter_presets,
    )?;

    // Build set of already-stored chunk hashes for O(1) deduplication checks.
    let existing_keys = backend.list("chunks").await.unwrap_or_default();
    let mut existing_chunks: HashSet<String> = existing_keys
        .into_iter()
        .filter_map(|k| k.rsplit('/').next().map(|s| s.to_string()))
        .collect();

    // Phase 1: Discover files across all configured sources.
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

    struct DiscoveredFile {
        abs_path: PathBuf,
        rel_path: String,
        is_dir: bool,
        size: u64,
        modified_unix: i64,
        permissions: u32,
    }

    let mut discovered: Vec<DiscoveredFile> = Vec::new();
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
        let root_label = src_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("source_{src_idx}"));

        if src_path.is_file() {
            let rel_name = Path::new(&root_label);
            if filter.should_include(rel_name) {
                let meta = std::fs::metadata(&src_path)?;
                let size = meta.len();
                total_bytes = total_bytes.saturating_add(size);
                discovered.push(DiscoveredFile {
                    abs_path: vss.resolve_path(&src_path),
                    rel_path: root_label,
                    is_dir: false,
                    size,
                    modified_unix: meta_mtime(&meta),
                    permissions: meta_mode(&meta),
                });
            }
            _vss_guards.push(vss);
            continue;
        }

        for entry in WalkDir::new(&src_path).follow_links(false).into_iter().flatten() {
            let p = entry.path();
            let rel_path_obj = p.strip_prefix(&src_path).unwrap_or(p);
            if !rel_path_obj.as_os_str().is_empty() && !filter.should_include(rel_path_obj) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let rel = rel_path_obj.to_string_lossy().replace('\\', "/");
            let snap_path = if rel.is_empty() {
                root_label.clone()
            } else {
                format!("{root_label}/{rel}")
            };
            let is_dir = meta.is_dir();
            let size = if is_dir { 0 } else { meta.len() };
            total_bytes = total_bytes.saturating_add(size);
            discovered.push(DiscoveredFile {
                abs_path: vss.resolve_path(p),
                rel_path: snap_path,
                is_dir,
                size,
                modified_unix: meta_mtime(&meta),
                permissions: meta_mode(&meta),
            });
        }
        _vss_guards.push(vss);
    }

    let files_total = discovered.len() as u64;
    let mut files_done: u64 = 0;
    let mut bytes_done: u64 = 0;
    let mut bytes_stored: u64 = 0;
    let mut new_chunks: u64 = 0;
    let mut reused_chunks: u64 = 0;
    let mut entries: Vec<FileEntry> = Vec::with_capacity(discovered.len());

    let bw_limit_bps = job.performance.max_bandwidth_kib_s.saturating_mul(1024);

    // Phase 2: Chunk, deduplicate, compress, encrypt & upload.
    for item in discovered {
        control.check_point().await?;

        if item.is_dir {
            entries.push(FileEntry {
                path: item.rel_path,
                is_dir: true,
                size: 0,
                modified_unix: item.modified_unix,
                permissions: item.permissions,
                chunks: Vec::new(),
                file_hash: None,
            });
            files_done += 1;
            continue;
        }

        let data = match fs::read(&item.abs_path).await {
            Ok(d) => d,
            Err(err) => {
                warn!(file = %item.abs_path.display(), error = %err, "Could not read file, skipping");
                files_done += 1;
                continue;
            }
        };

        let file_hash = blake3::hash(&data).to_hex().to_string();
        let skip_comp =
            job.performance.adaptive_compression && is_likely_incompressible(&item.abs_path);
        let chunks = chunk_bytes(&data);
        let mut chunk_hashes = Vec::with_capacity(chunks.len());

        for c in chunks {
            control.check_point().await?;
            if existing_chunks.contains(&c.hash) {
                reused_chunks += 1;
                chunk_hashes.push(c.hash);
                continue;
            }

            let raw_slice = &data[c.offset..c.offset + c.length];
            let compressed = compress_chunk(raw_slice, job.performance.compression_level, skip_comp)?;
            let payload = if let Some(ref key) = master_key {
                key.encrypt(&compressed)?
            } else {
                compressed
            };

            let payload_len = payload.len() as u64;
            let upload_start = Instant::now();
            backend.put(&chunk_storage_key(&c.hash), payload).await?;
            bytes_stored = bytes_stored.saturating_add(payload_len);
            new_chunks += 1;
            existing_chunks.insert(c.hash.clone());
            chunk_hashes.push(c.hash);

            // Cooperative bandwidth throttling
            if bw_limit_bps > 0 {
                let ideal = Duration::from_secs_f64(payload_len as f64 / bw_limit_bps as f64);
                let actual = upload_start.elapsed();
                if ideal > actual {
                    tokio::time::sleep(ideal - actual).await;
                }
            }
        }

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
        });

        if let Some(ref cb) = on_progress {
            let elapsed_s = started.elapsed().as_secs_f64().max(0.001);
            let speed_bps = (bytes_done as f64 / elapsed_s) as u64;
            let remaining = total_bytes.saturating_sub(bytes_done);
            let eta_seconds = if speed_bps > 0 {
                Some(remaining / speed_bps)
            } else {
                None
            };
            let percent = if total_bytes > 0 {
                (bytes_done as f64 / total_bytes as f64 * 100.0).min(100.0) as f32
            } else if files_total > 0 {
                (files_done as f64 / files_total as f64 * 100.0).min(100.0) as f32
            } else {
                100.0
            };
            cb(BackupProgress {
                job_id: job.id.clone(),
                run_id: run_id.clone(),
                phase: "backing_up".into(),
                current_file: item.rel_path,
                files_done,
                files_total,
                bytes_done,
                bytes_total: total_bytes,
                bytes_stored,
                speed_bps,
                eta_seconds,
                percent,
                paused: control.is_paused(),
            });
        }
    }

    let hostname = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "haven-host".into());

    let mut snapshot = Snapshot {
        id: Uuid::new_v4().to_string(),
        job_id: job.id.clone(),
        job_name: job.name.clone(),
        hostname,
        created_at: Utc::now(),
        backup_mode: job.backup_mode,
        replicated: false,
        total_files: entries.iter().filter(|e| !e.is_dir).count() as u64,
        total_bytes,
        stored_bytes: bytes_stored,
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

    // Optional 3-2-1 Replication: mirror repo header, referenced chunks, and snapshot manifest to secondary target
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
                let mut unique_hashes: HashSet<&str> = HashSet::new();
                for f in &snapshot.files {
                    for h in &f.chunks {
                        unique_hashes.insert(h.as_str());
                    }
                }
                for h in unique_hashes {
                    let key = chunk_storage_key(h);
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
        files = snapshot.total_files,
        bytes = snapshot.total_bytes,
        stored = snapshot.stored_bytes,
        "Backup snapshot created"
    );

    Ok(snapshot)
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

/// List all snapshots currently present in the target repository.
pub async fn list_repo_snapshots(job: &BackupJob) -> Result<Vec<Snapshot>> {
    let backend = create_backend(&job.target)?;
    let master_key = open_or_init_repo(backend.as_ref(), job).await?;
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
            Some(ref k) => match k.decrypt(&blob) {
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
    snapshots.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(snapshots)
}

/// Restore selected paths (or entire snapshot when `req.paths` is empty) with integrity checks.
pub async fn restore_snapshot(job: &BackupJob, req: &RestoreRequest) -> Result<u64> {
    let backend = create_backend(&job.target)?;
    let master_key = open_or_init_repo(backend.as_ref(), job).await?;
    let snap = load_snapshot(job, &req.snapshot_id).await?;
    let dest_root = PathBuf::from(&req.destination);
    fs::create_dir_all(&dest_root).await?;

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

        let mut target_path = dest_root.join(&entry.path);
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

        let mut assembled = Vec::with_capacity(entry.size as usize);
        for chunk_hash in &entry.chunks {
            let blob = backend.get(&chunk_storage_key(chunk_hash)).await?;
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
            assembled.extend_from_slice(&plain);
        }

        if let Some(ref expected) = entry.file_hash {
            let actual = blake3::hash(&assembled).to_hex().to_string();
            if actual != *expected {
                return Err(HavenError::IntegrityFailed(format!(
                    "Restored file hash mismatch for {}",
                    entry.path
                )));
            }
        }

        fs::write(&target_path, assembled).await?;
        restored_files += 1;
    }

    Ok(restored_files)
}

/// Verify integrity of all snapshots and referenced chunks in a job's repository.
pub async fn verify_repository(job: &BackupJob) -> Result<VerifyReport> {
    let started = Instant::now();
    let backend = create_backend(&job.target)?;
    let master_key = open_or_init_repo(backend.as_ref(), job).await?;
    let snapshots = list_repo_snapshots(job).await?;

    let mut needed_chunks: HashSet<String> = HashSet::new();
    for s in &snapshots {
        for f in &s.files {
            for h in &f.chunks {
                needed_chunks.insert(h.clone());
            }
        }
    }

    let mut missing = Vec::new();
    let mut corrupted = Vec::new();

    for hash in &needed_chunks {
        let key = chunk_storage_key(hash);
        match backend.get(&key).await {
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

/// Apply Grandfather-Father-Son (GFS) retention policy and garbage-collect unreferenced chunks.
pub async fn prune_repository(job: &BackupJob) -> Result<PruneReport> {
    let started = Instant::now();
    let backend = create_backend(&job.target)?;
    let snapshots = list_repo_snapshots(job).await?;

    let keep_ids = select_retained_snapshots(&snapshots, &job.retention);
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

    // Garbage-collect unreferenced chunks
    let all_chunk_keys = backend.list("chunks").await.unwrap_or_default();
    let mut chunks_removed = 0usize;
    let mut bytes_reclaimed = 0u64;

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
    years.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, id) in years.into_iter().take(policy.keep_yearly) {
        kept.insert(id);
    }

    kept
}

fn take_newest(map: HashMap<(i32, u32), String>, limit: usize) -> Vec<((i32, u32), String)> {
    let mut items: Vec<_> = map.into_iter().collect();
    items.sort_by(|a, b| b.0.cmp(&a.0));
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
    use crate::model::{CipherSuite, StorageTarget};
    use tempfile::tempdir;

    #[tokio::test]
    async fn full_backup_dedup_restore_verify_prune_cycle() {
        let src = tempdir().unwrap();
        let repo = tempdir().unwrap();
        let restore_dir = tempdir().unwrap();

        std::fs::write(src.path().join("notes.txt"), b"Hello Haven Backup World!").unwrap();
        std::fs::create_dir_all(src.path().join("nested")).unwrap();
        std::fs::write(
            src.path().join("nested/data.bin"),
            vec![42u8; 300_000],
        )
        .unwrap();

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

        // First backup
        let snap1 = run_backup(&job, RunControl::new(), None).await.unwrap();
        assert_eq!(snap1.total_files, 2);
        assert!(snap1.new_chunks > 0);

        // Second backup with no changes -> 100% deduplicated!
        let snap2 = run_backup(&job, RunControl::new(), None).await.unwrap();
        assert_eq!(snap2.new_chunks, 0);
        assert_eq!(snap2.reused_chunks, snap1.new_chunks);
        assert_eq!(snap2.stored_bytes, 0);

        // Verify integrity
        let verify = verify_repository(&job).await.unwrap();
        assert!(verify.ok);
        assert_eq!(verify.snapshots_checked, 2);

        // Restore
        let count = restore_snapshot(
            &job,
            &RestoreRequest {
                job_id: job.id.clone(),
                snapshot_id: snap2.id.clone(),
                paths: vec![],
                destination: restore_dir.path().to_string_lossy().to_string(),
                conflict: ConflictStrategy::Overwrite,
            },
        )
        .await
        .unwrap();
        assert_eq!(count, 2);

        // Prune (keep_last = 1 -> removes 1 snapshot)
        let prune = prune_repository(&job).await.unwrap();
        assert_eq!(prune.snapshots_kept, 1);
        assert_eq!(prune.snapshots_removed, 1);
    }
}
