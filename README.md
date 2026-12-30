<div align="center">
  <img src="docs/assets/haven-logo.png" alt="Haven Logo" width="112" height="112" />
  <h1>Haven</h1>
  <p><strong>Fast, reliable, resource-friendly encrypted backup written in Rust.</strong></p>
  <p>
    <a href="https://github.com/TomateMozzarella/haven/actions/workflows/ci.yml">
      <img src="https://github.com/TomateMozzarella/haven/actions/workflows/ci.yml/badge.svg" alt="CI Status" />
    </a>
    <a href="https://github.com/TomateMozzarella/haven/releases">
      <img src="https://img.shields.io/github/v/release/TomateMozzarella/haven?include_prereleases&color=7cb9dc" alt="Latest Release" />
    </a>
    <a href="LICENSE">
      <img src="https://img.shields.io/badge/License-GPL--3.0-5ca2cc.svg" alt="License: GPL-3.0" />
    </a>
    <img src="https://img.shields.io/badge/Platforms-Windows%2011%20%7C%20Linux-2d3542.svg" alt="Platforms" />
  </p>
  <p>
    <a href="docs/README.md">Documentation</a> ·
    <a href="ROADMAP.md">Roadmap</a> ·
    <a href="docs/implementation-roadmap.md">Technical Spec</a> ·
    <a href="CHANGELOG.md">Changelog</a> ·
    <a href="https://github.com/TomateMozzarella/haven/releases">Downloads (Installer & Portable)</a>
  </p>
</div>

---

## Live Demo

<div align="center">
  <img src="docs/assets/haven-demo.gif" alt="Haven Backup Demo" width="880" />
</div>

---

## Why Haven?

Most backup tools force an uncomfortable trade-off: open-source tools often run in a browser tab with cumbersome updates, while commercial suites are expensive and bloated with antivirus modules.

**Haven** delivers a calm, native, high-speed backup experience built in Rust:
- **Single Ultra-Light Background Process**: Only one native Rust executable (`havend`, with an embedded **dynamic 4-state system tray** and *"Run job now"* menu) runs in the background (**~2–4 MiB RAM**). The desktop UI (`haven-ui`) runs strictly **on demand** and exits completely when closed (**0 MiB RAM**).
- **Installer & Portable Edition**: Install cleanly with the branded Windows 11 Inno Setup wizard or run **Haven Portable** from any folder/USB drive with zero Registry or `%APPDATA%` changes.
- **Zero-Blocker Multi-GB Performance**: Bounded-RAM streaming **FastCDC** + parallel **rayon** workers + **16 MiB packfile bundling** + SQLite `mtime + size` **fast-skip cache**.
- **True Disaster Recovery & Acronis-Class Restore**: Re-attach an existing repository on a new PC in seconds, browse snapshots in a **collapsible folder tree**, inspect every **file version timeline**, preview **dry-runs**, and restore directly to the **original location** with preserved timestamps and permissions.
- **Calm Frosted Liquid Glass UI**: Windows 11-tuned Sky-Blue (`#0284c7`) & matte anthracite design with native DWM titlebar matching, circular View-Transition theme wipe (**System / Light / Dark**), hover-expanding **ToastStack**, bilingual **English & German** support, and native OS folder/file pickers.

---

## Screenshots

| Dark Mode (Anthracite & Sky-Blue) | Light Mode |
|---|---|
| <img src="docs/assets/haven-dashboard-dark.png" alt="Haven Dark Mode" width="440" /> | <img src="docs/assets/haven-dashboard-light.png" alt="Haven Light Mode" width="440" /> |

---

## Key Features

| Category | Capabilities |
|---|---|
| **Streaming Engine & Speed** | Bounded-memory **StreamCDC**, parallel **rayon** compression/encryption workers, **16 MiB packfiles** (`packs/*.pack` + encrypted `index/*.idx` with legacy chunk fallback), **sub-second / inode / source-root fast-skip cache**, and adaptive **Zstandard** compression. |
| **Backup Strategies, CDP & 3-2-1** | True **Incremental-Forever**, **Full**, **Incremental**, **Differential**, and **CDP / Nonstop (Real-Time)** filesystem-watcher chains with deferred-batch retention & compaction, periodic `full_every_n_runs`, owner-isolated & chain-safe GFS pruning, verified pack repacking, and UI-configurable **3-2-1 secondary replication**. |
| **Zero-Knowledge, Security & Immutability** | Client-side **AES-256-GCM** or **XChaCha20-Poly1305** with **Argon2id** and `ZeroizeOnDrop`. Local secrets (passphrases, cloud keys, SMTP, Gotify, webhooks) sealed via **Windows DPAPI** / machine key and redacted over user-scoped IPC. **Ransomware Guard**, repository-wide **Append-Only Mode**, **S3 Object Lock**, strict `quick-xml` storage parsing, and SSH **host-key pinning**. |
| **Storage Targets & 70+ Clouds** | **Local / USB Drives** (fail-closed volume-label/serial edge-triggered auto-backup), **SMB / NAS** (Win32 `WNetAddConnection2W`), **persistent pure-Rust SFTP** (`known_hosts.json` pinning), **S3-Compatible Cloud** (paginated `ListObjectsV2` + SigV4 + Object Lock), **WebDAV**, native **Azure Blob Storage** (SAS & SharedKey), and universal **`rclone` bridge** (OneDrive, Google Drive, Dropbox, GCS, Box, Mega, FTP/FTPS, etc.). |
| **Disaster Recovery, Mounts & Restore UX** | **Import Existing Repository**, **Mountable Read-Only Snapshots** (isolated private temp copy with free-space check), backup/restore **Dry-Run Previews**, **hierarchical folder tree**, **File Version Timeline**, full-file **100% verify**, traversal/symlink/SUID restore guards, and **1-click restore to original location**. |
| **Bare-Metal Imaging, Cloning & Rescue** | **Isolated Disk & Partition Imaging** (`image_chunks/` + shared `image_repo.json`, sparse 4 MiB encrypted blocks + Windows VSS), **Image Restore UI** (pre-verified atomic restore + BLAKE3 read-back), **Safe 1:1 Disk Cloning** (fail-closed OS lock, serial confirmation, tail truncation & BLAKE3 verify), and **Offline Rescue Kit / WinPE ADK Builder** with masked `HAVEN_PASSPHRASE` CLI. |
| **Filters, Analytics & Power** | **Max file size**, **Regex excludes**, hidden/system filters, full-subtree directory exclusion, **Symlink policies** (`Skip` / `StoreLink` / `Follow`), **30-Day Time-Series Charts**, DST-safe scheduling (`last_scheduled_run_at`), Win32 battery/metered pause, post-backup Sleep/Shutdown, **Desktop / ntfy / Gotify / Webhook / SMTP**, **SHA-256 enforced HTTPS updates**, and **`--locked` reproducible builds**. |

---

## Architecture

```text
[ haven-ui (Tauri v2, on-demand, 0 MiB when closed) ] ──┐
[ haven (CLI & Recovery)                            ] ──┼── Local IPC (Named Pipe / Unix Socket) ──▶ [ havend (Daemon + Dynamic Tray, ~2–4 MiB) ]
                                                                                                                  │
                                                                                                                  ▼
                                                                             [ haven-core: StreamCDC · Packfiles · Fast-Skip · Anomaly Guard · Mounts ]
                                                                                                                  │
                                                                            ┌─────────┬──────────┬──────────┬─────┴────┬────────┬──────────┐
                                                                            ▼         ▼          ▼          ▼          ▼        ▼          ▼
                                                                       Local / USB  SMB/NAS  Pure-Rust   S3 (+Lock)  WebDAV  Azure Blob  Rclone (70+)
```

---

## Quick Start

### Download Prebuilt Release
Grab the **Windows 11 Installer (`Haven-Setup-x.y.z-x64.exe`)**, **Windows Portable (`Haven-Portable-x.y.z-win64.zip`)**, **Linux tarball**, and **`SHA256SUMS.txt`** from [GitHub Releases](https://github.com/TomateMozzarella/haven/releases).

### Build from Source

```bash
# 1. Run Rust tests & build daemon and CLI
cargo test --workspace
cargo build --release --workspace

# 2. Build the desktop UI frontend
cd apps/haven-ui
npm ci
npm run build
```

---

## Documentation & Roadmap

- [Documentation Index](docs/README.md)
- [Architecture & Process Separation](docs/architecture.md)
- [Storage Backends (Local/USB, SMB, SFTP, S3, WebDAV)](docs/storage-backends.md)
- [Encryption & Repository Security](docs/encryption-and-security.md)
- [Implementation Roadmap (v0.3 → v1.0)](docs/implementation-roadmap.md)
- [Building, Packaging & Releasing](docs/building-and-releasing.md)
- [Roadmap Overview](ROADMAP.md)
- [Changelog](CHANGELOG.md)

---

## License

Copyright © 2026 **TomateMozzarella**

Haven is free software released under the **GNU General Public License v3.0 or later** ([LICENSE](LICENSE)).
