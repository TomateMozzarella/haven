# Changelog

All notable changes to **Haven** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-27

### Added
- **Rust Backup Engine (`haven-core`)**: Content-defined chunking (**FastCDC**), **BLAKE3** content-addressed deduplication, adaptive **Zstandard** compression (automatically skips incompressible media formats), and zero-knowledge **Argon2id + AES-256-GCM / XChaCha20-Poly1305** encryption.
- **v1 Storage Backends**: Local & USB drives (with automatic backup on USB connect), SMB/NAS network shares, SFTP/SSH, and S3-compatible object storage (AWS S3, Backblaze B2, Cloudflare R2, Hetzner, Wasabi, MinIO).
- **Clean Backend / Frontend Architecture**:
  - Standalone headless background daemon (`havend`) with low idle memory footprint, scheduler, GFS retention pruning, integrity verification, Windows VSS shadow copies, and GitHub update checker.
  - Ultra-lightweight native system tray (`haven-tray`) with OS notifications and quick controls.
  - On-demand Tauri v2 desktop UI (`haven-ui`) communicating strictly over local IPC (Windows Named Pipes / Linux Unix Domain Sockets) and exiting completely on close.
  - Full command-line client (`haven`).
- **Minimalist Glass-Blue & Anthracite Desktop UI**:
  - Full **Dark Mode** and **Light Mode** support.
  - Full **English & German** bilingual interface.
  - 9 tactile micro-interactions (`ToggleSquash`, `HoldToConfirm`, `MagneticButton`, `TabPillGlide`, `SkeletonHandoff`, `ButtonToProgress`, `OriginAwareMenu`, `SearchExpand`, `VelocityTilt`) with `prefers-reduced-motion` support.
  - Analytics dashboard, encrypted/plain settings export & import, snapshot file explorer, and Help & About dialog with diagnostics export.
- **Branded Windows 11 Installer & Uninstaller**: Custom Inno Setup 6 wizard with Haven logo, autostart option, graceful process shutdown, and optional configuration retention on uninstall.
- **Linux Support**: `systemd --user` service unit and desktop entry.

### Fixed
- Fixed Windows path filtering so exclusion presets match relative paths inside each backup source rather than ancestor directories (e.g., `AppData\Local\Temp`).
- Hardened Windows VSS path resolution with safe fallback to live file reads when shadow paths are inaccessible.
