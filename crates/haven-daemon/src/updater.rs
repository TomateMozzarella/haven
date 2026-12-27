use anyhow::Result;
use haven_core::model::UpdateInfo;
use haven_core::{APP_VERSION, GITHUB_REPO};
use semver::Version;
use serde::Deserialize;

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

/// Check GitHub Releases for a newer version of Haven.
pub async fn check_github_updates() -> Result<UpdateInfo> {
    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let client = reqwest::Client::builder()
        .user_agent(format!("Haven-Daemon/{APP_VERSION}"))
        .timeout(std::time::Duration::from_secs(12))
        .build()?;

    let resp = client.get(&url).send().await?;
    if resp.status().as_u16() == 404 {
        // No releases published yet
        return Ok(UpdateInfo {
            current_version: APP_VERSION.to_string(),
            latest_version: APP_VERSION.to_string(),
            update_available: false,
            release_url: format!("https://github.com/{GITHUB_REPO}/releases"),
            release_notes: "Noch keine Releases veröffentlicht.".into(),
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

    let preferred_ext = if cfg!(target_os = "windows") {
        ".exe"
    } else {
        ".AppImage"
    };

    let download_url = release
        .assets
        .iter()
        .find(|a| a.name.ends_with(preferred_ext))
        .or_else(|| release.assets.first())
        .map(|a| a.browser_download_url.clone());

    Ok(UpdateInfo {
        current_version: APP_VERSION.to_string(),
        latest_version: latest_clean,
        update_available,
        release_url: release.html_url,
        release_notes: release.body.unwrap_or_default(),
        published_at: release.published_at,
        download_url,
        sha256: None,
    })
}
