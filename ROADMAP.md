# Haven Roadmap

Haven aims to combine the zero-knowledge reliability and deduplication of **Duplicati** with the calm, native desktop ergonomics of **Acronis True Image** — without browser UIs, bloatware, or subscriptions.

---

## v0.1.0 — Core Foundation *(Released)*
- Pure-Rust **FastCDC** chunking, **BLAKE3** deduplication, adaptive **Zstandard** compression
- Zero-knowledge **Argon2id + AES-256-GCM / XChaCha20-Poly1305** encryption
- Storage targets: **Local / USB** (with connect auto-trigger), **SMB / NAS**, **SFTP / SSH**, **S3-compatible**
- Windows **VSS** shadow copies, GFS retention pruning, integrity verification (`verify`), pause/resume/cancel
- Local IPC (Windows Named Pipes / Linux Unix Domain Sockets), SQLite analytics, encrypted settings export/import
- Branded Windows 11 Inno Setup installer & uninstaller, Linux `systemd --user` unit

---

## v0.2.0 — Polished UX, Portable Mode & Extended Backends *(Current Release)*
- **Unified Single Background Process**: Merged system tray into `havend.exe` (~2–4 MiB RAM) with embedded Windows `.ico` icons for all binaries
- **Portable Edition (`Haven-Portable-win64.zip`)**: Zero Registry / `%APPDATA%` writes when `portable.flag` is present
- **Synvero-Inspired Frosted Glass UI**: Calm glass-blue & matte anthracite sidebar layout, **System / Light / Dark** theme, bilingual **DE / EN**, and **First-Run Setup Assistant**
- **Backup Modes**: Explicit **Full**, **Incremental**, **Differential**, and **Incremental-Forever** strategies
- **WebDAV Storage Backend**: Nextcloud, Hetzner Storage Box, Synology NAS, ownCloud
- **3-2-1 Backup Replication**: Optional automatic mirroring of snapshots to a secondary offsite target
- **External Notifications**: **Discord / Slack / Generic JSON Webhooks** & **ntfy** push alerts

---

## v0.3.0 — Cloud OAuth, Email Reports & Smart Scheduling *(Planned)*
- **Cloud Storage Backends**: OneDrive, Google Drive, Dropbox (OAuth2 device flow)
- **Email (SMTP) Reports**: HTML/plain-text summaries on completion or failure
- **Time-Window Bandwidth Throttling**: Different speed limits during daytime vs. night hours
- **In-App File Version Diff & Timeline Slider**: Compare file versions across snapshots visually
- **Interactive Native Folder & File Picker**: Browse local/network folders directly inside the Job Wizard

---

## v0.4.0 — System & Volume Protection *(Planned)*
- **Volume & Disk Image Backup**: Sector-level NTFS/EXT4/FAT32 partition backup with FastCDC deduplication (similar to Acronis & Duplicati 2.4)
- **Live Restore & Mountable Snapshots**: Browse encrypted snapshots as a read-only virtual drive (WinFsp / FUSE)
- **Bootable Recovery Media Builder**: Create a minimal rescue USB image for bare-metal restores

---

## v1.0.0 — Production Hardening *(Planned)*
- Cryptographically signed Windows installers & Tauri Ed25519 in-app delta updates
- Package manager distribution: **WinGet**, **Scoop**, **Flatpak**, **AUR**, `.deb` / `.rpm`
- Independent security & repository-format specification audit
