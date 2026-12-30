use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chrono::Utc;
use hmac::{Hmac, Mac};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method};
use sha2::Sha256;

use crate::error::{HavenError, Result};
use crate::storage::StorageBackend;

type HmacSha256 = Hmac<Sha256>;
const AZURE_API_VERSION: &str = "2023-11-03";

/// Native pure-Rust Azure Blob Storage REST backend supporting both SAS Tokens and SharedKey HMAC-SHA256.
pub struct AzureBlobBackend {
    client: Client,
    account: String,
    container: String,
    prefix: String,
    sas_token: Option<String>,
    shared_key: Option<String>,
}

impl AzureBlobBackend {
    pub fn new(
        account: &str,
        container: &str,
        prefix: &str,
        sas_token: Option<String>,
        shared_key: Option<String>,
    ) -> Result<Self> {
        let account = account.trim().to_string();
        let container = container.trim().trim_matches('/').to_string();
        if account.is_empty() || container.is_empty() {
            return Err(HavenError::InvalidConfig(
                "Azure Blob requires both storage account name and container name".into(),
            ));
        }
        let sas_token = sas_token
            .map(|s| s.trim().trim_start_matches('?').to_string())
            .filter(|s| !s.is_empty());
        let shared_key = shared_key
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if sas_token.is_none() && shared_key.is_none() {
            return Err(HavenError::InvalidConfig(
                "Azure Blob requires either a SAS Token or a Shared Key".into(),
            ));
        }
        let client = Client::builder()
            .user_agent(concat!("Haven/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| HavenError::Storage(e.to_string()))?;

        Ok(Self {
            client,
            account,
            container,
            prefix: prefix.trim_matches('/').to_string(),
            sas_token,
            shared_key,
        })
    }

    fn blob_name(&self, key: &str) -> String {
        let clean = key.trim_start_matches('/');
        if self.prefix.is_empty() {
            clean.to_string()
        } else if clean.is_empty() {
            self.prefix.clone()
        } else {
            format!("{}/{clean}", self.prefix)
        }
    }

    fn build_url(&self, blob_path: Option<&str>, extra_query: &[(&str, &str)]) -> String {
        let mut url = match blob_path {
            Some(p) if !p.is_empty() => format!(
                "https://{}.blob.core.windows.net/{}/{}",
                self.account, self.container, p
            ),
            _ => format!(
                "https://{}.blob.core.windows.net/{}",
                self.account, self.container
            ),
        };
        let mut parts: Vec<String> = extra_query
            .iter()
            .map(|(k, v)| format!("{k}={}", urlencoding_simple(v)))
            .collect();
        if let Some(ref sas) = self.sas_token {
            parts.push(sas.clone());
        }
        if !parts.is_empty() {
            url.push('?');
            url.push_str(&parts.join("&"));
        }
        url
    }

    /// Build Azure SharedKey HMAC-SHA256 Authorization header (when SAS token is not used).
    fn auth_headers(
        &self,
        method: &Method,
        blob_path: Option<&str>,
        query: &[(&str, &str)],
        content_len: Option<usize>,
        extra_xms: &[(&str, &str)],
    ) -> Result<HeaderMap> {
        let mut headers = HeaderMap::new();
        let xms_date = Utc::now().format("%a, %d %b %Y %H:%M:%S GMT").to_string();
        headers.insert(
            HeaderName::from_static("x-ms-date"),
            HeaderValue::from_str(&xms_date).map_err(|e| HavenError::Storage(e.to_string()))?,
        );
        headers.insert(
            HeaderName::from_static("x-ms-version"),
            HeaderValue::from_static(AZURE_API_VERSION),
        );
        for (k, v) in extra_xms {
            let hn = HeaderName::from_bytes(k.as_bytes())
                .map_err(|e| HavenError::Storage(e.to_string()))?;
            let hv = HeaderValue::from_str(v).map_err(|e| HavenError::Storage(e.to_string()))?;
            headers.insert(hn, hv);
        }

        // If using SAS token, no SharedKey Authorization header is needed
        if self.sas_token.is_some() {
            return Ok(headers);
        }

        let Some(ref key_b64) = self.shared_key else {
            return Ok(headers);
        };
        let key_bytes = B64
            .decode(key_b64)
            .map_err(|e| HavenError::InvalidConfig(format!("Invalid Azure Shared Key base64: {e}")))?;

        let mut xms_list: Vec<(String, String)> = vec![
            ("x-ms-date".into(), xms_date),
            ("x-ms-version".into(), AZURE_API_VERSION.into()),
        ];
        for (k, v) in extra_xms {
            xms_list.push((k.to_lowercase(), (*v).to_string()));
        }
        xms_list.sort_by(|a, b| a.0.cmp(&b.0));
        let canonical_headers = xms_list
            .iter()
            .map(|(k, v)| format!("{k}:{v}\n"))
            .collect::<String>();

        let resource_path = match blob_path {
            Some(p) if !p.is_empty() => format!("/{}/{}/{}", self.account, self.container, p),
            _ => format!("/{}/{}", self.account, self.container),
        };
        let mut q_sorted: Vec<(String, String)> = query
            .iter()
            .map(|(k, v)| (k.to_lowercase(), (*v).to_string()))
            .collect();
        q_sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let mut canonical_resource = resource_path;
        for (k, v) in q_sorted {
            canonical_resource.push('\n');
            canonical_resource.push_str(&k);
            canonical_resource.push(':');
            canonical_resource.push_str(&v);
        }

        let len_str = match content_len {
            Some(n) if n > 0 => n.to_string(),
            _ => String::new(),
        };

        let string_to_sign = format!(
            "{}\n\n\n{}\n\n\n\n\n\n\n\n\n{}{}",
            method.as_str(),
            len_str,
            canonical_headers,
            canonical_resource
        );

        let mut mac = HmacSha256::new_from_slice(&key_bytes)
            .map_err(|e| HavenError::Storage(e.to_string()))?;
        mac.update(string_to_sign.as_bytes());
        let sig = B64.encode(mac.finalize().into_bytes());
        let auth = format!("SharedKey {}:{sig}", self.account);
        headers.insert(
            HeaderName::from_static("authorization"),
            HeaderValue::from_str(&auth).map_err(|e| HavenError::Storage(e.to_string()))?,
        );
        Ok(headers)
    }
}

fn urlencoding_simple(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub(crate) fn parse_azure_list_xml(xml: &str) -> Result<(Vec<String>, Option<String>)> {
    use quick_xml::events::Event;
    use quick_xml::Reader;

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut saw_root = false;
    let mut closed_root = false;
    let mut in_blob = false;
    let mut current_tag: Option<String> = None;
    let mut text_buf = String::new();
    let mut names = Vec::new();
    let mut next_marker: Option<String> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if name == "EnumerationResults" {
                    saw_root = true;
                } else if name == "Blob" {
                    in_blob = true;
                } else if matches!(name.as_str(), "Name" | "NextMarker") {
                    current_tag = Some(name);
                    text_buf.clear();
                }
            }
            Ok(Event::Text(t)) => {
                if current_tag.is_some() {
                    let unescaped = t
                        .unescape()
                        .map_err(|e| HavenError::Storage(format!("Azure XML text error: {e}")))?;
                    text_buf.push_str(&unescaped);
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if name == "EnumerationResults" {
                    closed_root = true;
                } else if name == "Blob" {
                    in_blob = false;
                } else if current_tag.as_deref() == Some(name.as_str()) {
                    match name.as_str() {
                        "Name" if in_blob => names.push(text_buf.clone()),
                        "NextMarker" if !text_buf.is_empty() => {
                            next_marker = Some(text_buf.clone());
                        }
                        _ => {}
                    }
                    current_tag = None;
                    text_buf.clear();
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(HavenError::Storage(format!(
                    "Malformed Azure Blob list XML: {e}"
                )));
            }
            _ => {}
        }
    }

    if !saw_root || !closed_root {
        return Err(HavenError::Storage(
            "Malformed Azure Blob list XML: missing or unclosed <EnumerationResults>".into(),
        ));
    }

    Ok((names, next_marker))
}

#[async_trait]
impl StorageBackend for AzureBlobBackend {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        let blob = self.blob_name(key);
        let url = self.build_url(Some(&blob), &[]);
        let headers = self.auth_headers(
            &Method::PUT,
            Some(&blob),
            &[],
            Some(data.len()),
            &[("x-ms-blob-type", "BlockBlob")],
        )?;
        let resp = self
            .client
            .put(&url)
            .headers(headers)
            .body(data)
            .send()
            .await
            .map_err(|e| HavenError::Storage(format!("Azure PUT failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(HavenError::Storage(format!("Azure PUT HTTP {status}: {body}")));
        }
        Ok(())
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>> {
        let blob = self.blob_name(key);
        let url = self.build_url(Some(&blob), &[]);
        let headers = self.auth_headers(&Method::GET, Some(&blob), &[], None, &[])?;
        let resp = self
            .client
            .get(&url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| HavenError::Storage(format!("Azure GET failed: {e}")))?;
        if resp.status().as_u16() == 404 {
            return Err(HavenError::Storage(format!("Blob not found: {key}")));
        }
        if !resp.status().is_success() {
            return Err(HavenError::Storage(format!("Azure GET HTTP {}", resp.status())));
        }
        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| HavenError::Storage(e.to_string()))
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        let blob = self.blob_name(key);
        let url = self.build_url(Some(&blob), &[]);
        let headers = self.auth_headers(&Method::HEAD, Some(&blob), &[], None, &[])?;
        let resp = self
            .client
            .head(&url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| HavenError::Storage(format!("Azure HEAD failed: {e}")))?;
        let status = resp.status();
        if status.is_success() {
            Ok(true)
        } else if status.as_u16() == 404 {
            Ok(false)
        } else {
            Err(HavenError::Storage(format!(
                "Azure HEAD '{key}' failed (HTTP {status})"
            )))
        }
    }

    async fn delete(&self, key: &str) -> Result<()> {
        let blob = self.blob_name(key);
        let url = self.build_url(Some(&blob), &[]);
        let headers = self.auth_headers(&Method::DELETE, Some(&blob), &[], None, &[])?;
        let resp = self
            .client
            .delete(&url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| HavenError::Storage(format!("Azure DELETE failed: {e}")))?;
        if resp.status().as_u16() == 404 || resp.status().is_success() {
            return Ok(());
        }
        Err(HavenError::Storage(format!("Azure DELETE HTTP {}", resp.status())))
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let full_prefix = self.blob_name(prefix);
        let strip = if self.prefix.is_empty() {
            String::new()
        } else {
            format!("{}/", self.prefix)
        };
        let mut results = Vec::new();
        let mut marker: Option<String> = None;

        loop {
            let mut query: Vec<(&str, &str)> = vec![("comp", "list"), ("restype", "container")];
            if !full_prefix.is_empty() {
                query.push(("prefix", &full_prefix));
            }
            if let Some(ref m) = marker {
                query.push(("marker", m.as_str()));
            }
            let url = self.build_url(None, &query);
            let headers = self.auth_headers(&Method::GET, None, &query, None, &[])?;
            let resp = self
                .client
                .get(&url)
                .headers(headers)
                .send()
                .await
                .map_err(|e| HavenError::Storage(format!("Azure LIST failed: {e}")))?;
            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(HavenError::Storage(format!("Azure LIST HTTP {status}: {body}")));
            }
            let xml = resp
                .text()
                .await
                .map_err(|e| HavenError::Storage(e.to_string()))?;
            let (names, next) = parse_azure_list_xml(&xml)?;
            for name in names {
                let rel = name.strip_prefix(&strip).unwrap_or(&name).to_string();
                results.push(rel);
            }
            if next.is_none() {
                break;
            }
            marker = next;
        }
        Ok(results)
    }

    async fn test_connection(&self) -> Result<String> {
        let query = [("comp", "list"), ("maxresults", "1"), ("restype", "container")];
        let url = self.build_url(None, &query);
        let headers = self.auth_headers(&Method::GET, None, &query, None, &[])?;
        let resp = self
            .client
            .get(&url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| HavenError::Storage(format!("Azure connection failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(HavenError::Storage(format!(
                "Azure container check HTTP {status}: {body}"
            )));
        }
        Ok(format!(
            "Connected to Azure Blob container '{}/{}'",
            self.account, self.container
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_azure_list_xml_and_next_marker() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
        <EnumerationResults>
          <Blobs>
            <Blob><Name>haven/packs/01.pack</Name></Blob>
            <Blob><Name>haven/snapshots/a&amp;b.snap</Name></Blob>
          </Blobs>
          <NextMarker>tok-99</NextMarker>
        </EnumerationResults>"#;
        let (names, next) = parse_azure_list_xml(xml).unwrap();
        assert_eq!(names, vec!["haven/packs/01.pack", "haven/snapshots/a&b.snap"]);
        assert_eq!(next.as_deref(), Some("tok-99"));
    }

    #[test]
    fn rejects_malformed_azure_xml() {
        assert!(parse_azure_list_xml("<EnumerationResults><Blobs><Blob><Name>a").is_err());
    }
}
