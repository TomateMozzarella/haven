# Encryption & Repository Security

Haven provides **zero-knowledge, client-side end-to-end encryption**: all data chunks and snapshot manifests (including file paths and metadata) are encrypted before leaving your machine.

## Cryptographic Primitives

- **Key Derivation (KDF)**: **Argon2id** (`64 MiB` memory, `3` iterations, `1` lane, 32-byte random CSPRNG salt).
- **Authenticated Encryption (AEAD)**:
  - **AES-256-GCM** (default, hardware-accelerated via AES-NI on modern CPUs)
  - **XChaCha20-Poly1305** (192-bit nonce, ideal for software-only or high-volume workloads)
- **Content Addressing & Integrity**: Every chunk and every full file is hashed with **BLAKE3**. During restore and `verify`, Haven decrypts, decompresses, and recomputes BLAKE3 hashes to detect any bit-rot or tampering.
- **Memory Hygiene**: Master keys implement `ZeroizeOnDrop` so key material is wiped from RAM when dropped.

## Repository Layout

```
<repository-root>/
├── repo.json               # Argon2id salt, KDF parameters, cipher ID, encrypted verification canary
├── chunks/
│   └── <ab>/
│       └── <blake3-hex>    # Encrypted & adaptively Zstd-compressed FastCDC chunk
└── snapshots/
    └── <uuid>.snap         # Encrypted & compressed snapshot manifest (file list + chunk map)
```

> **Important:** Haven never stores your repository passphrase on the storage target. Keep a copy of your passphrase (or an encrypted Haven Settings Export bundle) in a safe place.
