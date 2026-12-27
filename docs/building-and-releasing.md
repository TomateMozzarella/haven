# Building, Packaging & Releasing

## Prerequisites

- **Rust** 1.80+ (`rustup`)
- **Node.js** 22+
- **Linux**: `sudo apt install libdbus-1-dev pkg-config libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev`
- **Windows 11**: [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`iscc` on `PATH`)

## Local Development

```bash
# Run all unit & end-to-end Rust tests
cargo test --workspace

# Build release binaries (havend, haven-tray, haven)
cargo build --release --workspace

# Build desktop UI frontend
cd apps/haven-ui
npm ci
npm run build
```

## Windows 11 Installer & Uninstaller

```powershell
# After building release binaries & Tauri UI:
iscc /DMyAppVersion=0.1.0 installer\windows\haven.iss
```

The installer bundles `havend.exe`, `haven-tray.exe`, `haven-ui.exe`, and `haven.exe`, offers optional autostart and desktop shortcuts, gracefully stops running Haven processes during upgrades/uninstalls, and prompts whether to keep or delete local configuration on uninstall.

## Linux `systemd --user` Setup

```bash
mkdir -p ~/.local/bin ~/.config/systemd/user ~/.local/share/applications
cp target/release/havend target/release/haven-tray target/release/haven ~/.local/bin/
cp installer/linux/havend.service ~/.config/systemd/user/
cp installer/linux/haven.desktop ~/.local/share/applications/
systemctl --user daemon-reload
systemctl --user enable --now havend.service
```

## Publishing a Release with Changelog

1. Add a new version section (`## [x.y.z] - YYYY-MM-DD`) to [`CHANGELOG.md`](../CHANGELOG.md).
2. Bump versions in `Cargo.toml`, `apps/haven-ui/package.json`, and `apps/haven-ui/src-tauri/tauri.conf.json`.
3. Tag and push:
   ```bash
   git tag v0.1.0
   git push origin v0.1.0
   ```
4. GitHub Actions (`.github/workflows/release.yml`) automatically builds the Windows 11 `.exe` installer and Linux `.tar.gz` package, extracts the matching section from `CHANGELOG.md`, and publishes the GitHub Release.
