//! OpenAI-compatible and local model provider (OpenRouter, DeepSeek, Ollama, LM Studio,
//! llama.cpp server, etc.) over blocking HTTP with SSE streaming.

use crate::discovery;
use crate::{
    ApprovalDecision, ApprovalKind, ApprovalRequest, AttachmentInput, AuthState, CostClass,
    Detection, ModelInfo, Provider, ProviderCapabilities, ProviderError, ProviderEvent,
    ProviderKind, ProviderTurnStatus, SessionHandle, SessionRequest, TurnHandle, TurnRequest,
    UsageSnapshot,
};
use base64::Engine;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct OpenAiCompatConfig {
    pub id: String,
    pub base_url: String,
    /// Key is injected from the OS credential store by the caller; never persisted in config.
    pub api_key: Option<String>,
    pub local: bool,
    pub paid_api: bool,
    pub supports_vision: bool,
    pub supports_tools: bool,
    pub default_context_window: u64,
    pub strength_hint: u8,
    pub request_timeout: Duration,
    pub system_prompt: Option<String>,
}

impl OpenAiCompatConfig {
    pub fn local(base_url: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: None,
            local: true,
            paid_api: false,
            supports_vision: false,
            supports_tools: true,
            default_context_window: 32_768,
            strength_hint: 2,
            request_timeout: Duration::from_secs(60),
            system_prompt: None,
        }
    }

    pub fn paid(
        base_url: impl Into<String>,
        id: impl Into<String>,
        api_key: Option<String>,
    ) -> Self {
        Self {
            id: id.into(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key,
            local: false,
            paid_api: true,
            supports_vision: true,
            supports_tools: true,
            default_context_window: 128_000,
            strength_hint: 4,
            request_timeout: Duration::from_secs(90),
            system_prompt: None,
        }
    }

    fn endpoint(&self, path: &str) -> String {
        format!(
            "{}/{}",
            self.base_url.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    }

    fn agent(&self) -> ureq::Agent {
        ureq::AgentBuilder::new()
            .timeout(self.request_timeout)
            .build()
    }

    pub fn validate(&self) -> Result<(), ProviderError> {
        let lower = self.base_url.to_ascii_lowercase();
        if !(lower.starts_with("http://") || lower.starts_with("https://")) {
            return Err(ProviderError::NotInstalled(format!(
                "invalid base_url for provider {}: {}",
                self.id, self.base_url
            )));
        }
        if lower.starts_with("http://")
            && !self.local
            && !lower.contains("127.0.0.1")
            && !lower.contains("localhost")
            && !lower.contains("[::1]")
        {
            return Err(ProviderError::NotInstalled(format!(
                "refusing plain http for non-local provider {}",
                self.id
            )));
        }
        Ok(())
    }
}

struct PendingTurn {
    req: TurnRequest,
    session_cwd: PathBuf,
    usage: Option<u64>,
}

pub struct OpenAiCompatProvider {
    config: OpenAiCompatConfig,
    session_seq: Arc<AtomicU64>,
    turn_seq: Arc<AtomicU64>,
    sessions: HashMap<String, SessionHandle>,
    pending: HashMap<String, PendingTurn>,
    aborted: HashMap<String, Arc<AtomicBool>>,
    detection: Detection,
}

impl OpenAiCompatProvider {
    pub fn new(config: OpenAiCompatConfig) -> Self {
        let detection = if config.local {
            Detection {
                installed: true,
                path: Some(PathBuf::from(&config.base_url)),
                channel: Some("local-openai-compatible".into()),
                notes: vec!["local OpenAI-compatible endpoint".into()],
                ..Default::default()
            }
        } else {
            let host = config
                .base_url
                .split('/')
                .nth(2)
                .unwrap_or(&config.base_url)
                .to_string();
            Detection {
                installed: true,
                path: None,
                channel: Some("openai-compatible".into()),
                notes: vec![format!("remote endpoint {host}")],
                ..Default::default()
            }
        };
        Self {
            config,
            session_seq: Arc::new(AtomicU64::new(0)),
            turn_seq: Arc::new(AtomicU64::new(0)),
            sessions: HashMap::new(),
            pending: HashMap::new(),
            aborted: HashMap::new(),
            detection,
        }
    }

    fn auth_header(&self) -> Option<String> {
        self.config.api_key.as_ref().map(|k| format!("Bearer {k}"))
    }

    fn model_from_id(&self, id: &str) -> ModelInfo {
        ModelInfo {
            id: id.to_string(),
            display_name: id.to_string(),
            provider: self.config.id.clone(),
            default_effort: "medium".into(),
            supported_efforts: vec!["low".into(), "medium".into(), "high".into()],
            context_window: self.config.default_context_window,
            supports_tools: self.config.supports_tools,
            supports_vision: self.config.supports_vision,
            input_modalities: if self.config.supports_vision {
                vec!["text".into(), "image".into()]
            } else {
                vec!["text".into()]
            },
            is_default: false,
            hidden: false,
            cost_class: if self.config.paid_api {
                CostClass::Metered
            } else {
                CostClass::Free
            },
            strength_hint: self.config.strength_hint,
        }
    }

    fn map_transport_error(&self, e: ureq::Error) -> ProviderError {
        match e {
            ureq::Error::Status(code, resp) => {
                let body = resp.into_string().unwrap_or_default();
                let message = serde_json::from_str::<Value>(&body)
                    .ok()
                    .and_then(|v| {
                        v.pointer("/error/message")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| {
                        let trimmed = body.trim();
                        if trimmed.is_empty() {
                            format!("HTTP {code}")
                        } else {
                            trimmed.chars().take(300).collect()
                        }
                    });
                match code {
                    429 => ProviderError::RateLimited(message),
                    401 | 403 => ProviderError::NotAuthenticated(message),
                    402 => ProviderError::LimitExhausted(message),
                    500..=599 => ProviderError::Overloaded(format!("HTTP {code}: {message}")),
                    404 | 405 => ProviderError::Unsupported(message),
                    _ => ProviderError::Rpc {
                        code: i64::from(code),
                        message,
                    },
                }
            }
            ureq::Error::Transport(t) => {
                let s = t.to_string();
                if s.to_ascii_lowercase().contains("timed out")
                    || s.to_ascii_lowercase().contains("timeout")
                {
                    ProviderError::Timeout(self.config.request_timeout)
                } else {
                    ProviderError::Io(format!("transport error: {s}"))
                }
            }
        }
    }

    fn build_user_content(&self, req: &TurnRequest) -> Value {
        let supports_images = !req.attachments.is_empty() && self.config.supports_vision;
        if !supports_images {
            return Value::String(req.prompt.clone());
        }
        let mut parts = vec![json!({"type": "text", "text": req.prompt})];
        for AttachmentInput {
            local_path,
            mime_type,
        } in &req.attachments
        {
            if !mime_type.starts_with("image/") {
                continue;
            }
            if let Ok(bytes) = std::fs::read(local_path) {
                if bytes.len() <= 8 * 1024 * 1024 {
                    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
                    parts.push(json!({
                        "type": "image_url",
                        "image_url": {"url": format!("data:{mime_type};base64,{encoded}")}
                    }));
                }
            }
        }
        Value::Array(parts)
    }
}

impl Provider for OpenAiCompatProvider {
    fn id(&self) -> &str {
        &self.config.id
    }

    fn kind(&self) -> ProviderKind {
        if self.config.local {
            ProviderKind::Local
        } else {
            ProviderKind::OpenAiCompat
        }
    }

    fn detect(&self) -> Detection {
        self.detection.clone()
    }

    fn auth_state(&mut self) -> AuthState {
        if self.config.local {
            AuthState::LoggedIn {
                account_type: "local".into(),
                plan: None,
            }
        } else if self
            .config
            .api_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty())
        {
            AuthState::LoggedIn {
                account_type: "api_key".into(),
                plan: None,
            }
        } else {
            AuthState::NotLoggedIn
        }
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            streaming: true,
            tools: self.config.supports_tools,
            vision: self.config.supports_vision,
            approvals: false,
            local: self.config.local,
            subscription: false,
            paid_api: self.config.paid_api,
            max_context: self.config.default_context_window,
        }
    }

    fn list_models(&mut self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.config.validate()?;
        let url = self.config.endpoint("models");
        let mut req = self.config.agent().get(&url);
        if let Some(auth) = self.auth_header() {
            req = req.set("Authorization", &auth);
        }
        let resp = req.call().map_err(|e| self.map_transport_error(e))?;
        let value: Value = resp
            .into_json()
            .map_err(|e| ProviderError::Protocol(format!("invalid /models JSON: {e}")))?;
        let Some(data) = value.get("data").and_then(Value::as_array) else {
            return Err(ProviderError::Protocol(
                "/models response missing data array".into(),
            ));
        };
        let mut models = Vec::new();
        for item in data {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                let mut model = self.model_from_id(id);
                if let Some(ctx) = item
                    .get("context_length")
                    .or_else(|| item.get("context_window"))
                    .or_else(|| item.pointer("/top_provider/context_length"))
                    .and_then(Value::as_u64)
                {
                    model.context_window = ctx;
                }
                if let Some(mods) = item
                    .get("architecture")
                    .and_then(|a| a.get("input_modalities"))
                {
                    if let Some(arr) = mods.as_array() {
                        model.supports_vision = arr.iter().any(|m| m.as_str() == Some("image"));
                        model.input_modalities = arr
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect();
                    }
                }
                if model.supports_vision && !model.input_modalities.iter().any(|m| m == "image") {
                    model.input_modalities.push("image".into());
                }
                models.push(model);
            }
        }
        models.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(models)
    }

    fn start_session(&mut self, req: &SessionRequest) -> Result<SessionHandle, ProviderError> {
        let seq = self.session_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let id = format!("{}-session-{seq}", self.config.id);
        let handle = SessionHandle {
            id: id.clone(),
            provider: self.config.id.clone(),
            thread_id: Some(id.clone()),
            model: req.model.clone(),
            effort: req.effort.clone(),
            cwd: req.cwd.clone(),
        };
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
        self.config.validate()?;
        let seq = self.turn_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let turn_id = format!("{}-turn-{seq}", self.config.id);
        let cwd = req.cwd.clone().unwrap_or_else(|| session.cwd.clone());
        self.aborted
            .insert(turn_id.clone(), Arc::new(AtomicBool::new(false)));
        self.pending.insert(
            turn_id.clone(),
            PendingTurn {
                req: req.clone(),
                session_cwd: cwd,
                usage: None,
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
        _timeout: Duration,
    ) -> Result<Vec<ProviderEvent>, ProviderError> {
        let Some(pending) = self.pending.remove(&turn.id) else {
            return Ok(Vec::new());
        };
        let aborted = self.aborted.get(&turn.id).cloned().unwrap_or_default();
        if aborted.load(Ordering::SeqCst) {
            return Ok(vec![ProviderEvent::TurnCompleted {
                turn_id: turn.id.clone(),
                status: ProviderTurnStatus::Cancelled,
                error: Some("cancelled".into()),
                summary: None,
            }]);
        }
        let mut messages: Vec<Value> = Vec::new();
        if let Some(sys) = &self.config.system_prompt {
            messages.push(json!({"role": "system", "content": sys}));
        }
        messages.push(json!({"role": "user", "content": self.build_user_content(&pending.req)}));
        let body = json!({
            "model": pending.req.model,
            "messages": messages,
            "stream": true
        });
        let url = self.config.endpoint("chat/completions");
        let mut request = self
            .config
            .agent()
            .post(&url)
            .set("Content-Type", "application/json");
        if let Some(auth) = self.auth_header() {
            request = request.set("Authorization", &auth);
        }
        let resp = match request.send_json(body) {
            Ok(r) => r,
            Err(e) => return Err(self.map_transport_error(e)),
        };
        let mut events = vec![ProviderEvent::TurnStarted {
            turn_id: turn.id.clone(),
        }];
        let start = Instant::now();
        let mut full_text = String::new();
        let mut usage_opt: Option<u64> = pending.usage;
        let reader = BufReader::new(resp.into_reader());
        let mut finished_reason: Option<String> = None;
        for line in reader.lines() {
            let line = line.map_err(|e| ProviderError::Io(format!("SSE read failed: {e}")))?;
            let trimmed = line.trim();
            if trimmed.is_empty() || !trimmed.starts_with("data:") {
                continue;
            }
            let data = trimmed.trim_start_matches("data:").trim();
            if data == "[DONE]" {
                break;
            }
            let chunk: Value = match serde_json::from_str(data) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if let Some(err) = chunk.get("error") {
                let msg = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("provider stream error")
                    .to_string();
                let lower = msg.to_lowercase();
                if lower.contains("rate limit") || lower.contains("429") {
                    return Err(ProviderError::RateLimited(msg));
                }
                if lower.contains("context length") || lower.contains("maximum context") {
                    return Err(ProviderError::Protocol(msg));
                }
                return Err(ProviderError::Rpc {
                    code: -32000,
                    message: msg,
                });
            }
            if let Some(u) = chunk.get("usage") {
                if let Some(total) = u.get("total_tokens").and_then(Value::as_u64) {
                    usage_opt = Some(total);
                }
            }
            if let Some(choice) = chunk.pointer("/choices/0") {
                if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                    finished_reason = Some(reason.to_string());
                }
                if let Some(content) = choice.pointer("/delta/content").and_then(Value::as_str) {
                    if !content.is_empty() {
                        full_text.push_str(content);
                        events.push(ProviderEvent::TextDelta {
                            turn_id: turn.id.clone(),
                            text: content.to_string(),
                        });
                    }
                }
                if let Some(content) = choice.pointer("/message/content").and_then(Value::as_str) {
                    if !content.is_empty() && full_text.is_empty() {
                        full_text.push_str(content);
                        events.push(ProviderEvent::TextDelta {
                            turn_id: turn.id.clone(),
                            text: content.to_string(),
                        });
                    }
                }
            }
            if aborted.load(Ordering::SeqCst) {
                break;
            }
        }
        let _ = (pending.session_cwd, start);
        let status = if aborted.load(Ordering::SeqCst) {
            ProviderTurnStatus::Cancelled
        } else if finished_reason.as_deref() == Some("length") {
            ProviderTurnStatus::Failed
        } else {
            ProviderTurnStatus::Completed
        };
        let is_failed = status == ProviderTurnStatus::Failed;
        events.push(ProviderEvent::TurnCompleted {
            turn_id: turn.id.clone(),
            status,
            error: if is_failed {
                Some("response truncated (finish_reason=length)".into())
            } else {
                None
            },
            summary: usage_opt.map(|u| format!("tokens={u}")),
        });
        self.aborted.remove(&turn.id);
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
            note: Some(
                "OpenAI-compatible endpoints do not expose subscription limit windows".into(),
            ),
        })
    }

    fn abort(&mut self, turn: &TurnHandle) -> Result<(), ProviderError> {
        if let Some(flag) = self.aborted.get(&turn.id) {
            flag.store(true, Ordering::SeqCst);
            Ok(())
        } else {
            Ok(())
        }
    }
}

/// Probe common local OpenAI-compatible ports with a short TCP connect timeout.
pub fn probe_local_endpoints(timeout: Duration) -> Vec<(String, u16, bool)> {
    let mut out = Vec::new();
    for (name, port) in [
        ("ollama", 11434u16),
        ("lm-studio", 1234u16),
        ("llama-cpp", 8080u16),
    ] {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let open = std::net::TcpStream::connect_timeout(&addr, timeout).is_ok();
        out.push((name.to_string(), port, open));
    }
    out
}

/// Find a runnable OpenAI-compatible local endpoint by probing standard ports.
pub fn discover_local_endpoint(timeout: Duration) -> Option<OpenAiCompatConfig> {
    for (name, port, open) in probe_local_endpoints(timeout) {
        if open {
            return Some(OpenAiCompatConfig::local(
                format!("http://127.0.0.1:{port}/v1"),
                name,
            ));
        }
    }
    None
}

/// Build a detection record for a CLI executable without spawning it as a provider.
pub fn detect_cli_executable(name: &str) -> Detection {
    discovery::detect_command(std::path::Path::new(name))
}

/// Unused placeholders documenting provider capabilities; kept private.
#[allow(dead_code)]
fn _type_checks() {
    let _ = ApprovalKind::Permissions;
    let _ = ApprovalRequest {
        id: String::new(),
        kind: ApprovalKind::Permissions,
        summary: String::new(),
        details: String::new(),
        command: None,
        cwd: None,
        diff: None,
        raw_params: Value::Null,
    };
}
