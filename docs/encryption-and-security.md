# Encryption & Repository Security

Haven provides **zero-knowledge, client-side end-to-end encryption**: all data chunks, packfile indices, and snapshot manifests (including file paths and metadata) are encrypted before leaving your machine.

## Cryptographic Primitives

- **Key Derivation (KDF)**: **Argon2id** (`64 MiB` memory, `3` iterations, `1` lane, 32-byte random CSPRNG salt).
- **Authenticated Encryption (AEAD)**:
  - **AES-256-GCM** (default, hardware-accelerated via AES-NI on modern CPUs)
  - **XChaCha20-Poly1305** (192-bit nonce, ideal for software-only or high-volume workloads)
- **Content Addressing & Integrity**: Every chunk and every full file is hashed with **BLAKE3**. During restore, full `verify`, and configurable post-backup **sample verification**, Haven decrypts, decompresses, and recomputes BLAKE3 hashes to detect bit-rot or tampering.
- **Memory Hygiene**: Master keys implement `ZeroizeOnDrop` so key material is wiped from RAM when dropped.

## Local Credential Protection (`secrets.rs`)

Credentials stored in the local SQLite database (`haven.db`) — repository passphrases, S3 secret keys, SMB/SFTP/WebDAV passwords, and SMTP passwords — are never stored in plaintext:
- **Windows (Installed)**: Sealed with **Windows DPAPI** (`CryptProtectData` / `CryptUnprotectData`, prefix `dpapi:`), bound to the current Windows user account.
- **Linux & Portable Mode**: Encrypted with **XChaCha20-Poly1305** using a key derived from `/etc/machine-id` or `<data_dir>/.haven-machine-key` (`0o600`, prefix `sealed:`).
- Legacy plaintext entries from v0.1/v0.2 databases unseal transparently and upgrade on the next save.

## Repository Layout

```text
<repository-root>/
├── repo.json               # Argon2id salt, KDF parameters, cipher ID, encrypted verification canary
├── packs/
│   └── <pack_id>.pack      # Bundled encrypted & adaptively Zstd-compressed FastCDC chunks (~16 MiB)
├── index/
│   └── <pack_id>.idx       # Encrypted & compressed pack index mapping BLAKE3 hash -> (offset, length)
├── chunks/                 # Legacy v0.1/v0.2 loose chunks (read-compatible & garbage-collected on prune)
│   └── <ab>/<blake3-hex>
└── snapshots/
    └── <uuid>.snap         # Encrypted & compressed snapshot manifest (file list, chain IDs, source roots)
```

> **Important:** Haven never stores your repository passphrase on the storage target. Keep a copy of your passphrase (or an encrypted Haven Settings Export bundle) in a safe place for Disaster Recovery.
