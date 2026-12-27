# Haven Documentation

Welcome to the official **Haven** documentation. Haven is a fast, reliable, resource-friendly encrypted backup application written in Rust with a clean separation between its background daemon and on-demand desktop interface.

## Table of Contents

- [Architecture & Process Separation](architecture.md) — How `havend`, `haven-tray`, `haven-ui`, and `haven` CLI communicate over local IPC while keeping idle memory minimal.
- [Storage Backends](storage-backends.md) — Configuration guide for Local/USB drives (with auto-trigger), SMB/NAS shares, SFTP/SSH, and S3-compatible cloud storage.
- [Encryption & Repository Security](encryption-and-security.md) — Details on Argon2id key derivation, AES-256-GCM / XChaCha20-Poly1305 AEAD, FastCDC chunking, BLAKE3 integrity verification, and zero-knowledge storage.
- [Implementation Roadmap](implementation-roadmap.md) — Deep technical blueprints (crates, OS APIs, storage layouts, IPC, and testing) for v0.3.0 through v1.0.0.
- [Building, Packaging & Releasing](building-and-releasing.md) — How to build from source, generate the branded Windows 11 Inno Setup installer, install the Linux `systemd --user` service, and publish tagged releases with changelogs.
- [Roadmap](../ROADMAP.md) — Milestone overview and status.
- [Changelog](../CHANGELOG.md) — Full version history.
