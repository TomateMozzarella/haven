# Architecture & Process Separation

Haven is engineered around a strict separation of concerns so background backups consume minimal system resources without keeping a desktop UI or browser engine resident in memory.

## Process Overview

| Process | Binary | Language / Stack | Lifecycle | Typical Idle RAM |
|---|---|---|---|---|
| **Unified Backup Daemon + Tray** | `havend` | Pure Rust + Tokio + SQLite + `tray-icon` / `ksni` | Single background process with dynamic 4-state tray & *"Run job now"* menu (`--no-tray` for headless servers) | ~2–4 MiB |
| **Desktop UI** | `haven-ui` | Tauri v2 + React + TypeScript | Runs **only** when opened; exits completely on close | **0 MiB when closed** |
| **CLI** | `haven` | Pure Rust (`clap`) | On-demand command-line control, dry-run, sync & recovery | 0 MiB |

## Engine Pipeline (`haven-core`)

1. **Discovery & Fast-Skip**: Walks configured sources, resolves Windows VSS shadow copies (if enabled), filters relative paths, and skips unchanged files via SQLite `file_cache(job_id, rel_path, modified_unix, size, file_hash, chunks_json)` when `effective_mode != Full` and chunks exist in `ChunkStore`.
2. **Streaming FastCDC**: `StreamingFileChunker` wraps `std::fs::File` in a `BufReader` + `TeeHashReader` so multi-GB files stay within bounded RAM (~4–16 MiB) while computing the full-file BLAKE3 hash incrementally.
3. **Parallel Compression & Encryption**: Bounded batches execute BLAKE3 hashing, adaptive Zstandard compression, and AEAD encryption across a `rayon::ThreadPool` honoring `max_threads`.
4. **Packfile Bundling (`pack.rs`)**: New encrypted chunks are appended to 16 MiB packfiles (`packs/<id>.pack`) followed by compressed + encrypted index files (`index/<id>.idx`). Legacy loose chunks (`chunks/<ab>/<hash>`) remain transparently readable.
5. **Streaming Restore**: Reads chunks through `ChunkStore`'s 4-pack cache, verifies every chunk hash and full-file BLAKE3 hash while streaming to a sibling `.haven-tmp` file, atomically renames into place, and restores `mtime` and Unix permissions.

## Local IPC Transport (`haven-ipc`)

All clients communicate with `havend` exclusively over OS-native local sockets using newline-delimited JSON (NDJSON):

- **Windows 11**: Named Pipe `\\.\pipe\haven-daemon`
- **Linux**: Unix Domain Socket `$XDG_RUNTIME_DIR/haven-daemon.sock` (fallback `/tmp/haven-daemon.sock`)

No TCP ports are opened and no web server is exposed on the network.

## Real-Time Event Streaming

Clients issue `subscribe_events` to receive live push events from `havend`:
- `progress`: Per-file progress, phase (`scanning`, `fast_skip`, `backing_up`), throughput (bytes/sec), ETA, and pause state.
- `job_finished`: Final status and summary for desktop/external notifications and UI refresh.
- `update_available`: Emitted when the background GitHub Releases checker detects a newer version (including its expected `SHA256SUMS.txt` digest).
