//! In-process deterministic fake provider for CLI demos, core tests and chaos tests.

use crate::{
    ApprovalDecision, ApprovalKind, ApprovalRequest, AuthState, CostClass, Detection, ModelInfo,
    Provider, ProviderCapabilities, ProviderError, ProviderEvent, ProviderKind, ProviderTurnStatus,
    SessionHandle, SessionRequest, TurnHandle, TurnRequest, UsageSnapshot,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Default)]
pub enum FakeBehavior {
    Happy {
        response: String,
    },
    #[default]
    Echo,
    NeedsApproval {
        command: String,
        allow_response: String,
        deny_response: String,
    },
    Slow {
        delay: Duration,
        response: String,
    },
    /// Writes a unique file `<cwd>/<dir>/<hash-of-prompt>.txt` then completes (for swarm/merge tests).
    WriteUnique {
        dir: String,
        response: String,
    },
    RateLimit,
    LimitExhausted,
    Fail(String),
}

#[derive(Debug, Clone, Default)]
pub struct FakeScript {
    pub behaviors: VecDeque<FakeBehavior>,
}

impl FakeScript {
    pub fn new(behaviors: impl IntoIterator<Item = FakeBehavior>) -> Self {
        Self {
            behaviors: behaviors.into_iter().collect(),
        }
    }
}

#[derive(Debug, Clone)]
struct ActiveTurn {
    turn_id: String,
    prompt: String,
    behavior: FakeBehavior,
    stage: TurnStage,
    cancelled: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum TurnStage {
    Fresh,
    AwaitingApproval(String),
    AfterApproval(bool),
    Finished,
}

fn default_models() -> Vec<ModelInfo> {
    vec![
        ModelInfo {
            id: "fake-fast".into(),
            display_name: "Fake Fast".into(),
            provider: "fake".into(),
            default_effort: "medium".into(),
            supported_efforts: vec!["low".into(), "medium".into()],
            context_window: 128_000,
            supports_tools: true,
            supports_vision: false,
            input_modalities: vec!["text".into()],
            is_default: false,
            hidden: false,
            cost_class: CostClass::Subscription,
            strength_hint: 2,
        },
        ModelInfo {
            id: "fake-deep".into(),
            display_name: "Fake Deep".into(),
            provider: "fake".into(),
            default_effort: "medium".into(),
            supported_efforts: vec!["low".into(), "medium".into(), "high".into()],
            context_window: 200_000,
            supports_tools: true,
            supports_vision: true,
            input_modalities: vec!["text".into(), "image".into()],
            is_default: true,
            hidden: false,
            cost_class: CostClass::Subscription,
            strength_hint: 4,
        },
    ]
}

pub struct FakeProvider {
    id: String,
    kind: ProviderKind,
    models: Vec<ModelInfo>,
    script: VecDeque<FakeBehavior>,
    default_behavior: FakeBehavior,
    usage: UsageSnapshot,
    auth: AuthState,
    caps: ProviderCapabilities,
    session_seq: u64,
    turn_seq: u64,
    sessions: HashMap<String, SessionHandle>,
    turns: HashMap<String, ActiveTurn>,
    completed: HashSet<String>,
    pub history: Vec<TurnRequest>,
}

impl FakeProvider {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            kind: ProviderKind::Fake,
            models: default_models(),
            script: VecDeque::new(),
            default_behavior: FakeBehavior::Echo,
            usage: UsageSnapshot {
                available: true,
                limits: vec![
                    crate::RateLimitWindowInfo {
                        window_mins: Some(300),
                        used_pct: 10.0,
                        remaining_pct: 90.0,
                        resets_at_unix: Some(1_800_000_000),
                        slot: Some("primary".into()),
                    },
                    crate::RateLimitWindowInfo {
                        window_mins: Some(10_080),
                        used_pct: 20.0,
                        remaining_pct: 80.0,
                        resets_at_unix: Some(1_900_000_000),
                        slot: Some("secondary".into()),
                    },
                ],
                note: None,
            },
            auth: AuthState::LoggedIn {
                account_type: "chatgpt".into(),
                plan: Some("plus".into()),
            },
            caps: ProviderCapabilities {
                streaming: true,
                tools: true,
                vision: true,
                approvals: true,
                local: false,
                subscription: true,
                paid_api: false,
                max_context: 200_000,
            },
            session_seq: 0,
            turn_seq: 0,
            sessions: HashMap::new(),
            turns: HashMap::new(),
            completed: HashSet::new(),
            history: Vec::new(),
        }
    }

    pub fn with_kind(mut self, kind: ProviderKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn with_models(mut self, models: Vec<ModelInfo>) -> Self {
        self.models = models;
        self
    }

    pub fn with_behavior(mut self, behavior: FakeBehavior) -> Self {
        self.default_behavior = behavior;
        self
    }

    pub fn with_script(mut self, script: FakeScript) -> Self {
        self.script = script.behaviors;
        self
    }

    pub fn push_behavior(&mut self, behavior: FakeBehavior) {
        self.script.push_back(behavior);
    }

    pub fn with_usage(mut self, usage: UsageSnapshot) -> Self {
        self.usage = usage;
        self
    }

    pub fn set_usage(&mut self, usage: UsageSnapshot) {
        self.usage = usage;
    }

    pub fn with_auth(mut self, auth: AuthState) -> Self {
        self.auth = auth;
        self
    }

    pub fn with_capabilities(mut self, caps: ProviderCapabilities) -> Self {
        self.caps = caps;
        self
    }

    pub fn set_default_behavior(&mut self, behavior: FakeBehavior) {
        self.default_behavior = behavior;
    }

    fn next_behavior(&mut self) -> FakeBehavior {
        self.script
            .pop_front()
            .unwrap_or_else(|| self.default_behavior.clone())
    }
}

impl Provider for FakeProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn kind(&self) -> ProviderKind {
        self.kind
    }

    fn detect(&self) -> Detection {
        Detection {
            installed: true,
            path: Some(PathBuf::from("fake-provider")),
            version: Some(format!("fake-{}", env!("CARGO_PKG_VERSION"))),
            channel: Some("builtin".into()),
            notes: vec!["deterministic in-process fake provider".into()],
            wsl: vec![],
        }
    }

    fn auth_state(&mut self) -> AuthState {
        self.auth.clone()
    }

    fn capabilities(&self) -> ProviderCapabilities {
        self.caps.clone()
    }

    fn list_models(&mut self) -> Result<Vec<ModelInfo>, ProviderError> {
        let mut models = self.models.clone();
        for m in &mut models {
            m.provider = self.id.clone();
        }
        Ok(models)
    }

    fn start_session(&mut self, req: &SessionRequest) -> Result<SessionHandle, ProviderError> {
        self.session_seq += 1;
        let id = req
            .resume_thread_id
            .clone()
            .unwrap_or_else(|| format!("fake-session-{}", self.session_seq));
        let handle = SessionHandle {
            id: id.clone(),
            provider: self.id.clone(),
            thread_id: Some(id),
            model: req.model.clone(),
            effort: req.effort.clone(),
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
        if !self.sessions.contains_key(&session.id) {
            return Err(ProviderError::Protocol(format!(
                "unknown fake session {}",
                session.id
            )));
        }
        if req.model.trim().is_empty() || req.effort.trim().is_empty() {
            return Err(ProviderError::Protocol(
                "model and effort must be explicit".into(),
            ));
        }
        let behavior = self.next_behavior();
        match &behavior {
            FakeBehavior::RateLimit => {
                return Err(ProviderError::RateLimited("fake 429 rate limit".into()));
            }
            FakeBehavior::LimitExhausted => {
                return Err(ProviderError::LimitExhausted(
                    "fake usage limit exhausted".into(),
                ));
            }
            FakeBehavior::Fail(msg) => {
                return Err(ProviderError::ProcessExited(msg.clone()));
            }
            FakeBehavior::WriteUnique { dir, .. } => {
                let cwd = req.cwd.clone().unwrap_or_else(|| session.cwd.clone());
                let dir_path = cwd.join(dir);
                std::fs::create_dir_all(&dir_path)
                    .map_err(|e| ProviderError::Io(format!("fake write failed: {e}")))?;
                // Stable short hash of prompt so parallel tasks touch different files.
                let mut h: u64 = 1469598103934665603;
                for b in req.prompt.as_bytes() {
                    h ^= u64::from(*b);
                    h = h.wrapping_mul(1099511628211);
                }
                let path = dir_path.join(format!("{:016x}.txt", h));
                std::fs::write(&path, &req.prompt)
                    .map_err(|e| ProviderError::Io(format!("fake write failed: {e}")))?;
            }
            _ => {}
        }
        self.turn_seq += 1;
        let turn_id = format!("fake-turn-{}-{}", self.id, self.turn_seq);
        self.turns.insert(
            turn_id.clone(),
            ActiveTurn {
                turn_id: turn_id.clone(),
                prompt: req.prompt.clone(),
                behavior,
                stage: TurnStage::Fresh,
                cancelled: false,
            },
        );
        self.history.push(req.clone());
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
        if self.completed.contains(&turn.id) {
            return Ok(Vec::new());
        }
        let Some(active) = self.turns.get_mut(&turn.id) else {
            return Err(ProviderError::Protocol(format!(
                "unknown fake turn {}",
                turn.id
            )));
        };
        if active.cancelled {
            self.completed.insert(turn.id.clone());
            return Ok(vec![ProviderEvent::TurnCompleted {
                turn_id: turn.id.clone(),
                status: ProviderTurnStatus::Cancelled,
                error: None,
                summary: None,
            }]);
        }
        let turn_id = active.turn_id.clone();
        match active.stage.clone() {
            TurnStage::Finished => Ok(Vec::new()),
            TurnStage::Fresh => match active.behavior.clone() {
                FakeBehavior::Happy { response } => {
                    active.stage = TurnStage::Finished;
                    self.completed.insert(turn_id.clone());
                    Ok(vec![
                        ProviderEvent::TurnStarted {
                            turn_id: turn_id.clone(),
                        },
                        ProviderEvent::TextDelta {
                            turn_id: turn_id.clone(),
                            text: response,
                        },
                        ProviderEvent::TurnCompleted {
                            turn_id,
                            status: ProviderTurnStatus::Completed,
                            error: None,
                            summary: None,
                        },
                    ])
                }
                FakeBehavior::Echo => {
                    let response = format!("Fake response for: {}", active.prompt);
                    active.stage = TurnStage::Finished;
                    self.completed.insert(turn_id.clone());
                    Ok(vec![
                        ProviderEvent::TurnStarted {
                            turn_id: turn_id.clone(),
                        },
                        ProviderEvent::TextDelta {
                            turn_id: turn_id.clone(),
                            text: response,
                        },
                        ProviderEvent::TurnCompleted {
                            turn_id,
                            status: ProviderTurnStatus::Completed,
                            error: None,
                            summary: None,
                        },
                    ])
                }
                FakeBehavior::WriteUnique { response, .. } => {
                    active.stage = TurnStage::Finished;
                    self.completed.insert(turn_id.clone());
                    Ok(vec![
                        ProviderEvent::TurnStarted {
                            turn_id: turn_id.clone(),
                        },
                        ProviderEvent::TextDelta {
                            turn_id: turn_id.clone(),
                            text: response,
                        },
                        ProviderEvent::TurnCompleted {
                            turn_id,
                            status: ProviderTurnStatus::Completed,
                            error: None,
                            summary: None,
                        },
                    ])
                }
                FakeBehavior::NeedsApproval { command, .. } => {
                    active.stage = TurnStage::AwaitingApproval("fake-approval-1".into());
                    Ok(vec![
                        ProviderEvent::TurnStarted {
                            turn_id: turn_id.clone(),
                        },
                        ProviderEvent::TextDelta {
                            turn_id: turn_id.clone(),
                            text: "Checking the command first…".into(),
                        },
                        ProviderEvent::ApprovalRequested(ApprovalRequest {
                            id: "fake-approval-1".into(),
                            kind: ApprovalKind::CommandExecution,
                            summary: format!("Run command: {command}"),
                            details: format!("{{\"command\":\"{command}\"}}"),
                            command: Some(command.clone()),
                            cwd: None,
                            diff: None,
                            raw_params: serde_json::json!({"command": command}),
                        }),
                    ])
                }
                FakeBehavior::Slow { delay, response } => {
                    std::thread::sleep(delay);
                    active.stage = TurnStage::Finished;
                    self.completed.insert(turn_id.clone());
                    Ok(vec![
                        ProviderEvent::TurnStarted {
                            turn_id: turn_id.clone(),
                        },
                        ProviderEvent::TextDelta {
                            turn_id: turn_id.clone(),
                            text: response,
                        },
                        ProviderEvent::TurnCompleted {
                            turn_id,
                            status: ProviderTurnStatus::Completed,
                            error: None,
                            summary: None,
                        },
                    ])
                }
                FakeBehavior::RateLimit | FakeBehavior::LimitExhausted | FakeBehavior::Fail(_) => {
                    active.stage = TurnStage::Finished;
                    self.completed.insert(turn_id.clone());
                    Ok(vec![ProviderEvent::TurnCompleted {
                        turn_id,
                        status: ProviderTurnStatus::Failed,
                        error: Some("fake error".into()),
                        summary: None,
                    }])
                }
            },
            TurnStage::AwaitingApproval(req_id) => Err(ProviderError::ApprovalPending(req_id)),
            TurnStage::AfterApproval(approved) => {
                active.stage = TurnStage::Finished;
                self.completed.insert(turn_id.clone());
                let (response, status, error) = match active.behavior.clone() {
                    FakeBehavior::NeedsApproval {
                        allow_response,
                        deny_response,
                        ..
                    } => {
                        if approved {
                            (allow_response, ProviderTurnStatus::Completed, None)
                        } else {
                            (
                                deny_response,
                                ProviderTurnStatus::Failed,
                                Some("approval declined".into()),
                            )
                        }
                    }
                    _ => ("approved".into(), ProviderTurnStatus::Completed, None),
                };
                Ok(vec![
                    ProviderEvent::TextDelta {
                        turn_id: turn_id.clone(),
                        text: response,
                    },
                    ProviderEvent::TurnCompleted {
                        turn_id,
                        status,
                        error,
                        summary: None,
                    },
                ])
            }
        }
    }

    fn respond_approval(
        &mut self,
        request_id: &str,
        decision: ApprovalDecision,
    ) -> Result<(), ProviderError> {
        let approved = matches!(
            decision,
            ApprovalDecision::Allow | ApprovalDecision::AllowForSession
        );
        let Some(active) = self
            .turns
            .values_mut()
            .find(|t| t.stage == TurnStage::AwaitingApproval(request_id.to_string()))
        else {
            return Err(ProviderError::UnknownApproval(request_id.to_string()));
        };
        active.stage = TurnStage::AfterApproval(approved);
        Ok(())
    }

    fn usage(&mut self) -> Result<UsageSnapshot, ProviderError> {
        Ok(self.usage.clone())
    }

    fn abort(&mut self, turn: &TurnHandle) -> Result<(), ProviderError> {
        if let Some(active) = self.turns.get_mut(&turn.id) {
            active.cancelled = true;
            Ok(())
        } else {
            Err(ProviderError::Protocol(format!(
                "unknown fake turn {}",
                turn.id
            )))
        }
    }
}
