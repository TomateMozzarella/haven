use anyhow::{anyhow, Result};
use haven_core::model::{AppSettings, SmtpConfig};
use haven_core::APP_VERSION;
use lettre::message::header::ContentType;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use tracing::warn;

#[cfg(target_os = "windows")]
fn ensure_windows_aumid() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::sync::OnceLock;

    static REGISTERED: OnceLock<()> = OnceLock::new();
    REGISTERED.get_or_init(|| {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let key = r"HKCU\Software\Classes\AppUserModelId\Haven";
        let _ = Command::new("reg")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["add", key, "/v", "DisplayName", "/t", "REG_SZ", "/d", "Haven", "/f"])
            .status();

        if let Ok(exe) = std::env::current_exe() {
            if let Some(icon_path) = exe.parent().map(|d| d.join("haven.ico")).filter(|p| p.exists()) {
                let icon_str = icon_path.to_string_lossy().to_string();
                let _ = Command::new("reg")
                    .creation_flags(CREATE_NO_WINDOW)
                    .args(["add", key, "/v", "IconUri", "/t", "REG_SZ", "/d", &icon_str, "/f"])
                    .status();
            }
        }
    });
}

/// Send a native OS desktop notification (Windows Action Center under "Haven", or Linux desktop).
pub fn send_desktop(title: &str, body: &str) {
    #[cfg(target_os = "windows")]
    {
        ensure_windows_aumid();
        let _ = notify_rust::Notification::new()
            .app_id("Haven")
            .summary(title)
            .body(body)
            .show();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = notify_rust::Notification::new()
            .summary(title)
            .body(body)
            .appname("Haven")
            .show();
    }
}

async fn send_webhook(
    client: &reqwest::Client,
    url: &str,
    title: &str,
    body: &str,
    is_error: bool,
) -> Result<()> {
    let payload = serde_json::json!({
        "content": format!("**{title}**\n{body}"),
        "text": format!("*{title}*\n{body}"),
        "title": title,
        "message": body,
        "severity": if is_error { "error" } else { "info" },
        "source": "haven"
    });
    let resp = client.post(url).json(&payload).send().await?;
    if !resp.status().is_success() {
        return Err(anyhow!("Webhook returned HTTP {}", resp.status()));
    }
    Ok(())
}

async fn send_ntfy(
    client: &reqwest::Client,
    base_url: Option<&str>,
    topic: &str,
    title: &str,
    body: &str,
    is_error: bool,
) -> Result<()> {
    let base = base_url
        .map(|s| s.trim().trim_end_matches('/'))
        .filter(|s| !s.is_empty())
        .unwrap_or("https://ntfy.sh");
    let url = format!("{base}/{topic}");
    let priority = if is_error { "high" } else { "default" };
    let resp = client
        .post(&url)
        .header("Title", title)
        .header("Priority", priority)
        .body(body.to_string())
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(anyhow!("ntfy returned HTTP {}", resp.status()));
    }
    Ok(())
}

async fn send_gotify(
    client: &reqwest::Client,
    base_url: &str,
    token: &str,
    title: &str,
    body: &str,
    is_error: bool,
) -> Result<()> {
    let base = base_url.trim().trim_end_matches('/');
    let url = format!("{base}/message?token={}", token.trim());
    let payload = serde_json::json!({
        "title": title,
        "message": body,
        "priority": if is_error { 8 } else { 5 }
    });
    let resp = client.post(&url).json(&payload).send().await?;
    if !resp.status().is_success() {
        return Err(anyhow!("Gotify returned HTTP {}", resp.status()));
    }
    Ok(())
}

async fn send_smtp(smtp: &SmtpConfig, title: &str, body: &str) -> Result<()> {
    if smtp.host.trim().is_empty() || smtp.from.trim().is_empty() || smtp.to.trim().is_empty() {
        return Err(anyhow!("SMTP host, sender (From), and recipient (To) are required"));
    }

    let email = Message::builder()
        .from(smtp.from.trim().parse()?)
        .to(smtp.to.trim().parse()?)
        .subject(title)
        .header(ContentType::TEXT_PLAIN)
        .body(format!("{title}\n\n{body}\n\n— Haven v{APP_VERSION}"))?;

    let mut builder = if smtp.starttls {
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(smtp.host.trim())?
    } else if smtp.port == 465 {
        AsyncSmtpTransport::<Tokio1Executor>::relay(smtp.host.trim())?
    } else {
        AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(smtp.host.trim())
    };
    builder = builder.port(smtp.port).timeout(Some(std::time::Duration::from_secs(15)));

    if !smtp.username.trim().is_empty() {
        let pass = smtp.password.clone().unwrap_or_default();
        builder = builder.credentials(Credentials::new(smtp.username.trim().to_string(), pass));
    }

    let mailer = builder.build();
    mailer.send(email).await?;
    Ok(())
}

fn build_http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(format!("Haven/{APP_VERSION}"))
        .timeout(std::time::Duration::from_secs(10))
        .build()?)
}

/// Dispatch configured external notifications (ntfy, Gotify, Webhook, SMTP).
pub async fn send_external(settings: &AppSettings, title: &str, body: &str, is_error: bool) {
    if let Ok(client) = build_http_client() {
        if settings.webhook_enabled {
            if let Some(url) = settings.webhook_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if let Err(e) = send_webhook(&client, url, title, body, is_error).await {
                    warn!(error = %e, "Webhook notification failed");
                }
            }
        }
        if settings.ntfy_enabled {
            if let Some(topic) = settings.ntfy_topic.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if let Err(e) =
                    send_ntfy(&client, settings.ntfy_url.as_deref(), topic, title, body, is_error).await
                {
                    warn!(error = %e, "ntfy notification failed");
                }
            }
        }
        if settings.gotify_enabled {
            if let (Some(url), Some(token)) = (
                settings.gotify_url.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                settings.gotify_token.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            ) {
                if let Err(e) = send_gotify(&client, url, token, title, body, is_error).await {
                    warn!(error = %e, "Gotify notification failed");
                }
            }
        }
    }

    if settings.smtp.enabled {
        if let Err(e) = send_smtp(&settings.smtp, title, body).await {
            warn!(error = %e, "SMTP notification failed");
        }
    }
}

/// Send an explicit test notification to a single channel (`desktop`, `ntfy`, `gotify`, `webhook`, `smtp`).
pub async fn send_test(settings: &AppSettings, channel: &str) -> Result<String> {
    let title = format!("Haven v{APP_VERSION} — Test");
    let body = "Notifications are configured and working.";
    match channel.trim().to_ascii_lowercase().as_str() {
        "desktop" => {
            send_desktop(&title, body);
            Ok("Desktop notification sent".into())
        }
        "webhook" => {
            let url = settings
                .webhook_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow!("No webhook URL configured"))?;
            let client = build_http_client()?;
            send_webhook(&client, url, &title, body, false).await?;
            Ok("Webhook test notification sent".into())
        }
        "ntfy" => {
            let topic = settings
                .ntfy_topic
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow!("No ntfy topic configured"))?;
            let client = build_http_client()?;
            send_ntfy(&client, settings.ntfy_url.as_deref(), topic, &title, body, false).await?;
            Ok(format!("ntfy test notification sent to '{topic}'"))
        }
        "gotify" => {
            let url = settings
                .gotify_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow!("No Gotify server URL configured"))?;
            let token = settings
                .gotify_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow!("No Gotify app token configured"))?;
            let client = build_http_client()?;
            send_gotify(&client, url, token, &title, body, false).await?;
            Ok("Gotify test notification sent".into())
        }
        "smtp" => {
            send_smtp(&settings.smtp, &title, body).await?;
            Ok(format!("SMTP test email sent to {}", settings.smtp.to.trim()))
        }
        other => Err(anyhow!("Unknown notification channel: {other}")),
    }
}
