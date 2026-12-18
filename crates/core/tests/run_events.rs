use hive_core::config::AppConfig;
use hive_core::run::{
    run_task, run_task_with_observer, DenyAllApprovals, RunEvent, RunObserver, RunOptions,
};
use hive_core::store::Store;
use hive_core::ProviderRegistry;
use hive_providers::FakeProvider;
use std::sync::Mutex;
use tempfile::TempDir;

struct RecordingObserver {
    events: Mutex<Vec<RunEvent>>,
}

impl RecordingObserver {
    fn new() -> Self {
        Self {
            events: Mutex::new(Vec::new()),
        }
    }

    fn snapshot(&self) -> Vec<RunEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl RunObserver for RecordingObserver {
    fn on_event(&self, event: RunEvent) {
        self.events.lock().unwrap().push(event);
    }
}

fn registry() -> ProviderRegistry {
    let mut r = ProviderRegistry::new();
    r.register(Box::new(FakeProvider::new("fake-pro"))).unwrap();
    r
}

#[test]
fn observer_streams_started_routed_and_text_deltas() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let config = AppConfig::default();
    let reg = registry();
    let mut opts = RunOptions::new(dir.path(), "Fix failing parser test in CSV export");
    opts.verify = false;

    let observer = RecordingObserver::new();
    let report = run_task_with_observer(
        &store,
        &config,
        &reg,
        &opts,
        &mut DenyAllApprovals,
        &observer,
    )
    .unwrap();
    assert!(report.ok, "report error: {:?}", report.error);
    assert_eq!(report.status, "done");

    let events = observer.snapshot();

    // Exactly one Started event, matching the persisted task and thread ids.
    let started: Vec<&RunEvent> = events
        .iter()
        .filter(|e| matches!(e, RunEvent::Started { .. }))
        .collect();
    assert_eq!(started.len(), 1, "events: {events:?}");
    match started[0] {
        RunEvent::Started { task_id, thread_id } => {
            assert_eq!(task_id, &report.task.id);
            assert_eq!(thread_id, &report.thread.id);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    // At least one Routed event matching the report's turn/decision.
    assert_eq!(report.turns.len(), 1);
    let turn_report = &report.turns[0];
    let turn = &turn_report.turn;
    let decision = turn_report.decision.as_ref().unwrap();
    let routed: Vec<&RunEvent> = events
        .iter()
        .filter(|e| matches!(e, RunEvent::Routed { .. }))
        .collect();
    assert!(!routed.is_empty(), "events: {events:?}");
    match routed[0] {
        RunEvent::Routed {
            provider,
            model,
            effort,
            tier,
            reason,
        } => {
            assert_eq!(provider, &turn.provider);
            assert_eq!(model, &turn.model);
            assert_eq!(provider, &decision.provider);
            assert_eq!(model, &decision.model);
            assert_eq!(effort, &decision.effort.to_string());
            assert_eq!(tier, &decision.tier.to_string());
            assert_eq!(reason, &decision.reason);
            assert!(!effort.is_empty());
            assert!(!tier.is_empty());
            assert!(!reason.is_empty());
        }
        other => panic!("unexpected event: {other:?}"),
    }

    // Concatenated text deltas reproduce the final response.
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            RunEvent::TextDelta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert!(!text.is_empty());
    assert_eq!(text, report.final_response);

    // Ordering: Started before Routed before the first TextDelta.
    let started_idx = events
        .iter()
        .position(|e| matches!(e, RunEvent::Started { .. }))
        .unwrap();
    let routed_idx = events
        .iter()
        .position(|e| matches!(e, RunEvent::Routed { .. }))
        .unwrap();
    let text_idx = events
        .iter()
        .position(|e| matches!(e, RunEvent::TextDelta(_)))
        .unwrap();
    assert!(started_idx < routed_idx, "events: {events:?}");
    assert!(routed_idx < text_idx, "events: {events:?}");
}

#[test]
fn prompt_context_reaches_provider_without_polluting_task_goal() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let config = AppConfig::default();
    let reg = registry();
    let goal = "Fix failing parser test in CSV export";
    let mut opts = RunOptions::new(dir.path(), goal);
    opts.verify = false;
    opts.prompt_context = Some(
        "[Conversation history]\nUser: add CSV export\nAssistant: added it and tests pass".into(),
    );

    let report = run_task_with_observer(
        &store,
        &config,
        &reg,
        &opts,
        &mut DenyAllApprovals,
        &RecordingObserver::new(),
    )
    .unwrap();
    assert!(report.ok, "report error: {:?}", report.error);

    // The provider received the history prefix plus the new goal...
    assert!(
        report.final_response.contains("add CSV export"),
        "response: {}",
        report.final_response
    );
    assert!(report.final_response.contains(goal));
    // ...while the persisted task/turn goal stays just the new prompt.
    assert_eq!(report.task.title, goal);
    assert_eq!(report.turns[0].turn.prompt, goal);
}

#[test]
fn run_task_keeps_existing_behavior() {
    let dir = TempDir::new().unwrap();
    let store = Store::open_in_memory().unwrap();
    let config = AppConfig::default();
    let reg = registry();
    let mut opts = RunOptions::new(dir.path(), "Fix failing parser test in CSV export");
    opts.verify = false;

    let report = run_task(&store, &config, &reg, &opts, &mut DenyAllApprovals).unwrap();
    assert!(report.ok, "report error: {:?}", report.error);
    assert_eq!(report.status, "done");
    assert!(!report.final_response.is_empty());
}
