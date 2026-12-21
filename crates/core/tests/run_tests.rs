#![allow(clippy::field_reassign_with_default)]
use hive_core::attachments::{attachment_input_from_artifact, store_attachment, AttachOptions};
use hive_core::config::AppConfig;
use hive_core::run::{
    run_task, AllowAllApprovals, ApprovalHandler, ApprovalPrompt, DenyAllApprovals, RunOptions,
};
use hive_core::store::Store;
use hive_core::ProviderRegistry;
use hive_providers::{
    ApprovalDecision as ProviderApprovalDecision, FakeBehavior, FakeProvider, FakeScript,
};
use std::sync::Arc;
use tempfile::TempDir;

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&[8, 6, 0, 0, 0]);
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(b"IEND");
    out
}

fn registry(providers: Vec<FakeProvider>) -> ProviderRegistry {
    let mut r = ProviderRegistry::new();
    for p in providers {
        r.register(Box::new(p)).unwrap();
    }
    r
}

fn counter_verifier(dir: &std::path::Path) -> String {
    if cfg!(windows) {
        let ps = "$c = if (Test-Path counter.txt) { [int](Get-Content counter.txt) } else { 0 }\n$c++\nSet-Content counter.txt $c\nif ($c -eq 2) { Write-Output 'regression check failed'; exit 1 } else { Write-Output 'ok'; exit 0 }\n";
        std::fs::write(dir.join("check.ps1"), ps).unwrap();
        "powershell -NoProfile -ExecutionPolicy Bypass -File check.ps1".into()
    } else {
        let sh = "#!/bin/sh\nc=$(cat counter.txt 2>/dev/null || echo 0)\nc=$((c+1))\necho $c > counter.txt\nif [ \"$c\" -eq 2 ]; then echo 'regression check failed'; exit 1; else echo ok; exit 0; fi\n";
        std::fs::write(dir.join("check.sh"), sh).unwrap();
        "sh check.sh".into()
    }
}

struct SessionAllowHandler;
impl ApprovalHandler for SessionAllowHandler {
    fn decide(&mut self, _prompt: &ApprovalPrompt) -> ProviderApprovalDecision {
        ProviderApprovalDecision::AllowForSession
    }
}

#[test]
fn happy_path_records_task_turn_decision_events_usage_and_audit() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let config = AppConfig::default();
    let reg = registry(vec![FakeProvider::new("fake-pro")]);
    let mut opts = RunOptions::new(dir.path(), "Fix failing parser test in CSV export");
    opts.verify = false;
    let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(report.ok, "report error: {:?}", report.error);
    assert_eq!(report.status, "done");
    assert_eq!(report.task.status, "done");
    assert_eq!(report.thread.status, "idle");
    assert!(report.final_response.contains("Fake response for:"));
    assert!(report.final_response.contains("Fix failing parser test"));
    assert_eq!(report.turns.len(), 1);
    let tr = &report.turns[0];
    assert_eq!(tr.turn.provider, "fake-pro");
    assert_eq!(tr.turn.status, "completed");
    assert!(tr.turn.router_decision_json.is_some());
    assert!(tr.decision.is_some());
    assert!(tr.turn.cost_pct > 0.0);
    // Decision is persisted and explainable.
    let decision_json = store.get_router_decision_json(&tr.turn.id).unwrap();
    assert_eq!(decision_json["provider"], "fake-pro");
    assert_eq!(decision_json["model"], tr.turn.model);
    assert!(decision_json["trace"]["rules"]
        .as_array()
        .is_some_and(|r| !r.is_empty()));
    assert!(decision_json["trace"]["candidates"]
        .as_array()
        .is_some_and(|c| !c.is_empty()));
    // Provider events persisted for replay.
    let events = store.list_events_for_turn(&tr.turn.id).unwrap();
    let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
    assert!(kinds.contains(&"text_delta"), "events: {kinds:?}");
    assert!(kinds.contains(&"turn_completed"), "events: {kinds:?}");
    // Usage samples captured.
    assert!(store.usage_sample_count("fake-pro").unwrap() >= 1);
    // FTS search finds the task by prompt words.
    let hits = store.search_history("parser", None, None, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].ref_id, tr.turn.id);
    // Audit chain is valid and includes task lifecycle entries.
    store.verify_audit().unwrap();
    let actions: Vec<String> = store
        .list_audit()
        .unwrap()
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert!(actions.contains(&"task.created".into()));
    assert!(actions.contains(&"task.completed".into()));
    // Thread route updated.
    let thread = store.get_thread(&report.thread.id).unwrap();
    assert_eq!(thread.provider.as_deref(), Some("fake-pro"));
    assert_eq!(thread.model.as_deref(), Some(tr.turn.model.as_str()));
    // Stats include the turn.
    let stats = store.model_stats().unwrap();
    assert_eq!(stats.len(), 1);
    assert_eq!(stats[0].turns, 1);
    assert_eq!(stats[0].successes, 1);
}

#[test]
fn pinned_model_and_effort_override_routing() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let config = AppConfig::default();
    let reg = registry(vec![FakeProvider::new("fake-pro")]);
    let mut opts = RunOptions::new(
        dir.path(),
        "Implement a distributed transactional scheduler",
    );
    opts.verify = false;
    opts.provider = Some("fake-pro".into());
    opts.model = Some("fake-fast".into());
    opts.effort = Some("low".into());
    let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(report.ok, "error: {:?}", report.error);
    let tr = &report.turns[0];
    assert_eq!(tr.turn.provider, "fake-pro");
    assert_eq!(tr.turn.model, "fake-fast");
    assert_eq!(tr.turn.effort, "low");
    assert!(tr
        .decision
        .as_ref()
        .unwrap()
        .reason
        .to_lowercase()
        .contains("pin"));
}

#[test]
fn pinned_model_without_provider_is_rejected() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let config = AppConfig::default();
    let reg = registry(vec![FakeProvider::new("fake-pro")]);
    let mut opts = RunOptions::new(dir.path(), "task");
    opts.verify = false;
    opts.model = Some("fake-fast".into());
    let err = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap_err();
    assert!(
        matches!(err, hive_core::CoreError::Invalid(_)),
        "got {err:?}"
    );
}

#[test]
fn approval_allow_deny_session_and_policy_deny_override() {
    // Allow.
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let config = AppConfig::default();
    let provider = FakeProvider::new("fake-pro").with_behavior(FakeBehavior::NeedsApproval {
        command: "cargo test --workspace".into(),
        allow_response: "All green".into(),
        deny_response: "Stopped by user".into(),
    });
    let reg = registry(vec![provider]);
    let mut opts = RunOptions::new(dir.path(), "Run tests");
    opts.verify = false;
    let report = run_task(&store, &config, &reg, &opts, &mut AllowAllApprovals).unwrap();
    assert!(report.ok, "error: {:?}", report.error);
    assert_eq!(report.approvals.len(), 1);
    assert_eq!(report.approvals[0].decision, "allow");
    assert_eq!(report.approvals[0].kind, "command_execution");
    assert!(report.final_response.contains("All green"));
    assert!(!report.final_response.contains("Stopped by user"));
    let actions: Vec<String> = store
        .list_audit()
        .unwrap()
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert!(actions.contains(&"approval.requested".into()));
    assert!(actions.contains(&"approval.decided".into()));
    store.verify_audit().unwrap();

    // Deny.
    let dir = TempDir::new().unwrap();
    let store2 = Store::open_in_memory().unwrap();
    let provider = FakeProvider::new("fake-pro").with_behavior(FakeBehavior::NeedsApproval {
        command: "cargo test --workspace".into(),
        allow_response: "All green".into(),
        deny_response: "Stopped by user".into(),
    });
    let reg = registry(vec![provider]);
    let mut opts = RunOptions::new(dir.path(), "Run tests");
    opts.verify = false;
    let report = run_task(&store2, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(!report.ok);
    assert_eq!(report.status, "failed");
    assert_eq!(report.approvals.len(), 1);
    assert_eq!(report.approvals[0].decision, "deny");
    assert!(report
        .error
        .as_deref()
        .unwrap_or("")
        .contains("approval declined"));
    assert_eq!(report.task.status, "failed");

    // AllowForSession label.
    let dir = TempDir::new().unwrap();
    let store3 = Store::open_in_memory().unwrap();
    let provider = FakeProvider::new("fake-pro").with_behavior(FakeBehavior::NeedsApproval {
        command: "cargo test --workspace".into(),
        allow_response: "ok".into(),
        deny_response: "no".into(),
    });
    let reg = registry(vec![provider]);
    let mut opts = RunOptions::new(dir.path(), "Run tests");
    opts.verify = false;
    let report = run_task(&store3, &config, &reg, &opts, &mut SessionAllowHandler).unwrap();
    assert!(report.ok);
    assert_eq!(report.approvals[0].decision, "allow_for_session");

    // Policy deny always wins, even with an allow-all handler.
    let dir = TempDir::new().unwrap();
    let store4 = Store::open_in_memory().unwrap();
    let provider = FakeProvider::new("fake-pro").with_behavior(FakeBehavior::NeedsApproval {
        command: "rm -rf /".into(),
        allow_response: "SHOULD NOT RUN".into(),
        deny_response: "blocked by policy".into(),
    });
    let reg = registry(vec![provider]);
    let mut opts = RunOptions::new(dir.path(), "Dangerous command test");
    opts.verify = false;
    let report = run_task(&store4, &config, &reg, &opts, &mut AllowAllApprovals).unwrap();
    assert!(!report.ok);
    assert_eq!(report.approvals[0].decision, "deny");
    assert!(!report.final_response.contains("SHOULD NOT RUN"));
    let denied = store4
        .list_audit()
        .unwrap()
        .into_iter()
        .find(|e| e.action == "approval.decided")
        .unwrap();
    assert_eq!(denied.decision, "deny");
}

#[test]
fn rate_limit_triggers_fallback_with_handoff_and_records_both_turns() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let config = AppConfig::default();
    let a = FakeProvider::new("a-codex").with_script(FakeScript::new([FakeBehavior::RateLimit]));
    let b = FakeProvider::new("b-backup").with_behavior(FakeBehavior::Happy {
        response: "fallback worked".into(),
    });
    let reg = registry(vec![a, b]);
    let mut opts = RunOptions::new(dir.path(), "Fix parser bug");
    opts.verify = false;
    let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(report.ok, "error: {:?}", report.error);
    assert_eq!(report.final_response, "fallback worked");
    assert_eq!(
        report.turns.len(),
        2,
        "one rate-limited attempt + one fallback attempt"
    );
    assert_eq!(report.turns[0].turn.status, "rate_limited");
    assert_eq!(report.turns[0].turn.provider, "a-codex");
    assert_eq!(report.turns[1].turn.status, "completed");
    assert_eq!(report.turns[1].turn.provider, "b-backup");
    assert!(report.turns[1]
        .turn
        .prompt
        .contains("[Context handoff from previous model]"));
    let switched = report.switched_to.clone().expect("switched_to reported");
    assert_eq!(switched, "b-backup/fake-fast");
    let reason = report.switch_reason.clone().unwrap_or_default();
    assert!(
        reason.contains("switched from a-codex/"),
        "reason: {reason}"
    );
    // Audit contains fallback switch; events include first turn failure.
    let actions: Vec<String> = store
        .list_audit()
        .unwrap()
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert!(actions.contains(&"router.fallback_switch".into()));
    store.verify_audit().unwrap();
    assert_eq!(report.task.status, "done");
    // Both turns were indexed: rate-limited attempt failed, fallback succeeded.
    let stats = store.model_stats().unwrap();
    let a_row = stats.iter().find(|s| s.provider == "a-codex").unwrap();
    assert_eq!(a_row.failures, 1);
    let b_row = stats.iter().find(|s| s.provider == "b-backup").unwrap();
    assert_eq!(b_row.successes, 1);
}

#[test]
fn provider_failure_with_exhausted_chain_reports_failed_task() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let config = AppConfig::default();
    let p =
        FakeProvider::new("only-one").with_behavior(FakeBehavior::Fail("provider crashed".into()));
    let reg = registry(vec![p]);
    let mut opts = RunOptions::new(dir.path(), "Fix parser bug");
    opts.verify = false;
    let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(!report.ok);
    assert_eq!(report.status, "failed");
    assert_eq!(report.task.status, "failed");
    let err = report.error.clone().unwrap_or_default();
    assert!(
        err.contains("no fallback step remained available") || err.contains("provider crashed"),
        "err: {err}"
    );
    assert_eq!(report.turns.len(), 1);
    assert_eq!(report.turns[0].turn.status, "failed");
    store.verify_audit().unwrap();
}

#[test]
fn verification_regression_escalates_and_succeeds_on_next_attempt() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut config = AppConfig::default();
    config.router.max_escalations = 2;
    config.router.turn_timeout_secs = 30;
    config.verification.commands = vec![counter_verifier(dir.path())];
    let reg = registry(vec![FakeProvider::new("fake-pro")]);
    let mut opts = RunOptions::new(dir.path(), "Fix a subtle parser regression");
    opts.verify = true;
    let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(report.ok, "error: {:?}", report.error);
    assert_eq!(report.status, "done");
    assert_eq!(
        report.turns.len(),
        2,
        "first attempt fails verification, second succeeds"
    );
    assert_eq!(report.turns[0].turn.status, "verification_failed");
    assert_eq!(report.turns[0].turn.escalation, 0);
    assert_eq!(report.turns[1].turn.status, "completed");
    assert_eq!(report.turns[1].turn.escalation, 1);
    // Escalation raised the required tier in the router trace.
    let tier0 = report.turns[0]
        .decision
        .as_ref()
        .unwrap()
        .trace
        .base_required_tier;
    let tier1 = report.turns[1]
        .decision
        .as_ref()
        .unwrap()
        .trace
        .base_required_tier;
    assert!(
        tier1 > tier0,
        "tier should escalate: {tier0:?} -> {tier1:?}"
    );
    assert_eq!(report.task.status, "done");
    let verifications = store.list_verifications(&report.task.id).unwrap();
    assert_eq!(verifications.len(), 2);
    let actions: Vec<String> = store
        .list_audit()
        .unwrap()
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert!(actions.contains(&"verification.regression".into()));
    assert!(actions.contains(&"verification.escalate".into()));
    assert!(actions.contains(&"verification.passed".into()));
    assert!(report.verification.iter().all(|v| v.passed));
}

#[test]
fn pre_existing_failing_baseline_does_not_escalate() {
    let dir = TempDir::new().unwrap();
    // No Cargo.toml here: `cargo test` fails both before and after the turn, with no parsed tests.
    let store = Store::open_in_memory().unwrap();
    let mut config = AppConfig::default();
    config.verification.commands = vec!["cargo test --quiet".into()];
    config.verification.timeout_secs = 30;
    let reg = registry(vec![FakeProvider::new("fake-pro")]);
    let mut opts = RunOptions::new(dir.path(), "Fix parser bug");
    opts.verify = true;
    let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(
        report.ok,
        "pre-existing failure must not fail the task: {:?}",
        report.error
    );
    assert_eq!(
        report.turns.len(),
        1,
        "must not escalate on pre-existing failure"
    );
    assert_eq!(report.turns[0].turn.status, "completed");
    let _ = &report.turns;
}

#[test]
fn verification_failure_without_escalations_left_fails_task() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut config = AppConfig::default();
    config.router.max_escalations = 0;
    config.verification.commands = vec![counter_verifier(dir.path())];
    let reg = registry(vec![FakeProvider::new("fake-pro")]);
    let mut opts = RunOptions::new(dir.path(), "Fix bug");
    opts.verify = true;
    opts.max_escalations = Some(0);
    let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(!report.ok);
    assert_eq!(report.status, "failed");
    assert!(report
        .error
        .as_deref()
        .unwrap_or("")
        .contains("verification failed"));
    assert_eq!(report.turns.len(), 1);
    assert_eq!(report.turns[0].turn.status, "verification_failed");
    assert_eq!(report.task.status, "failed");
}

#[test]
fn disabled_models_are_excluded_from_routing_and_return_when_enabled() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let config = AppConfig::default();
    let reg = registry(vec![FakeProvider::new("fake-pro")]);
    store
        .set_model_enabled("fake-pro", "fake-deep", false)
        .unwrap();

    // A pin to a disabled model is not routable.
    let mut opts = RunOptions::new(dir.path(), "Fix parser bug");
    opts.verify = false;
    opts.provider = Some("fake-pro".into());
    opts.model = Some("fake-deep".into());
    let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(!report.ok, "disabled pinned model must not run");
    assert!(
        report
            .error
            .as_deref()
            .unwrap_or("")
            .contains("pinned route unavailable"),
        "error: {:?}",
        report.error
    );

    // Re-enabling the model makes the same pin routable again.
    store
        .set_model_enabled("fake-pro", "fake-deep", true)
        .unwrap();
    let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(report.ok, "error: {:?}", report.error);
    assert_eq!(report.turns[0].turn.model, "fake-deep");
}

#[test]
fn all_models_disabled_fails_with_no_eligible_candidate() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let config = AppConfig::default();
    let reg = registry(vec![FakeProvider::new("fake-pro")]);
    for model in ["fake-fast", "fake-deep"] {
        store.set_model_enabled("fake-pro", model, false).unwrap();
    }

    let mut opts = RunOptions::new(dir.path(), "Fix parser bug");
    opts.verify = false;
    let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(!report.ok);
    assert_eq!(report.status, "failed");
    let err = report.error.clone().unwrap_or_default();
    assert!(err.contains("no eligible candidate"), "err: {err}");
    assert!(
        err.contains("all models disabled"),
        "the error should explain the preference filter: {err}"
    );
    assert!(report.turns.is_empty());
}

#[test]
fn secret_scanner_blocks_outbound_prompt_before_provider_call() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let config = AppConfig::default();
    assert!(config.security.block_on_secret);
    let reg = registry(vec![FakeProvider::new("fake-pro")]);
    let key = format!("sk-{}", "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmn");
    let mut opts = RunOptions::new(
        dir.path(),
        format!("Please use this key {key} to call the API"),
    );
    opts.verify = false;
    let err = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap_err();
    assert!(
        matches!(err, hive_core::CoreError::Invalid(_)),
        "got {err:?}"
    );
    assert!(err.to_string().contains("secret"));
    // No provider turn was recorded.
    assert!(store.all_turns().unwrap().is_empty());
}

#[test]
fn hooks_run_with_timeout_and_are_audited() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut config = AppConfig::default();
    config.hooks.pre_task = vec![if cfg!(windows) {
        "echo pre> pre_hook.txt".into()
    } else {
        "echo pre > pre_hook.txt".into()
    }];
    config.hooks.post_turn = vec![if cfg!(windows) {
        "echo post> post_hook.txt".into()
    } else {
        "echo post > post_hook.txt".into()
    }];
    config.hooks.on_failure = vec!["exit 1".into()];
    config.hooks.timeout_secs = 10;
    let reg = registry(vec![FakeProvider::new("fake-pro")]);
    let mut opts = RunOptions::new(dir.path(), "Fix parser bug");
    opts.verify = false;
    let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(report.ok);
    assert!(dir.path().join("pre_hook.txt").is_file());
    assert!(dir.path().join("post_hook.txt").is_file());
    let actions: Vec<String> = store
        .list_audit()
        .unwrap()
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert!(actions.contains(&"hook.pre_task".into()));
    assert!(actions.contains(&"hook.post_turn".into()));
}

#[test]
fn image_attachment_routes_only_to_vision_capable_model_and_pin_incompatibility_is_reported() {
    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().join("data");
    let project_root = dir.path().join("proj");
    std::fs::create_dir_all(&project_root).unwrap();
    let mut config = AppConfig::default();
    config.data_dir = Some(data_dir);
    let store = Store::open_in_memory().unwrap();
    let project = store.ensure_project(&project_root, None).unwrap();
    let png = png_bytes(64, 48);
    let stored = store_attachment(
        &store,
        &config,
        &project.id,
        None,
        "screen.png",
        &png,
        &AttachOptions::default(),
    )
    .unwrap();
    assert_eq!(stored.artifact.width, Some(64));
    assert_eq!(stored.artifact.height, Some(48));
    let att_input = attachment_input_from_artifact(&stored.artifact).unwrap();
    let reg = registry(vec![FakeProvider::new("fake-pro")]);
    let mut opts = RunOptions::new(&project_root, "Fix parser bug");
    opts.verify = false;
    opts.attachments = vec![att_input.clone()];
    let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(report.ok, "error: {:?}", report.error);
    let tr = &report.turns[0];
    assert_eq!(
        tr.turn.model, "fake-deep",
        "vision requires the vision-capable fake model"
    );
    let decision = tr.decision.as_ref().unwrap();
    let fast = decision
        .trace
        .candidates
        .iter()
        .find(|c| c.model == "fake-fast")
        .unwrap();
    assert!(!fast.eligible);
    assert!(fast
        .rejected_reason
        .as_deref()
        .unwrap_or("")
        .contains("vision"));

    // Pinning the non-vision model must be rejected with a clear report.
    let mut opts2 = RunOptions::new(&project_root, "Fix parser bug");
    opts2.verify = false;
    opts2.attachments = vec![att_input];
    opts2.provider = Some("fake-pro".into());
    opts2.model = Some("fake-fast".into());
    let report2 = run_task(&store, &config, &reg, &opts2, &mut DenyAllApprovals).unwrap();
    assert!(!report2.ok);
    assert!(report2
        .error
        .as_deref()
        .unwrap_or("")
        .to_lowercase()
        .contains("vision"));
    let _ = Arc::new(());
}

#[test]
fn subscription_pool_limits_automatic_routes_pins_and_fallbacks() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let config: AppConfig = toml::from_str(
        r#"[providers.subscription_models]
        opencode = ["fake-fast"]"#,
    )
    .unwrap();
    let reg = registry(vec![
        FakeProvider::new("codex"),
        FakeProvider::new("opencode"),
    ]);
    let mut opts = RunOptions::new(dir.path(), "Summarize the test plan");
    opts.verify = false;
    let result = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(result.ok);
    assert_eq!(result.turns[0].turn.provider, "opencode");
    assert_eq!(result.turns[0].turn.model, "fake-fast");

    let limited = registry(vec![
        FakeProvider::new("opencode").with_behavior(FakeBehavior::RateLimit),
        FakeProvider::new("codex"),
    ]);
    let failed = run_task(&store, &config, &limited, &opts, &mut DenyAllApprovals).unwrap();
    assert!(!failed.ok);
    assert_eq!(failed.turns.len(), 1);
    assert_eq!(failed.turns[0].turn.status, "rate_limited");

    opts.provider = Some("opencode".into());
    opts.model = Some("fake-deep".into());
    let rejected = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(!rejected.ok);
    assert!(rejected.turns.is_empty());
    assert!(rejected.error.unwrap().contains("fake-deep"));
}

#[test]
fn subscription_pool_rejects_empty_or_unknown_entries() {
    for body in ["", "codex = []", "codex = [' ']", "other = ['model']"] {
        let cfg: AppConfig =
            toml::from_str(&format!("[providers.subscription_models]\n{body}")).unwrap();
        assert!(cfg.validate().is_err(), "accepted {body:?}");
    }
}
