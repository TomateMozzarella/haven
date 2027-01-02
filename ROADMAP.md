# Haven Roadmap

Haven combines the zero-knowledge reliability and deduplication strength of **Duplicati** with the calm, native desktop ergonomics of **Acronis True Image** — without browser UIs, bloatware, or subscriptions.

For deep architectural specifications (crates, OS APIs, storage formats, IPC schemas, edge cases, and testing strategies) for every milestone, see [docs/implementation-roadmap.md](docs/implementation-roadmap.md).

---

## v0.1.0 — Core Foundation *(Released)*
- Pure-Rust **FastCDC** chunking, **BLAKE3** deduplication, adaptive **Zstandard** compression
- Zero-knowledge **Argon2id + AES-256-GCM / XChaCha20-Poly1305** encryption
- Storage targets: **Local / USB** (with connect auto-trigger), **SMB / NAS**, **SFTP / SSH**, **S3-compatible**
- Windows **VSS** shadow copies, GFS retention pruning, integrity verification (`verify`), pause/resume/cancel
- Local IPC (Windows Named Pipes / Linux Unix Domain Sockets), SQLite analytics, encrypted settings export/import
- Branded Windows 11 Inno Setup installer & uninstaller, Linux `systemd --user` unit

---

## v0.2.0 — Polished UX, Portable Mode & Extended Backends *(Released)*
- **Unified Single Background Process**: Merged system tray into `havend.exe` (~2–4 MiB RAM) with embedded Windows `.ico` icons for all binaries
- **Portable Edition (`Haven-Portable-win64.zip`)**: Zero Registry / `%APPDATA%` writes when `portable.flag` is present
- **Synvero-Inspired Frosted Glass UI**: Calm glass-blue & matte anthracite sidebar layout, **System / Light / Dark** theme, bilingual **DE / EN**, and **First-Run Setup Assistant**
- **WebDAV Storage Backend**: Nextcloud, Hetzner Storage Box, Synology NAS, ownCloud
- **External Notifications**: **Discord / Slack / Generic JSON Webhooks** & **ntfy** push alerts
- **3-2-1 Replication Backend Foundation**: Initial secondary target mirroring inside `haven-core`

---

## v0.3.0–v0.3.6 — Rock-Solid Engine, Security, Recovery & Windows UX *(Released)*
Delivers **all Category A daily-driver priorities** and resolves every gap surfaced by the v0.2.0 audit:

- [x] **Streaming Engine + Parallel Workers + Fast-Skip Cache**
  - Bounded-RAM `fastcdc::v2020::StreamCDC` + `TeeHashReader` (multi-GB files no longer loaded into RAM)
  - Bounded `rayon` parallel compression/encryption pool honoring `max_threads`
  - SQLite `file_cache` (`mtime + size` fast-skip) skipping unchanged files in milliseconds
  - Streaming chunk-by-chunk restore with incremental BLAKE3 verification and atomic temp-file rename
- [x] **Packfile Bundling, S3 Pagination, Persistent Pure-Rust SFTP & Retry/Resume**
  - 16 MiB packfiles (`packs/<id>.pack` + encrypted `index/<id>.idx`) with seamless read fallback for legacy `chunks/<ab>/<hash>`
  - Full S3 `ListObjectsV2` pagination (`IsTruncated` / `NextContinuationToken`) with SigV4 sorted canonical queries & XML entity unescaping
  - Persistent pure-Rust SFTP client (`russh` + `russh-sftp`) supporting password & SSH key auth on a reused session
  - Exponential-backoff `RetryingBackend` decorator for transient network failures + natural dedup resume after interrupted runs
- [x] **Real Backup Modes & 3-2-1 Replication UI**
  - True `Full`, `Incremental`, `Differential`, and `IncrementalForever` chains with `parent_snapshot_id`, `base_full_snapshot_id`, and periodic `full_every_n_runs`
  - Full **3-2-1 Secondary Offsite Replication Target** configuration & connection test inside `JobEditorModal`
- [x] **Disaster Recovery & Dry-Run Preview**
  - Import/re-attach an existing repository on a new PC (`ImportRepository` + `SyncRepoSnapshots`)
  - Backup & Restore **Dry-Run Preview** before committing any writes or overwrites
- [x] **Acronis-Class Restore UX**
  - Hierarchical collapsible **Folder Tree** (`SnapshotTree`) instead of a flat file list
  - **File Version Timeline** (`FileVersionsModal`) comparing a single file across all snapshots
  - **1-Click Restore to Original Location** (`source_roots` mapping) with `mtime` and Unix permission restoration
- [x] **Automatic Maintenance**
  - Per-job **Auto-Prune** directly after backup (chain-safe baseline protection + packfile garbage collection / repacking)
  - Configurable **Sample Bit-Rot Verification** (`verify_sample_percent`) after backups or via CLI/UI
- [x] **Windows Power, Priority, Bandwidth Windows & USB Volume ID**
  - Native Win32 battery detection (`GetSystemPowerStatus`), metered-connection pause, and low CPU/I/O priority (`SetPriorityClass` / `setpriority`)
  - Post-backup power actions (**Sleep** / **Shutdown**)
  - Time-window bandwidth limits (day vs. night speed cap, wrap-around safe)
  - Drive-letter-independent USB detection via Win32 `GetLogicalDrives` + `GetVolumeInformationW` (volume label or serial)
- [x] **Credential Security & 1-Click In-App Updates**
  - Local secrets sealed with **Windows DPAPI** (`CryptProtectData`) or machine-bound **XChaCha20-Poly1305** on Linux/Portable (seamless legacy plaintext auto-migration)
  - SHA-256 verified 1-click self-updater in `havend` using release `SHA256SUMS.txt` (silent Inno Setup upgrade or detached Portable ZIP swap)
- [x] **SMTP Email Reports & Test Notifications**
  - Async **SMTP** report delivery via `lettre` (`tokio1-rustls-tls`, STARTTLS/TLS)
  - **Send Test Notification** buttons for Desktop, Webhook, ntfy, and SMTP
- [x] **Native OS Picker, Dynamic 4-State Tray & Complete DE/EN UI**
  - Native folder & file pickers (`tauri-plugin-dialog`) across source, target, SSH key, and restore fields
  - Dynamic tray icon & tooltip (`idle` / `active` / `error` / `update`) + **"Run Job Now"** submenu on Windows & Linux
  - 100% bilingual `JobEditorModal` (DE / EN)

---

## v0.4.0 — Power-User, Cloud Diversity & Analytics *(Released)*
- [x] **Cloud Provider Ecosystem**: Universal **`rclone` bridge backend** (unlocking 70+ cloud providers: OneDrive, Google Drive, Dropbox, Box, Mega, GCS, FTP/FTPS, etc.) + native pure-Rust **Azure Blob Storage** (SAS & SharedKey HMAC-SHA256)
- [x] **Mountable Read-Only Snapshots**: One-click **Mount / Open / Unmount** as a read-only virtual drive letter on Windows (`H:\`) or read-only virtual folder on Linux — browse encrypted backups directly in Explorer/Files with automatic cleanup
- [x] **Anomaly / Ransomware Early Warning & Immutable Backups**: Mass-change & ransomware-extension detector (`anomaly.rs`) that halts auto-prune and alerts immediately, plus **Immutable Append-Only Mode** and **S3 Object Lock** (`GOVERNANCE` / `COMPLIANCE`)
- [x] **Advanced Filters & Metadata**: Max file size, **Regex** exclude patterns, hidden/system attribute filters, **Symlink Policy** (`Skip` / `StoreLink` / `Follow`), and transparent excluded-file preview in Dry-Run
- [x] **30-Day Time-Series Analytics Charts**: Interactive zero-dependency SVG charts for 30-day storage growth (Original vs. Stored), throughput trend, and backup duration/health

---

## v0.5.0 — Continuous Data Protection *(Released)*
- [x] **CDP / Nonstop Backup**: Real-time recursive filesystem watcher (`notify` crate — Windows `ReadDirectoryChangesW` & Linux `inotify`) managed directly by `havend`
- [x] Coalescing `CdpDebouncer` (`15–300s` quiet window + max-wait cap) triggering automatic deduplicated micro-snapshots with zero idle polling overhead

---

## v0.6.0 — Bare-Metal Imaging, Cloning & Rescue Media *(Released)*
- [x] **Full Disk & Partition Imaging**: Sparse-aware 4 MiB aligned raw volume capture (`crates/haven-core/src/disks.rs`, Windows VSS live volume support + Linux block devices) with BLAKE3 deduplication, Zstd compression, optional AES-256-GCM encryption, and bit-exact image restore
- [x] **Safe Disk Cloning**: 1:1 disk/partition cloning with OS system-disk lock, target serial confirmation, **Hold-to-Confirm**, and optional post-clone BLAKE3 verification
- [x] **Bootable Rescue USB / ISO Builder**: Self-contained offline recovery kit (`Haven-Rescue/`) with offline-capable `haven` CLI (`disks`, `image`, `restore-image`, `clone`, `rescue`), interactive WinPE & Linux Live scripts, Windows ADK WinPE ISO script, and direct Linux ISO packaging

---

## v0.7.0 — Security & Reliability Hardening *(Released)*
Resolves all **40 findings (H01–H40, including 17 P0 items)** from the Haven 0.6.0 external audit:
- [x] **Data Integrity & Repository Safety (H01–H13, H17)**: Full-file 100% verify, strict read-only verify, abort-on-corrupt prune, isolated `image_chunks/` + `image_repo.json`, owner-isolated composite PK snapshots, all-zero retention safety floor, repo locks, verify-before-prune ordering, sub-second/inode/source-root fast-skip cache, and verified repack
- [x] **Storage, Restore & Mount Hardening (H14–H22, H27, H31)**: Strict HTTP/IO error propagation with `quick-xml` parsing, atomic temp-file writes, traversal/symlink/SUID restore guards, honest symlink handling, full subtree directory exclusion, overlap blocking, private mount dirs with free-space check, SFTP `known_hosts.json` pinning, and Win32 `WNetAddConnection2W` SMB auth
- [x] **Bare-Metal & Rescue Hardening (H23–H26, H39)**: Fail-closed device safety validation, pre-verified atomic image restore with read-back digest check, honest zero-block clone + tail truncation, masked `HAVEN_PASSPHRASE` rescue scripts, honest non-bootable Linux data ISO label, and **Restore Image** tab in `DisksView`
- [x] **Daemon, IPC, Updater, Secrets & Scheduler (H28–H30, H32–H38, H40)**: Per-user scoped IPC with size/timeout caps and secret redaction, mandatory SHA-256 + allowlisted HTTPS updater, strict secret sealing (SMTP/Gotify/Webhook) and safe atomic bundle import, repository-wide Append-Only policy, `update_job_run_state`, deferred CDP retention & compaction, DST-safe `last_scheduled_run_at` scheduling, edge-triggered USB connect, correlation `run_id`, and tracked `Cargo.lock` files (`--locked` CI)

---

## v0.8.0 — Second Audit Remediation *(Released)*
- Addresses the 16 reproduced (R01–R16) and 14 static (S01–S14) findings of the v0.7.0 review; see [CHANGELOG.md](CHANGELOG.md) for per-finding status
- Prune/delete/replication/full-backup data-safety fixes, atomic repository locking, stronger change detection (ctime, optional strict content verify)
- Still open: signed update metadata (S08), live testing on cloud backends, physical disks, WinPE and GUI

---

## v0.8.1 — Third Audit Remediation & Disks UI Polish *(Current Release)*
- Resolves all 12 reproduced finding groups (`N01`–`N12`, including all 6 P0 data-safety items) plus static hardening (`K01`–`K03`, `K05`–`K08`); includes `audit08.rs` and `schedule08.rs` unmodified
- Non-destructive replica writes, universal chunk verification before reuse, persistent inventory ledger & reclaimable-only GC, transient read-error abort, partial/damaged snapshot preservation, read-only import enforcement, unified manifest validation, and job-scoped verify reporting
- UI alignment and full-width layout fixes across **Disks & Rescue** (`Disk Imaging`, `Restore Image`, `Disk Cloning`, `Rescue Media`)
- Still open: `K04` signed update metadata & Windows Named Pipe DACL (planned for v1.0.0), plus live tests against cloud backends, physical disks, VSS, WinPE, and interactive GUI

---

## v1.0.0 — Production Hardening *(Planned)*
- [ ] Code-signed Windows installers (**Authenticode**) and Ed25519-signed Tauri delta manifests
- [ ] Package manager distribution: **WinGet**, **Scoop**, **Flatpak**, **AUR**, `.deb` / `.rpm`
- [ ] Formal repository-format specification freeze & independent cryptographic audit
