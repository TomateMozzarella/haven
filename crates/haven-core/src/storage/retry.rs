use async_trait::async_trait;
use std::sync::Arc;
use std::time::Duration;
use tracing::warn;

use crate::error::{HavenError, Result};
use crate::storage::StorageBackend;

/// Decorator around remote storage backends that retries transient network/IO failures
/// using exponential backoff (400ms, 1200ms, 2800ms...). Permanent errors (invalid config,
/// auth, crypto, cancellation, integrity, or not-found) pass straight through.
pub struct RetryingBackend {
    inner: Arc<dyn StorageBackend>,
    max_attempts: usize,
}

impl RetryingBackend {
    pub fn new(inner: Arc<dyn StorageBackend>, max_attempts: usize) -> Self {
        Self {
            inner,
            max_attempts: max_attempts.max(1),
        }
    }

    fn is_transient(err: &HavenError) -> bool {
        match err {
            HavenError::Io(_) => true,
            HavenError::Storage(msg) => {
                let lower = msg.to_ascii_lowercase();
                // Do not retry missing objects or client-side auth/permission rejections.
                !(lower.contains("(404")
                    || lower.contains("404 not found")
                    || lower.contains("not found")
                    || lower.contains("(401")
                    || lower.contains("(403")
                    || lower.contains("access denied")
                    || lower.contains("invalid sftp key")
                    || lower.contains("authentication failed"))
            }
            _ => false,
        }
    }

    async fn retry_op<T, F, Fut>(&self, label: &str, mut op: F) -> Result<T>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let mut last_err = None;
        for attempt in 1..=self.max_attempts {
            match op().await {
                Ok(val) => return Ok(val),
                Err(err) => {
                    if attempt == self.max_attempts || !Self::is_transient(&err) {
                        return Err(err);
                    }
                    let backoff_ms = 400u64 * (1u64 << (attempt - 1)).min(8);
                    warn!(
                        op = label,
                        attempt,
                        max = self.max_attempts,
                        backoff_ms,
                        error = %err,
                        "Transient storage error, retrying"
                    );
                    last_err = Some(err);
                    tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                }
            }
        }
        Err(last_err.unwrap_or_else(|| HavenError::Storage("Retry exhausted".into())))
    }
}

#[async_trait]
impl StorageBackend for RetryingBackend {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        let mut attempt = 0usize;
        loop {
            attempt += 1;
            match self.inner.put(key, data.clone()).await {
                Ok(()) => return Ok(()),
                Err(err) => {
                    if attempt >= self.max_attempts || !Self::is_transient(&err) {
                        return Err(err);
                    }
                    let backoff_ms = 400u64 * (1u64 << (attempt - 1)).min(8);
                    warn!(
                        op = "put",
                        key,
                        attempt,
                        backoff_ms,
                        error = %err,
                        "Transient storage error on put, retrying"
                    );
                    tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                }
            }
        }
    }

    async fn put_if_absent(&self, key: &str, data: Vec<u8>) -> Result<bool> {
        self.retry_op("put_if_absent", || self.inner.put_if_absent(key, data.clone()))
            .await
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>> {
        self.retry_op("get", || self.inner.get(key)).await
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        self.retry_op("exists", || self.inner.exists(key)).await
    }

    async fn delete(&self, key: &str) -> Result<()> {
        self.retry_op("delete", || self.inner.delete(key)).await
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        self.retry_op("list", || self.inner.list(prefix)).await
    }

    async fn test_connection(&self) -> Result<String> {
        // Test connection directly without long retry delays so UI feedback stays crisp.
        self.inner.test_connection().await
    }
}
