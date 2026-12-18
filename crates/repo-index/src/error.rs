//! Error type shared by the repository-index modules.

use thiserror::Error;

/// Errors produced while loading instructions, parsing or resolving mentions,
/// building a repository map, or reading project memory.
#[derive(Debug, Error)]
pub enum RepoIndexError {
    /// A filesystem operation failed.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// A persisted JSON document is malformed.
    #[error("invalid JSON in {path}: {message}")]
    Json {
        /// File that failed to parse.
        path: String,
        /// Parser message.
        message: String,
    },

    /// A mention is syntactically invalid or points somewhere unsafe.
    #[error("invalid mention {mention}: {reason}")]
    InvalidMention {
        /// Mention as written, for example `@../secret`.
        mention: String,
        /// Why the mention was rejected.
        reason: String,
    },

    /// A mention was valid but the resolver could not satisfy it.
    #[error("unresolved mention {mention}: {reason}")]
    UnresolvedMention {
        /// Mention as written.
        mention: String,
        /// Resolver failure.
        reason: String,
    },

    /// A relative path is absolute, escaped the root, or contains NUL.
    #[error("invalid path {path}: {reason}")]
    InvalidPath {
        /// Rejected path.
        path: String,
        /// Why it was rejected.
        reason: String,
    },

    /// A URL is not an absolute `http`/`https` URL.
    #[error("invalid URL {url}: {reason}")]
    InvalidUrl {
        /// Rejected URL.
        url: String,
        /// Why it was rejected.
        reason: String,
    },

    /// An external command failed.
    #[error("command failed: {command}: {message}")]
    Command {
        /// Command line that failed.
        command: String,
        /// Captured stderr or spawn error.
        message: String,
    },

    /// An HTTP request failed.
    #[error("http request failed for {url}: {message}")]
    Http {
        /// Requested URL.
        url: String,
        /// Transport or status error.
        message: String,
    },

    /// The operation is not supported by this resolver or backend.
    #[error("unsupported: {0}")]
    Unsupported(String),

    /// A memory fact id does not exist.
    #[error("memory fact not found: {0}")]
    FactNotFound(String),
}
