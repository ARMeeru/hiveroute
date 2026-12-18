//! Contract tests for the Antigravity CLI provider using a fake Node script.

use hive_providers::{
    drain_turn, AntigravityConfig, AntigravityProvider, ApprovalDecision, Provider, ProviderError,
    ProviderEvent, ProviderTurnStatus, SessionRequest, TurnRequest,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn write_script(dir: &tempfile::TempDir, name: &str, body: &str) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, body).unwrap();
    path
}

fn config(script: &Path, timeout: Duration) -> AntigravityConfig {
    AntigravityConfig {
        command: PathBuf::from("node"),
        args_prefix: vec![script.to_string_lossy().to_string()],
        request_timeout: timeout,
        default_context_window: 64_000,
    }
}

fn turn_req(session: &str, prompt: &str, model: &str, effort: &str) -> TurnRequest {
    TurnRequest {
        session: session.into(),
        prompt: prompt.into(),
        model: model.into(),
        effort: effort.into(),
        cwd: None,
        attachments: vec![],
        sandbox: None,
        approval_policy: None,
    }
}

const AGY_JS: &str = r#"
const args = process.argv.slice(2);
if (args[0] === 'models') {
  if (!args.includes('--output-format') || !args.includes('json')) {
    console.error('missing json output format');
    process.exit(2);
  }
  console.log(JSON.stringify({models:[{id:'agy-alpha'},{name:'agy-beta'}]}));
  process.exit(0);
}
const pIdx = args.indexOf('-p');
const prompt = pIdx >= 0 ? args[pIdx + 1] : '';
const mIdx = args.indexOf('--model');
const model = mIdx >= 0 ? args[mIdx + 1] : '';
if (!prompt || !model) {
  console.error('missing explicit prompt/model');
  process.exit(2);
}
if (prompt === 'hang') { setTimeout(() => {}, 10000); return; }
if (prompt === 'crash') { console.error('boom from agy'); process.exit(1); }
if (prompt === 'auth') { console.error('login required'); process.exit(1); }
if (prompt === 'rate') { console.error('429 rate limit'); process.exit(1); }
const cIdx = args.indexOf('--conversation');
const existing = cIdx >= 0 ? args[cIdx + 1] : null;
const conversation = existing || 'conv-1';
if (prompt === 'fail') {
  console.log(JSON.stringify({conversation_id: conversation, status: 'ERROR', response: '', error: 'boom status', usage: {input_tokens: 1, output_tokens: 2}}));
  process.exit(0);
}
const response = existing ? ('resumed ' + existing) : 'hello from agy';
console.log(JSON.stringify({
  conversation_id: conversation,
  status: 'SUCCESS',
  response,
  duration_seconds: 0.1,
  num_turns: 1,
  usage: {input_tokens: 10, output_tokens: 5, thinking_tokens: 0, total_tokens: 15}
}));
"#;

fn text_of(events: &[ProviderEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            ProviderEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn detects_lists_models_and_resumes_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(&dir, "fake_agy.js", AGY_JS);
    let mut p = AntigravityProvider::new(config(&script, Duration::from_secs(5)));
    assert!(p.detect().installed);
    assert!(p.auth_state().is_logged_in());
    let caps = p.capabilities();
    assert!(caps.streaming && caps.tools && !caps.vision);
    assert!(caps.subscription && !caps.paid_api && !caps.local);

    let models = p.list_models().unwrap();
    let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["agy-alpha", "agy-beta"]);
    assert!(models[0].is_default);
    assert_eq!(models[0].provider, "antigravity");
    assert_eq!(models[0].default_effort, "medium");
    assert_eq!(models[0].context_window, 64_000);

    let session = p.start_session(&SessionRequest::new(".")).unwrap();
    let turn = p
        .send_turn(
            &session,
            &turn_req(&session.id, "hello", "agy-alpha", "high"),
        )
        .unwrap();
    let events = drain_turn(&mut p, &turn, Duration::from_secs(5), |_| {}).unwrap();
    assert_eq!(text_of(&events), "hello from agy");
    let done = events
        .iter()
        .find_map(|e| match e {
            ProviderEvent::TurnCompleted {
                status,
                summary,
                error,
                ..
            } => Some((status.clone(), summary.clone(), error.clone())),
            _ => None,
        })
        .unwrap();
    assert_eq!(done.0, ProviderTurnStatus::Completed);
    assert_eq!(done.1.as_deref(), Some("tokens=15"));
    assert!(done.2.is_none());

    // Second turn must resume the conversation id reported by the CLI.
    let turn2 = p
        .send_turn(&session, &turn_req(&session.id, "again", "agy-alpha", ""))
        .unwrap();
    let events2 = drain_turn(&mut p, &turn2, Duration::from_secs(5), |_| {}).unwrap();
    assert_eq!(text_of(&events2), "resumed conv-1");

    let bad = turn_req(&session.id, "x", "  ", "low");
    assert!(p.send_turn(&session, &bad).is_err());
    assert!(p.respond_approval("a", ApprovalDecision::Allow).is_err());
    assert!(!p.usage().unwrap().available);
}

#[test]
fn reports_status_errors_exit_failures_auth_and_rate_limits() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(&dir, "fake_agy.js", AGY_JS);
    let mut p = AntigravityProvider::new(config(&script, Duration::from_secs(5)));
    let session = p.start_session(&SessionRequest::new(".")).unwrap();

    let fail = p
        .send_turn(&session, &turn_req(&session.id, "fail", "m", "low"))
        .unwrap();
    let events = p.stream_events(&fail, Duration::from_secs(5)).unwrap();
    assert!(events.iter().any(|e| matches!(
        e,
        ProviderEvent::TurnCompleted { status: ProviderTurnStatus::Failed, error: Some(err), .. }
            if err.contains("boom status")
    )));

    let crash = p
        .send_turn(&session, &turn_req(&session.id, "crash", "m", "low"))
        .unwrap();
    let events = p.stream_events(&crash, Duration::from_secs(5)).unwrap();
    assert!(events.iter().any(|e| matches!(
        e,
        ProviderEvent::TurnCompleted { status: ProviderTurnStatus::Failed, error: Some(err), .. }
            if err.contains("boom from agy")
    )));

    let auth = p
        .send_turn(&session, &turn_req(&session.id, "auth", "m", "low"))
        .unwrap();
    assert!(matches!(
        p.stream_events(&auth, Duration::from_secs(5)),
        Err(ProviderError::NotAuthenticated(_))
    ));

    let rate = p
        .send_turn(&session, &turn_req(&session.id, "rate", "m", "low"))
        .unwrap();
    assert!(matches!(
        p.stream_events(&rate, Duration::from_secs(5)),
        Err(ProviderError::RateLimited(_))
    ));
}

#[test]
fn times_out_hanging_process_and_cancels_before_stream() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(&dir, "fake_agy.js", AGY_JS);
    let mut p = AntigravityProvider::new(config(&script, Duration::from_secs(5)));
    let session = p.start_session(&SessionRequest::new(".")).unwrap();

    let hang = p
        .send_turn(&session, &turn_req(&session.id, "hang", "m", "low"))
        .unwrap();
    let started = std::time::Instant::now();
    let res = p.stream_events(&hang, Duration::from_millis(150));
    assert!(matches!(res, Err(ProviderError::Timeout(_))));
    assert!(started.elapsed() < Duration::from_secs(3));

    let cancel = p
        .send_turn(&session, &turn_req(&session.id, "hello", "m", "low"))
        .unwrap();
    p.abort(&cancel).unwrap();
    let events = p.stream_events(&cancel, Duration::from_secs(2)).unwrap();
    assert!(matches!(
        events.as_slice(),
        [ProviderEvent::TurnCompleted {
            status: ProviderTurnStatus::Cancelled,
            ..
        }]
    ));
    // A consumed turn returns an empty batch afterwards.
    assert!(p
        .stream_events(&cancel, Duration::from_secs(1))
        .unwrap()
        .is_empty());
}
