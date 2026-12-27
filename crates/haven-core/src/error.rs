use thiserror::Error;

#[derive(Debug, Error)]
pub enum HavenError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("Cryptography error: {0}")]
    Crypto(String),

    #[error("Storage backend error: {0}")]
    Storage(String),

    #[error("Filter pattern error: {0}")]
    Filter(String),

    #[error("Job not found: {0}")]
    JobNotFound(String),

    #[error("Snapshot not found: {0}")]
    SnapshotNotFound(String),

    #[error("Invalid configuration: {0}")]
    InvalidConfig(String),

    #[error("Operation cancelled by user")]
    Cancelled,

    #[error("Integrity verification failed: {0}")]
    IntegrityFailed(String),

    #[error("Repository locked or corrupted: {0}")]
    RepositoryError(String),
}

pub type Result<T> = std::result::Result<T, HavenError>;
