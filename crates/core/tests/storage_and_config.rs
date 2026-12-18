#![allow(clippy::field_reassign_with_default, clippy::too_many_arguments)]
use hive_core::config::{AppConfig, RouterSettings, SecuritySettings};
use hive_core::models::*;
use hive_core::queue::*;
use hive_core::replay::*;
use hive_core::run::LoopDetector;
use hive_core::stats::savings_summary;
use hive_core::store::Store;
use hive_core::AppConfig as RootConfig;
use hive_core::CoreError;
use hive_providers::{ProviderEvent, RateLimitWindowInfo, UsageSnapshot};
use hive_router::{LimitWindow, RoutingMode};
use std::path::PathBuf;
use tempfile::TempDir;

fn usage(used_5h: f64, used_week: f64) -> UsageSnapshot {
    UsageSnapshot {
        available: true,
        limits: vec![
            RateLimitWindowInfo {
                window_mins: Some(300),
                used_pct: used_5h,
                remaining_pct: 100.0 - used_5h,
                resets_at_unix: Some(1_800_000_000),
                slot: Some("primary".into()),
            },
            RateLimitWindowInfo {
                window_mins: Some(10_080),
                used_pct: used_week,
                remaining_pct: 100.0 - used_week,
                resets_at_unix: Some(1_900_000_000),
                slot: Some("secondary".into()),
            },
        ],
        note: None,
    }
}

fn create_turn(
    store: &Store,
    task_id: &str,
    thread_id: &str,
    provider: &str,
    model: &str,
    tier: &str,
    task_type: &str,
    prompt: &str,
) -> Turn {
    let new_turn = NewTurn {
        task_id: task_id.into(),
        thread_id: Some(thread_id.into()),
        provider: provider.into(),
        model: model.into(),
        effort: "medium".into(),
        tier: tier.into(),
        task_type: task_type.into(),
        prompt: prompt.into(),
        limit_before_json: None,
        escalation: 0,
        router_decision_json: Some("{\"provider\":\"x\"}".into()),
    };
    store.create_turn(&new_turn).unwrap()
}

#[test]
fn migrations_apply_and_reopen_preserves_data() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("data").join("hiveroute.db");
    let store = Store::open(&db).unwrap();
    assert_eq!(store.db().schema_version().unwrap(), 4);
    assert!(
        store.migrate().unwrap().is_empty(),
        "migrations are idempotent"
    );
    assert_eq!(store.db().integrity_check().unwrap(), "ok");

    let project = store.ensure_project(dir.path(), Some("Demo")).unwrap();
    assert_eq!(project.name, "Demo");
    let thread = store.create_thread(&project.id, "Main thread").unwrap();
    let task = store
        .create_task(&NewTask::simple(&project.id, "Fix parser bug"))
        .unwrap();
    let turn = create_turn(
        &store,
        &task.id,
        &thread.id,
        "codex",
        "runtime-deep",
        "high",
        "bug_fix",
        "Fix parser bug",
    );
    store
        .finish_turn(
            &turn.id,
            &FinishTurn {
                response: Some("Fixed parser bug".into()),
                tokens: 100,
                input_tokens: 60,
                output_tokens: 40,
                limit_after_json: None,
                cost_pct: 2.0,
                cost_is_estimated: false,
                duration_ms: 500,
                status: "completed".into(),
                error: None,
            },
        )
        .unwrap();
    store
        .append_audit("tester", Some(&task.id), "task.completed", "allow", "ok")
        .unwrap();
    drop(store);

    // Reopen (simulates restart/crash recovery): all data still there, no re-migration.
    let store = Store::open(&db).unwrap();
    assert_eq!(store.db().schema_version().unwrap(), 4);
    let projects = store.list_projects().unwrap();
    assert_eq!(projects.len(), 1);
    let loaded = store.get_turn(&turn.id).unwrap();
    assert_eq!(loaded.response.as_deref(), Some("Fixed parser bug"));
    assert_eq!(loaded.status, "completed");
    assert_eq!(store.list_turns(&task.id).unwrap().len(), 1);
    assert_eq!(store.list_audit().unwrap().len(), 1);
    assert_eq!(store.db().integrity_check().unwrap(), "ok");
}

#[test]
fn migration_from_v1_fixture_upgrades_without_data_loss() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("legacy.db");
    let fixture = include_str!("../../../fixtures/db/v1_fixture.sql");
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(fixture).unwrap();
    }
    // Before opening with Store, schema is version 1.
    let store = Store::open(&db_path).unwrap();
    assert_eq!(store.db().schema_version().unwrap(), 4);
    let projects = store.list_projects().unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].id, "prj_legacy");
    assert!(projects[0].last_opened_at.is_none());
    let threads = store.list_threads("prj_legacy").unwrap();
    assert_eq!(threads.len(), 1);
    let tasks = store.list_tasks("prj_legacy").unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].prompt, "Legacy prompt about parser");
    let turns = store.list_turns("tsk_legacy").unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(
        turns[0].response.as_deref(),
        Some("Legacy response fixed parser")
    );
    assert_eq!(turns[0].tokens, 1234);
    assert_eq!(turns[0].cost_pct, 2.5);
    // Re-migrating is a no-op.
    assert!(store.migrate().unwrap().is_empty());
    // New column and indexes exist.
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let cols: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('projects') WHERE name = 'last_opened_at'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(cols, 1);
    let idx: i64 = conn
        .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_turns_provider_model'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(idx, 1);
}

#[test]
fn audit_chain_persists_and_detects_tampering() {
    let store = Store::open_in_memory().unwrap();
    let e1 = store
        .append_audit(
            "user",
            Some("t1"),
            "approval.decided",
            "allow",
            "cargo test",
        )
        .unwrap();
    let e2 = store
        .append_audit("core", Some("t1"), "task.completed", "allow", "done")
        .unwrap();
    let e3 = store
        .append_audit("user", None, "policy.changed", "allow", "reserve=15")
        .unwrap();
    assert_eq!(e1.seq, 1);
    assert_eq!(e2.seq, 2);
    assert_eq!(e3.seq, 3);
    assert_eq!(e1.prev_hash, "0".repeat(64));
    assert_eq!(e2.prev_hash, e1.entry_hash);
    assert_eq!(e3.prev_hash, e2.entry_hash);
    store.verify_audit().unwrap();
    assert_eq!(store.list_audit().unwrap().len(), 3);

    store.tamper_audit_for_test(2).unwrap();
    let err = store.verify_audit().unwrap_err();
    assert!(
        matches!(err, CoreError::Audit(_)),
        "expected audit error, got {err:?}"
    );
}

#[test]
fn fts_history_search_and_filters() {
    let store = Store::open_in_memory().unwrap();
    let dir = TempDir::new().unwrap();
    let project = store
        .ensure_project(dir.path(), Some("SearchProj"))
        .unwrap();
    let thread = store.create_thread(&project.id, "Thread").unwrap();
    let task = store
        .create_task(&NewTask::simple(&project.id, "search"))
        .unwrap();
    let t1 = create_turn(
        &store,
        &task.id,
        &thread.id,
        "codex",
        "runtime-deep",
        "high",
        "bug_fix",
        "Fix parser bug in CSV export",
    );
    store
        .finish_turn(
            &t1.id,
            &FinishTurn {
                response: Some("Updated parser to handle quoted commas".into()),
                tokens: 10,
                input_tokens: 5,
                output_tokens: 5,
                limit_after_json: None,
                cost_pct: 1.0,
                cost_is_estimated: true,
                duration_ms: 100,
                status: "completed".into(),
                error: None,
            },
        )
        .unwrap();
    let t2 = create_turn(
        &store,
        &task.id,
        &thread.id,
        "codex",
        "runtime-fast",
        "low",
        "feature",
        "Add dark theme toggle",
    );
    store
        .finish_turn(
            &t2.id,
            &FinishTurn {
                response: Some("Theme toggle implemented".into()),
                tokens: 8,
                input_tokens: 4,
                output_tokens: 4,
                limit_after_json: None,
                cost_pct: 0.5,
                cost_is_estimated: true,
                duration_ms: 80,
                status: "completed".into(),
                error: None,
            },
        )
        .unwrap();

    let hits = store
        .search_history("parser", Some(&project.id), None, 10)
        .unwrap();
    assert_eq!(hits.len(), 1, "hits: {hits:?}");
    assert_eq!(hits[0].ref_id, t1.id);
    assert_eq!(hits[0].kind, "turn");
    assert!(
        hits[0].snippet.contains("parser") || hits[0].snippet.contains("Parser"),
        "snippet: {}",
        hits[0].snippet
    );
    // Response text is indexed too.
    let hits = store
        .search_history("quoted", None, Some("turn"), 10)
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].ref_id, t1.id);
    // Project filter excludes other projects.
    let other_dir = TempDir::new().unwrap();
    let other = store
        .ensure_project(other_dir.path(), Some("Other"))
        .unwrap();
    assert!(store
        .search_history("parser", Some(&other.id), None, 10)
        .unwrap()
        .is_empty());
    // Prefix search works and empty query returns empty.
    assert_eq!(
        store.search_history("pars", None, None, 10).unwrap().len(),
        1
    );
    assert!(store
        .search_history("   ", None, None, 10)
        .unwrap()
        .is_empty());
    // FTS operators in user input do not break the query.
    let _ = store.search_history("parser OR", None, None, 10).unwrap();
    let _ = store.search_history("parser\"", None, None, 10).unwrap();
}

#[test]
fn export_csv_json_and_wipe_project() {
    let store = Store::open_in_memory().unwrap();
    let dir = TempDir::new().unwrap();
    let project = store
        .ensure_project(dir.path(), Some("Export, \"Proj\""))
        .unwrap();
    let thread = store.create_thread(&project.id, "Thread").unwrap();
    let task = store
        .create_task(&NewTask::simple(&project.id, "Export test"))
        .unwrap();
    let turn = create_turn(
        &store,
        &task.id,
        &thread.id,
        "codex",
        "runtime-deep",
        "high",
        "bug_fix",
        "Fix, \"CSV\"",
    );
    store
        .finish_turn(
            &turn.id,
            &FinishTurn {
                response: Some("Done".into()),
                tokens: 42,
                input_tokens: 20,
                output_tokens: 22,
                limit_after_json: None,
                cost_pct: 3.25,
                cost_is_estimated: false,
                duration_ms: 250,
                status: "completed".into(),
                error: None,
            },
        )
        .unwrap();

    let json = store.export_project_json(&project.id).unwrap();
    assert_eq!(json["project"]["id"], project.id);
    assert_eq!(json["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(json["turns"].as_array().unwrap().len(), 1);
    assert_eq!(json["turns"][0]["provider"], "codex");

    let csv = store.export_turns_csv(Some(&project.id)).unwrap();
    assert!(csv.starts_with("turn_id,task_id,thread_id,provider,model,effort,tier,task_type,status,tokens,cost_pct,cost_is_estimated,duration_ms,escalation,created_at\n"));
    let line = csv.lines().nth(1).unwrap();
    assert!(line.contains("codex,runtime-deep,medium,high,bug_fix,completed,42,3.2500,0"));
    // All-project export also contains the row.
    assert!(store.export_turns_csv(None).unwrap().contains(&turn.id));

    store
        .append_audit("tester", Some(&task.id), "task.completed", "allow", "ok")
        .unwrap();
    let removed = store.wipe_project(&project.id).unwrap();
    assert_eq!(removed, 1);
    assert!(store.list_projects().unwrap().is_empty());
    assert!(store.list_tasks(&project.id).unwrap().is_empty());
    assert!(store
        .search_history("Export", None, None, 10)
        .unwrap()
        .is_empty());
    assert!(matches!(
        store.wipe_project(&project.id),
        Err(CoreError::NotFound(_))
    ));
    // Audit log is global and not silently wiped by project deletion.
    assert!(!store.list_audit().unwrap().is_empty());
}

#[test]
fn usage_samples_latest_feedback_stats_and_savings() {
    let store = Store::open_in_memory().unwrap();
    let dir = TempDir::new().unwrap();
    let project = store.ensure_project(dir.path(), Some("Stats")).unwrap();
    let thread = store.create_thread(&project.id, "T").unwrap();
    let task = store
        .create_task(&NewTask::simple(&project.id, "Task"))
        .unwrap();

    store
        .record_usage_sample("codex", None, None, &usage(10.0, 20.0))
        .unwrap();
    store
        .record_usage_sample("codex", Some("trn_x"), Some(&task.id), &usage(12.5, 25.0))
        .unwrap();
    assert_eq!(store.usage_sample_count("codex").unwrap(), 2);
    let latest = store.latest_usage("codex").unwrap().unwrap();
    assert_eq!(latest.limits.len(), 2);
    let w = latest
        .limits
        .iter()
        .find(|w| w.window_mins == Some(10_080))
        .unwrap();
    assert!((w.used_pct - 25.0).abs() < 1e-9);
    assert!((w.remaining_pct - 75.0).abs() < 1e-9);
    assert_eq!(w.resets_at_unix, Some(1_900_000_000));
    assert!(store.latest_usage("unknown").unwrap().is_none());

    let t1 = create_turn(
        &store,
        &task.id,
        &thread.id,
        "codex",
        "runtime-deep",
        "high",
        "bug_fix",
        "p1",
    );
    let t1 = store
        .finish_turn(
            &t1.id,
            &FinishTurn {
                response: Some("r1".into()),
                tokens: 100,
                input_tokens: 50,
                output_tokens: 50,
                limit_after_json: None,
                cost_pct: 1.5,
                cost_is_estimated: false,
                duration_ms: 200,
                status: "completed".into(),
                error: None,
            },
        )
        .unwrap();
    let t2 = create_turn(
        &store,
        &task.id,
        &thread.id,
        "codex",
        "runtime-fast",
        "low",
        "feature",
        "p2",
    );
    let _t2 = store
        .finish_turn(
            &t2.id,
            &FinishTurn {
                response: Some("r2".into()),
                tokens: 50,
                input_tokens: 20,
                output_tokens: 30,
                limit_after_json: None,
                cost_pct: 5.0,
                cost_is_estimated: true,
                duration_ms: 100,
                status: "failed".into(),
                error: Some("boom".into()),
            },
        )
        .unwrap();

    let stats = store.model_stats().unwrap();
    assert_eq!(stats.len(), 2);
    let high = stats.iter().find(|s| s.model == "runtime-deep").unwrap();
    assert_eq!(high.turns, 1);
    assert_eq!(high.successes, 1);
    assert!((high.success_rate - 1.0).abs() < 1e-9);
    assert!((high.total_cost_pct - 1.5).abs() < 1e-9);
    let low = stats.iter().find(|s| s.model == "runtime-fast").unwrap();
    assert_eq!(low.failures, 1);
    assert!((low.success_rate).abs() < 1e-9);

    let turns = store.all_turns().unwrap();
    let savings = savings_summary(&turns, 6.0);
    assert_eq!(savings.total_turns, 2);
    assert_eq!(savings.measured_turns, 1);
    assert_eq!(savings.estimated_turns, 1);
    assert!((savings.baseline_cost_pct - 12.0).abs() < 1e-9);
    assert!((savings.actual_cost_pct - 6.5).abs() < 1e-9);
    assert!((savings.saved_pct - ((6.0 - 1.5) + (6.0 - 5.0))).abs() < 1e-9);
    assert!((savings.coverage_ratio - 1.0).abs() < 1e-9);

    let cells = store.outcome_cells().unwrap();
    let high_cell = cells
        .iter()
        .find(|c| c.tier == hive_router::Tier::High)
        .unwrap();
    assert_eq!(high_cell.successes, 1);
    assert_eq!(high_cell.failures, 0);
    let low_cell = cells
        .iter()
        .find(|c| c.tier == hive_router::Tier::Low)
        .unwrap();
    assert_eq!(low_cell.successes, 0);
    assert_eq!(low_cell.failures, 1);

    store
        .record_feedback(
            &t1.id,
            Some(&task.id),
            Some(-1),
            true,
            Some("too expensive"),
        )
        .unwrap();
    assert_eq!(
        store.wrong_decision_turn_ids().unwrap(),
        vec![t1.id.clone()]
    );
    assert!(matches!(
        store.record_feedback("missing", None, None, false, None),
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn config_roundtrip_from_project_file_and_validation() {
    let default = AppConfig::default();
    assert_eq!(
        default.ui.theme, "light",
        "desktop defaults to the light theme"
    );
    default.validate().unwrap();
    let toml_text = toml::to_string(&default).unwrap();
    let parsed: AppConfig = toml::from_str(&toml_text).unwrap();
    assert_eq!(parsed.router.mode, default.router.mode);
    assert_eq!(parsed.security.profile, "workspace-write");
    assert!(parsed.roles.contains_key("integrator"));

    let dir = TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("hive.toml"),
        r#"
[router]
mode = "cost"
reserve_pct = 20.0
max_escalations = 1
cost_pct_by_tier = [0.5, 1.0, 2.0, 4.0]

[security]
profile = "workspace-write"
command_deny = ["^danger\\s"]
session_allow_secs = 600

[roles.reviewer]
permissions = "read-only"

[ui]
theme = "light"
language = "ru"
"#,
    )
    .unwrap();
    let loaded = RootConfig::load(Some(dir.path())).unwrap();
    assert_eq!(loaded.router.mode, RoutingMode::Cost);
    assert!((loaded.router.reserve_pct - 20.0).abs() < 1e-9);
    assert_eq!(loaded.router.max_escalations, 1);
    assert_eq!(loaded.ui.theme, "light");
    assert_eq!(loaded.ui.language, "ru");
    assert_eq!(
        loaded.roles.get("reviewer").unwrap().permissions.as_deref(),
        Some("read-only")
    );
    assert!(loaded.router.policy().validate().is_ok());

    // Explicit data_dir resolution.
    let mut c = AppConfig::default();
    c.data_dir = Some(dir.path().join("mydata"));
    assert_eq!(c.data_dir(), dir.path().join("mydata"));
    assert_eq!(c.db_path(), dir.path().join("mydata").join("hiveroute.db"));
    assert!(
        c.attachments_dir("prj_1")
            .ends_with("projects/prj_1/attachments")
            || c.attachments_dir("prj_1")
                .ends_with("projects\\prj_1\\attachments")
    );

    // Validation failures.
    let mut bad = RouterSettings::default();
    bad.critical_limit_pct = 50.0;
    bad.low_limit_pct = 30.0;
    assert!(bad.validate().is_err());
    let mut bad = RouterSettings::default();
    bad.exploration_rate = 0.2;
    assert!(bad.validate().is_err());
    let mut bad = SecuritySettings::default();
    bad.profile = "god-mode".into();
    assert!(bad.validate().is_err());
    let mut bad = SecuritySettings::default();
    bad.command_deny = vec!["(unclosed".into()];
    assert!(bad.validate().is_err());
}

#[test]
fn queue_deferral_waits_for_weekly_reset_and_handles_urgent_and_high_limits() {
    let store = Store::open_in_memory().unwrap();
    let dir = TempDir::new().unwrap();
    let project = store.ensure_project(dir.path(), None).unwrap();
    let task = store
        .create_task(&NewTask::simple(&project.id, "low priority"))
        .unwrap();
    let config = AppConfig::default();
    let now = 1_800_000_000i64;
    let reset = 1_800_003_600i64;
    let low_limits = vec![LimitWindow {
        duration_mins: 10_080,
        used_pct: 85.0,
        resets_at: Some(reset.to_string()),
    }];

    let job = maybe_defer_for_limits(
        &store,
        &config,
        &task.id,
        Some(&project.id),
        None,
        false,
        &low_limits,
        now,
    )
    .unwrap()
    .expect("non-urgent low-limit task must be deferred");
    assert_eq!(job.status, "deferred");
    let due = job.due_at_unix.unwrap();
    assert!(
        due >= reset && due <= reset + config.queue.jitter_secs as i64,
        "due {due}, reset {reset}"
    );
    assert_eq!(store.get_task(&task.id).unwrap().status, "deferred");
    let listed = list_queue(&store, false).unwrap();
    assert_eq!(listed.len(), 1);
    assert!(due_jobs(&store, reset - 1).unwrap().is_empty());
    let ready = claim_due_jobs(&store, due).unwrap();
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].status, "ready");
    assert!(due_jobs(&store, due + 5).unwrap().is_empty());
    update_job_status(&store, &job.id, "done").unwrap();
    assert_eq!(list_queue(&store, false).unwrap().len(), 0);
    assert_eq!(list_queue(&store, true).unwrap().len(), 1);

    // Urgent tasks are never deferred.
    assert!(maybe_defer_for_limits(
        &store,
        &config,
        &task.id,
        Some(&project.id),
        None,
        true,
        &low_limits,
        now
    )
    .unwrap()
    .is_none());
    // High remaining limits are not deferred.
    let high = vec![LimitWindow {
        duration_mins: 10_080,
        used_pct: 50.0,
        resets_at: Some(reset.to_string()),
    }];
    assert!(maybe_defer_for_limits(
        &store,
        &config,
        &task.id,
        Some(&project.id),
        None,
        false,
        &high,
        now
    )
    .unwrap()
    .is_none());
    // Only 5h window or no windows: no weekly deferral.
    let no_week = vec![LimitWindow {
        duration_mins: 300,
        used_pct: 95.0,
        resets_at: Some(reset.to_string()),
    }];
    assert!(maybe_defer_for_limits(
        &store,
        &config,
        &task.id,
        Some(&project.id),
        None,
        false,
        &no_week,
        now
    )
    .unwrap()
    .is_none());
    assert!(maybe_defer_for_limits(
        &store,
        &config,
        &task.id,
        Some(&project.id),
        None,
        false,
        &[],
        now
    )
    .unwrap()
    .is_none());
}

#[test]
fn replay_transcript_reconstructs_thread_from_stored_events() {
    let store = Store::open_in_memory().unwrap();
    let dir = TempDir::new().unwrap();
    let project = store.ensure_project(dir.path(), Some("Replay")).unwrap();
    let thread = store.create_thread(&project.id, "Replay thread").unwrap();
    let task = store
        .create_task(&NewTask::simple(&project.id, "Replay task"))
        .unwrap();
    let turn = create_turn(
        &store,
        &task.id,
        &thread.id,
        "codex",
        "runtime-deep",
        "high",
        "bug_fix",
        "Replay prompt",
    );
    store
        .insert_event(
            Some(&thread.id),
            Some(&task.id),
            Some(&turn.id),
            Some("codex"),
            "text_delta",
            "{\"text\":\"Hello\"}",
        )
        .unwrap();
    store
        .insert_event(
            Some(&thread.id),
            Some(&task.id),
            Some(&turn.id),
            Some("codex"),
            "turn_completed",
            "{\"status\":\"completed\"}",
        )
        .unwrap();
    store
        .finish_turn(
            &turn.id,
            &FinishTurn {
                response: Some("Replay answer".into()),
                tokens: 7,
                input_tokens: 3,
                output_tokens: 4,
                limit_after_json: None,
                cost_pct: 1.0,
                cost_is_estimated: true,
                duration_ms: 77,
                status: "completed".into(),
                error: None,
            },
        )
        .unwrap();
    store
        .insert_verification(
            &task.id,
            Some(&turn.id),
            "cargo test",
            "passed",
            Some("passed"),
            "ok",
            50,
        )
        .unwrap();

    let replay = replay_thread(&store, &thread.id).unwrap();
    assert_eq!(replay.thread.id, thread.id);
    assert_eq!(replay.turns.len(), 1);
    assert_eq!(replay.events.len(), 2);
    let text = &replay.transcript;
    let turn_id_ref = turn.id.as_str();
    for needle in [
        "Replay thread",
        turn_id_ref,
        "Replay prompt",
        "Replay answer",
        "event text_delta",
        "event turn_completed",
        "verification [passed]: cargo test",
        "tokens: 7",
    ] {
        assert!(
            text.contains(needle),
            "missing {needle:?} in replay:\n{text}"
        );
    }
    assert!(replay_events(&replay.events).contains("text_delta"));
}

#[test]
fn loop_detector_flags_repeated_signatures_but_not_short_or_distinct_events() {
    let mut detector = LoopDetector::new(3);
    let req = |cmd: &str| {
        ProviderEvent::ApprovalRequested(hive_providers::ApprovalRequest {
            id: "1".into(),
            kind: hive_providers::ApprovalKind::CommandExecution,
            summary: "run".into(),
            details: "{}".into(),
            command: Some(cmd.into()),
            cwd: None,
            diff: None,
            raw_params: serde_json::json!({}),
        })
    };
    assert!(detector.observe_event(&req("git push")).is_none());
    assert!(detector.observe_event(&req("cargo test")).is_none());
    assert!(detector.observe_event(&req("git push")).is_none());
    let hit = detector.observe_event(&req("git push"));
    assert!(hit.as_deref().unwrap_or("").contains("loop detected"));
    assert!(detector.triggered.is_some());

    let mut d2 = LoopDetector::new(3);
    let long = ProviderEvent::TextDelta {
        turn_id: "t".into(),
        text: "same repeated chunk".into(),
    };
    assert!(d2.observe_event(&long).is_none());
    assert!(d2.observe_event(&long).is_none());
    assert!(d2.observe_event(&long).is_some());
    let mut d3 = LoopDetector::new(3);
    let short = ProviderEvent::TextDelta {
        turn_id: "t".into(),
        text: "ok".into(),
    };
    for _ in 0..10 {
        assert!(d3.observe_event(&short).is_none());
    }
    let _ = PathBuf::new();
}
