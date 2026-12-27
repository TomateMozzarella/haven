# Building, Packaging & Releasing

## Prerequisites

- **Rust** 1.85+ (`rustup`)
- **Node.js** 22+
- **Linux**: `sudo apt install libdbus-1-dev pkg-config libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev`
- **Windows 11**: [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`iscc` on `PATH`)

## Local Development

```bash
# Run all unit & end-to-end Rust tests
cargo test --workspace

# Build release binaries (havend with embedded tray, haven CLI)
cargo build --release --workspace

# Build desktop UI frontend
cd apps/haven-ui
npm ci
npm run build

# Check Tauri v2 desktop shell
cargo check --manifest-path src-tauri/Cargo.toml --features custom-protocol
```

## Windows 11 Installer & Portable Edition

```powershell
# After building release binaries & Tauri UI:
iscc /DMyAppVersion=0.3.0 installer\windows\haven.iss
```

- **Installer**: Bundles `havend.exe`, `haven-ui.exe`, and `haven.exe` (all with embedded icons), supports silent in-app upgrades (`/VERYSILENT /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS`), optional autostart, and clean uninstall.
- **Portable Edition (`Haven-Portable-x.y.z-win64.zip`)**: Ships with `portable.flag` so all settings and SQLite data stay inside `./data/` next to the binaries with zero Registry or `%APPDATA%` modifications.

## Linux `systemd --user` Setup

```bash
mkdir -p ~/.local/bin ~/.config/systemd/user ~/.local/share/applications
cp target/release/havend target/release/haven ~/.local/bin/
cp installer/linux/havend.service ~/.config/systemd/user/
cp installer/linux/haven.desktop ~/.local/share/applications/
systemctl --user daemon-reload
systemctl --user enable --now havend.service
```

## Publishing a Release with Changelog & Checksums

1. Add a new version section (`## [x.y.z] - YYYY-MM-DD`) to [`CHANGELOG.md`](../CHANGELOG.md).
2. Bump versions in `Cargo.toml`, `apps/haven-ui/package.json`, `apps/haven-ui/src-tauri/Cargo.toml`, `apps/haven-ui/src-tauri/tauri.conf.json`, and `installer/windows/haven.iss`.
3. Tag and push:
   ```bash
   git tag -a v0.3.0 -m "Haven v0.3.0"
   git push origin v0.3.0
   ```
4. GitHub Actions (`.github/workflows/release.yml`) builds the Windows 11 `.exe` installer, Portable `.zip`, Linux `.tar.gz`, generates `SHA256SUMS.txt` (used by Haven's 1-click SHA-256 verified in-app updater), extracts the matching section from `CHANGELOG.md`, and publishes the GitHub Release.
