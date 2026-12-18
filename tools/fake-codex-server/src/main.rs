//! Scripted fake Codex App Server for deterministic HiveRoute tests and demos.
//!
//! Speaks the same newline-delimited JSON-RPC shape as `codex app-server` 0.174.0 (no
//! `jsonrpc` member on the wire). Scenarios are selected with `--scenario <name>` and every
//! received line can be recorded with `--record <path>` for assertions.

use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

struct Fake {
    scenario: String,
    record: Option<PathBuf>,
    thread_seq: u32,
    turn_seq: u32,
    approval_seq: u32,
    turn: Option<TurnCtx>,
    pending: Option<Pending>,
}

#[derive(Clone)]
struct TurnCtx {
    thread_id: String,
    turn_id: String,
    cwd: String,
}

enum Pending {
    Command(TurnCtx),
    File(TurnCtx),
    Permissions(TurnCtx),
}

impl Fake {
    fn record(&self, line: &str) {
        if let Some(path) = &self.record {
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(f, "{line}");
                let _ = f.flush();
            }
        }
    }

    fn send(&self, out: &mut impl Write, value: Value) {
        let _ = writeln!(out, "{value}");
        let _ = out.flush();
    }

    fn send_raw(&self, out: &mut impl Write, raw: &str) {
        let _ = writeln!(out, "{raw}");
        let _ = out.flush();
    }

    fn ok(&self, out: &mut impl Write, id: Value, result: Value) {
        self.send(out, json!({"id": id, "result": result}));
    }

    fn err(&self, out: &mut impl Write, id: Value, code: i64, message: &str) {
        self.send(
            out,
            json!({"id": id, "error": {"code": code, "message": message}}),
        );
    }

    fn notify(&self, out: &mut impl Write, method: &str, params: Value) {
        self.send(out, json!({"method": method, "params": params}));
    }

    fn window(used: f64, mins: u32, reset: i64) -> Value {
        json!({"usedPercent": used, "windowDurationMins": mins, "resetsAt": reset})
    }

    fn rate_limits_response(&self) -> Value {
        let (primary, secondary) = match self.scenario.as_str() {
            "limits_odd" => (
                Self::window(61.0, 10_080, 1_900_000_000),
                Self::window(12.0, 300, 1_800_000_000),
            ),
            "no_limits" | "no_limits_method" => (Value::Null, Value::Null),
            _ => (
                Self::window(20.0, 300, 1_800_000_000),
                Self::window(35.0, 10_080, 1_900_000_000),
            ),
        };
        json!({
            "ordinaryUsageAllowed": null,
            "rateLimits": {
                "limitId": "codex",
                "limitName": null,
                "normalModelSlug": null,
                "primary": primary,
                "secondary": secondary,
                "credits": null,
                "individualLimit": null,
                "spendControlReached": null,
                "planType": "plus",
                "rateLimitReachedType": null
            },
            "rateLimitsByLimitId": null,
            "rateLimitResetCredits": null,
            "accountId": null,
            "rateLimitUpsell": null
        })
    }

    fn models_response() -> Value {
        json!({
            "data": [
                {
                    "id": "runtime-fast",
                    "model": "runtime-fast",
                    "displayName": "Runtime Fast",
                    "description": "Fake fast model from runtime catalog",
                    "hidden": false,
                    "supportedReasoningEfforts": [
                        {"reasoningEffort": "low", "description": "quick"},
                        {"reasoningEffort": "medium", "description": "normal"}
                    ],
                    "defaultReasoningEffort": "medium",
                    "inputModalities": ["text"],
                    "serviceTiers": [],
                    "defaultServiceTier": null,
                    "isDefault": false,
                    "upgrade": null,
                    "upgradeInfo": null,
                    "availabilityNux": null,
                    "modelSpecialty": null,
                    "multiAgentVersion": null,
                    "availableAccessPrograms": null,
                    "supportsPersonality": false,
                    "additionalSpeedTiers": []
                },
                {
                    "id": "runtime-deep",
                    "model": "runtime-deep",
                    "displayName": "Runtime Deep",
                    "description": "Fake deep model with vision",
                    "hidden": false,
                    "supportedReasoningEfforts": [
                        {"reasoningEffort": "low", "description": "quick"},
                        {"reasoningEffort": "medium", "description": "normal"},
                        {"reasoningEffort": "high", "description": "deep"}
                    ],
                    "defaultReasoningEffort": "medium",
                    "inputModalities": ["text", "image"],
                    "serviceTiers": [],
                    "defaultServiceTier": null,
                    "isDefault": true,
                    "upgrade": null,
                    "upgradeInfo": null,
                    "availabilityNux": null,
                    "modelSpecialty": null,
                    "multiAgentVersion": null,
                    "availableAccessPrograms": null,
                    "supportsPersonality": false,
                    "additionalSpeedTiers": []
                }
            ],
            "nextCursor": null
        })
    }

    fn handle_request(&mut self, id: Value, method: &str, params: Value, out: &mut impl Write) {
        match method {
            "initialize" => {
                self.ok(
                    out,
                    id,
                    json!({
                        "userAgent": "fake-codex/0.174.0 (HiveRoute test double)",
                        "codexHome": "C:\\fake\\codex-home",
                        "platformFamily": "windows",
                        "platformOs": "windows"
                    }),
                );
            }
            "model/list" => {
                self.ok(out, id, Self::models_response());
            }
            "account/read" => match self.scenario.as_str() {
                "login_required" => {
                    self.ok(
                        out,
                        id,
                        json!({"account": null, "userId": null, "requiresOpenaiAuth": true}),
                    );
                }
                "auth_unknown" => {
                    self.err(
                        out,
                        id,
                        -32600,
                        "Invalid request: unknown variant `account/read`",
                    );
                }
                _ => {
                    self.ok(
                        out,
                        id,
                        json!({
                            "account": {"type": "chatgpt", "email": "fake@example.invalid", "planType": "plus", "workspaceName": null},
                            "userId": "user-fake",
                            "requiresOpenaiAuth": false
                        }),
                    );
                }
            },
            "account/rateLimits/read" => {
                if self.scenario == "no_limits_method" {
                    self.err(
                        out,
                        id,
                        -32600,
                        "Invalid request: unknown variant `account/rateLimits/read`",
                    );
                } else {
                    self.ok(out, id, self.rate_limits_response());
                }
            }
            "thread/start" | "thread/resume" => {
                let resume = method == "thread/resume";
                let thread_id = if resume {
                    params
                        .get("threadId")
                        .and_then(Value::as_str)
                        .unwrap_or("fake-thread-resumed")
                        .to_string()
                } else {
                    self.thread_seq += 1;
                    format!("fake-thread-{}", self.thread_seq)
                };
                let cwd = params
                    .get("cwd")
                    .and_then(Value::as_str)
                    .unwrap_or("C:\\fake\\project")
                    .to_string();
                let model = params
                    .get("model")
                    .and_then(Value::as_str)
                    .unwrap_or("runtime-deep")
                    .to_string();
                let sandbox = params
                    .get("sandbox")
                    .and_then(Value::as_str)
                    .unwrap_or("workspace-write");
                self.ok(
                    out,
                    id,
                    json!({
                        "thread": {"id": thread_id, "modelProvider": "openai", "model": model, "cwd": cwd},
                        "model": model,
                        "modelProvider": "openai",
                        "serviceTier": null,
                        "disabledPluginIds": [],
                        "cwd": cwd,
                        "instructionSources": [],
                        "approvalPolicy": "on-request",
                        "approvalsReviewer": "user",
                        "sandbox": sandbox,
                        "reasoningEffort": "medium"
                    }),
                );
                self.notify(out, "thread/started", json!({"thread": {"id": thread_id}}));
            }
            "turn/start" => {
                let thread_id = params
                    .get("threadId")
                    .and_then(Value::as_str)
                    .unwrap_or("fake-thread-1")
                    .to_string();
                let cwd = params
                    .get("cwd")
                    .and_then(Value::as_str)
                    .unwrap_or("C:\\fake\\project")
                    .to_string();
                self.turn_seq += 1;
                let turn_id = format!("fake-turn-{}", self.turn_seq);
                let ctx = TurnCtx {
                    thread_id,
                    turn_id,
                    cwd,
                };

                if self.scenario == "limit_error" {
                    self.err(
                        out,
                        id,
                        -32001,
                        "Too Many Requests (429): rate limit exceeded, retry later",
                    );
                    return;
                }
                if self.scenario == "malformed" {
                    self.send_raw(out, "this is not valid json {{{");
                }
                self.ok(
                    out,
                    id,
                    json!({"turn": {"id": ctx.turn_id, "status": "inProgress", "items": [], "error": null}}),
                );
                self.turn = Some(ctx.clone());
                self.begin_turn(ctx, out);
            }
            "turn/interrupt" => {
                self.ok(out, id, json!({}));
                let t = self.turn.clone().or_else(|| {
                    params
                        .get("threadId")
                        .and_then(Value::as_str)
                        .map(|th| TurnCtx {
                            thread_id: th.to_string(),
                            turn_id: params
                                .get("turnId")
                                .and_then(Value::as_str)
                                .unwrap_or("fake-turn-1")
                                .to_string(),
                            cwd: "C:\\fake\\project".into(),
                        })
                });
                if let Some(t) = t {
                    self.notify(
                        out,
                        "turn/completed",
                        json!({"threadId": t.thread_id, "turn": {"id": t.turn_id, "status": "interrupted", "error": null}}),
                    );
                }
            }
            other => {
                self.err(
                    out,
                    id,
                    -32600,
                    &format!("Invalid request: unknown variant `{other}`"),
                );
            }
        }
    }

    fn begin_turn(&mut self, ctx: TurnCtx, out: &mut impl Write) {
        let turn_notif = |status: &str, error: Value| json!({"threadId": ctx.thread_id, "turn": {"id": ctx.turn_id, "status": status, "items": [], "error": error}});
        match self.scenario.as_str() {
            "approval_command" => {
                self.notify(out, "turn/started", json!({"threadId": ctx.thread_id, "turn": {"id": ctx.turn_id, "status": "inProgress", "items": [], "error": null}}));
                self.delta(out, &ctx, "item-1", "Checking...");
                self.approval_seq += 1;
                let req_id = 1000 + self.approval_seq;
                self.send(
                    out,
                    json!({
                        "id": req_id,
                        "method": "item/commandExecution/requestApproval",
                        "params": {
                            "kind": "command",
                            "threadId": ctx.thread_id,
                            "turnId": ctx.turn_id,
                            "itemId": "item-cmd-1",
                            "startedAtMs": 1_700_000_000_000i64,
                            "approvalId": null,
                            "environmentId": null,
                            "reason": "Run the test suite",
                            "command": "cargo test --workspace",
                            "cwd": ctx.cwd,
                            "commandActions": null,
                            "proposedExecpolicyAmendment": null,
                            "proposedNetworkPolicyAmendments": null
                        }
                    }),
                );
                self.pending = Some(Pending::Command(ctx));
            }
            "approval_file" => {
                self.notify(out, "turn/started", json!({"threadId": ctx.thread_id, "turn": {"id": ctx.turn_id, "status": "inProgress", "items": [], "error": null}}));
                self.approval_seq += 1;
                let req_id = 1000 + self.approval_seq;
                self.send(
                    out,
                    json!({
                        "id": req_id,
                        "method": "item/fileChange/requestApproval",
                        "params": {
                            "threadId": ctx.thread_id,
                            "turnId": ctx.turn_id,
                            "itemId": "item-file-1",
                            "startedAtMs": 1_700_000_000_000i64,
                            "reason": "Apply patch to src/lib.rs",
                            "grantRoot": null
                        }
                    }),
                );
                self.pending = Some(Pending::File(ctx));
            }
            "approval_permissions" => {
                self.notify(out, "turn/started", json!({"threadId": ctx.thread_id, "turn": {"id": ctx.turn_id, "status": "inProgress", "items": [], "error": null}}));
                self.approval_seq += 1;
                let req_id = 1000 + self.approval_seq;
                self.send(
                    out,
                    json!({
                        "id": req_id,
                        "method": "item/permissions/requestApproval",
                        "params": {
                            "threadId": ctx.thread_id,
                            "turnId": ctx.turn_id,
                            "itemId": "item-perm-1",
                            "environmentId": null,
                            "startedAtMs": 1_700_000_000_000i64,
                            "cwd": ctx.cwd,
                            "reason": "Need network and write access",
                            "permissions": {
                                "network": {"enabled": true},
                                "fileSystem": {"read": [ctx.cwd.clone()], "write": [ctx.cwd.clone()], "globScanMaxDepth": null, "entries": []}
                            }
                        }
                    }),
                );
                self.pending = Some(Pending::Permissions(ctx));
            }
            "limit_turn" | "rate_limit_turn" => {
                self.notify(out, "turn/started", json!({"threadId": ctx.thread_id, "turn": {"id": ctx.turn_id, "status": "inProgress", "items": [], "error": null}}));
                let msg = if self.scenario == "limit_turn" {
                    "You have hit your usage limit. Try again later."
                } else {
                    "429 Too Many Requests: rate limit exceeded"
                };
                self.notify(
                    out,
                    "error",
                    json!({
                        "error": {"message": msg, "codexErrorInfo": "other", "additionalDetails": null, "misalignment": null},
                        "willRetry": false,
                        "threadId": ctx.thread_id,
                        "turnId": ctx.turn_id
                    }),
                );
                self.notify(
                    out,
                    "turn/completed",
                    turn_notif("failed", json!({"message": msg, "codexErrorInfo": "other", "additionalDetails": null, "misalignment": null})),
                );
            }
            "crash_mid_turn" => {
                self.notify(out, "turn/started", json!({"threadId": ctx.thread_id, "turn": {"id": ctx.turn_id, "status": "inProgress", "items": [], "error": null}}));
                self.delta(out, &ctx, "item-1", "Working...");
                let _ = out.flush();
                thread::sleep(Duration::from_millis(40));
                std::process::exit(7);
            }
            "slow" => {
                self.notify(out, "turn/started", json!({"threadId": ctx.thread_id, "turn": {"id": ctx.turn_id, "status": "inProgress", "items": [], "error": null}}));
                thread::sleep(Duration::from_millis(900));
                self.delta(out, &ctx, "item-1", "Slow but done");
                self.notify(out, "turn/completed", turn_notif("completed", Value::Null));
            }
            "duplicate_reordered" => {
                self.notify(out, "turn/started", json!({"threadId": ctx.thread_id, "turn": {"id": ctx.turn_id, "status": "inProgress", "items": [], "error": null}}));
                self.delta(out, &ctx, "item-1", "Part A");
                self.notify(out, "turn/completed", turn_notif("completed", Value::Null));
                // Duplicate completion and late delta after completion must be tolerated.
                self.notify(out, "turn/completed", turn_notif("completed", Value::Null));
                self.delta(out, &ctx, "item-1", "LATE");
            }
            _ => {
                // happy, malformed, limits_odd, no_limits, login_required, etc.
                self.notify(out, "turn/started", json!({"threadId": ctx.thread_id, "turn": {"id": ctx.turn_id, "status": "inProgress", "items": [], "error": null}}));
                self.delta(out, &ctx, "item-1", "Hello from ");
                self.delta(out, &ctx, "item-1", "fake codex");
                // Authoritative item/completed must not duplicate the streamed text.
                self.notify(
                    out,
                    "item/completed",
                    json!({"threadId": ctx.thread_id, "turnId": ctx.turn_id, "completedAtMs": 1_700_000_000_500i64, "item": {"type": "agentMessage", "id": "item-1", "text": "Hello from fake codex"}}),
                );
                self.notify(out, "turn/completed", turn_notif("completed", Value::Null));
            }
        }
    }

    fn delta(&self, out: &mut impl Write, ctx: &TurnCtx, item_id: &str, text: &str) {
        self.notify(
            out,
            "item/agentMessage/delta",
            json!({"threadId": ctx.thread_id, "turnId": ctx.turn_id, "itemId": item_id, "delta": text}),
        );
    }

    fn handle_response(&mut self, _id: Value, result: Value, out: &mut impl Write) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        let (ctx, kind) = match pending {
            Pending::Command(c) => (c, "command"),
            Pending::File(c) => (c, "file"),
            Pending::Permissions(c) => (c, "permissions"),
        };
        let turn_completed = |status: &str, msg: Option<&str>| {
            json!({
                "threadId": ctx.thread_id,
                "turn": {
                    "id": ctx.turn_id,
                    "status": status,
                    "items": [],
                    "error": msg.map(|m| json!({"message": m, "codexErrorInfo": "other", "additionalDetails": null, "misalignment": null}))
                }
            })
        };
        match kind {
            "command" => {
                let decision = result.get("decision").and_then(Value::as_str).unwrap_or("");
                if decision.starts_with("accept") {
                    self.delta(out, &ctx, "item-1", "Tests passed");
                    self.notify(out, "turn/completed", turn_completed("completed", None));
                } else if decision == "cancel" {
                    self.notify(out, "turn/completed", turn_completed("interrupted", None));
                } else {
                    self.delta(out, &ctx, "item-1", "Command declined");
                    self.notify(
                        out,
                        "turn/completed",
                        turn_completed("failed", Some("command rejected by user")),
                    );
                }
            }
            "file" => {
                let decision = result.get("decision").and_then(Value::as_str).unwrap_or("");
                if decision.starts_with("accept") {
                    self.delta(out, &ctx, "item-1", "Patch applied");
                    self.notify(out, "turn/completed", turn_completed("completed", None));
                } else if decision == "cancel" {
                    self.notify(out, "turn/completed", turn_completed("interrupted", None));
                } else {
                    self.delta(out, &ctx, "item-1", "Patch rejected");
                    self.notify(
                        out,
                        "turn/completed",
                        turn_completed("failed", Some("patch rejected by user")),
                    );
                }
            }
            _ => {
                let perms = result.get("permissions").and_then(Value::as_object);
                let has_any = perms.is_some_and(|m| !m.is_empty());
                if has_any {
                    let scope = result
                        .get("scope")
                        .and_then(Value::as_str)
                        .unwrap_or("turn");
                    self.delta(
                        out,
                        &ctx,
                        "item-1",
                        &format!("permissions granted scope={scope}"),
                    );
                    self.notify(out, "turn/completed", turn_completed("completed", None));
                } else {
                    self.delta(out, &ctx, "item-1", "permissions denied");
                    self.notify(
                        out,
                        "turn/completed",
                        turn_completed("failed", Some("permissions denied by user")),
                    );
                }
            }
        }
    }
}

fn main() {
    let mut scenario = std::env::var("FAKE_CODEX_SCENARIO").unwrap_or_else(|_| "happy".into());
    let mut record: Option<PathBuf> = std::env::var_os("FAKE_CODEX_RECORD").map(PathBuf::from);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--scenario" | "-s" => {
                if let Some(v) = args.get(i + 1) {
                    scenario = v.clone();
                    i += 2;
                } else {
                    i += 1;
                }
            }
            "--record" | "-r" => {
                if let Some(v) = args.get(i + 1) {
                    record = Some(PathBuf::from(v));
                    i += 2;
                } else {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    let mut fake = Fake {
        scenario,
        record,
        thread_seq: 0,
        turn_seq: 0,
        approval_seq: 0,
        turn: None,
        pending: None,
    };
    let stdin = io::stdin();
    let mut out = io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        fake.record(&line);
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(method) = v.get("method").and_then(Value::as_str) {
            if let Some(id) = v.get("id").cloned() {
                let params = v.get("params").cloned().unwrap_or(Value::Null);
                fake.handle_request(id, method, params, &mut out);
            }
        } else if let Some(id) = v.get("id").cloned() {
            let result = v.get("result").cloned().unwrap_or(Value::Null);
            fake.handle_response(id, result, &mut out);
        }
    }
}
