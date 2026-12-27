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
    <a href="CHANGELOG.md">Changelog</a> ·
    <a href="https://github.com/TomateMozzarella/haven/releases">Downloads (Installer & Portable)</a>
  </p>
</div>

---

## Live Demo

<div align="center">
  <img src="docs/assets/haven-demo.gif" alt="Haven v0.2 Backup Demo" width="880" />
</div>

---

## Why Haven?

Most backup tools force an uncomfortable trade-off: open-source tools often run in a browser tab with cumbersome updates, while commercial suites are expensive and bloated with antivirus modules.

**Haven** delivers a calm, native, high-speed backup experience built in Rust:
- **Single Ultra-Light Background Process**: Only one native Rust executable (`havend`, with embedded system tray) runs in the background (**~2–4 MiB RAM**). The desktop UI (`haven-ui`) runs strictly **on demand** and exits completely when closed (**0 MiB RAM**).
- **Installer & Portable Edition**: Install cleanly with the branded Windows 11 Inno Setup wizard or run **Haven Portable** from any folder/USB drive with zero Registry or `%APPDATA%` changes.
- **Clean Backend / Frontend Separation**: All clients communicate with `havend` over OS-native local IPC (Windows Named Pipes / Linux Unix Domain Sockets) — no exposed TCP ports, no embedded browser server.
- **Minimalist Frosted Glass UI**: Calm glass-blue & matte anthracite design in **System / Light / Dark** modes with bilingual **English & German** support and a First-Run Setup Assistant.

---

## Screenshots

| Dark Mode (Anthracite & Glass-Blue) | Light Mode |
|---|---|
| <img src="docs/assets/haven-dashboard-dark.png" alt="Haven Dark Mode" width="440" /> | <img src="docs/assets/haven-dashboard-light.png" alt="Haven Light Mode" width="440" /> |

---

## Key Features

| Category | Capabilities |
|---|---|
| **Backup Modes & Speed** | **Incremental-Forever** (FastCDC + BLAKE3 deduplication), **Full**, **Incremental**, and **Differential** modes + adaptive **Zstandard (zstd)** compression (skips already-compressed media). |
| **Zero-Knowledge Security** | Client-side **AES-256-GCM** or **XChaCha20-Poly1305** authenticated encryption with **Argon2id** key derivation and `ZeroizeOnDrop` key hygiene. |
| **Storage Targets** | **Local & USB Drives** (auto-backup on USB connect), **SMB / NAS**, **SFTP / SSH**, **S3-Compatible Cloud** (AWS, B2, R2, Hetzner, Wasabi, MinIO), and **WebDAV** (Nextcloud, Hetzner Storage Box, Synology). |
| **3-2-1 Replication & Reliability** | Optional secondary mirror target (**3-2-1**), Windows **VSS** shadow copies, live **Pause / Resume / Cancel**, bandwidth & battery controls, GFS retention pruning, and full integrity verification (`verify`). |
| **Notifications & Updates** | Native OS notifications, **Discord / Slack / JSON Webhooks**, **ntfy** push alerts, automatic GitHub Releases update checks, and encrypted/plain settings export & import. |
| **Desktop Experience** | First-Run Setup Assistant, System/Light/Dark mode, **English & German** UI, analytics dashboard, and 9 subtle `prefers-reduced-motion`-aware micro-interactions. |

---

## Architecture

```text
[ haven-ui (Tauri v2, on-demand, 0 MiB when closed) ] ──┐
[ haven (CLI & Recovery)                            ] ──┼── Local IPC (Named Pipe / Unix Socket) ──▶ [ havend (Daemon + Embedded Tray, ~2–4 MiB) ]
                                                                                                                  │
                                                                                                                  ▼
                                                                                              [ haven-core: FastCDC · BLAKE3 · Zstd · AEAD ]
                                                                                                                  │
                                                                                            ┌─────────┬───────────┼──────────┬────────┐
                                                                                            ▼         ▼           ▼          ▼        ▼
                                                                                       Local / USB  SMB/NAS     SFTP      S3 Cloud  WebDAV
```

---

## Quick Start

### Download Prebuilt Release
Grab either the **Windows 11 Installer (`Haven-Setup-x.y.z-x64.exe`)**, **Windows Portable (`Haven-Portable-x.y.z-win64.zip`)**, or **Linux archive** from the [GitHub Releases](https://github.com/TomateMozzarella/haven/releases) page.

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
- [Building, Packaging & Releasing](docs/building-and-releasing.md)
- [Roadmap (v0.3, v0.4, v1.0)](ROADMAP.md)
- [Changelog](CHANGELOG.md)

---

## License

Copyright © 2026 **TomateMozzarella**

Haven is free software released under the **GNU General Public License v3.0 or later** ([LICENSE](LICENSE)).
