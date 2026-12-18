//! Core domain error type.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("TOML parse error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("router error: {0}")]
    Router(#[from] hive_router::RouterError),
    #[error("provider error: {0}")]
    Provider(#[from] hive_providers::ProviderError),
    #[error("classifier error: {0}")]
    Classifier(#[from] hive_classifier::ClassifierError),
    #[error("security error: {0}")]
    Security(#[from] hive_security::SecurityError),
    #[error("repo index error: {0}")]
    RepoIndex(#[from] hive_repo_index::RepoIndexError),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("invalid configuration: {0}")]
    Config(String),
    #[error("verification failed: {0}")]
    Verification(String),
    #[error("git error: {0}")]
    Git(String),
    #[error("provider fallback exhausted: {0}")]
    FallbackExhausted(String),
    #[error("task cancelled: {0}")]
    Cancelled(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("audit chain invalid: {0}")]
    Audit(String),
}
