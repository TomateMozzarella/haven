use haven_core::model::AppSettings;
use haven_core::APP_VERSION;
use tracing::warn;

/// Send an OS desktop notification.
pub fn send_desktop(title: &str, body: &str) {
    let _ = notify_rust::Notification::new()
        .summary(title)
        .body(body)
        .appname("Haven")
        .show();
}

/// Dispatch configured v0.2 external notifications (Discord/Slack/Generic Webhook + ntfy).
pub async fn send_external(settings: &AppSettings, title: &str, body: &str, is_error: bool) {
    let client = match reqwest::Client::builder()
        .user_agent(format!("Haven/{APP_VERSION}"))
        .timeout(std::time::Duration::from_secs(10))
        .build()
    {
        Ok(c) => c,
        Err(_) => return,
    };

    // Webhook (compatible with Discord `content`, Slack `text`, and generic JSON consumers)
    if let Some(ref url) = settings.webhook_url {
        let url = url.trim();
        if !url.is_empty() {
            let payload = serde_json::json!({
                "content": format!("**{title}**\n{body}"),
                "text": format!("*{title}*\n{body}"),
                "title": title,
                "message": body,
                "severity": if is_error { "error" } else { "info" },
                "source": "haven"
            });
            if let Err(e) = client.post(url).json(&payload).send().await {
                warn!(error = %e, "Webhook notification failed");
            }
        }
    }

    // ntfy push notification
    if let Some(ref topic) = settings.ntfy_topic {
        let topic = topic.trim();
        if !topic.is_empty() {
            let base = settings
                .ntfy_url
                .as_deref()
                .map(|s| s.trim().trim_end_matches('/'))
                .filter(|s| !s.is_empty())
                .unwrap_or("https://ntfy.sh");
            let url = format!("{base}/{topic}");
            let priority = if is_error { "high" } else { "default" };
            if let Err(e) = client
                .post(&url)
                .header("Title", title)
                .header("Priority", priority)
                .body(body.to_string())
                .send()
                .await
            {
                warn!(error = %e, "ntfy notification failed");
            }
        }
    }
}
