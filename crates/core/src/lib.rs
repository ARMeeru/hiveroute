//! HiveRoute core: persistence, routing glue, verification, swarm orchestration and providers.
//!
//! Pure policy lives in `hive-router`, `hive-classifier` and `hive-security`. This crate owns all
//! I/O, SQLite persistence, process/session coordination and the loopback protocol server.

pub mod attachments;
pub mod config;
pub mod credentials;
pub mod db;
pub mod error;
pub mod health;
pub mod hooks;
pub mod loopback;
pub mod mcp;
pub mod models;
pub mod queue;
pub mod registry;
pub mod replay;
pub mod routing;
pub mod run;
pub mod snapshot;
pub mod stats;
pub mod store;
pub mod swarm;
pub mod verify;

pub use attachments::{attach_image_file, attachment_input_from_artifact, StoredAttachment};
pub use config::AppConfig;
pub use error::CoreError;
pub use models::*;
pub use registry::ProviderRegistry;
pub use run::{
    run_task, run_task_with_observer, AllowAllApprovals, ApprovalHandler, ApprovalPrompt,
    DenyAllApprovals, NoopObserver, PolicyOnlyApprovals, RunEvent, RunObserver, RunOptions,
    RunReport,
};
pub use store::Store;

use chrono::{SecondsFormat, Utc};

/// UTC RFC 3339 timestamp with millisecond precision.
pub fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Short unique id with a readable prefix.
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", uuid::Uuid::new_v4().simple())
}
