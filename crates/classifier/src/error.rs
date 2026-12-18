/// Errors produced by the classifier crate.
#[derive(Debug, thiserror::Error)]
pub enum ClassifierError {
    /// The local LLM returned something that is not a valid classification.
    #[error("invalid LLM response: {0}")]
    InvalidResponse(String),

    /// The LLM backend could not be reached or failed.
    #[error("LLM backend error: {0}")]
    Backend(String),

    /// Filesystem error while loading the eval set.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Malformed eval-set JSON.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}
