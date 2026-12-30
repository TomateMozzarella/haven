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
    object_lock_mode: Option<String>,
    object_lock_retain_days: Option<u32>,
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
        object_lock_mode: Option<String>,
        object_lock_retain_days: Option<u32>,
    ) -> Result<Self> {
        let endpoint = endpoint.into().trim_end_matches('/').to_string();
        let bucket = bucket.into();
        if endpoint.is_empty() || bucket.is_empty() {
            return Err(HavenError::InvalidConfig(
                "S3 endpoint and bucket are required".into(),
            ));
        }
        let client = Client::builder()
            .user_agent(concat!("Haven-Backup/", env!("CARGO_PKG_VERSION")))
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
            object_lock_mode: object_lock_mode
                .map(|m| m.trim().to_uppercase())
                .filter(|m| m == "GOVERNANCE" || m == "COMPLIANCE"),
            object_lock_retain_days: object_lock_retain_days.filter(|d| *d > 0),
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
        let mut extra_headers: Vec<(String, String)> = Vec::new();
        if method == Method::PUT {
            if let (Some(ref mode), Some(days)) =
                (&self.object_lock_mode, self.object_lock_retain_days)
            {
                let retain_until = (now + chrono::Duration::days(i64::from(days)))
                    .format("%Y-%m-%dT%H:%M:%SZ")
                    .to_string();
                extra_headers.push(("x-amz-object-lock-mode".into(), mode.clone()));
                extra_headers.push(("x-amz-object-lock-retain-until-date".into(), retain_until));
            }
        }

        let mut header_pairs: Vec<(String, String)> = vec![
            ("host".into(), host.clone()),
            ("x-amz-content-sha256".into(), payload_hash.clone()),
            ("x-amz-date".into(), amz_date.clone()),
        ];
        header_pairs.extend(extra_headers.clone());
        header_pairs.sort_by(|a, b| a.0.cmp(&b.0));

        let canonical_headers = header_pairs
            .iter()
            .map(|(k, v)| format!("{k}:{v}\n"))
            .collect::<String>();
        let signed_headers = header_pairs
            .iter()
            .map(|(k, _)| k.as_str())
            .collect::<Vec<_>>()
            .join(";");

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

        let mut req = self
            .client
            .request(method, &full_url)
            .header("Host", &host)
            .header("x-amz-date", &amz_date)
            .header("x-amz-content-sha256", &payload_hash)
            .header("Authorization", auth_header);
        for (k, v) in extra_headers {
            req = req.header(k, v);
        }
        let req = req.body(body);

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
        let status = resp.status();
        if status.is_success() {
            Ok(true)
        } else if status.as_u16() == 404 {
            Ok(false)
        } else {
            Err(HavenError::Storage(format!(
                "S3 HEAD '{key}' failed ({status})"
            )))
        }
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
        let strip_prefix = if self.prefix.is_empty() {
            String::new()
        } else {
            format!("{}/", self.prefix)
        };
        let mut keys = Vec::new();
        let mut continuation_token: Option<String> = None;

        loop {
            let query = build_list_v2_query(&fk, continuation_token.as_deref());
            let resp = self
                .signed_request(Method::GET, None, &query, Vec::new())
                .await?;
            if !resp.status().is_success() {
                return Err(HavenError::Storage(format!(
                    "S3 LIST failed ({})",
                    resp.status()
                )));
            }
            let xml = resp
                .text()
                .await
                .map_err(|e| HavenError::Storage(format!("S3 LIST body read failed: {e}")))?;
            let (page_keys, next_token) = parse_list_v2_xml(&xml, &strip_prefix)?;
            keys.extend(page_keys);

            match next_token {
                Some(tok) if !tok.is_empty() => continuation_token = Some(tok),
                _ => break,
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

/// Build an alphabetically sorted AWS SigV4 canonical query string for ListObjectsV2.
pub(crate) fn build_list_v2_query(prefix: &str, continuation_token: Option<&str>) -> String {
    match continuation_token {
        Some(tok) if !tok.is_empty() => format!(
            "continuation-token={}&list-type=2&prefix={}",
            percent_encode(tok),
            percent_encode(prefix)
        ),
        _ => format!("list-type=2&prefix={}", percent_encode(prefix)),
    }
}

/// Parse an S3 ListObjectsV2 XML response strictly using `quick-xml`, returning keys
/// (with `strip_prefix` removed) and the `NextContinuationToken` when `IsTruncated` is `true`.
pub(crate) fn parse_list_v2_xml(
    xml: &str,
    strip_prefix: &str,
) -> Result<(Vec<String>, Option<String>)> {
    use quick_xml::events::Event;
    use quick_xml::Reader;

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut saw_root = false;
    let mut closed_root = false;
    let mut in_contents = false;
    let mut current_tag: Option<String> = None;
    let mut text_buf = String::new();
    let mut keys = Vec::new();
    let mut is_truncated = false;
    let mut next_token: Option<String> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if name == "ListBucketResult" {
                    saw_root = true;
                } else if name == "Contents" {
                    in_contents = true;
                } else if matches!(name.as_str(), "Key" | "IsTruncated" | "NextContinuationToken") {
                    current_tag = Some(name);
                    text_buf.clear();
                }
            }
            Ok(Event::Text(t)) => {
                if current_tag.is_some() {
                    let unescaped = t
                        .unescape()
                        .map_err(|e| HavenError::Storage(format!("S3 XML text decode error: {e}")))?;
                    text_buf.push_str(&unescaped);
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if name == "ListBucketResult" {
                    closed_root = true;
                } else if name == "Contents" {
                    in_contents = false;
                } else if current_tag.as_deref() == Some(name.as_str()) {
                    match name.as_str() {
                        "Key" if in_contents => {
                            let clean = text_buf
                                .strip_prefix(strip_prefix)
                                .unwrap_or(&text_buf)
                                .to_string();
                            keys.push(clean);
                        }
                        "IsTruncated" => {
                            is_truncated = text_buf.trim().eq_ignore_ascii_case("true");
                        }
                        "NextContinuationToken" if !text_buf.is_empty() => {
                            next_token = Some(text_buf.clone());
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
                    "Malformed S3 ListObjectsV2 XML: {e}"
                )));
            }
            _ => {}
        }
    }

    if !saw_root || !closed_root {
        return Err(HavenError::Storage(
            "Malformed S3 ListObjectsV2 XML: missing or unclosed <ListBucketResult>".into(),
        ));
    }
    if is_truncated && next_token.as_deref().is_none_or(str::is_empty) {
        return Err(HavenError::Storage(
            "S3 LIST response is truncated without NextContinuationToken".into(),
        ));
    }

    Ok((keys, if is_truncated { next_token } else { None }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_v2_query_sorted_for_sigv4() {
        assert_eq!(
            build_list_v2_query("haven/chunks", None),
            "list-type=2&prefix=haven%2Fchunks"
        );
        assert_eq!(
            build_list_v2_query("haven/chunks", Some("abc+/==")),
            "continuation-token=abc%2B%2F%3D%3D&list-type=2&prefix=haven%2Fchunks"
        );
    }

    #[test]
    fn list_v2_xml_pagination_and_unescape() {
        let page1 = r#"<ListBucketResult>
            <IsTruncated>true</IsTruncated>
            <NextContinuationToken>tok+1&amp;2</NextContinuationToken>
            <Contents><Key>haven/chunks/a&amp;b</Key></Contents>
            <Contents><Key>haven/chunks/c&lt;d&gt;</Key></Contents>
        </ListBucketResult>"#;
        let (keys1, tok1) = parse_list_v2_xml(page1, "haven/").unwrap();
        assert_eq!(keys1, vec!["chunks/a&b", "chunks/c<d>"]);
        assert_eq!(tok1.as_deref(), Some("tok+1&2"));

        let page2 = r#"<ListBucketResult>
            <IsTruncated>false</IsTruncated>
            <Contents><Key>haven/packs/p1.pack</Key></Contents>
        </ListBucketResult>"#;
        let (keys2, tok2) = parse_list_v2_xml(page2, "haven/").unwrap();
        assert_eq!(keys2, vec!["packs/p1.pack"]);
        assert!(tok2.is_none());
    }

    #[test]
    fn list_v2_xml_rejects_malformed_and_truncated_without_token() {
        assert!(parse_list_v2_xml("<ListBucketResult><Contents><Key>a", "").is_err());
        assert!(parse_list_v2_xml(
            "<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>",
            ""
        )
        .is_err());
    }
}
