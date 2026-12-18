//! Codex provider backed by the official `codex app-server` over stdio JSONL JSON-RPC.
//!
//! Protocol facts are documented in `docs/research/codex-app-server.md`; schemas live under
//! `fixtures/schemas/<version>/`. Key rules enforced here:
//! - every `turn/start` carries explicit `model` and `effort` (App Server overrides are sticky);
//! - rate-limit windows are returned as reported and classified by `windowDurationMins`, never
//!   by `primary`/`secondary` order;
//! - approval server requests stop the stream and require an explicit response;
//! - malformed lines are ignored with a warning; duplicate/late events are tolerated;
//! - unknown methods degrade instead of crashing the client.

use crate::discovery;
use crate::process::{Incoming, ProcessIo};
use crate::{
    ApprovalDecision, ApprovalKind, ApprovalPolicy, ApprovalRequest, AuthState, CostClass,
    Detection, ModelInfo, Provider, ProviderCapabilities, ProviderError, ProviderEvent,
    ProviderKind, ProviderTurnStatus, RateLimitWindowInfo, SandboxMode, SessionHandle,
    SessionRequest, TurnHandle, TurnRequest, UsageSnapshot,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

const FAKE_NOTE: &str = "Codex App Server adapter";

#[derive(Debug, Clone)]
pub struct CodexProviderConfig {
    pub command: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: HashMap<String, String>,
    pub request_timeout: Duration,
    pub default_context_window: u64,
    /// Hide the console window on Windows when spawning the provider.
    pub no_window: bool,
}

impl Default for CodexProviderConfig {
    fn default() -> Self {
        Self::real()
    }
}

impl CodexProviderConfig {
    pub fn real() -> Self {
        let command = std::env::var_os("HIVE_CODEX_BIN")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("codex"));
        Self {
            command,
            args: vec!["app-server".into()],
            cwd: None,
            env: HashMap::new(),
            request_timeout: Duration::from_secs(30),
            default_context_window: 128_000,
            no_window: true,
        }
    }

    pub fn with_args(mut self, args: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.args = args.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    pub fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }
}

struct PendingApproval {
    raw_id: Value,
    kind: ApprovalKind,
    params: Value,
}

struct ActiveTurn {
    turn_id: String,
    thread_id: String,
}

pub struct CodexProvider {
    config: CodexProviderConfig,
    detection: Detection,
    io: Option<ProcessIo>,
    next_id: i64,
    initialized: bool,
    sessions: HashMap<String, SessionHandle>,
    pending_incoming: VecDeque<Value>,
    pending_events: VecDeque<ProviderEvent>,
    pending_approvals: HashMap<String, PendingApproval>,
    awaiting_approval: Option<String>,
    completed_turns: HashSet<String>,
    items_with_deltas: HashSet<String>,
    active_turn: Option<ActiveTurn>,
    pending_turn_error: Option<String>,
    cached_limits: Option<UsageSnapshot>,
}

impl CodexProvider {
    pub fn new(config: CodexProviderConfig) -> Self {
        let detection = if config.command == std::path::Path::new("codex") {
            discovery::detect_codex()
        } else {
            let mut d = discovery::detect_command(&config.command);
            if d.installed && !d.notes.iter().any(|n| n.contains("custom")) {
                d.notes.push(FAKE_NOTE.into());
            }
            d.wsl.clear();
            d
        };
        Self {
            config,
            detection,
            io: None,
            next_id: 0,
            initialized: false,
            sessions: HashMap::new(),
            pending_incoming: VecDeque::new(),
            pending_events: VecDeque::new(),
            pending_approvals: HashMap::new(),
            awaiting_approval: None,
            completed_turns: HashSet::new(),
            items_with_deltas: HashSet::new(),
            active_turn: None,
            pending_turn_error: None,
            cached_limits: None,
        }
    }

    /// Pid of the running child, if any (useful for diagnostics and process-tree tests).
    pub fn child_pid(&self) -> Option<u32> {
        self.io.as_ref().map(|io| io.child.id())
    }

    fn build_command(&self) -> Command {
        let mut cmd = Command::new(&self.config.command);
        cmd.args(&self.config.args);
        if let Some(cwd) = &self.config.cwd {
            cmd.current_dir(cwd);
        }
        for (k, v) in &self.config.env {
            cmd.env(k, v);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            if self.config.no_window {
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
        }
        cmd
    }

    fn ensure_process(&mut self) -> Result<(), ProviderError> {
        if let Some(io) = &mut self.io {
            match io.child.try_wait() {
                Ok(Some(status)) => {
                    let tail = io.stderr_summary();
                    self.io = None;
                    self.initialized = false;
                    self.sessions.clear();
                    self.pending_incoming.clear();
                    self.pending_approvals.clear();
                    self.awaiting_approval = None;
                    self.active_turn = None;
                    if status.success() {
                        return Err(ProviderError::ProcessExited(format!(
                            "provider process exited; stderr: {tail}"
                        )));
                    }
                    return Err(ProviderError::ProcessExited(format!(
                        "provider process previously exited with {status}; stderr: {tail}"
                    )));
                }
                Ok(None) => {
                    if self.initialized {
                        return Ok(());
                    }
                }
                Err(e) => {
                    return Err(ProviderError::Io(format!(
                        "failed to poll provider process: {e}"
                    )));
                }
            }
        }
        if self.io.is_none() {
            let cmd = self.build_command();
            let io = ProcessIo::spawn(cmd)?;
            self.io = Some(io);
            self.initialized = false;
            self.next_id = 0;
            self.pending_incoming.clear();
            self.pending_approvals.clear();
            self.pending_events.clear();
            self.awaiting_approval = None;
            self.active_turn = None;
            self.pending_turn_error = None;
            self.sessions.clear();
        }
        if !self.initialized {
            self.handshake()?;
        }
        Ok(())
    }

    fn handshake(&mut self) -> Result<(), ProviderError> {
        let params = json!({
            "clientInfo": {
                "name": "HiveRoute",
                "title": "HiveRoute",
                "version": env!("CARGO_PKG_VERSION")
            },
            "capabilities": null
        });
        let timeout = self.config.request_timeout;
        let _ = self.request_raw("initialize", params, timeout)?;
        self.write_message(&json!({"method": "initialized"}))?;
        self.initialized = true;
        Ok(())
    }

    fn write_message(&mut self, value: &Value) -> Result<(), ProviderError> {
        let io = self
            .io
            .as_mut()
            .ok_or_else(|| ProviderError::ProcessExited("provider is not running".into()))?;
        io.write_json(value)
    }

    fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, ProviderError> {
        self.ensure_process()?;
        self.request_raw(method, params, timeout)
    }

    fn request_raw(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, ProviderError> {
        let id = self.next_id;
        self.next_id += 1;
        let request = json!({"id": id, "method": method, "params": params});
        self.write_message(&request)?;
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ProviderError::Timeout(timeout));
            }
            let incoming = {
                let Some(io) = self.io.as_ref() else {
                    return Err(ProviderError::ProcessExited(
                        "provider is not running".into(),
                    ));
                };
                match io.rx.recv_timeout(remaining) {
                    Ok(v) => Some(v),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err(ProviderError::ProcessExited(
                            "provider output channel closed".into(),
                        ));
                    }
                }
            };
            let Some(incoming) = incoming else {
                return Err(ProviderError::Timeout(timeout));
            };
            match incoming {
                Incoming::Message(v) => {
                    if v.get("method").is_some() {
                        // Notifications or server-initiated requests can interleave with the
                        // response. Queue them for stream_events.
                        self.pending_incoming.push_back(v);
                        continue;
                    }
                    let Some(resp_id) = v.get("id") else { continue };
                    // Match our request id (nums or strings).
                    if resp_id != &json!(id) {
                        continue;
                    }
                    if let Some(err) = v.get("error") {
                        let code = err.get("code").and_then(Value::as_i64).unwrap_or(-32603);
                        let message = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown provider error")
                            .to_string();
                        return Err(map_rpc_error(code, message));
                    }
                    return Ok(v.get("result").cloned().unwrap_or(Value::Null));
                }
                Incoming::Malformed(raw) => {
                    self.pending_events
                        .push_back(ProviderEvent::Warning(format!("ignored {raw}")));
                }
                Incoming::Closed(reason) => {
                    let tail = self
                        .io
                        .as_ref()
                        .map(|io| io.stderr_summary())
                        .unwrap_or_else(|| "no stderr output".into());
                    self.io = None;
                    self.initialized = false;
                    return Err(ProviderError::ProcessExited(format!(
                        "{reason}; stderr: {tail}"
                    )));
                }
            }
        }
    }

    fn thread_id_for_session(&self, session: &SessionHandle) -> Result<String, ProviderError> {
        if let Some(th) = self.sessions.get(&session.id) {
            return Ok(th.thread_id.clone().unwrap_or_else(|| th.id.clone()));
        }
        if let Some(th) = &session.thread_id {
            return Ok(th.clone());
        }
        Err(ProviderError::Protocol(format!(
            "unknown session {}",
            session.id
        )))
    }

    fn handle_stream_message(
        &mut self,
        v: Value,
        current_turn: &str,
    ) -> Result<(Vec<ProviderEvent>, bool, bool), ProviderError> {
        // Returns (events, terminal, stop_for_approval)
        if let Some(method) = v.get("method").and_then(Value::as_str).map(str::to_string) {
            if let Some(id) = v.get("id").cloned() {
                let params = v.get("params").cloned().unwrap_or(Value::Null);
                return self.handle_server_request(id, &method, params);
            }
            let params = v.get("params").cloned().unwrap_or(Value::Null);
            return Ok(self.handle_notification(&method, params, current_turn));
        }
        Ok((Vec::new(), false, false))
    }

    fn handle_server_request(
        &mut self,
        raw_id: Value,
        method: &str,
        params: Value,
    ) -> Result<(Vec<ProviderEvent>, bool, bool), ProviderError> {
        let key = request_id_key(&raw_id);
        let (kind, summary) = match method {
            "item/commandExecution/requestApproval" => {
                let summary = params
                    .get("command")
                    .and_then(Value::as_str)
                    .map(|c| format!("Run command: {c}"))
                    .unwrap_or_else(|| "Command execution approval request".into());
                (ApprovalKind::CommandExecution, summary)
            }
            "item/fileChange/requestApproval" => {
                let summary = params
                    .get("reason")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("File change: {s}"))
                    .unwrap_or_else(|| "File change approval request".into());
                (ApprovalKind::FileChange, summary)
            }
            "item/permissions/requestApproval" => {
                let summary = params
                    .get("reason")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("Permissions: {s}"))
                    .unwrap_or_else(|| "Additional permissions request".into());
                (ApprovalKind::Permissions, summary)
            }
            other => {
                // Never leave an unknown server request hanging.
                let _ = self.write_message(&json!({
                    "id": raw_id,
                    "error": {"code": -32601, "message": format!("Unsupported server request: {other}")}
                }));
                return Ok((
                    vec![ProviderEvent::Warning(format!(
                        "unsupported server request `{other}` was declined"
                    ))],
                    false,
                    false,
                ));
            }
        };
        let details = serde_json::to_string_pretty(&params).unwrap_or_else(|_| params.to_string());
        let req = ApprovalRequest {
            id: key.clone(),
            kind,
            summary,
            details,
            command: params
                .get("command")
                .and_then(Value::as_str)
                .map(str::to_string),
            cwd: params.get("cwd").and_then(Value::as_str).map(PathBuf::from),
            diff: params
                .get("diff")
                .and_then(Value::as_str)
                .map(str::to_string),
            raw_params: params.clone(),
        };
        self.pending_approvals.insert(
            key.clone(),
            PendingApproval {
                raw_id,
                kind,
                params,
            },
        );
        self.awaiting_approval = Some(key);
        Ok((vec![ProviderEvent::ApprovalRequested(req)], false, true))
    }

    fn handle_notification(
        &mut self,
        method: &str,
        params: Value,
        current_turn: &str,
    ) -> (Vec<ProviderEvent>, bool, bool) {
        match method {
            "turn/started" => {
                let turn_id = params
                    .pointer("/turn/id")
                    .and_then(Value::as_str)
                    .unwrap_or(current_turn)
                    .to_string();
                if turn_id == current_turn {
                    (vec![ProviderEvent::TurnStarted { turn_id }], false, false)
                } else {
                    (Vec::new(), false, false)
                }
            }
            "item/agentMessage/delta" => {
                let turn_id = params
                    .get("turnId")
                    .and_then(Value::as_str)
                    .unwrap_or(current_turn);
                if turn_id != current_turn {
                    return (Vec::new(), false, false);
                }
                if let Some(item_id) = params.get("itemId").and_then(Value::as_str) {
                    self.items_with_deltas.insert(item_id.to_string());
                }
                let text = params
                    .get("delta")
                    .or_else(|| params.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if text.is_empty() {
                    (Vec::new(), false, false)
                } else {
                    (
                        vec![ProviderEvent::TextDelta {
                            turn_id: turn_id.to_string(),
                            text,
                        }],
                        false,
                        false,
                    )
                }
            }
            "item/completed" => {
                let turn_id = params
                    .get("turnId")
                    .and_then(Value::as_str)
                    .unwrap_or(current_turn);
                if turn_id != current_turn {
                    return (Vec::new(), false, false);
                }
                let item = params.get("item").cloned().unwrap_or(Value::Null);
                if item.get("type").and_then(Value::as_str) == Some("agentMessage") {
                    let item_id = item.get("id").and_then(Value::as_str).unwrap_or("");
                    if self.items_with_deltas.contains(item_id) {
                        return (Vec::new(), false, false);
                    }
                    if let Some(text) = item.get("text").and_then(Value::as_str) {
                        if !text.is_empty() {
                            return (
                                vec![ProviderEvent::TextDelta {
                                    turn_id: turn_id.to_string(),
                                    text: text.to_string(),
                                }],
                                false,
                                false,
                            );
                        }
                    }
                }
                (Vec::new(), false, false)
            }
            "turn/completed" => {
                let turn = params.get("turn").cloned().unwrap_or(Value::Null);
                let turn_id = turn
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or(current_turn)
                    .to_string();
                if turn_id != current_turn {
                    return (Vec::new(), false, false);
                }
                if self.completed_turns.contains(&turn_id) {
                    return (Vec::new(), true, false);
                }
                self.completed_turns.insert(turn_id.clone());
                let raw_status = turn
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("failed");
                let turn_error = turn
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| self.pending_turn_error.take());
                let (status, error) = match raw_status {
                    "completed" => (ProviderTurnStatus::Completed, None),
                    "interrupted" | "cancelled" | "canceled" => {
                        (ProviderTurnStatus::Cancelled, turn_error)
                    }
                    "failed" => {
                        let msg = turn_error
                            .clone()
                            .unwrap_or_else(|| "turn failed without an error message".into());
                        let status = classify_turn_error(&msg);
                        (status, Some(msg))
                    }
                    other => (
                        ProviderTurnStatus::Failed,
                        Some(format!("unknown turn status: {other}")),
                    ),
                };
                (
                    vec![ProviderEvent::TurnCompleted {
                        turn_id,
                        status,
                        error,
                        summary: None,
                    }],
                    true,
                    false,
                )
            }
            "error" => {
                let message = params
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown provider error")
                    .to_string();
                let will_retry = params
                    .get("willRetry")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if will_retry {
                    (
                        vec![ProviderEvent::Warning(format!(
                            "provider error (will retry): {message}"
                        ))],
                        false,
                        false,
                    )
                } else {
                    self.pending_turn_error = Some(message);
                    (Vec::new(), false, false)
                }
            }
            "account/rateLimits/updated" => {
                if let Some(snapshot) = params.get("rateLimits") {
                    let limits = parse_snapshot_windows(snapshot);
                    let usage = UsageSnapshot {
                        available: true,
                        limits,
                        note: None,
                    };
                    self.cached_limits = Some(usage.clone());
                    (vec![ProviderEvent::LimitsUpdated(usage)], false, false)
                } else {
                    (Vec::new(), false, false)
                }
            }
            _ => (Vec::new(), false, false),
        }
    }
}

fn request_id_key(id: &Value) -> String {
    match id {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn map_rpc_error(code: i64, message: String) -> ProviderError {
    let lower = message.to_lowercase();
    if lower.contains("429") || lower.contains("rate limit") || lower.contains("too many requests")
    {
        ProviderError::RateLimited(message)
    } else if lower.contains("usage limit")
        || lower.contains("quota")
        || lower.contains("limit reached")
        || lower.contains("limit exhausted")
    {
        ProviderError::LimitExhausted(message)
    } else if code == -32001 || lower.contains("overloaded") {
        ProviderError::Overloaded(message)
    } else {
        ProviderError::Rpc { code, message }
    }
}

fn classify_turn_error(message: &str) -> ProviderTurnStatus {
    let lower = message.to_lowercase();
    if lower.contains("usage limit")
        || lower.contains("quota")
        || lower.contains("limit reached")
        || lower.contains("limit exhausted")
    {
        ProviderTurnStatus::LimitExhausted
    } else if lower.contains("429")
        || lower.contains("rate limit")
        || lower.contains("too many requests")
    {
        ProviderTurnStatus::RateLimited
    } else {
        ProviderTurnStatus::Failed
    }
}

fn parse_window(v: &Value, slot: &str) -> Option<RateLimitWindowInfo> {
    if v.is_null() {
        return None;
    }
    let used = v
        .get("usedPercent")
        .and_then(Value::as_f64)
        .filter(|u| u.is_finite())
        .unwrap_or(0.0);
    let window_mins = v
        .get("windowDurationMins")
        .and_then(Value::as_u64)
        .map(|m| m.min(u32::MAX as u64) as u32);
    let resets_at_unix = v.get("resetsAt").and_then(Value::as_i64);
    Some(RateLimitWindowInfo {
        window_mins,
        used_pct: used,
        remaining_pct: (100.0 - used).clamp(0.0, 100.0),
        resets_at_unix,
        slot: Some(slot.to_string()),
    })
}

fn parse_snapshot_windows(snapshot: &Value) -> Vec<RateLimitWindowInfo> {
    let mut limits = Vec::new();
    // Deliberately do NOT interpret primary/secondary positionally; preserve both as reported.
    if let Some(w) = snapshot
        .get("primary")
        .and_then(|v| parse_window(v, "primary"))
    {
        limits.push(w);
    }
    if let Some(w) = snapshot
        .get("secondary")
        .and_then(|v| parse_window(v, "secondary"))
    {
        limits.push(w);
    }
    limits
}

fn usage_from_response(result: &Value) -> UsageSnapshot {
    let snapshot = result
        .get("rateLimitsByLimitId")
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty())
        .and_then(|m| m.get("codex").or_else(|| m.values().next()))
        .or_else(|| result.get("rateLimits"));
    match snapshot {
        Some(snap) if !snap.is_null() => UsageSnapshot {
            available: true,
            limits: parse_snapshot_windows(snap),
            note: None,
        },
        _ => UsageSnapshot {
            available: true,
            limits: Vec::new(),
            note: None,
        },
    }
}

fn map_models(result: Value, provider_id: &str, default_context_window: u64) -> Vec<ModelInfo> {
    let Some(data) = result.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in data {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let hidden = item.get("hidden").and_then(Value::as_bool).unwrap_or(false);
        let mut efforts: Vec<String> = item
            .get("supportedReasoningEfforts")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| e.get("reasoningEffort").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if efforts.is_empty() {
            if let Some(default_effort) = item.get("defaultReasoningEffort").and_then(Value::as_str)
            {
                efforts.push(default_effort.to_string());
            }
        }
        let default_effort = item
            .get("defaultReasoningEffort")
            .and_then(Value::as_str)
            .or_else(|| efforts.first().map(String::as_str))
            .unwrap_or("medium")
            .to_string();
        let modalities: Vec<String> = item
            .get("inputModalities")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_else(|| vec!["text".into(), "image".into()]);
        let supports_vision = modalities.iter().any(|m| m == "image");
        let lower_efforts: Vec<String> = efforts.iter().map(|e| e.to_lowercase()).collect();
        let strength_hint = if lower_efforts
            .iter()
            .any(|e| matches!(e.as_str(), "high" | "xhigh" | "max"))
        {
            4
        } else if lower_efforts.iter().any(|e| e == "medium") {
            3
        } else {
            2
        };
        let context_window = item
            .get("contextWindow")
            .or_else(|| item.get("context_window"))
            .and_then(Value::as_u64)
            .unwrap_or(default_context_window);
        out.push(ModelInfo {
            id: id.to_string(),
            display_name: item
                .get("displayName")
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_string(),
            provider: provider_id.to_string(),
            default_effort,
            supported_efforts: efforts,
            context_window,
            supports_tools: true,
            supports_vision,
            input_modalities: modalities,
            is_default: item
                .get("isDefault")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            hidden,
            cost_class: CostClass::Subscription,
            strength_hint,
        });
    }
    out
}

fn sandbox_policy_json(mode: SandboxMode, cwd: &std::path::Path) -> Value {
    let cwd_str = cwd.to_string_lossy().to_string();
    match mode {
        SandboxMode::ReadOnly => json!({"type": "readOnly", "networkAccess": false}),
        SandboxMode::WorkspaceWrite => json!({
            "type": "workspaceWrite",
            "writableRoots": [cwd_str],
            "networkAccess": false,
            "excludeTmpdirEnvVar": false,
            "excludeSlashTmp": false
        }),
        SandboxMode::FullAccess => json!({"type": "dangerFullAccess"}),
    }
}

impl Provider for CodexProvider {
    fn id(&self) -> &str {
        "codex"
    }

    fn kind(&self) -> ProviderKind {
        ProviderKind::Codex
    }

    fn detect(&self) -> Detection {
        self.detection.clone()
    }

    fn auth_state(&mut self) -> AuthState {
        let timeout = self.config.request_timeout;
        match self.request("account/read", json!({"refreshToken": false}), timeout) {
            Ok(result) => {
                let account = result.get("account").filter(|v| !v.is_null());
                match account {
                    Some(acc) => {
                        let account_type = acc
                            .get("type")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_string();
                        let plan = acc
                            .get("planType")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        AuthState::LoggedIn { account_type, plan }
                    }
                    None => {
                        let requires = result
                            .get("requiresOpenaiAuth")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if requires {
                            AuthState::NotLoggedIn
                        } else {
                            AuthState::Unknown("account/read returned no account".into())
                        }
                    }
                }
            }
            Err(ProviderError::Rpc { ref message, .. }) if is_unknown_method(message) => {
                AuthState::Unknown(format!("account/read unavailable: {message}"))
            }
            Err(ProviderError::NotInstalled(m)) => AuthState::Unknown(m),
            Err(e) => AuthState::Unknown(e.to_string()),
        }
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            streaming: true,
            tools: true,
            vision: true,
            approvals: true,
            local: false,
            subscription: true,
            paid_api: false,
            max_context: self.config.default_context_window,
        }
    }

    fn list_models(&mut self) -> Result<Vec<ModelInfo>, ProviderError> {
        let timeout = self.config.request_timeout;
        let result = self.request("model/list", json!({"includeHidden": false}), timeout)?;
        Ok(map_models(
            result,
            "codex",
            self.config.default_context_window,
        ))
    }

    fn start_session(&mut self, req: &SessionRequest) -> Result<SessionHandle, ProviderError> {
        let timeout = self.config.request_timeout;
        let cwd = req.cwd.to_string_lossy().to_string();
        let mut params = json!({
            "cwd": cwd,
            "approvalPolicy": req.approval_policy.as_str(),
            "sandbox": req.sandbox.as_str(),
            "serviceName": "hiveroute"
        });
        if let Some(model) = &req.model {
            params["model"] = json!(model);
        }
        if let Some(instructions) = &req.instructions {
            params["baseInstructions"] = json!(instructions);
        }
        let (method, result) = if let Some(thread_id) = &req.resume_thread_id {
            params["threadId"] = json!(thread_id);
            (
                "thread/resume",
                self.request("thread/resume", params, timeout)?,
            )
        } else {
            (
                "thread/start",
                self.request("thread/start", params, timeout)?,
            )
        };
        let _ = method;
        let thread_id = result
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::Protocol("thread response missing thread.id".into()))?
            .to_string();
        let model = result
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| req.model.clone());
        let effort = result
            .get("reasoningEffort")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| req.effort.clone());
        let handle = SessionHandle {
            id: thread_id.clone(),
            provider: "codex".into(),
            thread_id: Some(thread_id),
            model,
            effort,
            cwd: req.cwd.clone(),
        };
        self.sessions.insert(handle.id.clone(), handle.clone());
        Ok(handle)
    }

    fn send_turn(
        &mut self,
        session: &SessionHandle,
        req: &TurnRequest,
    ) -> Result<TurnHandle, ProviderError> {
        if req.model.trim().is_empty() {
            return Err(ProviderError::Protocol(
                "turn/start requires an explicit non-empty model".into(),
            ));
        }
        if req.effort.trim().is_empty() {
            return Err(ProviderError::Protocol(
                "turn/start requires an explicit non-empty effort".into(),
            ));
        }
        let thread_id = self.thread_id_for_session(session)?;
        let cwd = req.cwd.clone().unwrap_or_else(|| session.cwd.clone());
        let mut input = vec![json!({"type": "text", "text": req.prompt, "text_elements": []})];
        for att in &req.attachments {
            if att.mime_type.starts_with("image/") {
                input.push(json!({
                    "type": "localImage",
                    "path": att.local_path.to_string_lossy()
                }));
            }
        }
        let sandbox = req.sandbox.unwrap_or(SandboxMode::WorkspaceWrite);
        let approval = req.approval_policy.unwrap_or(ApprovalPolicy::OnRequest);
        let params = json!({
            "threadId": thread_id,
            "input": input,
            // Explicit on every turn: App Server overrides are sticky across turns.
            "model": req.model,
            "effort": req.effort,
            "cwd": cwd.to_string_lossy(),
            "approvalPolicy": approval.as_str(),
            "sandboxPolicy": sandbox_policy_json(sandbox, &cwd)
        });
        let timeout = self.config.request_timeout;
        let result = self.request("turn/start", params, timeout)?;
        let turn_id = result
            .pointer("/turn/id")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::Protocol("turn/start response missing turn.id".into()))?
            .to_string();
        self.active_turn = Some(ActiveTurn {
            turn_id: turn_id.clone(),
            thread_id,
        });
        self.pending_turn_error = None;
        self.awaiting_approval = None;
        self.items_with_deltas.clear();
        Ok(TurnHandle {
            id: turn_id,
            session: session.id.clone(),
        })
    }

    fn stream_events(
        &mut self,
        turn: &TurnHandle,
        timeout: Duration,
    ) -> Result<Vec<ProviderEvent>, ProviderError> {
        if self.completed_turns.contains(&turn.id) {
            return Ok(Vec::new());
        }
        if let Some(pending) = &self.awaiting_approval {
            return Err(ProviderError::ApprovalPending(pending.clone()));
        }
        if !self.pending_events.is_empty() {
            return Ok(self.pending_events.drain(..).collect());
        }
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(v) = self.pending_incoming.pop_front() {
                let (events, terminal, stop) = self.handle_stream_message(v, &turn.id)?;
                if stop || terminal || !events.is_empty() {
                    return Ok(events);
                }
                continue;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ProviderError::Timeout(timeout));
            }
            let incoming = {
                let Some(io) = self.io.as_ref() else {
                    return Err(ProviderError::ProcessExited(
                        "provider process is not running".into(),
                    ));
                };
                match io.rx.recv_timeout(remaining) {
                    Ok(v) => Some(v),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => {
                        let tail = io.stderr_summary();
                        self.io = None;
                        return Err(ProviderError::ProcessExited(format!(
                            "provider output channel closed; stderr: {tail}"
                        )));
                    }
                }
            };
            let Some(incoming) = incoming else {
                if self.completed_turns.contains(&turn.id) {
                    return Ok(Vec::new());
                }
                return Err(ProviderError::Timeout(timeout));
            };
            match incoming {
                Incoming::Message(v) => {
                    let (events, terminal, stop) = self.handle_stream_message(v, &turn.id)?;
                    if stop || terminal || !events.is_empty() {
                        return Ok(events);
                    }
                }
                Incoming::Malformed(raw) => {
                    return Ok(vec![ProviderEvent::Warning(format!("ignored {raw}"))]);
                }
                Incoming::Closed(reason) => {
                    let tail = self
                        .io
                        .as_ref()
                        .map(|io| io.stderr_summary())
                        .unwrap_or_else(|| "no stderr output".into());
                    self.io = None;
                    self.initialized = false;
                    if self.completed_turns.contains(&turn.id) {
                        return Ok(Vec::new());
                    }
                    return Err(ProviderError::ProcessExited(format!(
                        "{reason}; stderr: {tail}"
                    )));
                }
            }
        }
    }

    fn respond_approval(
        &mut self,
        request_id: &str,
        decision: ApprovalDecision,
    ) -> Result<(), ProviderError> {
        let Some(pending) = self.pending_approvals.remove(request_id) else {
            return Err(ProviderError::UnknownApproval(request_id.to_string()));
        };
        let result = match pending.kind {
            ApprovalKind::CommandExecution | ApprovalKind::FileChange => {
                let d = match decision {
                    ApprovalDecision::Allow => "accept",
                    ApprovalDecision::Deny => "decline",
                    ApprovalDecision::AllowForSession => "acceptForSession",
                    ApprovalDecision::Cancel => "cancel",
                };
                json!({"decision": d})
            }
            ApprovalKind::Permissions => match decision {
                ApprovalDecision::Allow => {
                    let requested = pending
                        .params
                        .get("permissions")
                        .cloned()
                        .unwrap_or_else(|| json!({}));
                    json!({"permissions": requested, "scope": "turn"})
                }
                ApprovalDecision::AllowForSession => {
                    let requested = pending
                        .params
                        .get("permissions")
                        .cloned()
                        .unwrap_or_else(|| json!({}));
                    json!({"permissions": requested, "scope": "session"})
                }
                ApprovalDecision::Deny | ApprovalDecision::Cancel => {
                    json!({"permissions": {}, "scope": "turn"})
                }
            },
        };
        self.write_message(&json!({"id": pending.raw_id, "result": result}))?;
        if self.awaiting_approval.as_deref() == Some(request_id) {
            self.awaiting_approval = None;
        }
        Ok(())
    }

    fn usage(&mut self) -> Result<UsageSnapshot, ProviderError> {
        let timeout = self.config.request_timeout;
        match self.request("account/rateLimits/read", json!({}), timeout) {
            Ok(result) => {
                let usage = usage_from_response(&result);
                self.cached_limits = Some(usage.clone());
                Ok(usage)
            }
            Err(ProviderError::Rpc { ref message, .. }) if is_unknown_method(message) => {
                Ok(UsageSnapshot {
                    available: false,
                    limits: Vec::new(),
                    note: Some(format!("rate limits unavailable: {message}")),
                })
            }
            Err(e) => Err(e),
        }
    }

    fn abort(&mut self, turn: &TurnHandle) -> Result<(), ProviderError> {
        let thread_id = if let Some(active) = &self.active_turn {
            if active.turn_id == turn.id {
                active.thread_id.clone()
            } else {
                self.sessions
                    .get(&turn.session)
                    .and_then(|s| s.thread_id.clone())
                    .unwrap_or_else(|| turn.session.clone())
            }
        } else {
            self.sessions
                .get(&turn.session)
                .and_then(|s| s.thread_id.clone())
                .unwrap_or_else(|| turn.session.clone())
        };
        let timeout = self.config.request_timeout;
        let _ = self.request(
            "turn/interrupt",
            json!({"threadId": thread_id, "turnId": turn.id}),
            timeout,
        )?;
        Ok(())
    }
}

fn is_unknown_method(message: &str) -> bool {
    let lower = message.to_lowercase();
    lower.contains("unknown variant")
        || lower.contains("unknown method")
        || lower.contains("method not found")
        || lower.contains("not supported")
}

impl Drop for CodexProvider {
    fn drop(&mut self) {
        // ProcessIo::drop terminates the process tree.
        self.io.take();
    }
}
