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
    <a href="CHANGELOG.md">Changelog</a> ·
    <a href="https://github.com/TomateMozzarella/haven/releases">Downloads</a> ·
    <a href="https://github.com/TomateMozzarella/haven/issues">Report a Bug</a>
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

**Haven** delivers a native, minimalist, high-speed backup experience built in Rust:
- **Zero UI Overhead in the Background**: Only the tiny Rust daemon (`havend`) and native system tray (`haven-tray`) stay resident (~10–15 MiB RAM). The desktop UI (`haven-ui`) runs strictly **on demand** and exits completely when closed (**0 MiB RAM**).
- **Clean Backend / Frontend Separation**: All clients communicate with `havend` over OS-native local IPC (Windows Named Pipes / Linux Unix Domain Sockets) — no exposed TCP ports, no embedded browser server.
- **Calm, Minimalist Design**: Glass-blue & anthracite aesthetic in both **Dark Mode** and **Light Mode**, with bilingual **English & German** support.

---

## Screenshots

| Dark Mode (Anthracite & Glass-Blue) | Light Mode |
|---|---|
| <img src="docs/assets/haven-dashboard-dark.png" alt="Haven Dark Mode" width="430" /> | <img src="docs/assets/haven-dashboard-light.png" alt="Haven Light Mode" width="430" /> |

---

## Key Features

| Category | Capabilities |
|---|---|
| **Speed & Deduplication** | Content-Defined Chunking (**FastCDC**), **BLAKE3** content addressing, incremental-forever snapshots, adaptive **Zstandard (zstd)** compression (skips incompressible media like `.mp4`, `.jpg`, `.zip`). |
| **Zero-Knowledge Security** | Client-side **AES-256-GCM** or **XChaCha20-Poly1305** authenticated encryption with **Argon2id** key derivation and `ZeroizeOnDrop` key hygiene. |
| **Storage Targets (v1)** | **Local & USB Drives** (with automatic backup on USB connect), **SMB / NAS**, **SFTP / SSH**, and **S3-Compatible Cloud** (AWS S3, Backblaze B2, Cloudflare R2, Hetzner, Wasabi, MinIO). |
| **Reliability & Control** | Windows **VSS** shadow copies for locked files, live **Pause / Resume / Cancel**, bandwidth throttling, battery-power pause, include/exclude globs & presets, pre/post hooks, **GFS retention pruning**, and full **integrity verification (`verify`)**. |
| **Desktop Experience** | Dark & Light mode, **English & German** UI, analytics dashboard, encrypted/plain settings export & import, native OS notifications, in-app update checks, and 9 subtle `prefers-reduced-motion`-aware micro-interactions (`ToggleSquash`, `HoldToConfirm`, `MagneticButton`, `TabPillGlide`, `SkeletonHandoff`, `ButtonToProgress`, `OriginAwareMenu`, `SearchExpand`, `VelocityTilt`). |
| **Installers & Updates** | Branded **Windows 11 Inno Setup** installer & uninstaller (with option to keep or remove configuration), Linux `systemd --user` unit, and automated GitHub Releases with changelogs. |

---

## Architecture

```text
[ haven-ui (Tauri v2, on-demand) ] ──┐
[ haven-tray (Native System Tray)] ──┼── Local IPC (Named Pipe / Unix Socket) ──▶ [ havend (Rust Daemon) ]
[ haven (CLI & Recovery)         ] ──┘                                                     │
                                                                                           ▼
                                                                      [ haven-core: FastCDC · BLAKE3 · Zstd · AEAD ]
                                                                                           │
                                                                         ┌─────────┬───────┴───────┬─────────┐
                                                                         ▼         ▼               ▼         ▼
                                                                    Local / USB  SMB / NAS       SFTP     S3 Cloud
```

See [docs/architecture.md](docs/architecture.md) for full details.

---

## Quick Start

### Download Prebuilt Release
Grab the latest **Windows 11 Installer (`Haven-Setup-x.y.z-x64.exe`)** or **Linux archive** from the [GitHub Releases](https://github.com/TomateMozzarella/haven/releases) page.

### Build from Source

```bash
# 1. Run Rust tests & build daemon, tray, and CLI
cargo test --workspace
cargo build --release --workspace

# 2. Build the desktop UI frontend
cd apps/haven-ui
npm ci
npm run build
```

For Windows 11 Inno Setup packaging, Linux `systemd --user` installation, and release instructions, see [docs/building-and-releasing.md](docs/building-and-releasing.md).

---

## Documentation

- [Documentation Index](docs/README.md)
- [Architecture & Process Separation](docs/architecture.md)
- [Storage Backends (Local/USB, SMB, SFTP, S3)](docs/storage-backends.md)
- [Encryption & Repository Security](docs/encryption-and-security.md)
- [Building, Packaging & Releasing](docs/building-and-releasing.md)
- [Changelog](CHANGELOG.md)

---

## License

Copyright © 2026 **TomateMozzarella**

Haven is free software released under the **GNU General Public License v3.0 or later** ([LICENSE](LICENSE)).
