//! Provider abstraction and concrete provider implementations for HiveRoute.
//!
//! Model ids and effort values are runtime data: nothing in this crate hard-codes model names.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;
use thiserror::Error;

pub mod acp;
pub mod anthropic;
pub mod antigravity;
pub mod cli_agents;
pub mod codex;
pub mod discovery;
pub mod fake;
pub mod openai_compat;
pub mod process;

pub use acp::{AcpProvider, AcpProviderConfig};
pub use anthropic::{AnthropicConfig, AnthropicProvider};
pub use antigravity::{AntigravityConfig, AntigravityProvider};
pub use cli_agents::{ClaudeCodeProvider, CliAgentConfig, OpenCodeProvider};
pub use codex::{CodexProvider, CodexProviderConfig};
pub use discovery::{detect_codex, detect_command, WslDetection};
pub use fake::{FakeBehavior, FakeProvider, FakeScript};
pub use openai_compat::{
    detect_cli_executable, discover_local_endpoint, probe_local_endpoints, OpenAiCompatConfig,
    OpenAiCompatProvider,
};

/// Kinds of providers supported by the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Codex,
    OpenCode,
    ClaudeCode,
    Anthropic,
    Antigravity,
    Acp,
    OpenAiCompat,
    Local,
    Fake,
}

impl ProviderKind {
    pub const fn as_str(&self) -> &'static str {
        match self {
            ProviderKind::Codex => "codex",
            ProviderKind::OpenCode => "opencode",
            ProviderKind::ClaudeCode => "claude-code",
            ProviderKind::Anthropic => "anthropic",
            ProviderKind::Antigravity => "antigravity",
            ProviderKind::Acp => "acp",
            ProviderKind::OpenAiCompat => "openai-compatible",
            ProviderKind::Local => "local",
            ProviderKind::Fake => "fake",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Detection {
    pub installed: bool,
    pub path: Option<PathBuf>,
    pub version: Option<String>,
    pub channel: Option<String>,
    pub notes: Vec<String>,
    pub wsl: Vec<WslDetection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthState {
    LoggedIn {
        account_type: String,
        plan: Option<String>,
    },
    NotLoggedIn,
    Unknown(String),
}

impl AuthState {
    pub fn is_logged_in(&self) -> bool {
        matches!(self, AuthState::LoggedIn { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCapabilities {
    pub streaming: bool,
    pub tools: bool,
    pub vision: bool,
    pub approvals: bool,
    pub local: bool,
    pub subscription: bool,
    pub paid_api: bool,
    pub max_context: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostClass {
    Free,
    Subscription,
    Metered,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    pub display_name: String,
    pub provider: String,
    pub default_effort: String,
    pub supported_efforts: Vec<String>,
    pub context_window: u64,
    pub supports_tools: bool,
    pub supports_vision: bool,
    pub input_modalities: Vec<String>,
    pub is_default: bool,
    pub hidden: bool,
    pub cost_class: CostClass,
    /// Capability hint derived from runtime metadata (never from model names): 2..=4.
    pub strength_hint: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SandboxMode {
    ReadOnly,
    WorkspaceWrite,
    FullAccess,
}

impl SandboxMode {
    pub const fn as_str(&self) -> &'static str {
        match self {
            SandboxMode::ReadOnly => "read-only",
            SandboxMode::WorkspaceWrite => "workspace-write",
            SandboxMode::FullAccess => "danger-full-access",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalPolicy {
    OnRequest,
    Untrusted,
    Never,
}

impl ApprovalPolicy {
    pub const fn as_str(&self) -> &'static str {
        match self {
            ApprovalPolicy::OnRequest => "on-request",
            ApprovalPolicy::Untrusted => "untrusted",
            ApprovalPolicy::Never => "never",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRequest {
    pub cwd: PathBuf,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub sandbox: SandboxMode,
    pub approval_policy: ApprovalPolicy,
    pub instructions: Option<String>,
    pub resume_thread_id: Option<String>,
}

impl SessionRequest {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            model: None,
            effort: None,
            sandbox: SandboxMode::WorkspaceWrite,
            approval_policy: ApprovalPolicy::OnRequest,
            instructions: None,
            resume_thread_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionHandle {
    pub id: String,
    pub provider: String,
    pub thread_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub cwd: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentInput {
    pub local_path: PathBuf,
    pub mime_type: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnRequest {
    pub session: String,
    pub prompt: String,
    /// Explicit model for this turn. Always sent to the provider (never rely on sticky state).
    pub model: String,
    /// Explicit effort for this turn. Always sent to the provider.
    pub effort: String,
    pub cwd: Option<PathBuf>,
    #[serde(default)]
    pub attachments: Vec<AttachmentInput>,
    pub sandbox: Option<SandboxMode>,
    pub approval_policy: Option<ApprovalPolicy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnHandle {
    pub id: String,
    pub session: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    CommandExecution,
    FileChange,
    Permissions,
}

impl ApprovalKind {
    pub const fn as_str(&self) -> &'static str {
        match self {
            ApprovalKind::CommandExecution => "command_execution",
            ApprovalKind::FileChange => "file_change",
            ApprovalKind::Permissions => "permissions",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Allow,
    Deny,
    AllowForSession,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub id: String,
    pub kind: ApprovalKind,
    pub summary: String,
    pub details: String,
    pub command: Option<String>,
    pub cwd: Option<PathBuf>,
    pub diff: Option<String>,
    pub raw_params: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderTurnStatus {
    Completed,
    Failed,
    Cancelled,
    LimitExhausted,
    RateLimited,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitWindowInfo {
    /// Window length in minutes as reported by the provider (e.g. 300 or 10080), if known.
    pub window_mins: Option<u32>,
    pub used_pct: f64,
    pub remaining_pct: f64,
    /// Unix timestamp in seconds, if reported.
    pub resets_at_unix: Option<i64>,
    /// Informational only; routing classifies windows by `window_mins`, never by slot.
    pub slot: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UsageSnapshot {
    /// True when the provider answered the limits query (even if it returned no windows).
    pub available: bool,
    pub limits: Vec<RateLimitWindowInfo>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProviderEvent {
    TurnStarted {
        turn_id: String,
    },
    TextDelta {
        turn_id: String,
        text: String,
    },
    ApprovalRequested(ApprovalRequest),
    LimitsUpdated(UsageSnapshot),
    TurnCompleted {
        turn_id: String,
        status: ProviderTurnStatus,
        error: Option<String>,
        summary: Option<String>,
    },
    Warning(String),
}

/// Result of `stream_events`: events plus whether the turn reached a terminal event.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EventBatch {
    pub events: Vec<ProviderEvent>,
    pub terminal: bool,
}

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("provider not installed: {0}")]
    NotInstalled(String),
    #[error("provider is not authenticated: {0}")]
    NotAuthenticated(String),
    #[error("failed to start provider process: {0}")]
    Spawn(String),
    #[error("provider process exited unexpectedly: {0}")]
    ProcessExited(String),
    #[error("provider I/O error: {0}")]
    Io(String),
    #[error("provider RPC error {code}: {message}")]
    Rpc { code: i64, message: String },
    #[error("provider rate limited the request: {0}")]
    RateLimited(String),
    #[error("provider limit exhausted: {0}")]
    LimitExhausted(String),
    #[error("provider overloaded; retry later: {0}")]
    Overloaded(String),
    #[error("provider request timed out after {0:?}")]
    Timeout(Duration),
    #[error("approval request {0} is still pending; respond before reading more events")]
    ApprovalPending(String),
    #[error("unknown approval request: {0}")]
    UnknownApproval(String),
    #[error("unsupported operation: {0}")]
    Unsupported(String),
    #[error("protocol error: {0}")]
    Protocol(String),
}

/// Provider contract. Implementations manage their own process/session lifecycle.
///
/// `stream_events` returns a batch and stops at approval requests so the caller can resolve the
/// approval via `respond_approval` and call `stream_events` again. Once a turn has completed,
/// later `stream_events` calls for that turn return an empty batch.
pub trait Provider: Send {
    fn id(&self) -> &str;
    fn kind(&self) -> ProviderKind;
    fn detect(&self) -> Detection;
    fn auth_state(&mut self) -> AuthState;
    fn capabilities(&self) -> ProviderCapabilities;
    fn list_models(&mut self) -> Result<Vec<ModelInfo>, ProviderError>;
    fn start_session(&mut self, req: &SessionRequest) -> Result<SessionHandle, ProviderError>;
    fn send_turn(
        &mut self,
        session: &SessionHandle,
        req: &TurnRequest,
    ) -> Result<TurnHandle, ProviderError>;
    fn stream_events(
        &mut self,
        turn: &TurnHandle,
        timeout: Duration,
    ) -> Result<Vec<ProviderEvent>, ProviderError>;
    fn respond_approval(
        &mut self,
        request_id: &str,
        decision: ApprovalDecision,
    ) -> Result<(), ProviderError>;
    fn usage(&mut self) -> Result<UsageSnapshot, ProviderError>;
    fn abort(&mut self, turn: &TurnHandle) -> Result<(), ProviderError>;
}

/// Collect events until the turn terminates or an approval stops the stream.
/// Helper for callers/tests; returns the terminal status when completed.
pub fn drain_turn<F>(
    provider: &mut dyn Provider,
    turn: &TurnHandle,
    timeout: Duration,
    mut on_event: F,
) -> Result<Vec<ProviderEvent>, ProviderError>
where
    F: FnMut(&ProviderEvent),
{
    let mut all = Vec::new();
    loop {
        let events = provider.stream_events(turn, timeout)?;
        if events.is_empty() {
            break;
        }
        let mut done = false;
        for ev in events {
            on_event(&ev);
            if matches!(ev, ProviderEvent::TurnCompleted { .. }) {
                done = true;
            }
            all.push(ev);
        }
        if done {
            break;
        }
    }
    Ok(all)
}
