//! Google Antigravity CLI provider (`agy`).
//!
//! Headless turns run as `agy -p "<prompt>" --output-format json --model <model> [--effort ...]
//! [--conversation <id>]` and print one JSON envelope on stdout. The CLI is a subscription-backed
//! agent, so this provider emits completion text only: no tool-call loop and no approvals. Model
//! ids are runtime data from `agy models` (or `HIVE_ANTIGRAVITY_MODELS`), never hard-coded.

use crate::discovery;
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
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct AntigravityConfig {
    pub command: PathBuf,
    /// Arguments inserted before provider-specific arguments (e.g. a script path for tests).
    pub args_prefix: Vec<String>,
    pub request_timeout: Duration,
    pub default_context_window: u64,
}

impl AntigravityConfig {
    pub fn real() -> Self {
        Self {
            command: std::env::var_os("HIVE_ANTIGRAVITY_BIN")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("agy")),
            args_prefix: Vec::new(),
            request_timeout: Duration::from_secs(600),
            default_context_window: 200_000,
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

fn spawn_spec(config: &AntigravityConfig, args: &[String]) -> Command {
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

/// Run a short-lived command (model listing) to completion with a timeout.
fn run_to_completion(
    config: &AntigravityConfig,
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

fn push_id(out: &mut Vec<String>, id: &str) {
    let id = id.trim();
    if id.is_empty() || id.len() > 256 || out.iter().any(|existing| existing == id) {
        return;
    }
    out.push(id.to_string());
}

fn collect_model_ids(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(s) => push_id(out, s),
        Value::Array(items) => {
            for item in items {
                collect_model_ids(item, out);
            }
        }
        Value::Object(map) => {
            if let Some(id) = map.get("id").and_then(Value::as_str) {
                push_id(out, id);
                return;
            }
            if let Some(name) = map.get("name").and_then(Value::as_str) {
                push_id(out, name);
                return;
            }
            for key in ["models", "data", "items"] {
                if let Some(inner) = map.get(key) {
                    collect_model_ids(inner, out);
                }
            }
        }
        _ => {}
    }
}

fn parse_models_output(stdout: &str) -> Vec<String> {
    let mut out = Vec::new();
    let trimmed = stdout.trim();
    if !trimmed.is_empty() {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            collect_model_ids(&value, &mut out);
            if !out.is_empty() {
                return out;
            }
        }
    }
    // Fallback: plain lines, first whitespace-separated token, skipping flags/comments.
    for line in stdout.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('-') || line.starts_with('#') {
            continue;
        }
        if let Some(token) = line.split_whitespace().next() {
            push_id(&mut out, token);
        }
    }
    out
}

struct PendingTurn {
    req: TurnRequest,
    session: String,
    aborted: Arc<AtomicBool>,
}

pub struct AntigravityProvider {
    config: AntigravityConfig,
    detection: Detection,
    next_session: u64,
    next_turn: u64,
    sessions: HashMap<String, SessionHandle>,
    /// Session id -> Antigravity conversation id (used for `--conversation` on later turns).
    conversations: HashMap<String, String>,
    pending: HashMap<String, PendingTurn>,
}

impl AntigravityProvider {
    pub fn new(config: AntigravityConfig) -> Self {
        let detection = discovery::detect_command(&config.command);
        Self {
            config,
            detection,
            next_session: 0,
            next_turn: 0,
            sessions: HashMap::new(),
            conversations: HashMap::new(),
            pending: HashMap::new(),
        }
    }

    fn model_info(&self, id: &str, is_default: bool) -> ModelInfo {
        ModelInfo {
            id: id.to_string(),
            display_name: id.to_string(),
            provider: "antigravity".into(),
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

    fn models_from_ids(&self, ids: Vec<String>) -> Vec<ModelInfo> {
        ids.into_iter()
            .enumerate()
            .map(|(idx, id)| self.model_info(&id, idx == 0))
            .collect()
    }
}

impl Provider for AntigravityProvider {
    fn id(&self) -> &str {
        "antigravity"
    }

    fn kind(&self) -> ProviderKind {
        ProviderKind::Antigravity
    }

    fn detect(&self) -> Detection {
        self.detection.clone()
    }

    fn auth_state(&mut self) -> AuthState {
        if self.detection.installed {
            AuthState::LoggedIn {
                account_type: "antigravity-cli".into(),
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
        if let Ok(raw) = std::env::var("HIVE_ANTIGRAVITY_MODELS") {
            let ids: Vec<String> = raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            if !ids.is_empty() {
                return Ok(self.models_from_ids(ids));
            }
        }
        if !self.detection.installed {
            return Err(ProviderError::NotInstalled(
                "Antigravity CLI (agy) not found".into(),
            ));
        }
        let args = vec![
            "models".to_string(),
            "--output-format".to_string(),
            "json".to_string(),
        ];
        let (ok, stdout, stderr) = run_to_completion(&self.config, &args, Duration::from_secs(20))?;
        if !ok {
            return Err(ProviderError::ProcessExited(format!(
                "agy models failed: {}",
                stderr.trim()
            )));
        }
        Ok(self.models_from_ids(parse_models_output(&stdout)))
    }

    fn start_session(&mut self, req: &SessionRequest) -> Result<SessionHandle, ProviderError> {
        self.next_session += 1;
        let id = format!("antigravity-session-{}", self.next_session);
        let handle = SessionHandle {
            id: id.clone(),
            provider: "antigravity".into(),
            thread_id: req.resume_thread_id.clone().or_else(|| Some(id.clone())),
            model: req.model.clone(),
            effort: req.effort.clone(),
            cwd: req.cwd.clone(),
        };
        if let Some(resume) = &req.resume_thread_id {
            self.conversations.insert(id.clone(), resume.clone());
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
        let turn_id = format!("antigravity-turn-{}", self.next_turn);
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
        let timeout = timeout.min(self.config.request_timeout);
        let mut args: Vec<String> = vec![
            "-p".into(),
            pending.req.prompt.clone(),
            "--output-format".into(),
            "json".into(),
            "--model".into(),
            pending.req.model.clone(),
        ];
        let effort = pending.req.effort.trim();
        if !effort.is_empty() {
            args.push("--effort".into());
            args.push(effort.to_string());
        }
        if let Some(conversation) = self.conversations.get(&pending.session) {
            args.push("--conversation".into());
            args.push(conversation.clone());
        }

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
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| ProviderError::Spawn(format!("{}: {e}", self.config.command.display())))?;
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

        let deadline = Instant::now() + timeout;
        let mut aborted = false;
        let status = loop {
            if pending.aborted.load(Ordering::SeqCst) {
                aborted = true;
                guard.terminate();
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        guard.terminate();
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = out_thread.join();
                        let _ = err_thread.join();
                        return Err(ProviderError::Timeout(timeout));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break None,
            }
        };
        let stdout = out_thread.join().unwrap_or_default();
        let stderr = err_thread.join().unwrap_or_default();

        let mut events = vec![ProviderEvent::TurnStarted {
            turn_id: turn.id.clone(),
        }];
        if aborted {
            events.push(ProviderEvent::TurnCompleted {
                turn_id: turn.id.clone(),
                status: ProviderTurnStatus::Cancelled,
                error: Some("cancelled".into()),
                summary: None,
            });
            return Ok(events);
        }

        let exit_ok = status.map(|s| s.success()).unwrap_or(false);
        let envelope: Option<Value> = serde_json::from_str(stdout.trim()).ok();
        let Some(envelope) = envelope else {
            let combined = stderr.to_ascii_lowercase();
            if combined.contains("auth") || combined.contains("login") {
                return Err(ProviderError::NotAuthenticated(stderr));
            }
            if combined.contains("rate limit")
                || combined.contains("quota")
                || combined.contains("429")
            {
                return Err(ProviderError::RateLimited(stderr));
            }
            let error = if !exit_ok {
                format!(
                    "agy exited with {}: {}",
                    status
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "unknown status".into()),
                    stderr.trim()
                )
            } else {
                let preview: String = stdout.trim().chars().take(300).collect();
                format!("invalid JSON envelope from agy: {preview}")
            };
            events.push(ProviderEvent::TurnCompleted {
                turn_id: turn.id.clone(),
                status: ProviderTurnStatus::Failed,
                error: Some(error),
                summary: None,
            });
            return Ok(events);
        };

        if let Some(conversation) = envelope.get("conversation_id").and_then(Value::as_str) {
            if !conversation.trim().is_empty() {
                self.conversations
                    .insert(pending.session.clone(), conversation.to_string());
            }
        }
        let status_text = envelope
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();
        let response = envelope
            .get("response")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let error = envelope.get("error").and_then(|e| {
            e.as_str()
                .map(str::to_string)
                .or_else(|| e.get("message").and_then(Value::as_str).map(str::to_string))
        });
        let tokens = envelope
            .pointer("/usage/total_tokens")
            .and_then(Value::as_u64)
            .or_else(|| {
                let input = envelope
                    .pointer("/usage/input_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let output = envelope
                    .pointer("/usage/output_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let thinking = envelope
                    .pointer("/usage/thinking_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                (input + output + thinking > 0).then_some(input + output + thinking)
            });

        let combined = format!("{} {} {}", error.as_deref().unwrap_or(""), stderr, response)
            .to_ascii_lowercase();
        if combined.contains("auth") || combined.contains("login") {
            return Err(ProviderError::NotAuthenticated(error.unwrap_or(stderr)));
        }
        if combined.contains("rate limit") || combined.contains("quota") || combined.contains("429")
        {
            return Err(ProviderError::RateLimited(error.unwrap_or(stderr)));
        }

        let summary = tokens.map(|t| format!("tokens={t}"));
        let (turn_status, turn_error) = match status_text.as_str() {
            "SUCCESS" => {
                if !response.is_empty() {
                    events.push(ProviderEvent::TextDelta {
                        turn_id: turn.id.clone(),
                        text: response.clone(),
                    });
                }
                (ProviderTurnStatus::Completed, None)
            }
            "CANCELED" | "CANCELLED" => (
                ProviderTurnStatus::Cancelled,
                Some(error.unwrap_or_else(|| "cancelled".into())),
            ),
            "ERROR" | "INVALID" | "INTERRUPTED" | "FAILED" => (
                ProviderTurnStatus::Failed,
                Some(error.unwrap_or_else(|| {
                    if exit_ok {
                        format!("antigravity status {status_text}")
                    } else {
                        format!(
                            "agy exited with {}",
                            status
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| "unknown status".into())
                        )
                    }
                })),
            ),
            "" if exit_ok => {
                if !response.is_empty() {
                    events.push(ProviderEvent::TextDelta {
                        turn_id: turn.id.clone(),
                        text: response,
                    });
                }
                (ProviderTurnStatus::Completed, None)
            }
            other => (
                ProviderTurnStatus::Failed,
                Some(format!(
                    "antigravity returned status {}",
                    if other.is_empty() { "unknown" } else { other }
                )),
            ),
        };
        events.push(ProviderEvent::TurnCompleted {
            turn_id: turn.id.clone(),
            status: turn_status,
            error: turn_error,
            summary,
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
            note: Some("Antigravity CLI does not expose subscription limit windows".into()),
        })
    }

    fn abort(&mut self, turn: &TurnHandle) -> Result<(), ProviderError> {
        if let Some(p) = self.pending.get(&turn.id) {
            p.aborted.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
}
