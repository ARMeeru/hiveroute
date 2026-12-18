//! Contract tests for the CLI-backed OpenCode and Claude Code providers using fake Node scripts.

use hive_providers::{
    drain_turn, ApprovalDecision, ClaudeCodeProvider, CliAgentConfig, OpenCodeProvider, Provider,
    ProviderError, ProviderEvent, ProviderTurnStatus, SessionRequest, TurnRequest,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn write_script(dir: &tempfile::TempDir, name: &str, body: &str) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, body).unwrap();
    path
}

fn config(script: &Path, timeout: Duration) -> CliAgentConfig {
    CliAgentConfig {
        command: PathBuf::from("node"),
        args_prefix: vec![script.to_string_lossy().to_string()],
        request_timeout: timeout,
        default_context_window: 64_000,
        auth_note: "fake script".into(),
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

const OPENCODE_JS: &str = r#"
const args = process.argv.slice(2);
const mode = args[0];
if (mode === 'models') {
  console.log('acme/alpha');
  console.log('acme/beta');
  process.exit(0);
}
if (mode !== 'run') { console.error('unexpected mode'); process.exit(2); }
if (!args.includes('--format') || !args.includes('json')) { console.error('missing json format'); process.exit(2); }
const prompt = args[args.length - 1];
if (prompt === 'fail') { console.error('boom from fake'); process.exit(1); }
if (prompt === 'hang') { setTimeout(() => {}, 10000); return; }
if (!args.includes('--session')) {
  console.log(JSON.stringify({type:'step_start', sessionID:'ses_fake_1', part:{type:'step-start'}}));
  console.log(JSON.stringify({type:'text', sessionID:'ses_fake_1', part:{type:'text', text:'Hello '}}));
  console.log(JSON.stringify({type:'text', sessionID:'ses_fake_1', part:{type:'text', text:'from opencode'}}));
  console.log(JSON.stringify({type:'step_finish', sessionID:'ses_fake_1', part:{type:'step-finish', tokens:{input:10, output:5, reasoning:1}}}));
} else {
  const sid = args[args.indexOf('--session') + 1];
  console.log(JSON.stringify({type:'text', sessionID:sid, part:{type:'text', text:'resumed ' + sid}}));
  console.log(JSON.stringify({type:'step_finish', sessionID:sid, part:{type:'step-finish', tokens:{input:3, output:2, reasoning:0}}}));
}
"#;

const CLAUDE_JS: &str = r#"
const args = process.argv.slice(2);
if (!args.includes('-p') || !args.includes('--output-format') || !args.includes('stream-json')) {
  console.error('missing print/stream-json flags'); process.exit(2);
}
const modelIdx = args.indexOf('--model');
const model = modelIdx >= 0 ? args[modelIdx + 1] : '';
const effortIdx = args.indexOf('--effort');
const effort = effortIdx >= 0 ? args[effortIdx + 1] : '';
if (!model || !effort) { console.error('missing explicit model/effort'); process.exit(2); }
const prompt = args[args.length - 1];
if (prompt === 'fail') { console.error('boom from claude'); process.exit(1); }
if (prompt === 'hang') { setTimeout(() => {}, 10000); return; }
const resumed = args.includes('--resume');
const sid = resumed ? args[args.indexOf('--resume') + 1] : 'claude-session-xyz';
console.log(JSON.stringify({type:'system', subtype:'init', session_id:sid, model:model}));
const text = resumed ? 'resumed claude' : 'Claude says hi';
if (!resumed) {
  console.log(JSON.stringify({type:'assistant', message:{id:'msg_1', role:'assistant', model:model, content:[{type:'text', text:'Claude says hi'}], usage:{input_tokens:12, output_tokens:4}}, session_id:sid}));
}
console.log(JSON.stringify({type:'result', subtype:'success', is_error:false, result:text, session_id:sid, usage:{input_tokens:12, output_tokens:4}}));
"#;

#[test]
fn opencode_detects_lists_runtime_models_and_streams_turns() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(&dir, "fake_opencode.js", OPENCODE_JS);
    let mut p = OpenCodeProvider::new(config(&script, Duration::from_secs(5)));
    assert!(p.detect().installed);
    assert!(p.auth_state().is_logged_in());
    assert!(p.capabilities().streaming);

    let models = p.list_models().unwrap();
    let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["acme/alpha", "acme/beta"]);
    assert!(models[0].is_default);
    assert_eq!(models[0].provider, "opencode");
    assert_eq!(models[0].context_window, 64_000);

    let session = p.start_session(&SessionRequest::new(".")).unwrap();
    let req = turn_req(&session.id, "hello", "acme/alpha", "high");
    let turn = p.send_turn(&session, &req).unwrap();
    let events = drain_turn(&mut p, &turn, Duration::from_secs(5), |_| {}).unwrap();
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            ProviderEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Hello from opencode");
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
    assert_eq!(done.1.as_deref(), Some("tokens=16 chars=19"));
    assert!(done.2.is_none());

    // Second turn resumes the runtime-reported session id.
    let req2 = turn_req(&session.id, "again", "acme/alpha", "low");
    let turn2 = p.send_turn(&session, &req2).unwrap();
    let events2 = drain_turn(&mut p, &turn2, Duration::from_secs(5), |_| {}).unwrap();
    let text2: String = events2
        .iter()
        .filter_map(|e| match e {
            ProviderEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text2, "resumed ses_fake_1");

    // Explicit model required and unknown approvals rejected.
    let bad = turn_req(&session.id, "x", "  ", "low");
    assert!(p.send_turn(&session, &bad).is_err());
    assert!(p.respond_approval("a", ApprovalDecision::Allow).is_err());
    assert!(!p.usage().unwrap().available);
}

#[test]
fn opencode_reports_failures_timeouts_and_cancellations() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(&dir, "fake_opencode.js", OPENCODE_JS);
    let mut p = OpenCodeProvider::new(config(&script, Duration::from_millis(300)));
    let session = p.start_session(&SessionRequest::new(".")).unwrap();

    let fail = p
        .send_turn(
            &session,
            &turn_req(&session.id, "fail", "acme/alpha", "low"),
        )
        .unwrap();
    let events = p.stream_events(&fail, Duration::from_secs(2)).unwrap();
    assert!(events.iter().any(|e| matches!(e, ProviderEvent::TurnCompleted { status: ProviderTurnStatus::Failed, error: Some(err), .. } if err.contains("boom from fake"))));

    let hang = p
        .send_turn(
            &session,
            &turn_req(&session.id, "hang", "acme/alpha", "low"),
        )
        .unwrap();
    let started = std::time::Instant::now();
    let res = p.stream_events(&hang, Duration::from_millis(150));
    assert!(matches!(res, Err(ProviderError::Timeout(_))));
    assert!(started.elapsed() < Duration::from_secs(3));

    let cancel = p
        .send_turn(
            &session,
            &turn_req(&session.id, "hello", "acme/alpha", "low"),
        )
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
    // A completed turn returns an empty batch afterwards.
    assert!(p
        .stream_events(&cancel, Duration::from_secs(1))
        .unwrap()
        .is_empty());
}

#[test]
fn claude_code_lists_configured_models_and_streams_turns() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(&dir, "fake_claude.js", CLAUDE_JS);
    std::env::set_var("HIVE_CLAUDE_MODELS", "claude-runtime-a,claude-runtime-b");
    let mut p = ClaudeCodeProvider::new(config(&script, Duration::from_secs(5)));
    assert!(p.detect().installed);
    assert!(p.auth_state().is_logged_in());
    let models = p.list_models().unwrap();
    let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["claude-runtime-a", "claude-runtime-b"]);
    assert_eq!(models[0].provider, "claude-code");
    assert!(models[0].is_default);

    let session = p.start_session(&SessionRequest::new(".")).unwrap();
    let turn = p
        .send_turn(
            &session,
            &turn_req(&session.id, "hi", "claude-runtime-a", "medium"),
        )
        .unwrap();
    let events = drain_turn(&mut p, &turn, Duration::from_secs(5), |_| {}).unwrap();
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            ProviderEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Claude says hi");
    let done = events
        .iter()
        .find_map(|e| match e {
            ProviderEvent::TurnCompleted {
                status, summary, ..
            } => Some((status.clone(), summary.clone())),
            _ => None,
        })
        .unwrap();
    assert_eq!(done.0, ProviderTurnStatus::Completed);
    assert_eq!(done.1.as_deref(), Some("tokens=16 chars=14"));

    // Second turn resumes the captured session and emits the final result text.
    let turn2 = p
        .send_turn(
            &session,
            &turn_req(&session.id, "again", "claude-runtime-a", "low"),
        )
        .unwrap();
    let events2 = drain_turn(&mut p, &turn2, Duration::from_secs(5), |_| {}).unwrap();
    let text2: String = events2
        .iter()
        .filter_map(|e| match e {
            ProviderEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text2, "resumed claude");
    std::env::remove_var("HIVE_CLAUDE_MODELS");
}

#[test]
fn claude_code_failure_and_missing_model_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(&dir, "fake_claude.js", CLAUDE_JS);
    let mut p = ClaudeCodeProvider::new(config(&script, Duration::from_millis(500)));
    let session = p.start_session(&SessionRequest::new(".")).unwrap();
    assert!(p
        .send_turn(&session, &turn_req(&session.id, "hi", "", "low"))
        .is_err());
    let fail = p
        .send_turn(&session, &turn_req(&session.id, "fail", "m", "low"))
        .unwrap();
    let events = p.stream_events(&fail, Duration::from_secs(2)).unwrap();
    assert!(events.iter().any(|e| matches!(e, ProviderEvent::TurnCompleted { status: ProviderTurnStatus::Failed, error: Some(err), .. } if err.contains("boom from claude"))));
}
