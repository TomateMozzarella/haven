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

    async fn put_if_absent(&self, key: &str, data: Vec<u8>) -> Result<bool> {
        self.ensure_parent_dirs(key).await?;
        let url = self.key_url(key)?;
        let resp = self
            .apply_auth(
                self.client
                    .put(&url)
                    .header("If-None-Match", "*")
                    .body(data),
            )
            .send()
            .await
            .map_err(|e| HavenError::Storage(format!("WebDAV conditional PUT failed: {e}")))?;
        let status = resp.status();
        if status.is_success() {
            Ok(true)
        } else if status.as_u16() == 412 {
            Ok(false)
        } else {
            Err(HavenError::Storage(format!(
                "WebDAV conditional PUT '{key}' failed ({status})"
            )))
        }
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
        let status = resp.status();
        if status.is_success() {
            Ok(true)
        } else if status.as_u16() == 404 {
            Ok(false)
        } else {
            Err(HavenError::Storage(format!(
                "WebDAV HEAD '{key}' failed ({status})"
            )))
        }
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
        let status = resp.status();
        if status.as_u16() == 404 {
            return Ok(Vec::new());
        }
        if !status.is_success() && status.as_u16() != 207 {
            return Err(HavenError::Storage(format!(
                "WebDAV PROPFIND '{prefix}' failed ({status})"
            )));
        }
        let xml = resp
            .text()
            .await
            .map_err(|e| HavenError::Storage(format!("WebDAV PROPFIND body read failed: {e}")))?;
        let parsed_base = url::Url::parse(&self.base_url).ok();
        let base_path = parsed_base
            .as_ref()
            .map(|u| u.path().trim_end_matches('/').to_string())
            .unwrap_or_default();

        parse_webdav_multistatus_xml(&xml, &base_path)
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

pub(crate) fn parse_webdav_multistatus_xml(xml: &str, base_path: &str) -> Result<Vec<String>> {
    use quick_xml::events::Event;
    use quick_xml::Reader;

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut saw_root = false;
    let mut closed_root = false;
    let mut in_response = false;
    let mut in_href = false;
    let mut in_status = false;
    let mut in_collection = false;
    let mut current_href = String::new();
    let mut response_statuses: Vec<String> = Vec::new();
    let mut text_buf = String::new();
    let mut keys = Vec::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if name.eq_ignore_ascii_case("multistatus") {
                    saw_root = true;
                } else if name.eq_ignore_ascii_case("response") {
                    in_response = true;
                    in_collection = false;
                    current_href.clear();
                    response_statuses.clear();
                } else if in_response && name.eq_ignore_ascii_case("href") {
                    in_href = true;
                    text_buf.clear();
                } else if in_response && name.eq_ignore_ascii_case("status") {
                    in_status = true;
                    text_buf.clear();
                } else if in_response && name.eq_ignore_ascii_case("collection") {
                    in_collection = true;
                }
            }
            Ok(Event::Empty(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if in_response && name.eq_ignore_ascii_case("collection") {
                    in_collection = true;
                }
            }
            Ok(Event::Text(t)) => {
                if in_href || in_status {
                    let unescaped = t
                        .unescape()
                        .map_err(|e| HavenError::Storage(format!("WebDAV XML text error: {e}")))?;
                    text_buf.push_str(&unescaped);
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if name.eq_ignore_ascii_case("multistatus") {
                    closed_root = true;
                } else if name.eq_ignore_ascii_case("href") && in_href {
                    current_href = text_buf.trim().to_string();
                    in_href = false;
                    text_buf.clear();
                } else if name.eq_ignore_ascii_case("status") && in_status {
                    response_statuses.push(text_buf.trim().to_string());
                    in_status = false;
                    text_buf.clear();
                } else if name.eq_ignore_ascii_case("response") && in_response {
                    // Reject partial/error responses inside 207 Multi-Status so listings are never silently truncated (S07).
                    for st in &response_statuses {
                        let code = st
                            .split_whitespace()
                            .nth(1)
                            .and_then(|c| c.parse::<u16>().ok());
                        if let Some(code) = code {
                            if !(200..300).contains(&code) {
                                return Err(HavenError::Storage(format!(
                                    "WebDAV PROPFIND partial error for '{}': {st}",
                                    current_href
                                )));
                            }
                        } else if !st.is_empty() {
                            return Err(HavenError::Storage(format!(
                                "Malformed WebDAV response status for '{}': {st}",
                                current_href
                            )));
                        }
                    }
                    if !in_collection && !current_href.is_empty() && !current_href.ends_with('/') {
                        let href_path = url::Url::parse(&current_href)
                            .map(|u| u.path().to_string())
                            .unwrap_or_else(|_| current_href.clone());
                        let rel = href_path
                            .strip_prefix(base_path)
                            .unwrap_or(&href_path)
                            .trim_start_matches('/');
                        if !rel.is_empty() {
                            keys.push(rel.to_string());
                        }
                    }
                    in_response = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(HavenError::Storage(format!(
                    "Malformed WebDAV PROPFIND XML: {e}"
                )));
            }
            _ => {}
        }
    }

    if !saw_root || !closed_root {
        return Err(HavenError::Storage(
            "Malformed WebDAV PROPFIND XML: missing or unclosed <multistatus>".into(),
        ));
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_webdav_multistatus_and_rejects_malformed() {
        let xml = r#"<?xml version="1.0"?>
        <d:multistatus xmlns:d="DAV:">
          <d:response>
            <d:href>/dav/haven/</d:href>
            <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat>
          </d:response>
          <d:response>
            <d:href>/dav/haven/packs/p1.pack</d:href>
            <d:propstat><d:prop><d:resourcetype/></d:prop></d:propstat>
          </d:response>
        </d:multistatus>"#;
        let keys = parse_webdav_multistatus_xml(xml, "/dav/haven").unwrap();
        assert_eq!(keys, vec!["packs/p1.pack"]);
        assert!(parse_webdav_multistatus_xml("<d:multistatus><d:response>", "/dav").is_err());
    }
}
