# Changelog

All notable changes to **Haven** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.8.1] - 2027-01-02

Remediation release for the third external audit of v0.8.0 (`N01`–`N12` reproduced findings and static findings `K01`–`K03`, `K05`–`K08`) plus Disks & Rescue UI layout fixes. The reviewer's `audit08.rs` (29 tests: 26 cross-platform + 3 Windows-only) and `schedule08.rs` (3 tests) suites are included unmodified alongside `audit07.rs` (24), `review.rs` (13), and `hardening.rs` (25).

### Data Safety (P0)
- **Non-destructive 3-2-1 replication (N01)**: Replication no longer overwrites existing packfiles on the replica. Existing healthy chunks on the replica are left untouched; missing or corrupt chunks are cryptographically verified from primary and written into new immutable packs on the replica.
- **Universal chunk verification before reuse (N02)**: Both fast-skip cache hits and the chunking loop now cryptographically verify existing chunks before reuse across all backup modes (`IncrementalForever`, `Incremental`, `Differential`, `Full`, `Cdp`), automatically healing corrupt blocks from source.
- **Transient read-error abort & partial/damaged preservation (N03, N04)**: `prune_repository` aborts immediately with 0 deletions on transient I/O or storage read errors (such as a temporarily locked packfile) and preserves partial or damaged snapshots with recoverable files instead of expiring them; aborts with an error if no complete readable snapshot exists.
- **Persistent inventory ledger & reclaimable-only GC (N05)**: Added `repo_inventory.json` tracking committed snapshots and explicit deletion tombstones. `prune_repository` aborts if any expected snapshot manifest is missing from storage listing, and only reclaims packs/loose chunks explicitly dereferenced by deleted snapshots (never deleting unexplained packs or legacy image blocks when metadata is temporarily unavailable).
- **Read-only imported disaster-recovery views (N06)**: Added persistent `BackupJob.read_only`, set automatically on `ImportRepository`, and enforced in both `prune_repository` and `delete_snapshot`.

### Integrity, Scheduling & Diagnostics (P1/P2)
- **Unified manifest validation (N07)**: `load_snapshot` and `load_manifest_inventory` validate key-to-ID match, non-empty IDs, `total_files`, `total_bytes`, and duplicate snapshot IDs.
- **Job-scoped verify completeness & UI status (N08)**: `VerifyReport` now reports `owned_snapshots_checked`, `owned_complete_snapshots`, and `partial_snapshots`; `ok` requires at least one complete readable snapshot owned by the job. Fixed `job_finished` toast styling so `warning` and `cancelled` no longer use the success style.
- **Append-Only policy propagation to replica (N09)**: Replicating an `append_only` job propagates `repo_policy.json` (`append_only: true`) to the replica without downgrading stricter policies.
- **Scheduler backoff on Warning and Cancelled (N10)**: Overdue jobs now back off for 5 minutes after `Failed`/`Warning` and 30 minutes after `Cancelled`.
- **Dry-run authentication errors (N11)**: `dry_run_backup` now propagates wrong-passphrase and repository-open errors instead of returning an unconditional preview.
- **Controlled orphan-index quarantine after recovery (N12)**: When all snapshots are verified readable via live healed packs, `prune_repository` safely quarantines superseded `.idx` files under `quarantine/index/` instead of permanently blocking maintenance.

### Static Hardening & UI
- **Locking, repack completeness & daemon resilience (K01–K03, K05–K08)**: `RepoLockGuard` tracks lease renewal loss (`check_lease()`); `WebDavBackend` implements conditional `put_if_absent` (`If-None-Match: *`); replica `repo.json` uses `put_if_absent`; verify re-checks exclusive locks at completion; repack read-back checks `pack_id` and full hash-set completeness against the plan; SFTP identity includes `host_key_fingerprint` and SMTP/Gotify secret inheritance checks server/user identity; scheduler drains pending CDP reruns and deduplicates corrupt row logs; `ListJobs` uses `list_jobs_resilient()`; daemon binds exclusive IPC listener before cleaning orphaned mounts; live-file retry checks full file identity (`inode`, `ctime`, `ctime_nsec`).
- **Disks & Rescue UI fixes**: Aligned the **Create Bare-Metal Image** card vertically with the top disk card in **Disk Imaging**, and removed the narrow `max-w-3xl` cap so **Restore Image**, **Disk Cloning**, and **Rescue Media** span the full content width.

### Known Open Items
- `K04`: Signed release update metadata and explicit Windows Named Pipe DACL remain planned for v1.0.0.
- Live testing against real cloud providers, physical disks, Windows VSS, WinPE boot, and interactive GUI workflows was not performed in this environment.

## [0.8.0] - 2026-12-30

Remediation release for the second external review of v0.7.0 (R01–R16 reproduced, S01–S14 static). The reviewer's `audit07.rs` suite (23 tests on Linux, plus one Windows-only test) is included unmodified together with its fixture, next to `review.rs` (13) and `hardening.rs`.

### Data safety
- **Prune / delete (R01, R02, R03, R11)**: retention only counts complete, readable snapshots; all retained snapshots are verified and repacks are read-back-verified *before* anything is deleted; manifests are deleted first and the run aborts before any data deletion if a manifest delete fails; reclaimed bytes are counted only after confirmed deletes; `delete_snapshot` checks job ownership and holds the repository lock.
- **Full backups & replicas (R05, R06, R07)**: existing chunks/image chunks are verified before reuse and corrupt ones are healed; replication compares BLAKE3 and reads back every object, and the replica snapshot is verified readable before its manifest is published.
- **Change detection (R09, R10, R16)**: fast-skip requires size, mtime, inode, ctime (+ nanoseconds) and a normalized source root; optional `strict_content_verify`; dry-run uses the live chunk store.
- **Legacy & misc (R04, R08, R12–R15)**: legacy 0.6.0 image-manifest hashes are ignored for file backups; last-success timestamps advance only on success; restore enforces exact sizes; verify reports empty repositories as not-ok; repository inspection is read-only.

### Security & reliability
- Atomic repository lock (`put_if_absent`, lease + heartbeat, fail-closed on corrupt locks); symmetric path-overlap checks (S01).
- Credential sentinels are only merged when the target identity matches (S03); clone source/target distinctness check (S04); VSS only for device sources (S05); atomic restore symlink/overwrite (S06); strict WebDAV/rclone not-found handling (S07); resilient job loading (S09); scheduler/CDP rerun fixes (S10); orphaned mount cleanup (S11); verified-clone toast (S12); imported bundles never overwrite existing jobs (S13); `package-lock.json` version synced (S14).

### Known open items
- S08 signed update metadata / Windows pipe DACL (planned for v1.0.0).
- Windows file-identity code and the Windows-only audit test are verified only via Windows CI; no live tests against cloud backends, physical disks, WinPE or the interactive GUI were run.

## [0.7.0] - 2026-12-30

Comprehensive security, data-integrity, and reliability hardening release resolving all **40 findings (H01–H40, including all 17 P0 items)** from the Haven 0.6.0 technical audit. All 13 external audit integration tests (`crates/haven-core/tests/review.rs`) now pass unmodified alongside 20 new regression tests (`crates/haven-core/tests/hardening.rs`).

### Security & Data Integrity
- **Repository Header, Read-Only Verify & Lock Safety (H01, H02, H08, H09, H13, H17)**:
  - `verify_repository` / `verify_repository_sample` are strictly read-only (never initialize `repo.json` on empty targets), report every unreadable snapshot manifest and corrupt pack index, flag empty repositories (`empty_repository`), and perform full ordered file reconstruction and BLAKE3 hash/length verification at 100%.
  - `ChunkStore::load` propagates listing errors, loads `packs/` first, and never registers chunks whose `.pack` object is missing so Full backups cannot reference orphaned indices.
  - `prune_repository` aborts with zero deletions on any corrupt snapshot manifest, corrupt pack index, or unreadable image manifest, protects all live pack entries with full bounds/decrypt/decompress/BLAKE3 verification before repacking, verifies newly written packs exist before deleting old ones, and reports `deletion_errors`.
  - Added repository lock guards (`RepoLockGuard`) plus daemon-side per-repository async mutexes (`repo_locks`) and atomic single-lock `active_runs` registration.
  - Post-backup maintenance now runs sample verification **before** auto-prune and skips pruning/compaction on any verification, replication, anomaly, or partial-read error.
- **Job Isolation, Safety Floor & Append-Only Policy (H05, H10, H33)**:
  - Migrated SQLite `snapshots` table to composite primary key `(job_id, id)`. Retention pruning partitions by owner `job_id` while protecting chunks referenced by all foreign jobs and all disk images. `SyncRepoSnapshots` and `PruneJob` keep owner isolation instead of rewriting foreign snapshot ownership.
  - All-zero GFS retention policies now enforce a safety floor retaining at least the newest snapshot.
  - Added repository-wide `repo_policy.json` append-only enforcement so a second job on the same repository cannot prune or delete snapshots.
- **Backup Completeness, Fast-Skip Accuracy, Replication & Dry-Run (H06, H07, H11, H12, H18, H19, H20, H21)**:
  - Missing source paths fail immediately; read/stat errors are recorded in `partial_errors` (downgrading status to `Warning` and suppressing fast-skip cache replacement, auto-prune, and post-backup shutdown). Anomaly detection triggers on 100% disappearance even when fewer than 10 files existed previously.
  - Fast-skip cache now checks `modified_nsec`, `inode`, `ctime_unix`, and `source_root` so same-second edits and renamed source roots are never skipped.
  - Replication executes before primary manifest publication so `replicated = true` persists accurately; failed replication downgrades status to `Warning` and suppresses auto-prune.
  - `dry_run_backup` shares effective backup-mode planning (accurate periodic Full read estimates) and excludes root directory metadata from file/byte totals.
  - Implemented explicit `SymlinkPolicy::StoreLink` symlink restoration, `exclude_dir_subtree_reason` full-subtree pruning, `validate_target_source_overlap` checks on backup/upsert/import, live-file re-stat retry with `bytes_read` verification, and worker-scoped low thread priority (`apply_low_thread_priority`).
- **Storage Adapters (H14, H27, H31)**:
  - `local`, `s3`, `azure`, `webdav`, `rclone`, and `sftp` strictly distinguish `404`/not-found from HTTP, IO, auth, or malformed-response errors; `local::put` uses `sync_all()` + atomic replace (`MoveFileExW` on Windows, `rename` on Unix).
  - Replaced manual XML substring scanning in `s3.rs`, `azure.rs`, and `webdav.rs` with strict `quick-xml` parsing.
  - Added persistent SFTP `known_hosts.json` host-key verification (`verify_host_key`) with explicit `SHA256:...` pinning (`host_key_fingerprint`) and TOFU pinning restricted to `Test Connection`.
  - Replaced Windows SMB `net use` CLI password invocation with Win32 `WNetAddConnection2W` and propagated authentication errors.
- **Restore & Mount Safety (H15, H16, H22)**:
  - Restore validates relative path components, rejects traversal and redirected symlink/reparse escapes, strips Unix SUID/SGID/sticky bits (`& 0o0777`), validates symlink targets stay inside the destination root, and publishes temp files atomically without deleting existing targets before replacement.
  - Snapshot mounts use unique private staging directories (`0o700`), verify available free space (`statvfs` / `GetDiskFreeSpaceExW`), discard staging directories on errors, enforce read-only permissions strictly, and clearly label mounts as temporary decrypted copies.
- **Bare-Metal Imaging, Cloning & Rescue Media (H03, H04, H23, H24, H25, H26, H31, H39)**:
  - Isolated bare-metal images into `image_chunks/` with a shared `image_repo.json` encryption header so 2nd+ encrypted images reuse the same master key, reject encryption-mode mismatches, and never collide with file-backup `chunks/` (with legacy read-only fallback).
  - `list_disks` propagates enumeration errors; `enforce_target_safety_with_inventory` fails closed on missing/empty inventory, unrecognized devices, OS/boot disks or partitions, and mismatched serials; `clone_disk` checks canonical path aliases and target capacity.
  - `restore_disk_image` pre-verifies **every** extent, length, chunk hash, and total BLAKE3 digest before opening/modifying the target, writes regular files atomically via temp file, and performs full read-back verification.
  - `clone_disk` always writes all-zero blocks honestly (`zero_blocks_written`), truncates longer pre-existing target files, and runs full read-back verification.
  - `build_rescue_media` reports `cli_embedded` (warning when CLI is absent), adds strict `$ErrorActionPreference = 'Stop'` and `$LASTEXITCODE` checks in `build-winpe-iso.ps1`, masks passphrases via `HAVEN_PASSPHRASE` (`Read-Host -AsSecureString` / `stty -echo`), and clearly labels Linux ISOs as **non-bootable offline data ISOs**.
  - Added a dedicated **Restore Image** sub-tab in `DisksView.tsx` wired to `restoreDiskImage` with serial confirmation and `HoldToConfirm`.
- **IPC, Updater, Secrets, Export/Import & Daemon Reliability (H28, H29, H30, H32, H34, H35, H36, H37, H38, H40)**:
  - Scoped IPC endpoints per user (hashed Windows Named Pipe `haven-daemon-<12 hex>`, Unix `0o700` dir / `0o600` socket), enforced 8 MiB line cap + 30s timeout, and redacted secrets in `ListJobs` / `GetSettings` / `ImportRepository` responses with sentinel merging on write.
  - `updater.rs` enforces allowlisted HTTPS GitHub release URLs, safe artifact filenames, and mandatory 64-hex SHA-256 verification before downloading or installing.
  - `secrets.rs` propagates sealing/unsealing errors and seals `smtp.password`, `gotify_token`, and `webhook_url`; `export_bundle` rejects `include_secrets = true` without a passphrase and strips `webhook_url` in sanitized exports; `import_bundle` validates atomically in one transaction, disables imported jobs, and clears shell hooks.
  - `update_job_run_state` updates only run timestamps/status on existing jobs so concurrent edits or deletions are never overwritten or resurrected.
  - `CdpDebouncer` retains deferred batches (`deferred_ready`) across blocked ticks, `spawn_cdp_watcher` fails if zero sources can be watched, `havend` queues overlapping CDP triggers via `cdp_pending_rerun`, and `cdp_compact_after_count` is now enforced.
  - `scheduler.rs` separates `last_run_at`, `last_success_at`, and `last_scheduled_run_at` with DST-safe slot resolution, weekly catch-up, failure backoff, and edge-triggered USB connect detection (`usb_present`).
  - `platform::resolve_usb_target_path` fails closed when a configured volume label is absent and preserves nested Linux subpaths.
  - Propagated a single correlation `run_id` across IPC start, live progress, and `RunRecord` history; logged DB persistence errors visibly.

### Changed
- **Reproducible Builds**: Both `Cargo.lock` and `apps/haven-ui/src-tauri/Cargo.lock` are now tracked in Git, and GitHub Actions CI enforces `cargo test --locked --workspace` on both Windows and Linux.
- **UI Clarifications**: Added optional SSH Host Key Fingerprint inputs in `JobEditorModal` and `ImportRepoModal`, retention all-zero safety-floor note, repository-wide Append-Only clarification, decrypted-copy mount notice, and honest non-bootable Linux Data ISO labeling.

## [0.6.0] - 2026-12-30

### Added
- **Bare-Metal Disk & Partition Imaging** (`crates/haven-core/src/disks.rs`):
  - Physical disk & partition inventory on **Windows** (CIM `Get-Disk` / `Get-Partition` / `Get-Volume`) and **Linux** (`lsblk -J`) with live elevation status detection.
  - Sparse-aware deduplicated raw volume imaging (`create_disk_image` / `restore_disk_image`) streaming 4 MiB aligned blocks, skipping all-zero extents, deduplicating via BLAKE3, compressing with Zstandard, and optionally encrypting with **Argon2id + AES-256-GCM** (with automatic Windows VSS shadow copy support for live OS volumes).
- **Safe 1:1 Disk Cloning** (`clone_disk`):
  - Streams 4 MiB aligned blocks directly from source to target with optional post-clone bit-exact **BLAKE3 verification**.
  - Built-in safety locks: refuses to overwrite the running OS/system disk and requires explicit target serial confirmation + **Hold-to-Confirm** in the UI.
- **Bootable Rescue Media / Offline USB Builder** (`build_rescue_media`):
  - Generates a self-contained offline recovery kit (`Haven-Rescue/`) containing the companion `haven` CLI binary, interactive WinPE (`haven-recover.ps1`) and Linux Live (`haven-recover.sh`) recovery wizards, automated Windows ADK WinPE ISO script (`build-winpe-iso.ps1`), optional direct Linux ISO creation (`xorriso`/`mkisofs`), and optional sanitized job reference export.
- **New `Disks & Rescue` UI Tab** (`apps/haven-ui/src/components/DisksView.tsx`) and offline-capable **`haven` CLI** commands (`haven disks`, `haven image`, `haven restore-image`, `haven clone`, `haven rescue`) that work even without `havend` running in WinPE or Linux Live environments.

### Changed
- **Schedule & Maintenance Tab Pill**: Switched the schedule-mode selector inside `JobEditorModal` to the calm gray `subtle` glide pill style, matching the Target and Notifications provider tabs.

## [0.5.0] - 2026-12-29

### Added
- **Continuous Data Protection (CDP / Nonstop Real-Time Backup)**:
  - Added recursive OS filesystem watching (`crates/haven-core/src/cdp.rs`, powered by `notify` — Windows `ReadDirectoryChangesW` / Linux `inotify`) with a coalescing `CdpDebouncer` (`15–300s` quiet window + max-wait cap).
  - Daemon (`havend`) automatically syncs active CDP watchers at startup and whenever jobs are saved, deleted, or imported, triggering deduplicated micro-snapshots immediately after file bursts settle.
  - Added **CDP / Nonstop (Real-Time)** backup mode and debounce window configuration in the Job Wizard (`JobEditorModal`).
- **Single-Instance Desktop UI**: Integrated `tauri-plugin-single-instance` so launching `haven-ui` while it is already open focuses and unminimizes the existing window instead of spawning duplicate instances.
- **Streaming Update Progress Banner**:
  - Upgraded `havend` self-updater to stream release downloads in chunks with incremental SHA-256 verification and emit `UpdateProgressEvent` (`downloading` with MB/MB & %, `verifying`, `installing` with `/SUPPRESSMSGBOXES`) every ~80 ms.
  - Moved the sky-tinted glass Update Banner to the top of `<main>` across all tabs with an inline progress bar inside the same card (no extra green success toast) and deduplicated once-per-version `info` toast notifications.

### Changed
- **Job Wizard Target Tabs & Ransomware Guard Layout**:
  - Aligned target protocol tabs flush with the `1. SOURCE` and `2. TARGET` cards (`fullWidth`) using the calm gray `subtle` glide pill style.
  - Stacked the **Ransomware / Mass-Change Early Warning** toggle and **Alert Threshold (%)** input vertically for cleaner alignment.
- **Concise Import Label**: Renamed `Import Repository` / `Repository importieren` to **Import** / **Importieren** in the Backups header.

## [0.4.0] - 2026-12-29

### Added
- **Universal `rclone` Cloud Bridge (70+ Providers)** (`StorageTarget::Rclone`): Back up directly to OneDrive, Google Drive, Dropbox, Box, Mega, pCloud, GCS, FTP/FTPS, and any other rclone remote via `rclone rcat` / `cat` / `lsjson` / `deletefile` with zero idle daemon RAM overhead.
- **Native Azure Blob Storage Backend** (`StorageTarget::AzureBlob`): Pure-Rust REST client supporting both **SAS Token** and **SharedKey HMAC-SHA256** authentication, paginated XML listing, and DPAPI/machine-key secret sealing.
- **S3 Object Lock (`GOVERNANCE` & `COMPLIANCE`)**: Optional per-job `x-amz-object-lock-mode` and `x-amz-object-lock-retain-until-date` headers signed via AWS SigV4 on every PUT.
- **Mountable Read-Only Snapshots**: One-click **Mount** / **Open** / **Unmount** in the Snapshots view (`MountSnapshot`, `UnmountSnapshot`, `ListMounts` IPC). Maps a read-only virtual drive letter (e.g., `H:\`) on Windows via `subst` or a read-only virtual folder on Linux — zero third-party kernel driver install required, with automatic cleanup on unmount and daemon exit.
- **Ransomware / Mass-Change Early Warning & Immutable Append-Only Mode**:
  - Compares each new snapshot against the previous snapshot (`anomaly.rs`) to detect mass modifications, deletions, or ransomware extensions (`.locked`, `.encrypted`, `.lockbit`, etc.), automatically **suspending auto-prune** (circuit breaker), marking the run as `Warning`, and firing alerts.
  - Per-job **Immutable Append-Only** flag blocking `prune_repository` and `delete_snapshot` until explicitly unlocked.
- **Advanced Filters & Metadata**: Max file size cap (`max_file_size_bytes`), **Regex** exclude rules (`regex` crate), skip hidden files (`FILE_ATTRIBUTE_HIDDEN` / Unix dotfiles), skip OS system files (`FILE_ATTRIBUTE_SYSTEM`), configurable **Symlink Policy** (`Skip` / `StoreLink` / `Follow`), and transparent **Excluded Files Preview** with matched rule reasons in `DryRunModal`.
- **30-Day Time-Series Analytics Charts**: Added 30-day daily aggregation (`daily_series`) in `HavenDb::compute_stats()` and zero-dependency responsive SVG charts (**Storage Growth** + **Throughput & Duration**) in the Statistics view.

## [0.3.6] - 2026-12-29

### Changed
- **1:1 Synvero-Aligned Settings Redesign**:
  - Top category `TabPillGlide` (`General | Notifications | Backup & Import | Diagnostics`) sized to `h-11` (`44px`) outer / `h-9 px-3.5 rounded-lg` buttons.
  - **General Tab 3-Card Layout**: Merged *Daemon & Autostart* and *Background Daemon* into a single **Startup & Background Daemon** card with live `Running · XX MiB` status pill and 2 clean toggles (*Run standalone background daemon* + *Start on Windows/OS login*); unified language order (`English | Deutsch`); added subtle divider above *Reduce motion & animations*; converted *Check for updates* into a calm secondary `glass-surface` button and removed the redundant static version box.
  - **Notifications Tab**: Switched the inner 5-channel provider `TabPillGlide` (`Desktop | ntfy | Gotify | Webhook | Email`) to the subtle gray pill variant so it never competes with the Sky-Blue **Send Test** button.
  - **Backup & Import Tab**: Added an `Eye` / `EyeOff` password visibility toggle inside the encryption passphrase field.
  - **Diagnostics Tab**: Promoted **Export Diagnostics** to a primary Sky-Blue button with `FileJson` icon, kept **Refresh** and **Open Logs Folder** icons in Sky-Blue, added a subtle divider above the 4 runtime tiles, and placed the log viewer inside an inset frame.
- **Removed Redundant Logs Sidebar Tab**: Consolidated logs into *Settings → Diagnostics* for a cleaner 5-item sidebar (`Overview`, `Backups`, `Snapshots`, `Statistics`, `Settings`).
- **Clean Windows Apps & Features Metadata**: Control Panel now displays `Haven` as the app name and `Haven` as the publisher.
- **Refreshed README, Screenshots & Live Demo GIF**: Regenerated authentic Light/Dark screenshots and demo GIF directly from `v0.3.6` and updated feature documentation.

### Fixed
- **Permanent `Exit Haven Daemon`**: Fixed tray exit signaling (`notify_one()` + `notify_waiters()`, clean tray drop, `process::exit(0)`) and ensured `haven-ui` only auto-boots `havend` once at startup (never on subsequent refreshes), so exiting the daemon from the system tray keeps it stopped until the next reboot or manual launch.

## [0.3.5] - 2026-12-28

### Changed
- **Synvero-Style 5-Tab Notifications Settings**: Split Settings → Notifications into a clean two-card layout — left card strictly for event toggles (*Notify me on*), right card with a 5-tab `TabPillGlide` (`Desktop | ntfy | Gotify | Webhook | Email`) and a unified Sky-Blue **Send Test** button.
- **Static Backup Job Cards**: Removed the 3D `VelocityTilt` hover effect from backup job cards so cards stay crisp and stationary when opening the `...` context menu.
- **Cleaner Empty State on Backups Tab**: Removed the duplicate *New Backup* and *Import Repository* CTA buttons from inside the Backups empty-state card (already available in the top-right header).
- **Removed Setup Assistant**: Deleted the first-run `OnboardingModal` and its Settings button for a direct, clutter-free workflow.
- **Remote-Only Connection Test**: Scoped the *Test connection* button in the Job Wizard to remote targets (`SMB`, `SFTP`, `S3`, `WebDAV`) instead of showing it for local folders.

### Fixed
- **Job Wizard Step 3 (`Security & Options`) Now Opens Reliably**: Assigned distinct React keys (`wizard-btn-next` / `wizard-btn-save`) and explicit `e.preventDefault()` on the **Next** button so clicking *Next* on Step 2 no longer mutates the button into `type="submit"` and closes the dialog prematurely.
- **Aligned Performance & Power Inputs**: Added `items-end` alignment to the 3-column *Performance & Power* grid so *Default bandwidth limit*, *Zstd compression*, and *Parallel worker threads* align on the exact same baseline.
- **Automatic UI Relaunch After Silent In-App Update**: Added a native Inno Setup `[Run]` entry triggered by `/LAUNCHUI=1` (`IsSilentAutoLaunch`) and simplified `havend`'s updater to invoke the installer directly with `/VERYSILENT /CLOSEAPPLICATIONS /NORESTART /LAUNCHUI=1` instead of a separate PowerShell wrapper.
- **English Localization for `Last run: Never`**: Localized `formatDateTime` (`"Never"` in EN / `"Noch nie"` in DE) and `targetLabel` (`"Local / USB"` vs `"Lokal / USB"`).

## [0.3.4] - 2026-12-28

### Added
- **Card-Stack `ToastStack` with Measured Hover Fan-Out**: Up to 4 stacked toasts bottom-right (5200 ms auto-dismiss, newest in front) that measure real card `offsetHeight` via `useLayoutEffect` and fan out on hover with an exact `8px` gap, vertically centered `items-center` layout, calm Slate/Sky/Rose palette, and inner `.animate-toast-in` animation.
- **Circular View Transition Theme Wipe**: Clicking any theme switch expands the new theme radially from the clicked button (`580ms`, `cubic-bezier(0.25, 0.8, 0.25, 1)`) via `document.startViewTransition`, with automatic fallback for reduced motion.
- **Runtime & Storage + `Open Logs Folder`**: Settings → Diagnostics now shows the runtime mode (`Installed (AppData)` / `Portable`), exact storage path, and a native **Open Logs Folder** button.
- **Synvero-Style Help & About Modal**: Redesigned with a crisp high-contrast surface, 2×2 Quick Links cards (*Project*, *Changelog*, *Updates*, *Documentation*), and an expandable Haven Quick Guide.
- **Clickable Sidebar Daemon Status**: Clicking the bottom-left Daemon badge navigates directly to Settings.

### Changed
- **High-Contrast Create New Backup Dialog**: Replaced the muddy semi-transparent modal surface with a crisp solid `bg-white` / `dark:bg-[#161e2b]` surface, compact pill stepper, Job Name at top, and a clean 2-card **`1. SOURCE` | `2. TARGET`** switcher.
- **Non-Jumping Uniform View Headers**: Every main view now uses an identical `min-h-10` header row with `text-2xl font-semibold tracking-tight` so headings never shift vertically when switching tabs.

### Fixed
- **Tray Icon Left-Click Opens UI**: Disabled `menu_on_left_click` on Windows and wired single left-click (as well as double-click) on the system tray icon to launch Haven UI immediately.
- **Automatic Update Banner Sync & Separate Button States**: Syncs `update_info` during periodic daemon status polling so the top **Update now** banner appears automatically without manually clicking *Check for updates*, and separates `checkBtnState` from `installBtnState` so the banner button never flashes green before downloading.

## [0.3.3] - 2026-12-27

### Added
- **Gotify & Granular Notification Controls**: Redesigned the Notifications tab into a 2-column layout with per-event toggles (backup errors, target unreachable, integrity warnings, completed backups, new version available) and tabbed external channels (**ntfy**, **Gotify**, **Webhook**, **Email**) with individual enable toggles and test buttons.
- **Native Windows Action Center Notifications (`AppUserModelId`)**: Registers `Haven` as a native Windows Action Center `AppUserModelId` with the Haven icon so desktop toasts display under **Haven** instead of Windows PowerShell.
- **Selective Settings Export**: Choose exactly what to include when exporting (**Backup Jobs**, **App Settings & Notifications**, and **Credentials & Passphrases**).
- **Live Daemon Logs in Diagnostics**: Added a live refreshable daemon log panel inside Settings → Diagnostics along with the `Shield` tab icon.

### Changed
- **Overview & Settings Layout Parity**: Moved **+ New Backup** out of the sidebar into the top-right header of Overview and Backups, aligned the larger `h-11` Settings `TabPillGlide` directly alongside the `Settings` title (removing the extra subtitle), and split General settings into dedicated **Appearance** and **Daemon & Autostart** cards.
- **Uniform `h-10` Controls & Smooth Search**: Unified search bar and action button heights (`h-10`), replaced Framer layout distortion on `SearchExpand` with a smooth CSS width glide, and added clear Light/Dark hover feedback to all modal close buttons.

### Fixed
- **Automatic Relaunch After In-App Update**: Silent Inno Setup updates now wait for installation to complete via a hidden helper and automatically relaunch `havend.exe` and `haven-ui.exe`.
- **High-DPI Installer Artwork**: Regenerated `wizard-sidebar.bmp` (`328×628`) and `wizard-small.bmp` (`110×116`) at 2× DPI on Haven's frosted light canvas with clean alpha defringing, eliminating jagged white cutout edges.

## [0.3.2] - 2026-12-27

### Added
- **Calm Frosted Liquid Glass Design System (Windows 11)**: Adopted the unified Sky-Blue (`#0284c7`) & Matt-Anthracite Light/Dark design tokens, Slate typography (`Segoe UI Variable`), `.glass-sidebar` / `.glass-card` / `.glass-surface` surfaces, Emerald/Amber/Rose status colors, uniform `h-10` / `text-sm` / `rounded-xl` control proportions, hidden main-canvas scrollbars, and `6px` thin scrollbars on dense lists/logs.
- **Native Windows 11 DWM Titlebar & Anti-Flash Startup**: Starts the Tauri window hidden (`"visible": false`), applies exact `DWMWA_CAPTION_COLOR` (`#eef3f9` / `#10151e`) and `DWMWA_USE_IMMERSIVE_DARK_MODE` via Win32 DWM API before calling `window.show()` so the titlebar never flashes white on launch.
- **Calm Micro-Animations (`cubic-bezier(0.22, 1, 0.36, 1)`)**: Added **Dark Mode Wipe** (View Transitions API), **Toast Stack**, **Checkmark Draw**, **Badge Pop**, and **Number Odometer** on dashboard KPIs — all respecting `prefers-reduced-motion` and the in-app Reduced Motion setting.

### Changed
- **Consistent Sky-Blue Active Pills**: Active sidebar items and `TabPillGlide` controls now consistently use Sky Blue (`#0284c7`) with crisp white text in both Light and Dark Mode (250 ms glide easing; 160 ms pop menus).

## [0.3.1] - 2026-12-27

### Added
- **Step-by-Step Fixed-Size Backup Wizard**: Redesigned `JobEditorModal` into a 3-step sequential wizard (**1. Sources & Target** → **2. Mode & Schedule** → **3. Security & Options**) with constant modal dimensions, auto-generated (editable) job names from the chosen source folder and target type, and visual Backup Mode selector cards.
- **Categorized Settings View**: Reorganized Settings into 4 clean categories via `TabPillGlide` (**General**, **Notifications**, **Backup & Import**, **Diagnostics**) with gliding pill controls for Language (`DE`/`EN`) and Theme (`System`/`Light`/`Dark`) in both Settings and Onboarding.
- **Empty State Cards**: Added clear empty-state views with helpful guidance and CTAs on the Backups, Snapshots, Statistics, and Logs pages.

### Fixed
- **Windows Console Window Flashes on Settings Changes**: Added `CREATE_NO_WINDOW` (`0x08000000`) to all background Windows subprocess calls (`reg`, `netsh`, `vssadmin`, `powershell`, `net`, `cmd`, `rundll32`, `shutdown`) and stopped re-running OS autostart registration when unrelated settings (such as theme or language) change.
- **Windows Daemon Task Manager Icon & Name**: Regenerated `haven.ico` and `icon.ico` with uncompressed 32-bit BGRA DIB entries (16×16 through 64×64 + 256×256 PNG) so Windows Explorer and Task Manager display the Haven icon crisply on `havend.exe`, and renamed `FileDescription` to **`Haven - Background Daemon`**.
- **Inno Setup Autostart Default & Label**: Removed `checkedonce` so the background daemon autostart task is checked by default on installs and upgrades, and escaped `&&` in the autostart task label.
- **Overlapping Toggle Controls**: Fixed `ToggleSquash` to render as a full-width flex row when labeled, eliminating cramped/overlapping switches across all modals and settings cards.
- **Sidebar Polish**: Removed the version badge next to the Haven title, simplified the sidebar subtitle to `Backup`, and removed the cursor-chasing magnetic effect from the **New Backup** button.

## [0.3.0] - 2026-12-27

### Added
- **Streaming FastCDC Engine & Parallel Workers**: Bounded-memory `StreamCDC` + incremental `TeeHashReader` replaces whole-file RAM reads/writes on both backup and restore, paired with a bounded `rayon` parallel compression/encryption pool respecting `max_threads`.
- **SQLite Fast-Skip Metadata Cache (`file_cache`)**: Unchanged files matching `(mtime, size)` with existing repository chunks skip disk reads and re-chunking in milliseconds (automatically bypassed for `Full` backups).
- **Packfile Bundling (`packs/*.pack` + encrypted `index/*.idx`)**: Bundles encrypted chunks into 16 MiB packfiles to dramatically reduce remote API requests while maintaining seamless read fallback for legacy v0.1/v0.2 loose chunks (`chunks/<ab>/<hash>`).
- **Persistent Pure-Rust SFTP Backend (`russh` + `russh-sftp`)**: Replaces per-chunk OpenSSH subprocess spawning with a single persistent SSH session supporting both password and SSH private key authentication (Ed25519/ECDSA/RSA).
- **Exponential-Backoff Retry Layer (`RetryingBackend`)**: Transparently retries transient network/IO errors on SMB, SFTP, S3, and WebDAV backends without retrying permanent config/auth/integrity failures.
- **Disaster Recovery (`ImportRepository` & `SyncRepoSnapshots`)**: Attach any existing repository on a brand-new PC, verify the passphrase against `repo.json`, and import all remote snapshots immediately.
- **Dry-Run Previews**: Preview backup files (new/modified vs. fast-skipped vs. excluded) and restore conflicts/bytes before touching disk or storage.
- **Acronis-Class Restore Experience**: Collapsible hierarchical folder tree (`SnapshotTree`), **File Version Timeline** (`FileVersionsModal`) comparing a file across snapshots, and **1-Click Restore to Original Location** (`source_roots`) restoring `mtime` and Unix permissions.
- **Real Backup Chains & 3-2-1 UI**: True `Full`, `Incremental`, `Differential`, and `IncrementalForever` chain metadata with periodic `full_every_n_runs`, chain-safe pruning, >50%-dead packfile repacking, and full 3-2-1 secondary target configuration inside `JobEditorModal`.
- **Automatic Maintenance**: Per-job `auto_prune_after_backup` and configurable post-backup **sample bit-rot verification** (`verify_sample_percent`).
- **Windows Power, Priority, Bandwidth Windows & USB Volume ID**: Native Win32 battery detection (`GetSystemPowerStatus`), metered-connection pause, low CPU/I/O priority (`SetPriorityClass` / `setpriority`), post-backup Sleep/Shutdown actions, overnight-safe bandwidth time windows, and drive-letter-independent USB detection (`GetLogicalDrives` + `GetVolumeInformationW`).
- **OS-Protected Credential Sealing**: Secrets in `haven.db` are sealed via **Windows DPAPI** (`CryptProtectData`) on installed Windows systems or machine-bound **XChaCha20-Poly1305** on Linux/Portable, with transparent legacy plaintext migration.
- **SHA-256 Verified 1-Click In-App Updates**: Downloads the matching GitHub Release artifact, verifies its checksum against `SHA256SUMS.txt`, and executes silent Inno Setup upgrades or detached Portable ZIP swaps.
- **SMTP Email Reports & Test Notifications**: Async email reporting via `lettre` (`tokio1-rustls-tls`) plus **Send Test** buttons for Desktop, Webhook, ntfy, and SMTP.
- **Native OS Folder/File Pickers**: Integrated `tauri-plugin-dialog` across sources, targets, SSH keys, and restore destinations.
- **Dynamic 4-State System Tray**: Live icon/tooltip transitions (`idle` / `active` / `error` / `update`) plus a **"Run job now"** submenu on Windows and Linux.
- **Deep Technical Roadmap**: Added [`docs/implementation-roadmap.md`](docs/implementation-roadmap.md) covering v0.3.0 through v1.0.0.

### Fixed
- **S3 `ListObjectsV2` Pagination**: Added `IsTruncated` / `NextContinuationToken` loop with alphabetically sorted AWS SigV4 canonical query parameters and XML entity unescaping (fixes truncation beyond 1,000 objects).
- **Complete Bilingual `JobEditorModal`**: Translated 100% of labels, tabs, presets, and hints between German and English.
- **Removed Placeholder Updater Config**: Replaced non-functional placeholder Ed25519 updater key with the live SHA-256 release updater inside `havend`.

### Changed
- Cleared remaining Rust compiler warnings in `haven-ipc` (removed deprecated `stream.split()`) and `haven-core`.

## [0.2.0] - 2026-12-27

### Added
- **Portable Edition (`Haven-Portable-0.2.0-win64.zip`)**: Run Haven from any folder or USB drive with zero Windows Registry or `%APPDATA%` changes (`portable.flag` stores all data in `./data/`).
- **Backup Modes (`Full`, `Incremental`, `Differential`, `Incremental-Forever`)**: Choose your preferred backup strategy per job, displayed clearly on jobs and snapshots.
- **WebDAV Storage Backend**: Native support for Nextcloud, Hetzner Storage Box, Synology NAS, and ownCloud.
- **3-2-1 Backup Replication**: Automatically mirror snapshots and chunks to a secondary offsite storage target.
- **External Notification Channels**: Send backup alerts to **Discord / Slack / Generic JSON Webhooks** and **ntfy**.
- **First-Run Setup Assistant (`OnboardingModal`)**: Clean guided setup for language (English/German), theme (System/Light/Dark), and background daemon autostart.
- **Synvero-Inspired Frosted Glass UI**: Redesigned calm left-sidebar layout with glass cards, System/Light/Dark theme support, and refined glass-blue & matte anthracite contrast.
- **Project Roadmap**: Added [`ROADMAP.md`](ROADMAP.md) detailing upcoming v0.3, v0.4, and v1.0 milestones.

### Changed
- **Single Unified Background Process (`havend.exe`)**: Embedded the native system tray directly into `havend` (~2–4 MiB RAM total) instead of running two separate executables (`--no-tray` available for headless servers).
- **Embedded Windows Icons**: Added `winresource` build scripts so `havend.exe`, `haven-ui.exe`, and `haven.exe` all display the Haven icon in Task Manager and Windows Explorer.
- **Clean Installer Artwork**: Removed white fringe and bottom decorative pills from the Windows 11 Inno Setup wizard sidebar.

### Fixed
- **Fixed Windows UI Startup (`ERR_CONNECTION_REFUSED localhost`)**: Enabled Tauri `custom-protocol` by default in `haven-ui` so release binaries always embed the compiled frontend instead of attempting to load `http://localhost:1420`.

## [0.1.0] - 2026-12-27

### Added
- **Rust Backup Engine (`haven-core`)**: Content-defined chunking (**FastCDC**), **BLAKE3** content-addressed deduplication, adaptive **Zstandard** compression, and zero-knowledge **Argon2id + AES-256-GCM / XChaCha20-Poly1305** encryption.
- **v1 Storage Backends**: Local & USB drives (with connect auto-trigger), SMB/NAS network shares, SFTP/SSH, and S3-compatible object storage.
- **Desktop UI & IPC**: Tauri v2 on-demand UI over local Named Pipes / Unix Domain Sockets with 9 micro-interactions, analytics dashboard, and encrypted settings export/import.
- **Windows 11 Installer & Linux Unit**: Inno Setup 6 installer/uninstaller and `systemd --user` service.

### Fixed
- Fixed Windows path filtering so exclusion presets match relative paths inside each backup source rather than ancestor directories.
- Hardened Windows VSS path resolution with safe fallback to live file reads.
