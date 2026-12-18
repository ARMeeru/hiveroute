use hive_providers::*;
use pretty_assertions::assert_eq;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tempfile::TempDir;

fn fake_bin() -> PathBuf {
    if let Some(p) = std::env::var_os("FAKE_CODEX_BIN") {
        return PathBuf::from(p);
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root");
    let name = if cfg!(windows) {
        "fake-codex-server.exe"
    } else {
        "fake-codex-server"
    };
    let target_root = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map(|p| if p.is_absolute() { p } else { root.join(p) })
        .unwrap_or_else(|| root.join("target"));
    let mut candidates = vec![target_root.join("debug").join(name)];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(debug_dir) = exe.parent().and_then(|p| p.parent()) {
            candidates.push(debug_dir.join(name));
        }
        if let Some(deps_dir) = exe.parent() {
            candidates.push(deps_dir.join(name));
        }
    }
    if let Some(found) = candidates.iter().find(|c| c.is_file()) {
        return found.clone();
    }
    // Build it on demand for `cargo test -p hive-providers`.
    let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["build", "-p", "fake-codex-server"])
        .current_dir(root)
        .status()
        .expect("build fake-codex-server");
    assert!(status.success(), "building fake-codex-server failed");
    if let Some(found) = candidates.iter().find(|c| c.is_file()) {
        return found.clone();
    }
    panic!(
        "fake-codex-server binary not found; looked in: {}",
        candidates
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
}

fn fake_config(scenario: &str, record: Option<&Path>) -> CodexProviderConfig {
    let mut args = vec!["--scenario".to_string(), scenario.to_string()];
    if let Some(r) = record {
        args.push("--record".into());
        args.push(r.to_string_lossy().to_string());
    }
    CodexProviderConfig {
        command: fake_bin(),
        args,
        cwd: None,
        env: Default::default(),
        request_timeout: Duration::from_secs(5),
        default_context_window: 128_000,
        no_window: true,
    }
}

fn project_dir() -> PathBuf {
    std::env::temp_dir().join("hiveroute-provider-test-project")
}

fn read_record(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("record line is JSON"))
        .collect()
}

fn make_turn(session: &SessionHandle, prompt: &str, model: &str, effort: &str) -> TurnRequest {
    TurnRequest {
        session: session.id.clone(),
        prompt: prompt.into(),
        model: model.into(),
        effort: effort.into(),
        cwd: Some(project_dir()),
        attachments: vec![],
        sandbox: None,
        approval_policy: None,
    }
}

fn collect_text(events: &[ProviderEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            ProviderEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>()
}

fn completion(events: &[ProviderEvent]) -> Option<&ProviderEvent> {
    events
        .iter()
        .find(|e| matches!(e, ProviderEvent::TurnCompleted { .. }))
}

#[test]
fn codex_happy_path_handshake_models_session_explicit_turns_and_usage() {
    let dir = TempDir::new().unwrap();
    let record = dir.path().join("record.jsonl");
    let mut p = CodexProvider::new(fake_config("happy", Some(&record)));

    assert_eq!(p.id(), "codex");
    assert_eq!(p.kind(), ProviderKind::Codex);
    let det = p.detect();
    assert!(
        det.installed,
        "custom fake command should be detected: {det:?}"
    );

    let models = p.list_models().unwrap();
    assert_eq!(models.len(), 2);
    let fast = models.iter().find(|m| m.id == "runtime-fast").unwrap();
    assert!(!fast.supports_vision);
    assert_eq!(fast.supported_efforts, vec!["low", "medium"]);
    assert_eq!(fast.default_effort, "medium");
    assert_eq!(fast.cost_class, CostClass::Subscription);
    let deep = models.iter().find(|m| m.id == "runtime-deep").unwrap();
    assert!(deep.supports_vision);
    assert_eq!(deep.supported_efforts, vec!["low", "medium", "high"]);
    assert!(deep.is_default);

    match p.auth_state() {
        AuthState::LoggedIn { account_type, plan } => {
            assert_eq!(account_type, "chatgpt");
            assert_eq!(plan.as_deref(), Some("plus"));
        }
        other => panic!("expected logged in, got {other:?}"),
    }
    let caps = p.capabilities();
    assert!(caps.streaming && caps.tools && caps.vision && caps.approvals && caps.subscription);
    assert!(!caps.local && !caps.paid_api);

    let session = p
        .start_session(&SessionRequest::new(project_dir()))
        .unwrap();
    assert_eq!(session.id, "fake-thread-1");
    assert_eq!(session.provider, "codex");
    assert_eq!(session.model.as_deref(), Some("runtime-deep"));

    let t1 = p
        .send_turn(
            &session,
            &make_turn(&session, "Run the tests", "runtime-fast", "low"),
        )
        .unwrap();
    let ev1 = drain_turn(&mut p, &t1, Duration::from_secs(5), |_| {}).unwrap();
    assert_eq!(collect_text(&ev1), "Hello from fake codex");
    match completion(&ev1).expect("turn completed") {
        ProviderEvent::TurnCompleted { status, error, .. } => {
            assert_eq!(*status, ProviderTurnStatus::Completed);
            assert!(error.is_none());
        }
        _ => unreachable!(),
    }

    // Second turn uses a different model/effort: it must be sent explicitly again.
    let t2 = p
        .send_turn(
            &session,
            &make_turn(&session, "Go deeper", "runtime-deep", "high"),
        )
        .unwrap();
    let ev2 = drain_turn(&mut p, &t2, Duration::from_secs(5), |_| {}).unwrap();
    assert_eq!(collect_text(&ev2), "Hello from fake codex");
    assert!(matches!(
        completion(&ev2),
        Some(ProviderEvent::TurnCompleted {
            status: ProviderTurnStatus::Completed,
            ..
        })
    ));

    // Completed turns return an empty batch afterwards.
    assert!(p
        .stream_events(&t2, Duration::from_millis(50))
        .unwrap()
        .is_empty());

    let usage = p.usage().unwrap();
    assert!(usage.available);
    assert_eq!(usage.limits.len(), 2);
    let w300 = usage
        .limits
        .iter()
        .find(|w| w.window_mins == Some(300))
        .unwrap();
    assert!((w300.used_pct - 20.0).abs() < 1e-9);
    assert!((w300.remaining_pct - 80.0).abs() < 1e-9);
    assert_eq!(w300.resets_at_unix, Some(1_800_000_000));
    let w10080 = usage
        .limits
        .iter()
        .find(|w| w.window_mins == Some(10_080))
        .unwrap();
    assert!((w10080.used_pct - 35.0).abs() < 1e-9);
    assert!((w10080.remaining_pct - 65.0).abs() < 1e-9);

    let records = read_record(&record);
    let init = records
        .iter()
        .find(|v| v.get("method").and_then(Value::as_str) == Some("initialize"))
        .expect("initialize sent");
    assert_eq!(
        init.pointer("/params/clientInfo/name")
            .and_then(Value::as_str),
        Some("HiveRoute")
    );
    assert!(init.get("jsonrpc").is_none(), "wire omits jsonrpc member");
    assert!(
        records
            .iter()
            .any(|v| v.get("method").and_then(Value::as_str) == Some("initialized")),
        "initialized notification sent"
    );
    let thread_start = records
        .iter()
        .find(|v| v.get("method").and_then(Value::as_str) == Some("thread/start"))
        .expect("thread/start sent");
    assert_eq!(
        thread_start
            .pointer("/params/sandbox")
            .and_then(Value::as_str),
        Some("workspace-write")
    );
    assert_eq!(
        thread_start
            .pointer("/params/serviceName")
            .and_then(Value::as_str),
        Some("hiveroute")
    );

    let turn_starts: Vec<&Value> = records
        .iter()
        .filter(|v| v.get("method").and_then(Value::as_str) == Some("turn/start"))
        .collect();
    assert_eq!(turn_starts.len(), 2);
    assert_eq!(
        turn_starts[0]
            .pointer("/params/model")
            .and_then(Value::as_str),
        Some("runtime-fast")
    );
    assert_eq!(
        turn_starts[0]
            .pointer("/params/effort")
            .and_then(Value::as_str),
        Some("low")
    );
    assert_eq!(
        turn_starts[0]
            .pointer("/params/approvalPolicy")
            .and_then(Value::as_str),
        Some("on-request")
    );
    assert_eq!(
        turn_starts[0]
            .pointer("/params/sandboxPolicy/type")
            .and_then(Value::as_str),
        Some("workspaceWrite")
    );
    assert!(turn_starts[0]
        .pointer("/params/cwd")
        .and_then(Value::as_str)
        .is_some());
    assert_eq!(
        turn_starts[1]
            .pointer("/params/model")
            .and_then(Value::as_str),
        Some("runtime-deep")
    );
    assert_eq!(
        turn_starts[1]
            .pointer("/params/effort")
            .and_then(Value::as_str),
        Some("high")
    );
    // Explicit on each turn even though thread/start had no sticky model.
    for ts in &turn_starts {
        assert!(ts
            .pointer("/params/model")
            .and_then(Value::as_str)
            .is_some());
        assert!(ts
            .pointer("/params/effort")
            .and_then(Value::as_str)
            .is_some());
    }
}

#[test]
fn codex_send_turn_rejects_empty_model_or_effort() {
    let mut p = CodexProvider::new(fake_config("happy", None));
    let session = p
        .start_session(&SessionRequest::new(project_dir()))
        .unwrap();
    let mut req = make_turn(&session, "x", "runtime-fast", "low");
    req.model = "  ".into();
    let err = p.send_turn(&session, &req).unwrap_err();
    assert!(matches!(err, ProviderError::Protocol(_)), "got {err:?}");
    req.model = "runtime-fast".into();
    req.effort = "".into();
    let err = p.send_turn(&session, &req).unwrap_err();
    assert!(matches!(err, ProviderError::Protocol(_)), "got {err:?}");
}

fn run_approval_cycle(
    scenario: &str,
    decision: ApprovalDecision,
) -> (Vec<ProviderEvent>, Vec<Value>) {
    let dir = TempDir::new().unwrap();
    let record = dir.path().join("record.jsonl");
    let mut p = CodexProvider::new(fake_config(scenario, Some(&record)));
    let session = p
        .start_session(&SessionRequest::new(project_dir()))
        .unwrap();
    let turn = p
        .send_turn(
            &session,
            &make_turn(&session, "Please do it", "runtime-deep", "medium"),
        )
        .unwrap();
    let mut all = Vec::new();
    let mut responded = false;
    for _ in 0..20 {
        let batch = p.stream_events(&turn, Duration::from_secs(5)).unwrap();
        if batch.is_empty() {
            break;
        }
        for ev in &batch {
            if let ProviderEvent::ApprovalRequested(req) = ev {
                // While waiting for a decision, reading more events must fail explicitly.
                if !responded {
                    let pending = p
                        .stream_events(&turn, Duration::from_millis(50))
                        .unwrap_err();
                    assert!(
                        matches!(pending, ProviderError::ApprovalPending(_)),
                        "got {pending:?}"
                    );
                }
                p.respond_approval(&req.id, decision).unwrap();
                responded = true;
            }
        }
        let done = batch
            .iter()
            .any(|e| matches!(e, ProviderEvent::TurnCompleted { .. }));
        all.extend(batch);
        if done {
            break;
        }
    }
    (all, read_record(&record))
}

#[test]
fn codex_command_approval_allow_session_and_deny_roundtrip() {
    let allow = run_approval_cycle("approval_command", ApprovalDecision::Allow);
    let req = allow
        .0
        .iter()
        .find_map(|e| match e {
            ProviderEvent::ApprovalRequested(r) => Some(r),
            _ => None,
        })
        .expect("approval requested");
    assert_eq!(req.kind, ApprovalKind::CommandExecution);
    assert!(req.summary.contains("cargo test"));
    assert_eq!(req.command.as_deref(), Some("cargo test --workspace"));
    assert_eq!(collect_text(&allow.0), "Checking...Tests passed");
    assert!(matches!(
        completion(&allow.0),
        Some(ProviderEvent::TurnCompleted {
            status: ProviderTurnStatus::Completed,
            ..
        })
    ));
    assert!(allow
        .1
        .iter()
        .any(|v| v.pointer("/result/decision").and_then(Value::as_str) == Some("accept")));

    let session = run_approval_cycle("approval_command", ApprovalDecision::AllowForSession);
    assert!(session.1.iter().any(|v| {
        v.pointer("/result/decision").and_then(Value::as_str) == Some("acceptForSession")
    }));

    let deny = run_approval_cycle("approval_command", ApprovalDecision::Deny);
    assert_eq!(collect_text(&deny.0), "Checking...Command declined");
    match completion(&deny.0).unwrap() {
        ProviderEvent::TurnCompleted { status, error, .. } => {
            assert_eq!(*status, ProviderTurnStatus::Failed);
            assert!(error.as_deref().unwrap_or("").contains("rejected"));
        }
        _ => unreachable!(),
    }
    assert!(deny
        .1
        .iter()
        .any(|v| v.pointer("/result/decision").and_then(Value::as_str) == Some("decline")));
}

#[test]
fn codex_unknown_approval_id_is_reported() {
    let mut p = CodexProvider::new(fake_config("happy", None));
    let err = p
        .respond_approval("nope", ApprovalDecision::Allow)
        .unwrap_err();
    assert!(matches!(err, ProviderError::UnknownApproval(_)));
}

#[test]
fn codex_file_and_permissions_approvals() {
    let file = run_approval_cycle("approval_file", ApprovalDecision::Allow);
    let filed = file
        .0
        .iter()
        .find_map(|e| match e {
            ProviderEvent::ApprovalRequested(r) => Some(r),
            _ => None,
        })
        .unwrap();
    assert_eq!(filed.kind, ApprovalKind::FileChange);
    assert!(filed.summary.contains("src/lib.rs"));
    assert_eq!(collect_text(&file.0), "Patch applied");
    assert!(matches!(
        completion(&file.0),
        Some(ProviderEvent::TurnCompleted {
            status: ProviderTurnStatus::Completed,
            ..
        })
    ));

    let perms = run_approval_cycle("approval_permissions", ApprovalDecision::AllowForSession);
    let pr = perms
        .0
        .iter()
        .find_map(|e| match e {
            ProviderEvent::ApprovalRequested(r) => Some(r),
            _ => None,
        })
        .unwrap();
    assert_eq!(pr.kind, ApprovalKind::Permissions);
    assert_eq!(collect_text(&perms.0), "permissions granted scope=session");
    let resp = perms
        .1
        .iter()
        .find(|v| v.pointer("/result/scope").and_then(Value::as_str) == Some("session"))
        .expect("permissions response recorded");
    assert!(resp
        .pointer("/result/permissions")
        .and_then(Value::as_object)
        .is_some_and(|m| !m.is_empty()));
    assert!(matches!(
        completion(&perms.0),
        Some(ProviderEvent::TurnCompleted {
            status: ProviderTurnStatus::Completed,
            ..
        })
    ));
}

#[test]
fn codex_limit_errors_and_failed_turns_map_to_typed_outcomes() {
    // Turn start itself fails with 429 -> RateLimited.
    let mut p = CodexProvider::new(fake_config("limit_error", None));
    let session = p
        .start_session(&SessionRequest::new(project_dir()))
        .unwrap();
    let err = p
        .send_turn(
            &session,
            &make_turn(&session, "x", "runtime-deep", "medium"),
        )
        .unwrap_err();
    assert!(matches!(err, ProviderError::RateLimited(_)), "got {err:?}");

    for (scenario, expected) in [
        ("limit_turn", ProviderTurnStatus::LimitExhausted),
        ("rate_limit_turn", ProviderTurnStatus::RateLimited),
    ] {
        let mut p = CodexProvider::new(fake_config(scenario, None));
        let session = p
            .start_session(&SessionRequest::new(project_dir()))
            .unwrap();
        let turn = p
            .send_turn(
                &session,
                &make_turn(&session, "x", "runtime-deep", "medium"),
            )
            .unwrap();
        let events = drain_turn(&mut p, &turn, Duration::from_secs(5), |_| {}).unwrap();
        match completion(&events).expect("completed event") {
            ProviderEvent::TurnCompleted { status, error, .. } => {
                assert_eq!(*status, expected, "scenario {scenario}");
                assert!(error.is_some());
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn codex_crash_mid_turn_surfaces_process_exited_and_clears_process() {
    let mut p = CodexProvider::new(fake_config("crash_mid_turn", None));
    let session = p
        .start_session(&SessionRequest::new(project_dir()))
        .unwrap();
    let turn = p
        .send_turn(
            &session,
            &make_turn(&session, "x", "runtime-deep", "medium"),
        )
        .unwrap();
    assert!(p.child_pid().is_some());
    let mut saw_error = None;
    let mut texts = String::new();
    for _ in 0..20 {
        match p.stream_events(&turn, Duration::from_secs(5)) {
            Ok(events) => {
                if events.is_empty() {
                    break;
                }
                texts.push_str(&collect_text(&events));
            }
            Err(e) => {
                saw_error = Some(e);
                break;
            }
        }
    }
    let err = saw_error.expect("crash must surface an error, not hang or succeed");
    assert!(
        matches!(err, ProviderError::ProcessExited(_)),
        "got {err:?}"
    );
    assert!(texts.contains("Working..."));
    assert!(p.child_pid().is_none());
    // Subsequent calls fail clearly instead of hanging.
    let again = p
        .stream_events(&turn, Duration::from_millis(100))
        .unwrap_err();
    assert!(
        matches!(again, ProviderError::ProcessExited(_)),
        "got {again:?}"
    );
}

#[test]
fn codex_malformed_json_is_ignored_with_warning_and_turn_completes() {
    let mut p = CodexProvider::new(fake_config("malformed", None));
    let session = p
        .start_session(&SessionRequest::new(project_dir()))
        .unwrap();
    let turn = p
        .send_turn(
            &session,
            &make_turn(&session, "x", "runtime-deep", "medium"),
        )
        .unwrap();
    let events = drain_turn(&mut p, &turn, Duration::from_secs(5), |_| {}).unwrap();
    assert!(events
        .iter()
        .any(|e| matches!(e, ProviderEvent::Warning(w) if w.contains("malformed JSON"))));
    assert!(events.iter().all(|e| !matches!(
        e,
        ProviderEvent::TurnCompleted {
            status: ProviderTurnStatus::Failed,
            ..
        }
    )));
    assert_eq!(collect_text(&events), "Hello from fake codex");
    assert!(matches!(
        completion(&events),
        Some(ProviderEvent::TurnCompleted {
            status: ProviderTurnStatus::Completed,
            ..
        })
    ));
}

#[test]
fn codex_slow_turn_times_out_then_resumes_streaming() {
    let mut p = CodexProvider::new(fake_config("slow", None));
    let session = p
        .start_session(&SessionRequest::new(project_dir()))
        .unwrap();
    let turn = p
        .send_turn(
            &session,
            &make_turn(&session, "x", "runtime-deep", "medium"),
        )
        .unwrap();
    // Consume any immediate events (e.g. turn/started), then hit a real timeout.
    let start = std::time::Instant::now();
    loop {
        match p.stream_events(&turn, Duration::from_millis(120)) {
            Ok(ev) if ev.is_empty() => panic!("unexpected empty batch before timeout"),
            Ok(_) => {
                if start.elapsed() > Duration::from_millis(200) {
                    break;
                }
            }
            Err(ProviderError::Timeout(_)) => break,
            Err(other) => panic!("unexpected error before timeout: {other:?}"),
        }
    }
    let timed_out = p
        .stream_events(&turn, Duration::from_millis(80))
        .unwrap_err();
    assert!(
        matches!(timed_out, ProviderError::Timeout(_)),
        "got {timed_out:?}"
    );
    let events = drain_turn(&mut p, &turn, Duration::from_secs(5), |_| {}).unwrap();
    assert_eq!(collect_text(&events), "Slow but done");
    assert!(matches!(
        completion(&events),
        Some(ProviderEvent::TurnCompleted {
            status: ProviderTurnStatus::Completed,
            ..
        })
    ));
}

#[test]
fn codex_duplicate_and_late_events_are_tolerated() {
    let mut p = CodexProvider::new(fake_config("duplicate_reordered", None));
    let session = p
        .start_session(&SessionRequest::new(project_dir()))
        .unwrap();
    let turn = p
        .send_turn(
            &session,
            &make_turn(&session, "x", "runtime-deep", "medium"),
        )
        .unwrap();
    let events = drain_turn(&mut p, &turn, Duration::from_secs(5), |_| {}).unwrap();
    assert_eq!(
        collect_text(&events),
        "Part A",
        "late text after completion must not be delivered"
    );
    let completions = events
        .iter()
        .filter(|e| matches!(e, ProviderEvent::TurnCompleted { .. }))
        .count();
    assert_eq!(completions, 1);
    // Duplicate completion/late delta were queued; still no more events.
    let extra = p.stream_events(&turn, Duration::from_millis(50)).unwrap();
    assert!(
        extra.is_empty(),
        "expected no late/duplicate events, got {extra:?}"
    );
}

#[test]
fn codex_limits_by_duration_swapped_slots_missing_windows_and_unknown_method() {
    // Swapped slots: primary is weekly, secondary is 5h. Identify by windowDurationMins only.
    let mut p = CodexProvider::new(fake_config("limits_odd", None));
    let usage = p.usage().unwrap();
    assert!(usage.available);
    assert_eq!(usage.limits.len(), 2);
    let weekly = usage
        .limits
        .iter()
        .find(|w| w.window_mins == Some(10_080))
        .unwrap();
    assert!((weekly.used_pct - 61.0).abs() < 1e-9);
    assert!((weekly.remaining_pct - 39.0).abs() < 1e-9);
    let five = usage
        .limits
        .iter()
        .find(|w| w.window_mins == Some(300))
        .unwrap();
    assert!((five.used_pct - 12.0).abs() < 1e-9);
    assert_eq!(five.resets_at_unix, Some(1_800_000_000));
    assert_eq!(weekly.resets_at_unix, Some(1_900_000_000));

    // No windows at all (primary/secondary null) is normal, not an error.
    let mut p = CodexProvider::new(fake_config("no_limits", None));
    let usage = p.usage().unwrap();
    assert!(usage.available);
    assert!(usage.limits.is_empty());

    // Unknown rateLimits method degrades to unavailable rather than failing.
    let mut p = CodexProvider::new(fake_config("no_limits_method", None));
    let usage = p.usage().unwrap();
    assert!(!usage.available);
    assert!(usage.limits.is_empty());
    assert!(usage.note.as_deref().unwrap_or("").contains("unavailable"));

    // Auth states never expose tokens and handle missing/unknown methods.
    let mut p = CodexProvider::new(fake_config("login_required", None));
    assert_eq!(p.auth_state(), AuthState::NotLoggedIn);
    let mut p = CodexProvider::new(fake_config("auth_unknown", None));
    assert!(matches!(p.auth_state(), AuthState::Unknown(_)));
}

#[test]
fn codex_discovery_functions_and_contract_helpers() {
    use hive_providers::discovery::{windows_path_to_wsl, wsl_probe_command, wsl_unc_to_linux};
    assert_eq!(
        windows_path_to_wsl(Path::new("C:\\ProjectC\\HiveRoute")).as_deref(),
        Some("/mnt/c/ProjectC/HiveRoute")
    );
    assert_eq!(
        wsl_unc_to_linux("\\\\wsl$\\Ubuntu\\home\\dev\\repo").as_deref(),
        Some("/home/dev/repo")
    );
    assert_eq!(
        wsl_unc_to_linux("\\\\wsl.localhost\\Ubuntu-24.04\\srv\\app").as_deref(),
        Some("/srv/app")
    );
    assert!(wsl_unc_to_linux("C:\\ProjectC\\HiveRoute").is_none());
    let probe = wsl_probe_command("Ubuntu");
    assert!(probe.iter().any(|a| a.contains("command -v codex")));
    let p = CodexProvider::new(fake_config("happy", None));
    let det = p.detect();
    assert!(det.installed);
    assert!(det.path.is_some());
    // Discovery helper with nonexistent path reports not installed.
    let nope = detect_command(Path::new("C:\\definitely\\missing\\codex.exe"));
    assert!(!nope.installed);
    // Fake provider contract basics.
    let mut fake = FakeProvider::new("fake-a").with_behavior(FakeBehavior::Happy {
        response: "ok".into(),
    });
    assert_eq!(fake.kind(), ProviderKind::Fake);
    assert!(fake.auth_state().is_logged_in());
    let models = fake.list_models().unwrap();
    assert_eq!(models.len(), 2);
    assert!(models.iter().all(|m| m.provider == "fake-a"));
    let session = fake
        .start_session(&SessionRequest::new(project_dir()))
        .unwrap();
    let turn = fake
        .send_turn(&session, &make_turn(&session, "hello", "fake-deep", "high"))
        .unwrap();
    let events = drain_turn(&mut fake, &turn, Duration::from_secs(1), |_| {}).unwrap();
    assert_eq!(collect_text(&events), "ok");
    assert_eq!(fake.history.len(), 1);
}
