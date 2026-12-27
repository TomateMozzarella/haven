use async_trait::async_trait;
use reqwest::{Client, Method};

use crate::error::{HavenError, Result};
use crate::storage::StorageBackend;

/// WebDAV storage backend for Nextcloud, Hetzner Storage Box, Synology NAS, and ownCloud.
pub struct WebDavBackend {
    client: Client,
    base_url: String,
    username: Option<String>,
    password: Option<String>,
}

impl WebDavBackend {
    pub fn new(
        url: impl Into<String>,
        username: Option<String>,
        password: Option<String>,
    ) -> Result<Self> {
        let base_url = url.into().trim_end_matches('/').to_string();
        if base_url.is_empty() {
            return Err(HavenError::InvalidConfig("WebDAV URL cannot be empty".into()));
        }
        let client = Client::builder()
            .user_agent("Haven-Backup/0.2")
            .build()
            .map_err(|e| HavenError::Storage(format!("WebDAV HTTP client error: {e}")))?;
        Ok(Self {
            client,
            base_url,
            username,
            password,
        })
    }

    fn key_url(&self, key: &str) -> Result<String> {
        let clean = key.trim_start_matches('/');
        if clean.contains("..") {
            return Err(HavenError::Storage(format!("Invalid WebDAV key: {key}")));
        }
        if clean.is_empty() {
            Ok(self.base_url.clone())
        } else {
            Ok(format!("{}/{}", self.base_url, clean))
        }
    }

    fn apply_auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.username {
            Some(u) if !u.is_empty() => req.basic_auth(u, self.password.as_deref()),
            _ => req,
        }
    }

    async fn ensure_parent_dirs(&self, key: &str) -> Result<()> {
        let parts: Vec<&str> = key.trim_start_matches('/').split('/').collect();
        if parts.len() <= 1 {
            return Ok(());
        }
        let mkcol = Method::from_bytes(b"MKCOL").unwrap();
        let mut accum = String::new();
        for seg in &parts[..parts.len() - 1] {
            if !accum.is_empty() {
                accum.push('/');
            }
            accum.push_str(seg);
            let url = self.key_url(&accum)?;
            let _ = self.apply_auth(self.client.request(mkcol.clone(), &url)).send().await;
        }
        Ok(())
    }
}

#[async_trait]
impl StorageBackend for WebDavBackend {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        self.ensure_parent_dirs(key).await?;
        let url = self.key_url(key)?;
        let resp = self
            .apply_auth(self.client.put(&url).body(data))
            .send()
            .await
            .map_err(|e| HavenError::Storage(format!("WebDAV PUT failed: {e}")))?;
        if !resp.status().is_success() {
            return Err(HavenError::Storage(format!(
                "WebDAV PUT '{key}' failed ({})",
                resp.status()
            )));
        }
        Ok(())
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>> {
        let url = self.key_url(key)?;
        let resp = self
            .apply_auth(self.client.get(&url))
            .send()
            .await
            .map_err(|e| HavenError::Storage(format!("WebDAV GET failed: {e}")))?;
        if !resp.status().is_success() {
            return Err(HavenError::Storage(format!(
                "WebDAV GET '{key}' failed ({})",
                resp.status()
            )));
        }
        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| HavenError::Storage(e.to_string()))
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        let url = self.key_url(key)?;
        let resp = self
            .apply_auth(self.client.head(&url))
            .send()
            .await
            .map_err(|e| HavenError::Storage(format!("WebDAV HEAD failed: {e}")))?;
        Ok(resp.status().is_success())
    }

    async fn delete(&self, key: &str) -> Result<()> {
        let url = self.key_url(key)?;
        let resp = self
            .apply_auth(self.client.delete(&url))
            .send()
            .await
            .map_err(|e| HavenError::Storage(format!("WebDAV DELETE failed: {e}")))?;
        if !resp.status().is_success() && resp.status().as_u16() != 404 {
            return Err(HavenError::Storage(format!(
                "WebDAV DELETE '{key}' failed ({})",
                resp.status()
            )));
        }
        Ok(())
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let url = self.key_url(prefix)?;
        let propfind = Method::from_bytes(b"PROPFIND").unwrap();
        let resp = self
            .apply_auth(
                self.client
                    .request(propfind, &url)
                    .header("Depth", "infinity"),
            )
            .send()
            .await
            .map_err(|e| HavenError::Storage(format!("WebDAV PROPFIND failed: {e}")))?;
        if !resp.status().is_success() && resp.status().as_u16() != 207 {
            return Ok(Vec::new());
        }
        let xml = resp.text().await.unwrap_or_default();
        let parsed_base = url::Url::parse(&self.base_url).ok();
        let base_path = parsed_base
            .as_ref()
            .map(|u| u.path().trim_end_matches('/').to_string())
            .unwrap_or_default();

        let mut keys = Vec::new();
        let mut rest = xml.as_str();
        while let Some(pos) = rest.find("href>") {
            rest = &rest[pos + 5..];
            if let Some(end) = rest.find("</") {
                let href = rest[..end].trim();
                if !href.ends_with('/') {
                    let rel = href
                        .strip_prefix(&base_path)
                        .unwrap_or(href)
                        .trim_start_matches('/');
                    if !rel.is_empty() && !rel.starts_with("http") {
                        keys.push(rel.to_string());
                    }
                }
                rest = &rest[end + 2..];
            } else {
                break;
            }
        }
        Ok(keys)
    }

    async fn test_connection(&self) -> Result<String> {
        let mkcol = Method::from_bytes(b"MKCOL").unwrap();
        let _ = self.apply_auth(self.client.request(mkcol, &self.base_url)).send().await;
        let propfind = Method::from_bytes(b"PROPFIND").unwrap();
        let resp = self
            .apply_auth(self.client.request(propfind, &self.base_url).header("Depth", "0"))
            .send()
            .await
            .map_err(|e| HavenError::Storage(format!("WebDAV connection test failed: {e}")))?;
        if !resp.status().is_success() && resp.status().as_u16() != 207 {
            return Err(HavenError::Storage(format!(
                "WebDAV unreachable ({})",
                resp.status()
            )));
        }
        Ok(format!("WebDAV storage reachable at {}", self.base_url))
    }
}
