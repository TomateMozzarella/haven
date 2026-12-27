# Architecture & Process Separation

Haven is engineered around a strict separation of concerns so background backups consume minimal system resources without keeping a desktop UI or browser engine resident in memory.

## Process Overview

| Process | Binary | Language / Stack | Lifecycle | Typical Idle RAM |
|---|---|---|---|---|
| **Backup Daemon** | `havend` | Pure Rust + Tokio + SQLite | Runs in background (autostart configurable) | ~10–15 MiB |
| **System Tray** | `haven-tray` | Pure Rust (`tray-icon` / `ksni`) | Lightweight OS tray icon + notifications | ~4–6 MiB |
| **Desktop UI** | `haven-ui` | Tauri v2 + React + TypeScript | Runs **only** when opened; exits completely on close | **0 MiB when closed** |
| **CLI** | `haven` | Pure Rust (`clap`) | On-demand command-line control & recovery | 0 MiB |

## Local IPC Transport (`haven-ipc`)

All clients (`haven-ui`, `haven-tray`, `haven`) talk to `havend` exclusively over OS-native local sockets using newline-delimited JSON (NDJSON):

- **Windows 11**: Named Pipe `\\.\pipe\haven-daemon`
- **Linux**: Unix Domain Socket `$XDG_RUNTIME_DIR/haven-daemon.sock` (fallback `/tmp/haven-daemon.sock`)

No TCP ports are opened and no web server is exposed on the network.

## Real-Time Event Streaming

Clients can issue a `subscribe_events` IPC request to receive live push events from `havend`:
- `progress`: Per-file progress, throughput (bytes/sec), ETA, and pause state.
- `job_finished`: Final status and summary for desktop notifications and UI refresh.
- `update_available`: Emitted when the background GitHub Releases checker detects a newer version.
