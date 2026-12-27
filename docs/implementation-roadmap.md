# Haven Implementation Roadmap

This document specifies the concrete technical design — crates, OS APIs, storage layouts, IPC contracts, UI components, failure modes, and verification strategies — for every planned Haven release from `v0.3.0` through `v1.0.0`.

---

## 1. v0.3.0 — Rock-Solid Core Engine, Security, Recovery & Windows UX (Category A + Audit Fixes)

### 1.1 Streaming FastCDC, Parallel Workers & `mtime + size` Fast-Skip Cache
- **Crates**: `fastcdc = "3.1"` (`fastcdc::v2020::StreamCDC`), `rayon = "1.10"`, `blake3 = "1.5"`, `filetime = "0.2"`.
- **Backup pipeline (`crates/haven-core/src/chunker.rs`, `engine.rs`)**:
  - Wrap `std::fs::File` in a `BufReader` (256 KiB buffer) and a `TeeHashReader<R>` that feeds every byte through `blake3::Hasher` incrementally.
  - Pull chunks from `StreamCDC` (`256 KiB` min / `1 MiB` avg / `4 MiB` max) in bounded batches of `max_threads * 2` chunks so peak memory stays bounded even on 50 GiB+ VM images.
  - Offload each batch via `tokio::task::spawn_blocking` onto a dedicated `rayon::ThreadPool` (`job.performance.max_threads`, or `logical_cores / 2`, min 1) to compute BLAKE3 chunk hashes, adaptive Zstd compression, and AEAD encryption in parallel.
- **Fast-Skip Cache (`crates/haven-core/src/db.rs`)**:
  - Table `file_cache(job_id, rel_path, modified_unix, size, file_hash, chunks_json)` keyed by `(job_id, rel_path)`.
  - When `effective_mode != BackupMode::Full`, if a file matches `(modified_unix, size)` AND every referenced chunk hash is present in the repository's `ChunkStore`, reuse `(file_hash, chunks)` without opening the file.
  - Persisted atomically in a single SQLite transaction after snapshot upload.
- **Streaming Restore**:
  - Write decrypted & decompressed chunks directly to a sibling `.haven-tmp` file via `tokio::fs::File` + `AsyncWriteExt`, updating an incremental `blake3::Hasher`.
  - Delete `.haven-tmp` on any chunk or full-file hash mismatch; otherwise `tokio::fs::rename` into place.
  - Restore `mtime` with `filetime::set_file_mtime` and Unix mode bits (`permissions & 0o7777`).

### 1.2 Packfile Bundling, S3 Pagination, Pure-Rust SFTP & Retry/Resume
- **Packfiles (`crates/haven-core/src/pack.rs`)**:
  - Target pack size: `16 MiB` (`PACK_TARGET_BYTES`).
  - Layout:
    - `packs/<pack_id>.pack`: concatenated encrypted chunk payloads.
    - `index/<pack_id>.idx`: compressed + encrypted JSON `PackIndex { pack_id, entries: [{ hash, offset, length }] }`.
    - Legacy `chunks/<ab>/<hash>` remains readable via `ChunkLocation::Loose(key)` for full backward compatibility with v0.1/v0.2 repositories.
  - `PackWriter` flushes `.pack` first and `.idx` second so interrupted runs never leave dangling index references; already-uploaded packs automatically deduplicate on retry/resume.
  - `ChunkStore` keeps a bounded 4-pack LRU-style cache in memory to make sequential restores and verification fast without exploding RAM.
- **S3 Pagination (`crates/haven-core/src/storage/s3.rs`)**:
  - Loops while `<IsTruncated>true</IsTruncated>` using `<NextContinuationToken>`.
  - AWS SigV4 canonical query parameters sorted strictly alphabetically (`continuation-token` before `list-type=2` before `prefix`).
  - Full XML entity unescaping (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`).
- **Persistent Pure-Rust SFTP (`crates/haven-core/src/storage/sftp.rs`)**:
  - Uses `russh = "0.67"` (with `ring`, avoiding OpenSSL/NASM/CMake C dependencies on Windows) + `russh-sftp = "4.0"`.
  - Single persistent session guarded by `tokio::sync::Mutex<Option<PersistentSftp>>` with cached directory creation and 1 automatic reconnect on dropped connections.
  - Supports both SSH private keys (Ed25519/ECDSA/RSA with `best_supported_rsa_hash`) and password auth.
  - Atomic upload via `.tmp` write + `posix_rename` (falling back to remove + `rename` for SFTP v3 servers).
- **Retry Decorator (`crates/haven-core/src/storage/retry.rs`)**:
  - Wraps remote backends (`SMB`, `SFTP`, `S3`, `WebDAV`) with exponential backoff (`400ms`, `1200ms`, `2800ms`) on transient `Storage` / `Io` errors while passing permanent errors (`InvalidConfig`, `AuthFailed`, `Crypto`, `Cancelled`, `IntegrityFailed`, 404/not-found) straight through.

### 1.3 Real Backup Modes & 3-2-1 Replication UI
- `Snapshot` gains `parent_snapshot_id`, `base_full_snapshot_id`, and `source_roots: HashMap<String, String>`.
- `BackupJob` gains `full_every_n_runs: u32`:
  - `Full`: bypasses fast-skip cache, starts a fresh baseline.
  - `Incremental`: promotes to `Full` if no prior snapshot exists or `runs_since_full >= full_every_n_runs`; otherwise chains `parent_snapshot_id = latest` and `base_full_snapshot_id = latest_full`.
  - `Differential`: promotes to `Full` if no prior `Full` exists or `runs_since_full >= full_every_n_runs`; otherwise sets `parent_snapshot_id = latest_full` and `base_full_snapshot_id = latest_full`.
  - `IncrementalForever`: global FastCDC dedup + fast-skip cache.
- 3-2-1 replication mirrors `repo.json`, referenced packs (`.pack` + `.idx`) and loose chunks, plus snapshot manifests to `job.replication_target`. Fully configurable and testable in `JobEditorModal`.

### 1.4 Disaster Recovery & Dry-Run Preview
- **IPC**: `ImportRepository(ImportRepositoryRequest)`, `SyncRepoSnapshots { job_id }`, `DryRunBackup { job_id }`, `DryRunRestore(RestoreRequest)`.
- `inspect_existing_repo` unlocks `repo.json` directly from any target (rejecting bad passphrases immediately) and reads all remote snapshot manifests into a brand-new local SQLite database.
- `dry_run_backup` executes discovery + filter + `file_cache` matching without reading file bodies or writing to storage.
- `dry_run_restore` resolves target paths (including `restore_to_original`) and counts existing conflicts before restoring.

### 1.5 Acronis-Class Restore UX
- **`SnapshotTree.tsx`**: Collapsible hierarchical folder tree built client-side from `FileEntry[]`, supporting folder-level checkboxes, inline search filtering, size/mtime columns, and a per-file **Versions** trigger.
- **`FileVersionsModal.tsx`**: Calls `ListFileVersions { job_id, rel_path }` to compare timestamps, modes, sizes, and BLAKE3 hashes across snapshots and restore any single version in one click.
- **1-Click Restore to Original Location**: `RestoreRequest.restore_to_original` resolves each file's leading `root_label` through `Snapshot.source_roots` and protects overwrites with `HoldToConfirm`.

### 1.6 Automatic Maintenance & Bit-Rot Verification
- Per-job `auto_prune_after_backup: bool` and `verify_sample_percent: u8` (0–100).
- Chain-safe GFS pruning preserves any `Full` snapshot referenced as `base_full_snapshot_id` by a retained snapshot.
- Pack-aware GC deletes unreferenced loose chunks and unreferenced packfiles, and **repacks** partially-dead packfiles (>50% dead entries) so storage is actually reclaimed.
- `verify_repository_sample` randomly samples `ceil(N * sample_percent / 100)` chunks across packed and loose storage and validates decryption, decompression, and BLAKE3 hashes.

### 1.7 Windows Power, Priority, Bandwidth Windows & USB Volume ID
- **Module**: `crates/haven-core/src/platform.rs`.
- **Battery**: Win32 `GetSystemPowerStatus` (`ACLineStatus == 0`); Linux `/sys/class/power_supply/*/status == "Discharging"`.
- **Metered connection**: Best-effort 60s-cached probe (Linux `nmcli`, Windows safe non-blocking fallback).
- **Low CPU/I/O priority**: Win32 `SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS)`; Unix `libc::setpriority(PRIO_PROCESS, 0, 10)`.
- **Post-backup power action**: `PostBackupAction::{None, Sleep, Shutdown}` triggered only when no other backups are active.
- **Bandwidth time-window**: `effective_bandwidth_bps()` checks current local hour against `[start_hour, end_hour)` (supports overnight wrap-around such as `22 -> 06`).
- **USB Volume Label / Serial resolution**: Windows scans `GetLogicalDrives()` + `GetVolumeInformationW` matching volume label or `XXXX-XXXX` serial and rewrites drive letters automatically; Linux checks `/media/$USER/<label>`, `/run/media/$USER/<label>`, and `/mnt/<label>`.

### 1.8 Local Credential Sealing & 1-Click In-App Updater
- **Secrets (`crates/haven-core/src/secrets.rs`)**:
  - Windows (non-portable): DPAPI `CryptProtectData` / `CryptUnprotectData` (`CRYPTPROTECT_UI_FORBIDDEN`) prefixed `dpapi:`.
  - Linux / Portable fallback: `XChaCha20-Poly1305` keyed from BLAKE3 over `/etc/machine-id` or `<data_dir>/.haven-machine-key` (`0o600`), prefixed `sealed:`.
  - Legacy plaintext values in v0.2 databases unseal transparently and upgrade on next save.
- **Updater (`crates/haven-daemon/src/updater.rs`)**:
  - `release.yml` publishes `SHA256SUMS.txt` alongside all release binaries.
  - `InstallUpdate` downloads the matching asset (`Haven-Setup-*.exe`, `Haven-Portable-*.zip`, or Linux tarball), verifies SHA-256 strictly against `SHA256SUMS.txt`, executes silent Inno Setup (`/VERYSILENT /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS /NORESTART`) or a detached Portable ZIP swap script preserving `data/` and `portable.flag`, and gracefully shuts down `havend`.

### 1.9 SMTP Email Reports & Dynamic 4-State Tray
- **SMTP**: `lettre = "0.11"` (`tokio1-rustls-tls`, zero OpenSSL) in `crates/haven-daemon/src/notify.rs` plus `TestNotification { channel }` IPC method for `desktop`, `webhook`, `ntfy`, and `smtp`.
- **Dynamic Tray (`crates/haven-daemon/src/tray.rs`)**: 4 embedded status icons (`idle`, `active`, `error`, `update`) updated live via `TrayBridge`, tooltip progress indicator, and a dynamic **"Run Job Now"** submenu listing all jobs on Windows (`tray-icon`) and Linux (`ksni`).

---

## 2. v0.4.0 — Power-User, Cloud Diversity & Analytics (Category B)

### 2.1 Native Cloud Providers & Optional `rclone` Bridge
- **Architecture**:
  - Add `StorageTarget::Rclone { remote: String, path: String, config_path: Option<String>, binary_path: Option<String> }` implementing `StorageBackend` over `rclone rcat` / `cat` / `lsjson` / `deletefile` (or persistent `rclone rcd` JSON-RPC localhost API over ephemeral random port + auth token). Immediately unlocks **70+ cloud providers** (OneDrive, Google Drive, Dropbox, Box, Mega, pCloud, Azure Blob, GCS, FTP/FTPS, etc.) without bloating `havend` RAM.
  - First-class native Rust backends (zero external binary required) for **FTP/FTPS** (`suppaftp` with `rustls`), **Azure Blob** (HMAC-SHA256 REST), **Google Cloud Storage**, and **OAuth2 Device Flow** (`oauth2` crate + OS keyring token storage) for **OneDrive**, **Google Drive**, and **Dropbox**.
- **Failure modes**: Token refresh races guarded by per-backend `tokio::sync::Mutex`; rate-limit `429 Retry-After` respected in `RetryingBackend`.

### 2.2 Mountable Encrypted Snapshots (WinFsp / FUSE3)
- **Architecture**:
  - New optional crate `crates/haven-mount` behind feature flag `mount`.
  - **Windows**: `winfsp` crate implementing read-only `FileSystemContext` backed by an LRU-cached `ChunkStore` + snapshot directory tree index (`HashMap<PathBuf, NodeId>`).
  - **Linux**: `fuser` crate implementing read-only `Filesystem`.
  - IPC commands: `MountSnapshot { job_id, snapshot_id, mount_point }`, `UnmountSnapshot { mount_point }`, `ListMounts`.
  - Only `haven-mount` links driver shims; core `havend` memory stays unchanged when nothing is mounted.

### 2.3 Anomaly / Ransomware Early Warning & Immutable Backups
- **Ransomware heuristic (`haven-core/src/anomaly.rs`)**:
  - Compare new snapshot file list against `previous_snapshot`: compute `% modified`, `% deleted`, `% renamed with unknown extension`, and Shannon entropy delta of newly changed file headers.
  - When thresholds exceed configurable limits (default: `> 50%` files changed/deleted), flag snapshot as `RunStatus::Warning`, **automatically suspend `auto_prune_after_backup`** (circuit breaker), and fire high-priority desktop/SMTP/webhook alerts.
- **Immutability**:
  - **Append-Only repo flag** in `repo.json` (daemon refuses `delete_snapshot` / `prune` unless unlocked with separate maintenance key).
  - **S3 Object Lock**: optional `x-amz-object-lock-mode` (`COMPLIANCE` / `GOVERNANCE`) and `x-amz-object-lock-retain-until-date` headers in `S3Backend::put`.

### 2.4 Advanced Filters & Metadata
- Extend `PathFilter`: `max_file_size_bytes: Option<u64>`, `regex_exclude: Vec<String>` (`regex` crate), `skip_hidden_files: bool`, `skip_system_files: bool` (Windows `FILE_ATTRIBUTE_HIDDEN`/`FILE_ATTRIBUTE_SYSTEM`, Unix dotfiles), and `symlink_policy: SymlinkPolicy { Skip, StoreLink, Follow }`.
- Extend `DryRunBackupReport` with `excluded_sample: Vec<(String, String)>` (path + matched rule reason) for transparent filter debugging.

### 2.5 30-Day Time-Series Analytics Charts
- Extend `HavenDb::compute_stats()` with `daily_series: Vec<DailyMetricPoint>` aggregated over the last 30 days (`date`, `original_bytes`, `stored_bytes`, `avg_throughput_bps`, `avg_duration_ms`, `dedup_ratio_pct`, `runs_ok`, `runs_failed`).
- Render crisp, calm SVG/Recharts-free responsive charts in the Statistics view matching Haven's glass-blue & anthracite palette (zero heavy charting bundles, dark/light aware, reduced-motion safe).

---

## 3. v0.5.0 — Continuous Data Protection / Nonstop Backup (Category C1)

- **Windows**: Native NTFS **USN Change Journal** reader (`FSCTL_QUERY_USN_JOURNAL`, `FSCTL_READ_USN_JOURNAL` via `windows-sys`) with fallback to `notify` (`ReadDirectoryChangesW`).
- **Linux**: `notify` crate (`inotify` recursive watcher with queue-overflow full-rescan recovery).
- **Debouncer**: Ring buffer coalescing rapid writes (e.g., IDE saves) over a configurable window (`15s–300s`) before streaming changed paths into micro-snapshots stored under `backup_mode = Cdp`.
- **Compaction**: Periodic hourly/daily merge of micro-snapshots into regular GFS retention points to keep snapshot metadata compact.

---

## 4. v0.6.0 — Bare-Metal Disk / Partition Imaging, Cloning & Rescue Media (Category C2)

- **Raw Volume Capture**:
  - **Windows**: Create persistent VSS shadow copy, open raw volume handle `\\.\GLOBALROOT\Device\HarddiskVolumeShadowCopyN` (`CreateFileW`), skip unallocated clusters via `FSCTL_GET_VOLUME_BITMAP`, and stream allocated extents through `StreamCDC` + `PackWriter` (`image/<disk_id>/layout.json` capturing GPT/MBR partition table + volume metadata).
  - **Linux**: Read block devices / LVM snapshots with optional `e2fsprogs`/ext4 bitmap skipping or sparse-aware extent reads.
- **Disk Cloning**: Target disk safety lock (`HoldToConfirm` + serial mismatch confirmation), partition table rewrite, sector-aligned streaming copy, optional NTFS/ext4 resize.
- **Bootable Rescue USB Builder**: Scripted generator producing a minimal WinPE (via Windows ADK when installed) or Alpine Linux ISO/USB image embedding the static `haven` CLI + unlock wizard for offline bare-metal recovery.

---

## 5. v1.0.0 — Production Hardening

- **Authenticode** signing for Windows binaries and Inno Setup installer.
- **Ed25519** signed `latest.json` Tauri updater manifests (secrets stored in GitHub Actions Environments).
- Automated publishing to **WinGet**, **Scoop**, **Flatpak**, **AUR**, `.deb`, and `.rpm`.
- Frozen repository format spec (`docs/repo-format-v1.md`) and external cryptographic review.
