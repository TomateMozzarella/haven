use async_trait::async_trait;
use chrono::Utc;
use hmac::{Hmac, Mac};
use reqwest::{Client, Method};
use sha2::{Digest, Sha256};

use crate::error::{HavenError, Result};
use crate::storage::StorageBackend;

type HmacSha256 = Hmac<Sha256>;

/// Lightweight, pure-Rust S3-compatible storage backend with AWS Signature Version 4.
/// Compatible with AWS S3, Backblaze B2, Cloudflare R2, Hetzner Object Storage, Wasabi, and MinIO.
pub struct S3Backend {
    client: Client,
    endpoint: String,
    region: String,
    bucket: String,
    prefix: String,
    access_key: String,
    secret_key: String,
    force_path_style: bool,
}

impl S3Backend {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        endpoint: impl Into<String>,
        region: impl Into<String>,
        bucket: impl Into<String>,
        prefix: impl Into<String>,
        access_key: impl Into<String>,
        secret_key: impl Into<String>,
        force_path_style: bool,
    ) -> Result<Self> {
        let endpoint = endpoint.into().trim_end_matches('/').to_string();
        let bucket = bucket.into();
        if endpoint.is_empty() || bucket.is_empty() {
            return Err(HavenError::InvalidConfig(
                "S3 endpoint and bucket are required".into(),
            ));
        }
        let client = Client::builder()
            .user_agent("Haven-Backup/0.1")
            .build()
            .map_err(|e| HavenError::Storage(format!("HTTP client init failed: {e}")))?;
        Ok(Self {
            client,
            endpoint,
            region: region.into(),
            bucket,
            prefix: prefix.into().trim_matches('/').to_string(),
            access_key: access_key.into(),
            secret_key: secret_key.into(),
            force_path_style,
        })
    }

    fn full_key(&self, key: &str) -> String {
        let clean = key.trim_start_matches('/');
        if self.prefix.is_empty() {
            clean.to_string()
        } else if clean.is_empty() {
            self.prefix.clone()
        } else {
            format!("{}/{}", self.prefix, clean)
        }
    }

    fn build_url(&self, object_key: Option<&str>, query: &str) -> Result<(String, String, String)> {
        let parsed = url::Url::parse(&self.endpoint)
            .map_err(|e| HavenError::InvalidConfig(format!("Invalid S3 endpoint URL: {e}")))?;
        let scheme = parsed.scheme();
        let host_base = parsed
            .host_str()
            .ok_or_else(|| HavenError::InvalidConfig("S3 endpoint missing host".into()))?;
        let port_part = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();

        let (host, canonical_uri) = if self.force_path_style {
            let uri = match object_key {
                Some(k) if !k.is_empty() => format!("/{}/{}", self.bucket, encode_s3_path(k)),
                _ => format!("/{}", self.bucket),
            };
            (format!("{host_base}{port_part}"), uri)
        } else {
            let uri = match object_key {
                Some(k) if !k.is_empty() => format!("/{}", encode_s3_path(k)),
                _ => "/".to_string(),
            };
            (format!("{}.{host_base}{port_part}", self.bucket), uri)
        };

        let full_url = if query.is_empty() {
            format!("{scheme}://{host}{canonical_uri}")
        } else {
            format!("{scheme}://{host}{canonical_uri}?{query}")
        };
        Ok((full_url, host, canonical_uri))
    }

    async fn signed_request(
        &self,
        method: Method,
        object_key: Option<&str>,
        canonical_query: &str,
        body: Vec<u8>,
    ) -> Result<reqwest::Response> {
        let (full_url, host, canonical_uri) = self.build_url(object_key, canonical_query)?;
        let now = Utc::now();
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();

        let payload_hash = hex::encode(Sha256::digest(&body));
        let canonical_headers = format!(
            "host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
        );
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";

        let canonical_request = format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            method.as_str(),
            canonical_uri,
            canonical_query,
            canonical_headers,
            signed_headers,
            payload_hash
        );
        let credential_scope = format!("{date_stamp}/{}/s3/aws4_request", self.region);
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
            hex::encode(Sha256::digest(canonical_request.as_bytes()))
        );

        let k_date = hmac_sha256(format!("AWS4{}", self.secret_key).as_bytes(), date_stamp.as_bytes());
        let k_region = hmac_sha256(&k_date, self.region.as_bytes());
        let k_service = hmac_sha256(&k_region, b"s3");
        let k_signing = hmac_sha256(&k_service, b"aws4_request");
        let signature = hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()));

        let auth_header = format!(
            "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
            self.access_key
        );

        let req = self
            .client
            .request(method, &full_url)
            .header("Host", &host)
            .header("x-amz-date", &amz_date)
            .header("x-amz-content-sha256", &payload_hash)
            .header("Authorization", auth_header)
            .body(body);

        req.send()
            .await
            .map_err(|e| HavenError::Storage(format!("S3 HTTP request failed: {e}")))
    }
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key size");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn encode_s3_path(path: &str) -> String {
    path.split('/')
        .map(percent_encode)
        .collect::<Vec<_>>()
        .join("/")
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[async_trait]
impl StorageBackend for S3Backend {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        let fk = self.full_key(key);
        let resp = self
            .signed_request(Method::PUT, Some(&fk), "", data)
            .await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(HavenError::Storage(format!("S3 PUT failed ({status}): {text}")));
        }
        Ok(())
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>> {
        let fk = self.full_key(key);
        let resp = self
            .signed_request(Method::GET, Some(&fk), "", Vec::new())
            .await?;
        if !resp.status().is_success() {
            return Err(HavenError::Storage(format!(
                "S3 GET '{key}' failed ({})",
                resp.status()
            )));
        }
        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| HavenError::Storage(e.to_string()))
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        let fk = self.full_key(key);
        let resp = self
            .signed_request(Method::HEAD, Some(&fk), "", Vec::new())
            .await?;
        Ok(resp.status().is_success())
    }

    async fn delete(&self, key: &str) -> Result<()> {
        let fk = self.full_key(key);
        let resp = self
            .signed_request(Method::DELETE, Some(&fk), "", Vec::new())
            .await?;
        if !resp.status().is_success() && resp.status().as_u16() != 404 {
            return Err(HavenError::Storage(format!(
                "S3 DELETE '{key}' failed ({})",
                resp.status()
            )));
        }
        Ok(())
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let fk = self.full_key(prefix);
        let query = format!("list-type=2&prefix={}", percent_encode(&fk));
        let resp = self
            .signed_request(Method::GET, None, &query, Vec::new())
            .await?;
        if !resp.status().is_success() {
            return Err(HavenError::Storage(format!(
                "S3 LIST failed ({})",
                resp.status()
            )));
        }
        let xml = resp.text().await.unwrap_or_default();
        let mut keys = Vec::new();
        let strip_prefix = if self.prefix.is_empty() {
            String::new()
        } else {
            format!("{}/", self.prefix)
        };
        let mut rest = xml.as_str();
        while let Some(start) = rest.find("<Key>") {
            rest = &rest[start + 5..];
            if let Some(end) = rest.find("</Key>") {
                let raw_key = &rest[..end];
                let clean = raw_key
                    .strip_prefix(&strip_prefix)
                    .unwrap_or(raw_key)
                    .to_string();
                keys.push(clean);
                rest = &rest[end + 6..];
            } else {
                break;
            }
        }
        Ok(keys)
    }

    async fn test_connection(&self) -> Result<String> {
        let query = "list-type=2&max-keys=1";
        let resp = self
            .signed_request(Method::GET, None, query, Vec::new())
            .await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(HavenError::Storage(format!(
                "S3 connection test failed ({status}): {text}"
            )));
        }
        Ok(format!(
            "S3 bucket '{}' reachable at {}",
            self.bucket, self.endpoint
        ))
    }
}
