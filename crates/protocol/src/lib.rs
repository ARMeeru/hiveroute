//! Versioned UI <-> core protocol types.
//!
//! This crate is the single source of truth for the wire contract. JSON Schema and
//! TypeScript bindings are generated from the Rust types by [`schema`] and checked in CI.

pub mod schema;
pub use schema::{protocol_schema_json, typescript_bindings};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// Bumped on any breaking wire change.
pub const PROTOCOL_VERSION: u32 = 1;

/// Version of the protocol crate / server.
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Swarm,
    RouterExplain,
    Attachments,
    Replay,
    Stats,
    Queue,
    Mcp,
    Hooks,
    Terminal,
    Tui,
}

impl Capability {
    pub const fn all() -> &'static [Capability] {
        &[
            Capability::Swarm,
            Capability::RouterExplain,
            Capability::Attachments,
            Capability::Replay,
            Capability::Stats,
            Capability::Queue,
            Capability::Mcp,
            Capability::Hooks,
            Capability::Terminal,
            Capability::Tui,
        ]
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Capability::Swarm => "swarm",
            Capability::RouterExplain => "router_explain",
            Capability::Attachments => "attachments",
            Capability::Replay => "replay",
            Capability::Stats => "stats",
            Capability::Queue => "queue",
            Capability::Mcp => "mcp",
            Capability::Hooks => "hooks",
            Capability::Terminal => "terminal",
            Capability::Tui => "tui",
        }
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Capability {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "swarm" => Ok(Capability::Swarm),
            "router_explain" => Ok(Capability::RouterExplain),
            "attachments" => Ok(Capability::Attachments),
            "replay" => Ok(Capability::Replay),
            "stats" => Ok(Capability::Stats),
            "queue" => Ok(Capability::Queue),
            "mcp" => Ok(Capability::Mcp),
            "hooks" => Ok(Capability::Hooks),
            "terminal" => Ok(Capability::Terminal),
            "tui" => Ok(Capability::Tui),
            other => Err(format!("unknown capability: {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClientHello {
    pub protocol_version: u32,
    pub client_name: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerHello {
    pub protocol_version: u32,
    pub server_version: String,
    pub compatible: bool,
    pub capabilities: Vec<Capability>,
    pub accepted_capabilities: Vec<Capability>,
    pub degraded: bool,
    pub message: String,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("invalid client hello: {0}")]
    InvalidHello(String),
}

/// Evaluate a client hello. A protocol version mismatch is not a crash: the server replies with
/// `compatible = false`, a clear explanation and no accepted capabilities.
pub fn negotiate(hello: &ClientHello) -> Result<ServerHello, ProtocolError> {
    if hello.client_name.trim().is_empty() {
        return Err(ProtocolError::InvalidHello(
            "client_name must not be empty".into(),
        ));
    }
    let capabilities = Capability::all().to_vec();
    if hello.protocol_version != PROTOCOL_VERSION {
        return Ok(ServerHello {
            protocol_version: PROTOCOL_VERSION,
            server_version: SERVER_VERSION.into(),
            compatible: false,
            capabilities,
            accepted_capabilities: Vec::new(),
            degraded: true,
            message: format!(
                "Unsupported protocol version {}; this server speaks version {}. Update the client or server.",
                hello.protocol_version, PROTOCOL_VERSION
            ),
        });
    }
    let mut accepted = Vec::new();
    for raw in &hello.capabilities {
        if let Ok(cap) = raw.parse::<Capability>() {
            if !accepted.contains(&cap) {
                accepted.push(cap);
            }
        }
    }
    Ok(ServerHello {
        protocol_version: PROTOCOL_VERSION,
        server_version: SERVER_VERSION.into(),
        compatible: true,
        capabilities,
        accepted_capabilities: accepted,
        degraded: false,
        message: "ok".into(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RoutingMode {
    Cost,
    Balanced,
    Quality,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Micro,
    Low,
    Medium,
    High,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentRef {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub sha256: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Allow,
    Deny,
    AllowForSession,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalScope {
    pub command_pattern: Option<String>,
    pub duration_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ClientMessage {
    SubmitTask {
        request_id: String,
        project_id: Option<String>,
        goal: String,
        mode: Option<RoutingMode>,
        provider: Option<String>,
        model: Option<String>,
        effort: Option<Effort>,
        #[serde(default)]
        attachments: Vec<AttachmentRef>,
        #[serde(default)]
        urgent: bool,
    },
    CancelTask {
        request_id: String,
        task_id: String,
    },
    ApprovalDecision {
        request_id: String,
        approval_id: String,
        decision: ApprovalDecision,
        scope: Option<ApprovalScope>,
    },
    PlanRequest {
        request_id: String,
        project_id: Option<String>,
        goal: String,
        mode: Option<RoutingMode>,
    },
    ListStats {
        request_id: String,
    },
    Ping {
        request_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentRunStatus {
    Queued,
    Running,
    WaitingApproval,
    Verifying,
    Done,
    Failed,
    Cancelled,
    Paused,
    Deferred,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TurnStatus {
    Completed,
    Failed,
    Cancelled,
    LimitExhausted,
    RateLimited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    CommandExecution,
    FileChange,
    Permissions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Read,
    Write,
    Network,
    OutsideProject,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LimitWindowDto {
    pub duration_mins: u32,
    pub used_pct: f64,
    pub remaining_pct: f64,
    pub resets_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AlternativeDto {
    pub provider: String,
    pub model: String,
    pub tier: Tier,
    pub effort: Effort,
    pub score: f64,
    pub est_cost_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RouterDecisionDto {
    pub turn_id: String,
    pub task_id: String,
    pub provider: String,
    pub model: String,
    pub effort: Effort,
    pub tier: Tier,
    pub reason: String,
    pub confidence: f64,
    pub est_low_pct: f64,
    pub est_expected_pct: f64,
    pub est_high_pct: f64,
    pub alternatives: Vec<AlternativeDto>,
    /// Structured rules/weights/thresholds trace; shape is versioned with trace_version.
    pub trace: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwarmTaskDto {
    pub id: String,
    pub title: String,
    pub role: String,
    pub deps: Vec<String>,
    pub status: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub claimed_files: Vec<String>,
    pub progress: f64,
    pub est_cost_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ServerEvent {
    Hello {
        hello: ServerHello,
    },
    Ack {
        request_id: String,
        accepted: bool,
        message: String,
    },
    AgentStatus {
        task_id: String,
        thread_id: Option<String>,
        role: String,
        status: AgentRunStatus,
        provider: Option<String>,
        model: Option<String>,
        effort: Option<Effort>,
        progress: f64,
        current_action: Option<String>,
        tokens: u64,
        est_cost_pct: f64,
        elapsed_ms: u64,
    },
    TurnStarted {
        thread_id: String,
        turn_id: String,
        task_id: String,
        provider: String,
        model: String,
        effort: Effort,
        tier: Tier,
    },
    TurnDelta {
        thread_id: String,
        turn_id: String,
        text: String,
    },
    TurnCompleted {
        thread_id: String,
        turn_id: String,
        status: TurnStatus,
        summary: Option<String>,
        tokens: u64,
        cost_pct: f64,
        duration_ms: u64,
    },
    ApprovalRequested {
        approval_id: String,
        task_id: String,
        kind: ApprovalKind,
        risk: RiskLevel,
        summary: String,
        details: String,
        diff: Option<String>,
        can_allow_for_session: bool,
        expires_in_secs: Option<u64>,
    },
    LimitUpdate {
        limits: Vec<LimitWindowDto>,
    },
    RouterDecision {
        decision: RouterDecisionDto,
    },
    SwarmPlan {
        run_id: String,
        tasks: Vec<SwarmTaskDto>,
        critical_path: Vec<String>,
        est_cost_low_pct: f64,
        est_cost_high_pct: f64,
    },
    Error {
        code: String,
        message: String,
        recoverable: bool,
    },
    Pong {
        request_id: String,
    },
}
