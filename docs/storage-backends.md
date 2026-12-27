# Storage Backends

Haven v1 ships with four production-ready storage backends implementing a unified async `StorageBackend` trait.

## 1. Local Drives & Removable USB Storage
- Atomic temporary-file writes (`*.tmp-*` renamed into place) prevent partial chunk corruption on power loss.
- **USB Auto-Trigger**: Enable `trigger_on_connect` on a Local/USB target so `havend` automatically runs the backup job whenever the drive is attached (throttled to avoid redundant runs).

## 2. SMB / NAS Network Shares
- **Windows 11**: Enter a standard UNC path such as `\\nas.local\backups\haven`. Optional username, password, and domain credentials can be attached automatically.
- **Linux**: Point to a mounted CIFS/SMB path (e.g. `/mnt/nas/haven`).

## 3. SFTP / SSH
- Uses the platform's built-in OpenSSH client (preinstalled on Windows 11 and Linux) with `BatchMode=yes` and strict path quoting.
- Supports custom SSH ports, Ed25519/RSA private key paths (`~/.ssh/id_ed25519`), and SSH agent forwarding.

## 4. S3-Compatible Object Storage
- Pure-Rust **AWS Signature Version 4** (`HMAC-SHA256`) implementation with zero heavy SDK overhead.
- Works with **AWS S3**, **Backblaze B2**, **Cloudflare R2**, **Hetzner Object Storage**, **Wasabi**, and **MinIO**.
- Toggle `force_path_style` when connecting to self-hosted MinIO or path-style S3 endpoints.
