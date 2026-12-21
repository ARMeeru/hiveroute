//! CLI-backed providers: OpenCode (`opencode run --format json`) and Claude Code
//! (`claude -p --output-format stream-json`). Both stream newline-delimited JSON on stdout and
//! are driven as child processes with process-tree guards and timeouts.
//!
//! No model IDs are hard-coded: OpenCode models come from `opencode models` at runtime; Claude
//! Code has no listing command, so its catalog is supplied via `HIVE_CLAUDE_MODELS` (comma
//! separated), otherwise the catalog is empty and the provider is only usable when explicitly
//! pinned with a model.

use crate::discovery;
use crate::process::{Incoming, ProcessIo};
use crate::{
    ApprovalDecision, AuthState, CostClass, Detection, ModelInfo, Provider, ProviderCapabilities,
    ProviderError, ProviderEvent, ProviderKind, ProviderTurnStatus, SessionHandle, SessionRequest,
    TurnHandle, TurnRequest, UsageSnapshot,
};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc::RecvTimeoutError, Arc};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct CliAgentConfig {
    pub command: PathBuf,
    /// Arguments inserted before provider-specific arguments (e.g. a script path for tests).
    pub args_prefix: Vec<String>,
    pub request_timeout: Duration,
    pub default_context_window: u64,
    pub auth_note: String,
}

impl CliAgentConfig {
    pub fn opencode() -> Self {
        Self {
            command: std::env::var_os("HIVE_OPENCODE_BIN")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("opencode")),
            args_prefix: Vec::new(),
            request_timeout: Duration::from_secs(600),
            default_context_window: 128_000,
            auth_note: "uses OpenCode's own login (`opencode auth login`); credentials are never read by HiveRoute".into(),
        }
    }

    pub fn claude_code() -> Self {
        Self {
            command: std::env::var_os("HIVE_CLAUDE_BIN")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("claude")),
            args_prefix: Vec::new(),
            request_timeout: Duration::from_secs(600),
            default_context_window: 200_000,
            auth_note: "uses Claude Code's own login; HiveRoute never reads its credentials".into(),
        }
    }
}

fn resolve_command(command: &Path) -> PathBuf {
    if command.components().count() == 1 && command.extension().is_none() {
        if let Some(found) = discovery::find_on_path(command) {
            return found;
        }
    }
    command.to_path_buf()
}

fn spawn_spec(config: &CliAgentConfig, args: &[String]) -> Command {
    let resolved = resolve_command(&config.command);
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
    cmd.args(&config.args_prefix).args(args);
    cmd
}

fn detection_for(config: &CliAgentConfig) -> Detection {
    let mut d = discovery::detect_command(&config.command);
    if d.installed && d.notes.is_empty() {
        d.notes.push(config.auth_note.clone());
    }
    d
}

fn models_from_env(
    config: &CliAgentConfig,
    provider: &str,
    cost_class: CostClass,
) -> Vec<ModelInfo> {
    let raw = std::env::var("HIVE_CLAUDE_MODELS").unwrap_or_default();
    let mut out: Vec<ModelInfo> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|id| ModelInfo {
            id: id.to_string(),
            display_name: id.to_string(),
            provider: provider.to_string(),
            default_effort: "medium".into(),
            supported_efforts: vec!["low".into(), "medium".into(), "high".into()],
            context_window: config.default_context_window,
            supports_tools: true,
            supports_vision: false,
            input_modalities: vec!["text".into()],
            is_default: false,
            hidden: false,
            cost_class,
            strength_hint: 3,
        })
        .collect();
    if let Some(first) = out.first_mut() {
        first.is_default = true;
    }
    out.dedup_by(|a, b| a.id == b.id);
    out
}

fn run_to_completion(
    config: &CliAgentConfig,
    args: &[String],
    timeout: Duration,
) -> Result<(bool, String, String), ProviderError> {
    let mut cmd = spawn_spec(config, args);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| ProviderError::Spawn(format!("{}: {e}", config.command.display())))?;
    let pid = child.id();
    let mut guard = crate::process::ProcessTreeGuard::new(pid);
    let _ = guard.assign(&child);
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let out_thread = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(s) = stdout.as_mut() {
            use std::io::Read;
            let _ = s.read_to_string(&mut buf);
        }
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(s) = stderr.as_mut() {
            use std::io::Read;
            let _ = s.read_to_string(&mut buf);
        }
        buf
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    guard.terminate();
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break None,
        }
    };
    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();
    match status {
        Some(s) => Ok((s.success(), stdout, stderr)),
        None => Err(ProviderError::Timeout(timeout)),
    }
}

struct PendingTurn {
    req: TurnRequest,
    session: String,
    aborted: Arc<AtomicBool>,
}

pub struct OpenCodeProvider {
    config: CliAgentConfig,
    detection: Detection,
    next_session: u64,
    next_turn: u64,
    sessions: HashMap<String, SessionHandle>,
    server_sessions: HashMap<String, String>,
    pending: HashMap<String, PendingTurn>,
}

impl OpenCodeProvider {
    pub fn new(config: CliAgentConfig) -> Self {
        let detection = detection_for(&config);
        Self {
            config,
            detection,
            next_session: 0,
            next_turn: 0,
            sessions: HashMap::new(),
            server_sessions: HashMap::new(),
            pending: HashMap::new(),
        }
    }

    fn model_info(&self, id: &str, is_default: bool) -> ModelInfo {
        ModelInfo {
            id: id.to_string(),
            display_name: id.to_string(),
            provider: self.id().to_string(),
            default_effort: "medium".into(),
            supported_efforts: vec!["low".into(), "medium".into(), "high".into()],
            context_window: self.config.default_context_window,
            supports_tools: true,
            supports_vision: false,
            input_modalities: vec!["text".into()],
            is_default,
            hidden: false,
            cost_class: CostClass::Subscription,
            strength_hint: 3,
        }
    }
}

impl Provider for OpenCodeProvider {
    fn id(&self) -> &str {
        "opencode"
    }

    fn kind(&self) -> ProviderKind {
        ProviderKind::OpenCode
    }

    fn detect(&self) -> Detection {
        self.detection.clone()
    }

    fn auth_state(&mut self) -> AuthState {
        if self.detection.installed {
            AuthState::LoggedIn {
                account_type: "opencode-cli".into(),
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
            approvals: false,
            local: false,
            subscription: true,
            paid_api: false,
            max_context: self.config.default_context_window,
        }
    }

    fn list_models(&mut self) -> Result<Vec<ModelInfo>, ProviderError> {
        if !self.detection.installed {
            return Err(ProviderError::NotInstalled("opencode CLI not found".into()));
        }
        let args = vec!["models".to_string()];
        let (ok, stdout, stderr) = run_to_completion(&self.config, &args, Duration::from_secs(20))?;
        if !ok {
            return Err(ProviderError::ProcessExited(format!(
                "opencode models failed: {}",
                stderr.trim()
            )));
        }
        let mut models = Vec::new();
        for line in stdout.lines() {
            let id = line.trim();
            if id.is_empty()
                || !id.contains('/')
                || id.chars().any(char::is_whitespace)
                || id.len() > 256
            {
                continue;
            }
            if models.iter().any(|m: &ModelInfo| m.id == id) {
                continue;
            }
            let idx = models.len();
            models.push(self.model_info(id, idx == 0));
        }
        Ok(models)
    }

    fn start_session(&mut self, req: &SessionRequest) -> Result<SessionHandle, ProviderError> {
        self.next_session += 1;
        let id = format!("opencode-session-{}", self.next_session);
        let handle = SessionHandle {
            id: id.clone(),
            provider: "opencode".into(),
            thread_id: req.resume_thread_id.clone().or_else(|| Some(id.clone())),
            model: req.model.clone(),
            effort: req.effort.clone(),
            cwd: req.cwd.clone(),
        };
        if let Some(resume) = &req.resume_thread_id {
            self.server_sessions.insert(id.clone(), resume.clone());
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
        let turn_id = format!("opencode-turn-{}", self.next_turn);
        self.pending.insert(
            turn_id.clone(),
            PendingTurn {
                req: req.clone(),
                session: session.id.clone(),
                aborted: Arc::new(AtomicBool::new(false)),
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
        let Some(pending) = self.pending.remove(&turn.id) else {
            return Ok(Vec::new());
        };
        if pending.aborted.load(Ordering::SeqCst) {
            return Ok(vec![ProviderEvent::TurnCompleted {
                turn_id: turn.id.clone(),
                status: ProviderTurnStatus::Cancelled,
                error: Some("cancelled".into()),
                summary: None,
            }]);
        }
        let mut model = pending.req.model.clone();
        if !pending.req.effort.trim().is_empty() && !model.contains('#') {
            model = format!("{model}#{}", pending.req.effort.trim());
        }
        let mut args: Vec<String> = vec![
            "run".into(),
            "--format".into(),
            "json".into(),
            "--model".into(),
            model,
        ];
        if let Some(server_session) = self.server_sessions.get(&pending.session) {
            args.push("--session".into());
            args.push(server_session.clone());
        }
        let prompt = pending.req.prompt.clone();
        args.push(prompt);
        let mut cmd = spawn_spec(&self.config, &args);
        if let Some(cwd) = pending
            .req
            .cwd
            .as_ref()
            .or_else(|| self.sessions.get(&pending.session).map(|s| &s.cwd))
        {
            if cwd.is_dir() {
                cmd.current_dir(cwd);
            }
        }
        let mut io = ProcessIo::spawn_one_shot(cmd)?;
        let mut events = vec![ProviderEvent::TurnStarted {
            turn_id: turn.id.clone(),
        }];
        let mut full_text = String::new();
        let mut final_error: Option<String> = None;
        let mut tokens: Option<u64> = None;
        let mut aborted = false;
        let deadline = Instant::now() + timeout;
        loop {
            if pending.aborted.load(Ordering::SeqCst) {
                aborted = true;
                break;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ProviderError::Timeout(timeout));
            }
            match io
                .rx
                .recv_timeout(remaining.min(Duration::from_millis(200)))
            {
                Ok(Incoming::Message(v)) => {
                    if let Some(sid) = v.get("sessionID").and_then(Value::as_str) {
                        if !sid.is_empty() {
                            self.server_sessions
                                .insert(pending.session.clone(), sid.to_string());
                        }
                    }
                    match v.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(text) = v.pointer("/part/text").and_then(Value::as_str) {
                                if !text.is_empty() {
                                    full_text.push_str(text);
                                    events.push(ProviderEvent::TextDelta {
                                        turn_id: turn.id.clone(),
                                        text: text.to_string(),
                                    });
                                }
                            }
                        }
                        Some("step_finish") => {
                            if let Some(t) = v.pointer("/part/tokens") {
                                let input = t.get("input").and_then(Value::as_u64).unwrap_or(0);
                                let output = t.get("output").and_then(Value::as_u64).unwrap_or(0);
                                let reasoning =
                                    t.get("reasoning").and_then(Value::as_u64).unwrap_or(0);
                                tokens = Some(tokens.unwrap_or(0) + input + output + reasoning);
                            }
                        }
                        Some("error") => {
                            final_error = Some(
                                v.pointer("/error/message")
                                    .or_else(|| v.get("message"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("opencode reported an error")
                                    .to_string(),
                            );
                        }
                        _ => {}
                    }
                }
                Ok(Incoming::Malformed(_)) => {}
                Ok(Incoming::Closed(_)) => break,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        if aborted {
            drop(io);
            return Ok(vec![ProviderEvent::TurnCompleted {
                turn_id: turn.id.clone(),
                status: ProviderTurnStatus::Cancelled,
                error: Some("cancelled".into()),
                summary: None,
            }]);
        }
        let status = loop {
            match io.child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        drop(io);
                        return Err(ProviderError::Timeout(timeout));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break None,
            }
        };
        let stderr = io.stderr_summary();
        let exit_ok = status.map(|s| s.success()).unwrap_or(false);
        let lower_err = final_error.as_deref().unwrap_or("").to_ascii_lowercase();
        let stderr_lower = stderr.to_ascii_lowercase();
        let combined = format!("{lower_err} {stderr_lower}");
        if combined.contains("rate limit") || combined.contains("429") {
            return Err(ProviderError::RateLimited(final_error.unwrap_or(stderr)));
        }
        if combined.contains("auth")
            && (combined.contains("required")
                || combined.contains("login")
                || combined.contains("not logged"))
        {
            return Err(ProviderError::NotAuthenticated(
                final_error.unwrap_or(stderr),
            ));
        }
        let (turn_status, error) = if let Some(err) = final_error {
            (ProviderTurnStatus::Failed, Some(err))
        } else if !exit_ok {
            (
                ProviderTurnStatus::Failed,
                Some(format!(
                    "opencode exited with {}: {}",
                    status
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "unknown status".into()),
                    stderr
                )),
            )
        } else {
            (ProviderTurnStatus::Completed, None)
        };
        events.push(ProviderEvent::TurnCompleted {
            turn_id: turn.id.clone(),
            status: turn_status,
            error,
            summary: Some(format!(
                "tokens={} chars={}",
                tokens.unwrap_or(0),
                full_text.len()
            )),
        });
        Ok(events)
    }

    fn respond_approval(
        &mut self,
        request_id: &str,
        _decision: ApprovalDecision,
    ) -> Result<(), ProviderError> {
        Err(ProviderError::UnknownApproval(request_id.to_string()))
    }

    fn usage(&mut self) -> Result<UsageSnapshot, ProviderError> {
        Ok(UsageSnapshot {
            available: false,
            limits: Vec::new(),
            note: Some("OpenCode does not expose subscription limit windows".into()),
        })
    }

    fn abort(&mut self, turn: &TurnHandle) -> Result<(), ProviderError> {
        if let Some(p) = self.pending.get(&turn.id) {
            p.aborted.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
}

pub struct ClaudeCodeProvider {
    config: CliAgentConfig,
    detection: Detection,
    next_session: u64,
    next_turn: u64,
    sessions: HashMap<String, SessionHandle>,
    server_sessions: HashMap<String, String>,
    pending: HashMap<String, PendingTurn>,
}

impl ClaudeCodeProvider {
    pub fn new(config: CliAgentConfig) -> Self {
        let detection = detection_for(&config);
        Self {
            config,
            detection,
            next_session: 0,
            next_turn: 0,
            sessions: HashMap::new(),
            server_sessions: HashMap::new(),
            pending: HashMap::new(),
        }
    }

    fn catalog(&self) -> Vec<ModelInfo> {
        let mut models = models_from_env(&self.config, self.id(), CostClass::Subscription);
        for m in &mut models {
            m.provider = self.id().to_string();
        }
        models
    }
}

impl Provider for ClaudeCodeProvider {
    fn id(&self) -> &str {
        "claude-code"
    }

    fn kind(&self) -> ProviderKind {
        ProviderKind::ClaudeCode
    }

    fn detect(&self) -> Detection {
        self.detection.clone()
    }

    fn auth_state(&mut self) -> AuthState {
        if self.detection.installed {
            AuthState::LoggedIn {
                account_type: "claude-code-cli".into(),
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
            approvals: false,
            local: false,
            subscription: true,
            paid_api: false,
            max_context: self.config.default_context_window,
        }
    }

    fn list_models(&mut self) -> Result<Vec<ModelInfo>, ProviderError> {
        if !self.detection.installed {
            return Err(ProviderError::NotInstalled("claude CLI not found".into()));
        }
        Ok(self.catalog())
    }

    fn start_session(&mut self, req: &SessionRequest) -> Result<SessionHandle, ProviderError> {
        self.next_session += 1;
        let id = format!("claude-session-{}", self.next_session);
        let handle = SessionHandle {
            id: id.clone(),
            provider: "claude-code".into(),
            thread_id: req.resume_thread_id.clone().or_else(|| Some(id.clone())),
            model: req.model.clone(),
            effort: req.effort.clone(),
            cwd: req.cwd.clone(),
        };
        if let Some(resume) = &req.resume_thread_id {
            self.server_sessions.insert(id.clone(), resume.clone());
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
        let turn_id = format!("claude-turn-{}", self.next_turn);
        self.pending.insert(
            turn_id.clone(),
            PendingTurn {
                req: req.clone(),
                session: session.id.clone(),
                aborted: Arc::new(AtomicBool::new(false)),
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
        let Some(pending) = self.pending.remove(&turn.id) else {
            return Ok(Vec::new());
        };
        if pending.aborted.load(Ordering::SeqCst) {
            return Ok(vec![ProviderEvent::TurnCompleted {
                turn_id: turn.id.clone(),
                status: ProviderTurnStatus::Cancelled,
                error: Some("cancelled".into()),
                summary: None,
            }]);
        }
        let mut args: Vec<String> = vec![
            "-p".into(),
            "--output-format".into(),
            "stream-json".into(),
            "--verbose".into(),
            "--model".into(),
            pending.req.model.clone(),
            "--effort".into(),
            pending.req.effort.clone(),
        ];
        if let Some(server_session) = self.server_sessions.get(&pending.session) {
            args.push("--resume".into());
            args.push(server_session.clone());
        }
        args.push(pending.req.prompt.clone());
        let mut cmd = spawn_spec(&self.config, &args);
        if let Some(cwd) = pending
            .req
            .cwd
            .as_ref()
            .or_else(|| self.sessions.get(&pending.session).map(|s| &s.cwd))
        {
            if cwd.is_dir() {
                cmd.current_dir(cwd);
            }
        }
        let mut io = ProcessIo::spawn_one_shot(cmd)?;
        let mut events = vec![ProviderEvent::TurnStarted {
            turn_id: turn.id.clone(),
        }];
        let mut emitted_text = String::new();
        let mut result_text: Option<String> = None;
        let mut is_error = false;
        let mut error_detail: Option<String> = None;
        let mut tokens: Option<u64> = None;
        let mut aborted = false;
        let deadline = Instant::now() + timeout;
        loop {
            if pending.aborted.load(Ordering::SeqCst) {
                aborted = true;
                break;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ProviderError::Timeout(timeout));
            }
            match io
                .rx
                .recv_timeout(remaining.min(Duration::from_millis(200)))
            {
                Ok(Incoming::Message(v)) => {
                    if let Some(sid) = v.get("session_id").and_then(Value::as_str) {
                        if !sid.is_empty()
                            && v.get("type").and_then(Value::as_str) == Some("system")
                        {
                            self.server_sessions
                                .insert(pending.session.clone(), sid.to_string());
                        }
                    }
                    match v.get("type").and_then(Value::as_str) {
                        Some("assistant") => {
                            if let Some(items) =
                                v.pointer("/message/content").and_then(Value::as_array)
                            {
                                for item in items {
                                    if item.get("type").and_then(Value::as_str) == Some("text") {
                                        if let Some(text) = item.get("text").and_then(Value::as_str)
                                        {
                                            if !text.is_empty() {
                                                emitted_text.push_str(text);
                                                events.push(ProviderEvent::TextDelta {
                                                    turn_id: turn.id.clone(),
                                                    text: text.to_string(),
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(usage) = v.pointer("/message/usage") {
                                let i = usage
                                    .get("input_tokens")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0);
                                let o = usage
                                    .get("output_tokens")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0);
                                tokens = Some(tokens.unwrap_or(0) + i + o);
                            }
                        }
                        Some("stream_event") => {
                            if let Some(text) = v
                                .pointer("/event/delta/text")
                                .and_then(Value::as_str)
                                .filter(|t| !t.is_empty())
                            {
                                emitted_text.push_str(text);
                                events.push(ProviderEvent::TextDelta {
                                    turn_id: turn.id.clone(),
                                    text: text.to_string(),
                                });
                            }
                        }
                        Some("result") => {
                            is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                            result_text = v
                                .get("result")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                            if let Some(usage) = v.get("usage") {
                                let i = usage
                                    .get("input_tokens")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0);
                                let o = usage
                                    .get("output_tokens")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0);
                                if i + o > 0 {
                                    tokens = Some(i + o);
                                }
                            }
                            if is_error {
                                error_detail = Some(
                                    v.get("subtype")
                                        .and_then(Value::as_str)
                                        .unwrap_or("result")
                                        .to_string(),
                                );
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Incoming::Malformed(_)) => {}
                Ok(Incoming::Closed(_)) => break,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        if aborted {
            drop(io);
            return Ok(vec![ProviderEvent::TurnCompleted {
                turn_id: turn.id.clone(),
                status: ProviderTurnStatus::Cancelled,
                error: Some("cancelled".into()),
                summary: None,
            }]);
        }
        let status = loop {
            match io.child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        drop(io);
                        return Err(ProviderError::Timeout(timeout));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break None,
            }
        };
        let stderr = io.stderr_summary();
        let exit_ok = status.map(|s| s.success()).unwrap_or(false);
        let combined = format!(
            "{} {} {}",
            result_text.as_deref().unwrap_or(""),
            error_detail.as_deref().unwrap_or(""),
            stderr
        )
        .to_ascii_lowercase();
        if combined.contains("rate limit") || combined.contains("429") {
            return Err(ProviderError::RateLimited(stderr));
        }
        if combined.contains("not logged in")
            || combined.contains("login required")
            || combined.contains("auth required")
        {
            return Err(ProviderError::NotAuthenticated(stderr));
        }
        // If only the final result carried text (no assistant events), emit it now.
        let mut final_text = emitted_text;
        if final_text.is_empty() && !is_error {
            if let Some(text) = result_text.as_deref() {
                if !text.is_empty() {
                    final_text = text.to_string();
                    events.push(ProviderEvent::TextDelta {
                        turn_id: turn.id.clone(),
                        text: final_text.clone(),
                    });
                }
            }
        }
        let (turn_status, error) = if is_error {
            (
                ProviderTurnStatus::Failed,
                Some(format!(
                    "claude reported error ({}): {}",
                    error_detail.as_deref().unwrap_or("result"),
                    result_text.as_deref().unwrap_or("")
                )),
            )
        } else if !exit_ok {
            (
                ProviderTurnStatus::Failed,
                Some(format!(
                    "claude exited with {}: {}",
                    status
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "unknown status".into()),
                    stderr
                )),
            )
        } else {
            (ProviderTurnStatus::Completed, None)
        };
        events.push(ProviderEvent::TurnCompleted {
            turn_id: turn.id.clone(),
            status: turn_status,
            error,
            summary: Some(format!(
                "tokens={} chars={}",
                tokens.unwrap_or(0),
                final_text.len()
            )),
        });
        Ok(events)
    }

    fn respond_approval(
        &mut self,
        request_id: &str,
        _decision: ApprovalDecision,
    ) -> Result<(), ProviderError> {
        Err(ProviderError::UnknownApproval(request_id.to_string()))
    }

    fn usage(&mut self) -> Result<UsageSnapshot, ProviderError> {
        Ok(UsageSnapshot {
            available: false,
            limits: Vec::new(),
            note: Some("Claude Code CLI does not expose limit windows to this provider".into()),
        })
    }

    fn abort(&mut self, turn: &TurnHandle) -> Result<(), ProviderError> {
        if let Some(p) = self.pending.get(&turn.id) {
            p.aborted.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
}
