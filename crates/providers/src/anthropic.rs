//! Anthropic Messages API provider over blocking HTTP with SSE streaming.
//!
//! This is a plain chat backend: there is no tool-call loop and no approval flow. The provider
//! sends one user message per turn and streams the assistant text back. Model ids are runtime
//! data (fetched from `/models` or supplied by the caller), never hard-coded here.

use crate::{
    ApprovalDecision, AttachmentInput, AuthState, CostClass, Detection, ModelInfo, Provider,
    ProviderCapabilities, ProviderError, ProviderEvent, ProviderKind, ProviderTurnStatus,
    SessionHandle, SessionRequest, TurnHandle, TurnRequest, UsageSnapshot,
};
use base64::Engine;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const ANTHROPIC_VERSION: &str = "2023-06-01";

#[derive(Debug, Clone)]
pub struct AnthropicConfig {
    pub id: String,
    pub base_url: String,
    /// Key is injected from the OS credential store by the caller; never persisted in config.
    pub api_key: Option<String>,
    pub request_timeout: Duration,
    pub default_context_window: u64,
    pub max_tokens: u32,
    pub system_prompt: Option<String>,
}

impl AnthropicConfig {
    pub fn new(id: impl Into<String>, api_key: Option<String>) -> Self {
        Self {
            id: id.into(),
            base_url: "https://api.anthropic.com/v1".into(),
            api_key,
            request_timeout: Duration::from_secs(90),
            default_context_window: 200_000,
            max_tokens: 4096,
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

    /// Require HTTPS, except for loopback HTTP used by local test servers.
    pub fn validate(&self) -> Result<(), ProviderError> {
        let lower = self.base_url.to_ascii_lowercase();
        if lower.starts_with("https://") {
            return Ok(());
        }
        if lower.starts_with("http://")
            && (lower.contains("127.0.0.1")
                || lower.contains("localhost")
                || lower.contains("[::1]"))
        {
            return Ok(());
        }
        Err(ProviderError::NotInstalled(format!(
            "invalid base_url for provider {}: {} (https required, except loopback http)",
            self.id, self.base_url
        )))
    }
}

struct PendingTurn {
    req: TurnRequest,
    session_cwd: PathBuf,
}

pub struct AnthropicProvider {
    config: AnthropicConfig,
    session_seq: Arc<AtomicU64>,
    turn_seq: Arc<AtomicU64>,
    sessions: HashMap<String, SessionHandle>,
    pending: HashMap<String, PendingTurn>,
    aborted: HashMap<String, Arc<AtomicBool>>,
    detection: Detection,
}

impl AnthropicProvider {
    pub fn new(config: AnthropicConfig) -> Self {
        let host = config
            .base_url
            .split('/')
            .nth(2)
            .unwrap_or(&config.base_url)
            .to_string();
        let detection = Detection {
            installed: true,
            path: None,
            channel: Some("anthropic-messages".into()),
            notes: vec![format!("Anthropic Messages API endpoint {host}")],
            ..Default::default()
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

    fn api_key(&self) -> Option<&str> {
        self.config
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
    }

    fn model_from_id(&self, id: &str) -> ModelInfo {
        ModelInfo {
            id: id.to_string(),
            display_name: id.to_string(),
            provider: self.config.id.clone(),
            default_effort: "medium".into(),
            supported_efforts: vec!["low".into(), "medium".into(), "high".into()],
            context_window: self.config.default_context_window,
            supports_tools: true,
            supports_vision: true,
            input_modalities: vec!["text".into(), "image".into()],
            is_default: false,
            hidden: false,
            cost_class: CostClass::Metered,
            strength_hint: 4,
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
                let lower = s.to_ascii_lowercase();
                if lower.contains("timed out") || lower.contains("timeout") {
                    ProviderError::Timeout(self.config.request_timeout)
                } else {
                    ProviderError::Io(format!("transport error: {s}"))
                }
            }
        }
    }

    fn map_stream_error(err: &Value) -> ProviderError {
        let err_type = err.get("type").and_then(Value::as_str).unwrap_or("");
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("provider stream error")
            .to_string();
        let lower = format!("{err_type} {message}").to_ascii_lowercase();
        if lower.contains("rate_limit") || lower.contains("429") {
            ProviderError::RateLimited(message)
        } else if lower.contains("authentication")
            || lower.contains("permission")
            || lower.contains("401")
            || lower.contains("invalid x-api-key")
        {
            ProviderError::NotAuthenticated(message)
        } else if lower.contains("billing")
            || lower.contains("402")
            || lower.contains("quota")
            || lower.contains("credit")
        {
            ProviderError::LimitExhausted(message)
        } else if lower.contains("overloaded") || lower.contains("529") || lower.contains("500") {
            ProviderError::Overloaded(message)
        } else {
            ProviderError::Rpc {
                code: -32000,
                message,
            }
        }
    }

    fn build_user_content(&self, req: &TurnRequest) -> Value {
        let images: Vec<&AttachmentInput> = req
            .attachments
            .iter()
            .filter(|a| a.mime_type.starts_with("image/"))
            .collect();
        if images.is_empty() {
            return Value::String(req.prompt.clone());
        }
        let mut parts = vec![json!({"type": "text", "text": req.prompt})];
        for AttachmentInput {
            local_path,
            mime_type,
        } in images
        {
            if let Ok(bytes) = std::fs::read(local_path) {
                if bytes.len() <= 8 * 1024 * 1024 {
                    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
                    parts.push(json!({
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": mime_type,
                            "data": encoded
                        }
                    }));
                }
            }
        }
        Value::Array(parts)
    }
}

impl Provider for AnthropicProvider {
    fn id(&self) -> &str {
        &self.config.id
    }

    fn kind(&self) -> ProviderKind {
        ProviderKind::Anthropic
    }

    fn detect(&self) -> Detection {
        self.detection.clone()
    }

    fn auth_state(&mut self) -> AuthState {
        if self.api_key().is_some() {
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
            tools: true,
            vision: true,
            approvals: false,
            local: false,
            subscription: false,
            paid_api: true,
            max_context: self.config.default_context_window,
        }
    }

    fn list_models(&mut self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.config.validate()?;
        let url = self.config.endpoint("models");
        let mut request = self
            .config
            .agent()
            .get(&url)
            .set("anthropic-version", ANTHROPIC_VERSION);
        if let Some(key) = self.api_key() {
            request = request.set("x-api-key", key);
        }
        let resp = request.call().map_err(|e| self.map_transport_error(e))?;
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
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            let mut model = self.model_from_id(id);
            if let Some(name) = item.get("display_name").and_then(Value::as_str) {
                if !name.trim().is_empty() {
                    model.display_name = name.to_string();
                }
            }
            if let Some(ctx) = item
                .get("max_input_tokens")
                .or_else(|| item.get("context_window"))
                .or_else(|| item.get("context_length"))
                .and_then(Value::as_u64)
            {
                model.context_window = ctx;
            }
            models.push(model);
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
            self.aborted.remove(&turn.id);
            return Ok(vec![ProviderEvent::TurnCompleted {
                turn_id: turn.id.clone(),
                status: ProviderTurnStatus::Cancelled,
                error: Some("cancelled".into()),
                summary: None,
            }]);
        }
        let _ = &pending.session_cwd;

        let mut body = json!({
            "model": pending.req.model,
            "max_tokens": self.config.max_tokens,
            "stream": true,
            "messages": [{
                "role": "user",
                "content": self.build_user_content(&pending.req)
            }]
        });
        if let Some(system) = &self.config.system_prompt {
            if let Some(obj) = body.as_object_mut() {
                obj.insert("system".into(), Value::String(system.clone()));
            }
        }
        let url = self.config.endpoint("messages");
        let mut request = self
            .config
            .agent()
            .post(&url)
            .set("content-type", "application/json")
            .set("anthropic-version", ANTHROPIC_VERSION);
        if let Some(key) = self.api_key() {
            request = request.set("x-api-key", key);
        }
        let resp = match request.send_json(body) {
            Ok(r) => r,
            Err(e) => return Err(self.map_transport_error(e)),
        };

        let mut events = vec![ProviderEvent::TurnStarted {
            turn_id: turn.id.clone(),
        }];
        let mut input_tokens: Option<u64> = None;
        let mut output_tokens: Option<u64> = None;
        let mut saw_stop = false;
        let reader = BufReader::new(resp.into_reader());
        for line in reader.lines() {
            if aborted.load(Ordering::SeqCst) {
                break;
            }
            let line = line.map_err(|e| ProviderError::Io(format!("SSE read failed: {e}")))?;
            let trimmed = line.trim();
            if !trimmed.starts_with("data:") {
                continue;
            }
            let data = trimmed.trim_start_matches("data:").trim();
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            let chunk: Value = match serde_json::from_str(data) {
                Ok(v) => v,
                Err(_) => continue,
            };
            match chunk.get("type").and_then(Value::as_str) {
                Some("message_start") => {
                    if let Some(t) = chunk
                        .pointer("/message/usage/input_tokens")
                        .and_then(Value::as_u64)
                    {
                        input_tokens = Some(t);
                    }
                }
                Some("content_block_delta") => {
                    if chunk.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta") {
                        if let Some(text) = chunk.pointer("/delta/text").and_then(Value::as_str) {
                            if !text.is_empty() {
                                events.push(ProviderEvent::TextDelta {
                                    turn_id: turn.id.clone(),
                                    text: text.to_string(),
                                });
                            }
                        }
                    }
                }
                Some("message_delta") => {
                    if let Some(t) = chunk
                        .pointer("/usage/output_tokens")
                        .and_then(Value::as_u64)
                    {
                        output_tokens = Some(t);
                    }
                }
                Some("message_stop") => {
                    saw_stop = true;
                    break;
                }
                Some("error") => {
                    let err = chunk.get("error").cloned().unwrap_or(Value::Null);
                    return Err(Self::map_stream_error(&err));
                }
                _ => {}
            }
        }

        let was_aborted = aborted.load(Ordering::SeqCst);
        let tokens = match (input_tokens, output_tokens) {
            (Some(i), Some(o)) => Some(i + o),
            (Some(i), None) => Some(i),
            (None, Some(o)) => Some(o),
            (None, None) => None,
        };
        let _ = saw_stop;
        let status = if was_aborted {
            ProviderTurnStatus::Cancelled
        } else {
            ProviderTurnStatus::Completed
        };
        events.push(ProviderEvent::TurnCompleted {
            turn_id: turn.id.clone(),
            status,
            error: if was_aborted {
                Some("cancelled".into())
            } else {
                None
            },
            summary: tokens.map(|t| format!("tokens={t}")),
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
            note: Some("Anthropic API keys do not expose subscription limit windows".into()),
        })
    }

    fn abort(&mut self, turn: &TurnHandle) -> Result<(), ProviderError> {
        if let Some(flag) = self.aborted.get(&turn.id) {
            flag.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
}
