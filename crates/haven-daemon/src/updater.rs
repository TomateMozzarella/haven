use anyhow::{anyhow, Result};
use haven_core::model::UpdateInfo;
use haven_core::{is_portable_mode, APP_VERSION, GITHUB_REPO};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio::sync::Notify;

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    body: Option<String>,
    published_at: Option<String>,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

fn select_matching_asset(assets: &[GithubAsset]) -> Option<&GithubAsset> {
    if cfg!(target_os = "windows") {
        if is_portable_mode() {
            assets
                .iter()
                .find(|a| a.name.contains("Portable") && a.name.ends_with(".zip"))
        } else {
            assets
                .iter()
                .find(|a| a.name.contains("Setup") && a.name.ends_with(".exe"))
                .or_else(|| assets.iter().find(|a| a.name.ends_with(".exe")))
        }
    } else {
        assets
            .iter()
            .find(|a| a.name.contains("linux") && a.name.ends_with(".tar.gz"))
            .or_else(|| assets.iter().find(|a| a.name.ends_with(".AppImage")))
    }
}

/// Validate that a release download URL uses HTTPS on an allowlisted GitHub host and yields a safe filename.
pub fn validate_release_download_url(url: &str) -> Result<String> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .ok_or_else(|| anyhow!("Refusing non-HTTPS update URL: {trimmed}"))?;
    let (authority, path_and_query) = rest
        .split_once('/')
        .ok_or_else(|| anyhow!("Malformed update URL (missing path): {trimmed}"))?;
    let host = authority
        .split(':')
        .next()
        .unwrap_or(authority)
        .to_ascii_lowercase();
    let path = path_and_query
        .split(&['?', '#'][..])
        .next()
        .unwrap_or(path_and_query);

    let host_ok = match host.as_str() {
        "github.com" => {
            let expected_prefix = format!("{}/releases/download/", GITHUB_REPO.to_ascii_lowercase());
            path.to_ascii_lowercase().starts_with(&expected_prefix)
        }
        "objects.githubusercontent.com" | "release-assets.githubusercontent.com" => true,
        _ => false,
    };
    if !host_ok {
        return Err(anyhow!(
            "Refusing update download from untrusted host '{host}'"
        ));
    }

    let filename = path
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Update URL missing artifact filename"))?;
    if filename.contains("..")
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains('\0')
        || filename.contains(':')
        || filename.chars().any(char::is_whitespace)
    {
        return Err(anyhow!("Unsafe update artifact filename '{filename}'"));
    }
    let allowed_ext = filename.ends_with(".exe")
        || filename.ends_with(".zip")
        || filename.ends_with(".tar.gz")
        || filename.ends_with(".AppImage");
    if !allowed_ext {
        return Err(anyhow!(
            "Unsupported update artifact extension for '{filename}'"
        ));
    }
    Ok(filename.to_string())
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_allowlisted_sums_url(url: &str) -> bool {
    let Some(rest) = url.trim().strip_prefix("https://") else {
        return false;
    };
    let Some((authority, path_and_query)) = rest.split_once('/') else {
        return false;
    };
    let host = authority
        .split(':')
        .next()
        .unwrap_or(authority)
        .to_ascii_lowercase();
    let path = path_and_query
        .split(&['?', '#'][..])
        .next()
        .unwrap_or(path_and_query);
    match host.as_str() {
        "github.com" => {
            let expected_prefix = format!("{}/releases/download/", GITHUB_REPO.to_ascii_lowercase());
            path.to_ascii_lowercase().starts_with(&expected_prefix)
        }
        "objects.githubusercontent.com" | "release-assets.githubusercontent.com" => true,
        _ => false,
    }
}

fn parse_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    for line in sums_text.lines() {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let raw_name = parts.next()?.trim_start_matches('*');
        let base_name = raw_name.rsplit('/').next().unwrap_or(raw_name);
        if base_name == asset_name && is_valid_sha256_hex(hash) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Check GitHub Releases for a newer version of Haven and fetch its expected SHA-256 checksum.
pub async fn check_github_updates() -> Result<UpdateInfo> {
    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let client = reqwest::Client::builder()
        .user_agent(format!("Haven-Daemon/{APP_VERSION}"))
        .timeout(std::time::Duration::from_secs(12))
        .build()?;

    let resp = client.get(&url).send().await?;
    if resp.status().as_u16() == 404 {
        return Ok(UpdateInfo {
            current_version: APP_VERSION.to_string(),
            latest_version: APP_VERSION.to_string(),
            update_available: false,
            release_url: format!("https://github.com/{GITHUB_REPO}/releases"),
            release_notes: "No releases published yet.".into(),
            published_at: None,
            download_url: None,
            sha256: None,
        });
    }

    let release: GithubRelease = resp.error_for_status()?.json().await?;
    let latest_clean = release.tag_name.trim_start_matches('v').to_string();

    let update_available = match (Version::parse(APP_VERSION), Version::parse(&latest_clean)) {
        (Ok(curr), Ok(latest)) => latest > curr,
        _ => latest_clean != APP_VERSION,
    };

    let matched = select_matching_asset(&release.assets);
    let download_url = matched.map(|a| a.browser_download_url.clone());

    let mut sha256 = None;
    if let (Some(asset), Some(sums_asset)) = (
        matched,
        release.assets.iter().find(|a| a.name == "SHA256SUMS.txt"),
    ) {
        if is_allowlisted_sums_url(&sums_asset.browser_download_url) {
            if let Ok(sums_resp) = client.get(&sums_asset.browser_download_url).send().await {
                if let Ok(sums_resp) = sums_resp.error_for_status() {
                    if let Ok(text) = sums_resp.text().await {
                        sha256 = parse_sha256_for_asset(&text, &asset.name);
                    }
                }
            }
        }
    }

    Ok(UpdateInfo {
        current_version: APP_VERSION.to_string(),
        latest_version: latest_clean,
        update_available,
        release_url: release.html_url,
        release_notes: release.body.unwrap_or_default(),
        published_at: release.published_at,
        download_url,
        sha256,
    })
}

/// Download, SHA-256 verify, and apply the latest release update (silent installer on Windows,
/// detached ZIP swap in Portable Mode, verified tarball staging on Linux), streaming live
/// `UpdateProgressEvent` updates every ~80 ms.
pub async fn install_update(
    info: &UpdateInfo,
    shutdown: Arc<Notify>,
    events_tx: tokio::sync::broadcast::Sender<haven_ipc::DaemonEvent>,
) -> Result<String> {
    let emit = |phase: &str, downloaded_bytes: u64, total_bytes: Option<u64>, percent: u8| {
        let _ = events_tx.send(haven_ipc::DaemonEvent::UpdateProgress(
            haven_ipc::UpdateProgressEvent {
                phase: phase.to_string(),
                downloaded_bytes,
                total_bytes,
                percent,
            },
        ));
    };

    let url = info
        .download_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("No downloadable release artifact found for this platform"))?;

    let filename = validate_release_download_url(url)?;
    let expected_sha = info
        .sha256
        .as_deref()
        .filter(|s| is_valid_sha256_hex(s))
        .ok_or_else(|| {
            anyhow!("Refusing unverified update: missing or invalid SHA-256 checksum")
        })?;

    let client = reqwest::Client::builder()
        .user_agent(format!("Haven-Daemon/{APP_VERSION}"))
        .timeout(std::time::Duration::from_secs(300))
        .build()?;

    emit("downloading", 0, None, 0);

    let mut resp = client.get(url).send().await?.error_for_status()?;
    let total_bytes = resp.content_length();
    let mut bytes = Vec::with_capacity(total_bytes.unwrap_or(0) as usize);
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_emit = std::time::Instant::now();

    while let Some(chunk) = resp.chunk().await? {
        hasher.update(&chunk);
        bytes.extend_from_slice(&chunk);
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if last_emit.elapsed() >= std::time::Duration::from_millis(80) {
            let pct = total_bytes
                .filter(|t| *t > 0)
                .map(|t| ((downloaded as f64 / t as f64) * 90.0).min(90.0) as u8)
                .unwrap_or(50);
            emit("downloading", downloaded, total_bytes, pct);
            last_emit = std::time::Instant::now();
        }
    }

    emit("verifying", downloaded, total_bytes.or(Some(downloaded)), 94);

    let actual_sha = hex::encode(hasher.finalize());
    if !expected_sha.eq_ignore_ascii_case(&actual_sha) {
        return Err(anyhow!(
            "SHA-256 verification failed! Expected {expected_sha}, got {actual_sha}"
        ));
    }

    emit("installing", downloaded, total_bytes.or(Some(downloaded)), 98);

    #[cfg(target_os = "windows")]
    {
        let stage_dir = std::env::temp_dir().join("haven-update");
        std::fs::create_dir_all(&stage_dir)?;
        let staged_path = stage_dir.join(&filename);
        std::fs::write(&staged_path, &bytes)?;

        if filename.ends_with(".exe") {
            std::process::Command::new(&staged_path)
                .args([
                    "/VERYSILENT",
                    "/SUPPRESSMSGBOXES",
                    "/CLOSEAPPLICATIONS",
                    "/NORESTART",
                    "/LAUNCHUI=1",
                ])
                .spawn()?;
            emit("installing", downloaded, total_bytes.or(Some(downloaded)), 100);
            let sd = Arc::clone(&shutdown);
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                sd.notify_one();
                sd.notify_waiters();
            });
            return Ok(format!(
                "Verified v{} (SHA-256 OK). Updating and restarting Haven…",
                info.latest_version
            ));
        }

        if filename.ends_with(".zip") {
            let exe_dir = std::env::current_exe()?
                .parent()
                .ok_or_else(|| anyhow!("Cannot resolve executable directory"))?
                .to_path_buf();
            let script_path = stage_dir.join("apply-portable-update.ps1");
            let zip_esc = staged_path.to_string_lossy().replace('\'', "''");
            let dir_esc = exe_dir.to_string_lossy().replace('\'', "''");
            let ps_script = format!(
                "Start-Sleep -Seconds 2\n\
                 $tmp = Join-Path $env:TEMP 'haven-portable-extract'\n\
                 if (Test-Path $tmp) {{ Remove-Item -Recurse -Force $tmp }}\n\
                 Expand-Archive -Path '{zip_esc}' -DestinationPath $tmp -Force\n\
                 Get-ChildItem -Path $tmp | Where-Object {{ $_.Name -notin @('data','portable.flag') }} | Copy-Item -Destination '{dir_esc}' -Recurse -Force\n\
                 Start-Process (Join-Path '{dir_esc}' 'haven-ui.exe')\n"
            );
            std::fs::write(&script_path, ps_script)?;
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                std::process::Command::new("powershell")
                    .creation_flags(CREATE_NO_WINDOW)
                    .args([
                        "-NoProfile",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-File",
                        &script_path.to_string_lossy(),
                    ])
                    .spawn()?;
            }
            let sd = Arc::clone(&shutdown);
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                sd.notify_waiters();
            });
            return Ok(format!(
                "Verified portable v{} (SHA-256 OK). Applying update and restarting…",
                info.latest_version
            ));
        }

        Ok(format!(
            "Downloaded and verified v{} at {}",
            info.latest_version,
            staged_path.display()
        ))
    }

    #[cfg(not(target_os = "windows"))]
    {
        let cache_dir = std::env::var("XDG_CACHE_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| {
                std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                    .join(".cache")
            })
            .join("haven")
            .join("updates");
        std::fs::create_dir_all(&cache_dir)?;
        let staged_path = cache_dir.join(filename);
        std::fs::write(&staged_path, &bytes)?;
        let _ = shutdown;
        Ok(format!(
            "Verified v{} (SHA-256 {}) saved to {}",
            info.latest_version,
            &actual_sha[..12],
            staged_path.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_release_urls_and_rejects_untrusted_or_traversal_paths() {
        assert!(validate_release_download_url(
            "https://github.com/TomateMozzarella/haven/releases/download/v0.8.0/Haven-Setup-0.8.0.exe"
        )
        .is_ok());
        assert!(validate_release_download_url(
            "https://objects.githubusercontent.com/some/path/haven-linux-x86_64.tar.gz?token=abc"
        )
        .is_ok());
        assert!(validate_release_download_url(
            "http://github.com/TomateMozzarella/haven/releases/download/v0.8.0/Haven-Setup-0.8.0.exe"
        )
        .is_err());
        assert!(validate_release_download_url("https://evil.example.com/Haven-Setup-0.8.0.exe")
            .is_err());
        assert!(validate_release_download_url(
            "https://github.com/attacker/repo/releases/download/v1.0/Haven-Setup.exe"
        )
        .is_err());
        assert!(validate_release_download_url(
            "https://objects.githubusercontent.com/a/..%2fbad.exe"
        )
        .is_err());
        assert!(validate_release_download_url(
            "https://objects.githubusercontent.com/a/script.ps1"
        )
        .is_err());
    }
}
