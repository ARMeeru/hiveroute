//! Agent Client Protocol (ACP) client provider: JSON-RPC 2.0 over stdio (line-delimited).
//!
//! Implements the minimal interoperable flow used by HiveRoute:
//! `initialize` -> `session/new` -> `session/prompt` with `session/update` notifications,
//! `session/request_permission` approval round-trips, and `session/cancel` on abort.
//! Unknown notifications and server requests are tolerated; model catalogs come from the
//! optional `HIVE_ACP_MODELS` environment variable because ACP has no standard model-list call.

use crate::discovery;
use crate::process::{Incoming, ProcessIo};
use crate::{
    ApprovalDecision, ApprovalKind, ApprovalRequest, AuthState, CostClass, Detection, ModelInfo,
    Provider, ProviderCapabilities, ProviderError, ProviderEvent, ProviderKind, ProviderTurnStatus,
    SessionHandle, SessionRequest, TurnHandle, TurnRequest, UsageSnapshot,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct AcpProviderConfig {
    /// Program and arguments that start the ACP agent over stdio (e.g. `opencode acp`).
    pub command: Vec<String>,
    pub request_timeout: Duration,
    pub default_context_window: u64,
}

impl AcpProviderConfig {
    pub fn new(command: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            command: command.into_iter().map(Into::into).collect(),
            request_timeout: Duration::from_secs(60),
            default_context_window: 128_000,
        }
    }
}

struct AcpTurnState {
    session: String,
    req: TurnRequest,
    started: bool,
    prompt_id: Option<i64>,
    aborted: bool,
    text_chars: usize,
    tokens: u64,
}

pub struct AcpProvider {
    id: String,
    config: AcpProviderConfig,
    detection: Detection,
    io: Option<ProcessIo>,
    next_id: i64,
    initialized: bool,
    sessions: HashMap<String, SessionHandle>,
    next_session: u64,
    next_turn: u64,
    agent_sessions: HashMap<String, String>,
    turns: HashMap<String, AcpTurnState>,
    completed: HashSet<String>,
    inbox: VecDeque<Value>,
    pending_events: VecDeque<ProviderEvent>,
    pending_requests: VecDeque<Value>,
    current_turn: Option<String>,
    approval_requests: HashMap<String, Value>,
}

impl AcpProvider {
    pub fn new(id: impl Into<String>, config: AcpProviderConfig) -> Self {
        let program = config
            .command
            .first()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("acp-agent"));
        let mut detection = discovery::detect_command(&program);
        if detection.installed && detection.notes.is_empty() {
            detection
                .notes
                .push("ACP agent over stdio (newline-delimited JSON-RPC 2.0)".into());
        }
        Self {
            id: id.into(),
            config,
            detection,
            io: None,
            next_id: 0,
            initialized: false,
            sessions: HashMap::new(),
            next_session: 0,
            next_turn: 0,
            agent_sessions: HashMap::new(),
            turns: HashMap::new(),
            completed: HashSet::new(),
            inbox: VecDeque::new(),
            pending_events: VecDeque::new(),
            pending_requests: VecDeque::new(),
            current_turn: None,
            approval_requests: HashMap::new(),
        }
    }

    fn spawn_command(&self) -> Result<Command, ProviderError> {
        let Some(program) = self.config.command.first() else {
            return Err(ProviderError::NotInstalled("empty ACP command".into()));
        };
        let mut resolved = PathBuf::from(program);
        if resolved.components().count() == 1 && resolved.extension().is_none() {
            if let Some(found) = discovery::find_on_path(&resolved) {
                resolved = found;
            }
        }
        let is_batch = resolved
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        let mut cmd = if cfg!(windows) && is_batch {
            let mut c = Command::new("cmd.exe");
            c.args(["/d", "/s", "/c"]).arg(&resolved);
            c
        } else {
            Command::new(&resolved)
        };
        cmd.args(&self.config.command[1..]);
        Ok(cmd)
    }

    fn send(&mut self, value: Value) -> Result<(), ProviderError> {
        let Some(io) = self.io.as_mut() else {
            return Err(ProviderError::ProcessExited(
                "ACP agent is not running".into(),
            ));
        };
        let line = serde_json::to_string(&value)
            .map_err(|e| ProviderError::Protocol(format!("serialize ACP message: {e}")))?;
        io.write_json(&serde_json::from_str(&line).unwrap_or(Value::Null))
    }

    fn send_notification(&mut self, method: &str, params: Value) -> Result<(), ProviderError> {
        // Notifications have no id.
        let value = json!({"jsonrpc":"2.0","method":method,"params":params});
        if let Some(io) = self.io.as_mut() {
            let line = serde_json::to_string(&value)
                .map_err(|e| ProviderError::Protocol(format!("serialize ACP notification: {e}")))?;
            // ProcessIo writes JSON values; parse back as Value (already a Value).
            let _ = line;
            io.write_json(&value)?;
        }
        Ok(())
    }

    fn recv_value(&mut self, timeout: Duration) -> Result<Value, ProviderError> {
        if let Some(v) = self.inbox.pop_front() {
            return Ok(v);
        }
        let deadline = Instant::now() + timeout;
        let Some(io) = self.io.as_mut() else {
            return Err(ProviderError::ProcessExited(
                "ACP agent is not running".into(),
            ));
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(ProviderError::Timeout(timeout));
        }
        match io.rx.recv_timeout(remaining) {
            Ok(Incoming::Message(v)) => Ok(v),
            Ok(Incoming::Malformed(msg)) => Err(ProviderError::Protocol(format!(
                "malformed ACP message: {msg}"
            ))),
            Ok(Incoming::Closed(msg)) => {
                let stderr = io.stderr_summary();
                Err(ProviderError::ProcessExited(format!("{msg}: {stderr}")))
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(ProviderError::Timeout(timeout)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                Err(ProviderError::ProcessExited("ACP stdout closed".into()))
            }
        }
    }

    fn handle_message(&mut self, v: Value) -> Result<Option<ProviderEvent>, ProviderError> {
        // (helper used while waiting for synchronous responses)
        let method = v.get("method").and_then(Value::as_str).map(str::to_string);
        let has_id = v.get("id").is_some();
        match method.as_deref() {
            Some("session/update") => {
                let update = v.pointer("/params/update").cloned().unwrap_or(Value::Null);
                let kind = update
                    .get("sessionUpdate")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match kind {
                    "agent_message_chunk" => {
                        if let Some(text) = update.pointer("/content/text").and_then(Value::as_str)
                        {
                            if !text.is_empty() {
                                let turn_id = self.current_turn.clone().unwrap_or_default();
                                if let Some(t) = self.turns.get_mut(&turn_id) {
                                    t.text_chars += text.chars().count();
                                }
                                return Ok(Some(ProviderEvent::TextDelta {
                                    turn_id,
                                    text: text.to_string(),
                                }));
                            }
                        }
                    }
                    "usage_update" => {
                        let used = update.get("used").and_then(Value::as_u64).unwrap_or(0);
                        let size = update.get("size").and_then(Value::as_u64).unwrap_or(0);
                        if let Some(turn_id) = &self.current_turn {
                            if let Some(t) = self.turns.get_mut(turn_id) {
                                if used > 0 {
                                    t.tokens = used;
                                } else if size > 0 {
                                    t.tokens = size;
                                }
                            }
                        }
                    }
                    "tool_call"
                    | "tool_call_update"
                    | "plan"
                    | "agent_thought_chunk"
                    | "available_commands_update"
                    | "current_mode_update" => {}
                    _ => {}
                }
                Ok(None)
            }
            Some(_) if has_id => {
                self.pending_requests.push_back(v);
                Ok(None)
            }
            Some(_) => Ok(None),
            None => {
                // A response for some request id.
                if let Some(err) = v.get("error") {
                    let code = err.get("code").and_then(Value::as_i64).unwrap_or(-32000);
                    let message = err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("ACP error")
                        .to_string();
                    if code == -32000 && message.to_ascii_lowercase().contains("auth") {
                        return Err(ProviderError::NotAuthenticated(message));
                    }
                    return Err(ProviderError::Rpc { code, message });
                }
                self.inbox.push_back(v);
                Ok(None)
            }
        }
    }

    fn wait_response(&mut self, want_id: i64, timeout: Duration) -> Result<Value, ProviderError> {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ProviderError::Timeout(timeout));
            }
            let v = self.recv_value(remaining)?;
            if v.get("id").and_then(Value::as_i64) == Some(want_id) && v.get("method").is_none() {
                if let Some(err) = v.get("error") {
                    let code = err.get("code").and_then(Value::as_i64).unwrap_or(-32000);
                    let message = err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("ACP error")
                        .to_string();
                    if message.to_ascii_lowercase().contains("auth") {
                        return Err(ProviderError::NotAuthenticated(message));
                    }
                    return Err(ProviderError::Rpc { code, message });
                }
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
            // Notifications and server requests encountered while waiting are queued/handled.
            let method = v.get("method").and_then(Value::as_str);
            if method == Some("session/request_permission")
                || method.map(|m| m.starts_with("session/")).unwrap_or(false)
                    && v.get("id").is_some()
            {
                self.pending_requests.push_back(v);
            } else if method.is_some() {
                let _ = self.handle_message(v)?;
            } else {
                self.inbox.push_back(v);
            }
        }
    }

    fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, ProviderError> {
        self.next_id += 1;
        let id = self.next_id;
        let msg = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        self.send(msg)?;
        self.wait_response(id, timeout)
    }

    fn ensure_initialized(&mut self) -> Result<(), ProviderError> {
        if self.initialized {
            return Ok(());
        }
        if self.io.is_none() {
            let cmd = self.spawn_command()?;
            let io = ProcessIo::spawn(cmd)?;
            self.io = Some(io);
        }
        let result = self.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": {"readTextFile": false, "writeTextFile": false},
                    "terminal": false
                },
                "clientInfo": {"name": "HiveRoute", "version": env!("CARGO_PKG_VERSION")}
            }),
            self.config.request_timeout,
        )?;
        let version = result
            .get("protocolVersion")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if version != 1 {
            return Err(ProviderError::Protocol(format!(
                "ACP protocol version mismatch: agent answered {version}, client supports 1"
            )));
        }
        self.initialized = true;
        Ok(())
    }

    fn ensure_agent_session(&mut self, local_session: &str) -> Result<String, ProviderError> {
        if let Some(agent) = self.agent_sessions.get(local_session) {
            return Ok(agent.clone());
        }
        let Some(handle) = self.sessions.get(local_session) else {
            return Err(ProviderError::Protocol(format!(
                "unknown session {local_session}"
            )));
        };
        let cwd = std::fs::canonicalize(&handle.cwd).unwrap_or_else(|_| handle.cwd.clone());
        let result = self.request(
            "session/new",
            json!({
                "cwd": cwd.to_string_lossy(),
                "mcpServers": []
            }),
            self.config.request_timeout,
        )?;
        let agent_session = result
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ProviderError::Protocol("session/new response missing sessionId".into())
            })?
            .to_string();
        self.agent_sessions
            .insert(local_session.to_string(), agent_session.clone());
        if let Some(h) = self.sessions.get_mut(local_session) {
            h.thread_id = Some(agent_session.clone());
        }
        Ok(agent_session)
    }

    fn make_permission_event(&mut self, v: &Value) -> ProviderEvent {
        let raw_id = v.get("id").cloned().unwrap_or(Value::Null);
        let request_id = format!("acp-perm-{}", raw_id);
        let params = v.get("params").cloned().unwrap_or(Value::Null);
        let tool = params.get("toolCall").cloned().unwrap_or(Value::Null);
        let summary = tool
            .get("title")
            .and_then(Value::as_str)
            .or_else(|| tool.get("name").and_then(Value::as_str))
            .unwrap_or("Permission requested")
            .to_string();
        let command = tool
            .get("rawInput")
            .and_then(|r| r.get("command"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let details = tool.to_string();
        self.approval_requests.insert(request_id.clone(), v.clone());
        ProviderEvent::ApprovalRequested(ApprovalRequest {
            id: request_id,
            kind: if command.is_some() {
                ApprovalKind::CommandExecution
            } else {
                ApprovalKind::Permissions
            },
            summary,
            details,
            command,
            cwd: params.get("cwd").and_then(Value::as_str).map(PathBuf::from),
            diff: None,
            raw_params: params,
        })
    }
}

impl Provider for AcpProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn kind(&self) -> ProviderKind {
        ProviderKind::Acp
    }

    fn detect(&self) -> Detection {
        self.detection.clone()
    }

    fn auth_state(&mut self) -> AuthState {
        if self.detection.installed {
            AuthState::LoggedIn {
                account_type: "acp-agent".into(),
                plan: None,
            }
        } else {
            AuthState::NotLoggedIn
        }
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            streaming: true,
            tools: true,
            vision: false,
            approvals: true,
            local: false,
            subscription: true,
            paid_api: false,
            max_context: self.config.default_context_window,
        }
    }

    fn list_models(&mut self) -> Result<Vec<ModelInfo>, ProviderError> {
        if !self.detection.installed {
            return Err(ProviderError::NotInstalled(format!(
                "ACP agent {} not found",
                self.config.command.first().cloned().unwrap_or_default()
            )));
        }
        let raw = std::env::var("HIVE_ACP_MODELS").unwrap_or_default();
        let mut models: Vec<ModelInfo> = raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|id| ModelInfo {
                id: id.to_string(),
                display_name: id.to_string(),
                provider: self.id.clone(),
                default_effort: "medium".into(),
                supported_efforts: vec!["low".into(), "medium".into(), "high".into()],
                context_window: self.config.default_context_window,
                supports_tools: true,
                supports_vision: false,
                input_modalities: vec!["text".into()],
                is_default: false,
                hidden: false,
                cost_class: CostClass::Subscription,
                strength_hint: 3,
            })
            .collect();
        if let Some(first) = models.first_mut() {
            first.is_default = true;
        }
        models.dedup_by(|a, b| a.id == b.id);
        Ok(models)
    }

    fn start_session(&mut self, req: &SessionRequest) -> Result<SessionHandle, ProviderError> {
        if !self.detection.installed {
            return Err(ProviderError::NotInstalled(format!(
                "ACP agent {} not found",
                self.config.command.first().cloned().unwrap_or_default()
            )));
        }
        self.next_session += 1;
        let id = format!("acp-session-{}", self.next_session);
        let handle = SessionHandle {
            id: id.clone(),
            provider: self.id.clone(),
            thread_id: req.resume_thread_id.clone(),
            model: req.model.clone(),
            effort: req.effort.clone(),
            cwd: req.cwd.clone(),
        };
        if let Some(resume) = &req.resume_thread_id {
            self.agent_sessions.insert(id.clone(), resume.clone());
        }
        self.sessions.insert(id, handle.clone());
        Ok(handle)
    }

    fn send_turn(
        &mut self,
        session: &SessionHandle,
        req: &TurnRequest,
    ) -> Result<TurnHandle, ProviderError> {
        if req.model.trim().is_empty() {
            return Err(ProviderError::Protocol("model must be explicit".into()));
        }
        if !self.sessions.contains_key(&session.id) {
            return Err(ProviderError::Protocol(format!(
                "unknown session {}",
                session.id
            )));
        }
        self.next_turn += 1;
        let turn_id = format!("acp-turn-{}", self.next_turn);
        self.turns.insert(
            turn_id.clone(),
            AcpTurnState {
                session: session.id.clone(),
                req: req.clone(),
                started: false,
                prompt_id: None,
                aborted: false,
                text_chars: 0,
                tokens: 0,
            },
        );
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
        if self.completed.contains(&turn.id) {
            return Ok(Vec::new());
        }
        if !self.turns.contains_key(&turn.id) {
            return Ok(Vec::new());
        }
        self.current_turn = Some(turn.id.clone());
        let mut events: Vec<ProviderEvent> = Vec::new();
        let deadline = Instant::now() + timeout;

        if !self.initialized {
            self.ensure_initialized()?;
        }

        // Aborted before starting: cancel without sending a prompt.
        let (session_local, aborted, started, _prompt_id, agent_session) = {
            let t = self.turns.get(&turn.id).unwrap();
            (
                t.session.clone(),
                t.aborted,
                t.started,
                t.prompt_id,
                self.agent_sessions.get(&t.session).cloned(),
            )
        };
        if aborted && !started {
            self.turns.remove(&turn.id);
            self.completed.insert(turn.id.clone());
            let _ = self.ensure_initialized();
            events.push(ProviderEvent::TurnCompleted {
                turn_id: turn.id.clone(),
                status: ProviderTurnStatus::Cancelled,
                error: Some("cancelled".into()),
                summary: None,
            });
            self.current_turn = None;
            return Ok(events);
        }

        // Start the ACP session/prompt lazily on the first stream call.
        if !started {
            let agent_session = match agent_session {
                Some(s) => s,
                None => self.ensure_agent_session(&session_local)?,
            };
            let prompt = self
                .turns
                .get(&turn.id)
                .map(|t| t.req.prompt.clone())
                .unwrap_or_default();
            self.next_id += 1;
            let req_id = self.next_id;
            let msg = json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "session/prompt",
                "params": {
                    "sessionId": agent_session,
                    "prompt": [{"type": "text", "text": prompt}]
                }
            });
            self.send(msg)?;
            if let Some(t) = self.turns.get_mut(&turn.id) {
                t.started = true;
                t.prompt_id = Some(req_id);
            }
            events.push(ProviderEvent::TurnStarted {
                turn_id: turn.id.clone(),
            });
        }
        let prompt_id = self.turns.get(&turn.id).and_then(|t| t.prompt_id);

        loop {
            // Pending text deltas / notifications first.
            while let Some(ev) = self.pending_events.pop_front() {
                events.push(ev);
            }
            if !events.is_empty() {
                self.current_turn = None;
                return Ok(events);
            }
            // Server-initiated requests (permission) stop the batch.
            if let Some(req) = self.pending_requests.pop_front() {
                let ev = self.make_permission_event(&req);
                events.push(ev);
                self.current_turn = None;
                return Ok(events);
            }
            let aborted_now = self.turns.get(&turn.id).map(|t| t.aborted).unwrap_or(false);
            if aborted_now {
                let agent = self.agent_sessions.get(&session_local).cloned();
                if let Some(agent) = agent {
                    let _ = self.send_notification("session/cancel", json!({"sessionId": agent}));
                }
                self.turns.remove(&turn.id);
                self.completed.insert(turn.id.clone());
                self.current_turn = None;
                return Ok(vec![ProviderEvent::TurnCompleted {
                    turn_id: turn.id.clone(),
                    status: ProviderTurnStatus::Cancelled,
                    error: Some("cancelled".into()),
                    summary: None,
                }]);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.current_turn = None;
                return Err(ProviderError::Timeout(timeout));
            }
            let v = self.recv_value(remaining)?;
            let method = v.get("method").and_then(Value::as_str).map(str::to_string);
            let has_id = v.get("id").is_some();
            if method.is_none() && has_id {
                if v.get("id").and_then(Value::as_i64) == prompt_id {
                    let result = v.get("result").cloned().unwrap_or(Value::Null);
                    // Error responses carry "error" instead of result.
                    if let Some(err) = v.get("error") {
                        let message = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("ACP prompt error")
                            .to_string();
                        if message.to_ascii_lowercase().contains("auth") {
                            self.current_turn = None;
                            return Err(ProviderError::NotAuthenticated(message));
                        }
                        self.turns.remove(&turn.id);
                        self.completed.insert(turn.id.clone());
                        self.current_turn = None;
                        events.push(ProviderEvent::TurnCompleted {
                            turn_id: turn.id.clone(),
                            status: ProviderTurnStatus::Failed,
                            error: Some(message),
                            summary: None,
                        });
                        return Ok(events);
                    }
                    let stop = result
                        .get("stopReason")
                        .and_then(Value::as_str)
                        .unwrap_or("end_turn");
                    if let Some(u) = result.get("usage") {
                        let i = u
                            .get("inputTokens")
                            .or_else(|| u.get("input_tokens"))
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let o = u
                            .get("outputTokens")
                            .or_else(|| u.get("output_tokens"))
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        if let Some(t) = self.turns.get_mut(&turn.id) {
                            if i + o > 0 {
                                t.tokens = i + o;
                            }
                        }
                    }
                    let (status, error) = match stop {
                        "end_turn" => (ProviderTurnStatus::Completed, None),
                        "cancelled" => (ProviderTurnStatus::Cancelled, Some("cancelled".into())),
                        other => (
                            ProviderTurnStatus::Failed,
                            Some(format!("ACP prompt stopped: {other}")),
                        ),
                    };
                    let (chars, tokens) = self
                        .turns
                        .get(&turn.id)
                        .map(|t| (t.text_chars, t.tokens))
                        .unwrap_or((0, 0));
                    self.turns.remove(&turn.id);
                    self.completed.insert(turn.id.clone());
                    events.push(ProviderEvent::TurnCompleted {
                        turn_id: turn.id.clone(),
                        status,
                        error,
                        summary: Some(format!("tokens={tokens} chars={chars}")),
                    });
                    self.current_turn = None;
                    return Ok(events);
                }
                // Response to some other request (e.g. unknown server request cancelled) ignore.
                continue;
            }
            if method.is_some() && has_id {
                // Server request.
                self.pending_requests.push_back(v);
                continue;
            }
            // Notification.
            if let Some(ev) = self.handle_message(v)? {
                events.push(ev);
            }
            if !events.is_empty() {
                self.current_turn = None;
                return Ok(events);
            }
        }
    }

    fn respond_approval(
        &mut self,
        request_id: &str,
        decision: ApprovalDecision,
    ) -> Result<(), ProviderError> {
        let Some(req) = self.approval_requests.remove(request_id) else {
            return Err(ProviderError::UnknownApproval(request_id.to_string()));
        };
        let raw_id = req.get("id").cloned().unwrap_or(Value::Null);
        let options = req
            .pointer("/params/options")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let pick = |preferred: &[&str]| -> Option<String> {
            for want in preferred {
                if let Some(opt) = options.iter().find(|o| {
                    o.get("kind")
                        .and_then(Value::as_str)
                        .is_some_and(|k| k.eq_ignore_ascii_case(want))
                }) {
                    if let Some(id) = opt.get("optionId").and_then(Value::as_str) {
                        return Some(id.to_string());
                    }
                }
            }
            None
        };
        let result = match decision {
            ApprovalDecision::Cancel => json!({"outcome":{"outcome":"cancelled"}}),
            ApprovalDecision::Allow => {
                let id = pick(&["allow_once", "allow_always"]).or_else(|| {
                    options
                        .iter()
                        .find(|o| {
                            o.get("kind")
                                .and_then(Value::as_str)
                                .is_some_and(|k| k.starts_with("allow"))
                        })
                        .and_then(|o| {
                            o.get("optionId")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                });
                match id {
                    Some(option_id) => {
                        json!({"outcome":{"outcome":"selected","optionId":option_id}})
                    }
                    None => json!({"outcome":{"outcome":"cancelled"}}),
                }
            }
            ApprovalDecision::AllowForSession => {
                let id = pick(&["allow_always", "allow_once"]).or_else(|| {
                    options
                        .iter()
                        .find(|o| {
                            o.get("kind")
                                .and_then(Value::as_str)
                                .is_some_and(|k| k.starts_with("allow"))
                        })
                        .and_then(|o| {
                            o.get("optionId")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                });
                match id {
                    Some(option_id) => {
                        json!({"outcome":{"outcome":"selected","optionId":option_id}})
                    }
                    None => json!({"outcome":{"outcome":"cancelled"}}),
                }
            }
            ApprovalDecision::Deny => {
                let id = pick(&["reject_once", "reject_always"]).or_else(|| {
                    options
                        .iter()
                        .find(|o| {
                            o.get("kind")
                                .and_then(Value::as_str)
                                .is_some_and(|k| k.starts_with("reject") || k.starts_with("deny"))
                        })
                        .and_then(|o| {
                            o.get("optionId")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                });
                match id {
                    Some(option_id) => {
                        json!({"outcome":{"outcome":"selected","optionId":option_id}})
                    }
                    None => json!({"outcome":{"outcome":"cancelled"}}),
                }
            }
        };
        let response = json!({"jsonrpc":"2.0","id":raw_id,"result":result});
        self.send(response)
    }

    fn usage(&mut self) -> Result<UsageSnapshot, ProviderError> {
        Ok(UsageSnapshot {
            available: false,
            limits: Vec::new(),
            note: Some("ACP agents do not expose subscription limit windows".into()),
        })
    }

    fn abort(&mut self, turn: &TurnHandle) -> Result<(), ProviderError> {
        let (aborted, session, agent) = {
            let Some(t) = self.turns.get_mut(&turn.id) else {
                return Ok(());
            };
            t.aborted = true;
            (
                t.req.session.clone(),
                t.session.clone(),
                self.agent_sessions.get(&t.session).cloned(),
            )
        };
        let _ = aborted;
        let _ = session;
        if let Some(agent) = agent {
            let _ = self.send_notification("session/cancel", json!({"sessionId": agent}));
        }
        Ok(())
    }
}
