# Storage Backends

Haven ships with five production-ready storage backends implementing a unified async `StorageBackend` trait. Remote backends (`SMB`, `SFTP`, `S3`, `WebDAV`) are automatically wrapped in an exponential-backoff retry decorator (`RetryingBackend`) that retries transient network/IO errors while letting permanent auth, config, and integrity errors fail immediately.

## 1. Local Drives & Removable USB Storage
- Atomic temporary-file writes prevent partial corruption on power loss.
- **Drive-Letter-Independent USB Auto-Trigger**: Set `usb_volume_label` to a volume label (e.g. `HAVEN_USB`) or serial number (e.g. `1A2B-3C4D`) and enable `trigger_on_connect`. On Windows, Haven resolves drives via `GetLogicalDrives` + `GetVolumeInformationW`; on Linux it probes `/media/$USER/<label>`, `/run/media/$USER/<label>`, and `/mnt/<label>`.

## 2. SMB / NAS Network Shares
- **Windows 11**: Standard UNC path such as `\\nas.local\backups\haven` with optional username, password, and domain.
- **Linux**: Mounted CIFS/SMB path (e.g. `/mnt/nas/haven`).

## 3. Persistent Pure-Rust SFTP / SSH
- Built directly on **`russh`** (`ring` crypto backend, zero OpenSSL/libssh2 build dependencies) and **`russh-sftp`**.
- Reuses a single persistent SSH/SFTP session across uploads, reads, and listings with cached directory creation and automatic single reconnect.
- Supports both **SSH private keys** (Ed25519, ECDSA, RSA with `best_supported_rsa_hash`) and **password authentication**.
- Performs atomic uploads via `.tmp` write + `posix_rename` (with SFTP v3 remove+rename fallback).

## 4. S3-Compatible Object Storage
- Pure-Rust **AWS Signature Version 4** (`HMAC-SHA256`) implementation with zero heavy SDK overhead.
- Full **`ListObjectsV2` pagination** (`IsTruncated` / `NextContinuationToken`) with alphabetically sorted canonical query strings and XML entity unescaping (safe for repositories with >1,000 objects).
- Works with **AWS S3**, **Backblaze B2**, **Cloudflare R2**, **Hetzner Object Storage**, **Wasabi**, and **MinIO** (`force_path_style`).

## 5. WebDAV
- Native HTTPS WebDAV backend for **Nextcloud**, **Hetzner Storage Box**, **Synology NAS**, and **ownCloud** with Basic auth / App-Token support.
