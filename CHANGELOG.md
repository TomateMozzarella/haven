# Changelog

All notable changes to **Haven** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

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
