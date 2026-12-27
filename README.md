# Haven

**Fast, reliable, resource-friendly encrypted backup application written in Rust.**

Haven combines the zero-knowledge security and deduplication of modern open-source backup engines with the clean, intuitive desktop experience of tools like Acronis — without browser-UI friction, heavy background bloat, or subscription fees.

---

## Architecture (Clean Backend / Frontend Separation)

Haven splits responsibilities into four focused binaries so your system stays fast and quiet:

| Component | Binary | Role | Idle RAM |
|---|---|---|---|
| **Backup Daemon** | `havend` | Pure Rust background service: FastCDC + BLAKE3 engine, encryption, scheduler, USB auto-trigger, SQLite stats/logs, GitHub update checker, local IPC server | ~10–15 MiB |
| **System Tray** | `haven-tray` | Ultra-light native Windows 11 / Linux tray icon, OS notifications, quick pause/resume, launches UI on demand | ~4–6 MiB |
| **Desktop UI** | `haven-ui` | Modern Tauri v2 + React + Tailwind + Motion app. **Exits completely when closed** and talks strictly over local IPC (Windows Named Pipes / Linux Unix Domain Socket) | **0 MiB when closed** |
| **CLI** | `haven` | Command-line client & emergency recovery tool using the same IPC protocol | On-demand |

```
[ haven-ui (Tauri v2, on-demand) ] ──┐
[ haven-tray (Native Tray)       ] ──┼── Local IPC (Named Pipe / Unix Socket) ──▶ [ havend (Rust Daemon) ]
[ haven (CLI)                    ] ──┘                                                     │
                                                                                           ▼
                                                                      [ haven-core: FastCDC · BLAKE3 · Zstd · AEAD ]
                                                                                           │
                                                                         ┌─────────┬───────┴───────┬─────────┐
                                                                         ▼         ▼               ▼         ▼
                                                                    Local / USB  SMB / NAS       SFTP     S3 Cloud
```

---

## Features

- **Fast, Deduplicated Engine (`haven-core`)**: Content-Defined Chunking (**FastCDC**), **BLAKE3** hashing, incremental-forever snapshots, and adaptive **Zstandard (zstd)** compression (automatically skips already-compressed media like `.mp4`, `.jpg`, `.zip`).
- **Zero-Knowledge Encryption**: **AES-256-GCM** or **XChaCha20-Poly1305** with **Argon2id** key derivation.
- **v1 Storage Backends**: Local Drives & USB (with connect auto-trigger), SMB/NAS shares, SFTP/SSH, and S3-compatible object storage (AWS S3, Backblaze B2, Cloudflare R2, Hetzner, Wasabi, MinIO).
- **Windows 11 First + Linux Support**: Windows VSS shadow copies for locked files, Registry/XDG autostart toggle, branded Inno Setup Windows 11 Installer & Uninstaller, plus `systemd --user` unit for Linux.
- **Full Lifecycle Control**: Pause/Resume/Cancel live backups, bandwidth throttling, battery-power pause, include/exclude glob filters & one-click presets, pre/post hooks, GFS retention pruning, and full integrity verification (`verify`).
- **Modern UI & Micro-Interactions**: Toggle Squash, Hold to Confirm, Magnetic Button, Tab Pill Glide, Skeleton Handoff, Button to Progress, Origin-Aware Menu, Search Expand, and Velocity Tilt — all respecting `prefers-reduced-motion`.
- **In-App Updates & Portability**: Automatic GitHub Releases update notifications, Tauri updater integration, encrypted/plain settings export & import, statistics dashboard, and Help & About diagnostics.

---

## Development & Building

### Prerequisites
- **Rust** 1.80+ (`rustup`)
- **Node.js** 22+
- **Linux**: `sudo apt install libdbus-1-dev pkg-config` (plus `libwebkit2gtk-4.1-dev` for Tauri UI builds)
- **Windows 11**: Inno Setup 6 (`iscc`) for building the branded installer

### Run Tests & Build Backend
```bash
cargo test --workspace
cargo build --release --workspace
```

### Build Frontend UI
```bash
cd apps/haven-ui
npm install
npm run build
```

### Build Windows 11 Installer
```powershell
iscc installer\windows\haven.iss
```

---

## License

Copyright © 2026 **TomateMozzarella**

Haven is free software licensed under the **GNU General Public License v3.0 or later** ([LICENSE](LICENSE)).
