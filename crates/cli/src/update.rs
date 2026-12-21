//! Retain the CLI and desktop response schema without any remote updater.
use serde::{Deserialize, Serialize};

pub const DISABLED: &str = "Self-updates are disabled in this fork.";

/// Result of checking the latest GitHub release against the running version.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheck {
    pub current: String,
    pub latest: Option<String>,
    pub update_available: bool,
    pub release_url: Option<String>,
    pub release_name: Option<String>,
    pub published_at: Option<String>,
    pub notes: Option<String>,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub checksum_url: Option<String>,
    pub checked_at: String,
    pub error: Option<String>,
}

/// Result of attempting to install the latest release over the running binary.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    pub updated: bool,
    pub current: String,
    pub latest: Option<String>,
    pub installed_path: Option<String>,
    pub restart_required: bool,
    pub message: String,
    pub error: Option<String>,
}

/// Version of the running `hive` binary.
pub fn current_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

pub fn check_update() -> UpdateCheck {
    UpdateCheck {
        current: current_version(),
        latest: None,
        update_available: false,
        release_url: None,
        release_name: None,
        published_at: None,
        notes: None,
        asset_name: None,
        asset_url: None,
        checksum_url: None,
        checked_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        error: Some(DISABLED.into()),
    }
}

pub fn install_update() -> InstallResult {
    InstallResult {
        updated: false,
        current: current_version(),
        latest: None,
        installed_path: None,
        restart_required: false,
        message: DISABLED.into(),
        error: Some(DISABLED.into()),
    }
}
