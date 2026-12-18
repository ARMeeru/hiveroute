//! Contract tests for the ACP provider using a scripted fake ACP agent over stdio.

use hive_providers::{
    AcpProvider, AcpProviderConfig, ApprovalDecision, Provider, ProviderEvent, ProviderTurnStatus,
    SessionRequest, TurnRequest,
};
use std::fs;
use std::path::Path;
use std::time::Duration;

const ACP_JS: &str = r#"
const readline = require('readline');
const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
let nextServerId = 900;
let pendingPrompt = null;
const send = (v) => process.stdout.write(JSON.stringify(v) + '\n');
const note = (method, params) => send({ jsonrpc: '2.0', method, params });
const askPermission = (sessionId) => {
  const id = nextServerId++;
  send({
    jsonrpc: '2.0', id, method: 'session/request_permission',
    params: {
      sessionId,
      toolCall: { toolCallId: 't1', title: 'Run tests', kind: 'execute', rawInput: { command: 'cargo test' } },
      options: [
        { optionId: 'allow_once_id', name: 'Allow once', kind: 'allow_once' },
        { optionId: 'allow_always_id', name: 'Always allow', kind: 'allow_always' },
        { optionId: 'reject_once_id', name: 'Reject once', kind: 'reject_once' },
      ],
    },
  });
  return id;
};
rl.on('line', (line) => {
  if (!line.trim()) return;
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') {
    send({ jsonrpc: '2.0', id: msg.id, result: {
      protocolVersion: msg.params.protocolVersion,
      agentCapabilities: { loadSession: false },
      agentInfo: { name: 'fake-acp', version: '0.1.0' },
      authMethods: [],
    }});
    return;
  }
  if (msg.method === 'session/new') {
    send({ jsonrpc: '2.0', id: msg.id, result: { sessionId: 'acp-agent-session-1' } });
    return;
  }
  if (msg.method === 'session/prompt') {
    const sessionId = msg.params.sessionId;
    const text = msg.params.prompt.map((p) => p.text || '').join('');
    if (text === 'hang') {
      pendingPrompt = { id: msg.id, sessionId };
      return;
    }
    pendingPrompt = { id: msg.id, sessionId, permissionId: null };
    note('session/update', { sessionId, update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'Working on ' } } });
    pendingPrompt.permissionId = askPermission(sessionId);
    return;
  }
  if (msg.method === 'session/cancel') {
    if (pendingPrompt) {
      send({ jsonrpc: '2.0', id: pendingPrompt.id, result: { stopReason: 'cancelled' } });
      pendingPrompt = null;
    }
    return;
  }
  // Response to permission request.
  if (msg.id !== undefined && pendingPrompt && msg.id === pendingPrompt.permissionId) {
    const outcome = (msg.result && msg.result.outcome) || { outcome: 'cancelled' };
    const label = outcome.outcome === 'selected' ? outcome.optionId : outcome.outcome;
    note('session/update', { sessionId: pendingPrompt.sessionId, update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: label } } });
    note('session/update', { sessionId: pendingPrompt.sessionId, update: { sessionUpdate: 'tool_call_update', toolCallId: 't1', status: 'completed' } });
    send({ jsonrpc: '2.0', id: pendingPrompt.id, result: { stopReason: 'end_turn', usage: { inputTokens: 5, outputTokens: 2 } } });
    pendingPrompt = null;
  }
});
process.on('SIGTERM', () => process.exit(0));
"#;

fn provider(script: &Path, timeout_ms: u64) -> AcpProvider {
    let mut cfg = AcpProviderConfig::new(["node", &script.to_string_lossy()]);
    cfg.request_timeout = Duration::from_millis(timeout_ms);
    AcpProvider::new("acp", cfg)
}

fn turn_req(session: &str, prompt: &str) -> TurnRequest {
    TurnRequest {
        session: session.into(),
        prompt: prompt.into(),
        model: "acp-model".into(),
        effort: "medium".into(),
        cwd: None,
        attachments: vec![],
        sandbox: None,
        approval_policy: None,
    }
}

#[test]
fn acp_initializes_sessions_streams_text_and_round_trips_permission() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("fake_acp.js");
    fs::write(&script, ACP_JS).unwrap();
    let mut p = provider(&script, 8000);
    assert!(p.detect().installed);
    assert!(p.capabilities().approvals);
    assert!(!p.usage().unwrap().available);

    // Empty catalog unless configured through the environment.
    let _ = p.list_models().unwrap();

    let session = p.start_session(&SessionRequest::new(".")).unwrap();
    let turn = p
        .send_turn(&session, &turn_req(&session.id, "hello"))
        .unwrap();

    let mut text = String::new();
    let mut approval_id = None;
    let mut completed: Option<ProviderTurnStatus> = None;
    let mut summary = None;
    for _ in 0..20 {
        let events = p.stream_events(&turn, Duration::from_secs(8)).unwrap();
        if events.is_empty() {
            break;
        }
        for ev in events {
            match ev {
                ProviderEvent::TextDelta { text: t, .. } => text.push_str(&t),
                ProviderEvent::ApprovalRequested(a) => {
                    assert_eq!(a.summary, "Run tests");
                    assert_eq!(a.command.as_deref(), Some("cargo test"));
                    approval_id = Some(a.id);
                }
                ProviderEvent::TurnCompleted {
                    status, summary: s, ..
                } => {
                    completed = Some(status);
                    summary = s;
                }
                _ => {}
            }
        }
        if let Some(id) = approval_id.take() {
            p.respond_approval(&id, ApprovalDecision::Allow).unwrap();
            approval_id = None;
        }
        if completed.is_some() {
            break;
        }
    }
    assert_eq!(completed, Some(ProviderTurnStatus::Completed));
    assert_eq!(text, "Working on allow_once_id");
    assert_eq!(summary.as_deref(), Some("tokens=7 chars=24"));
    // Completed turns return no further events.
    assert!(p
        .stream_events(&turn, Duration::from_secs(1))
        .unwrap()
        .is_empty());
    assert!(p
        .respond_approval("missing", ApprovalDecision::Allow)
        .is_err());
}

#[test]
fn acp_deny_selects_reject_option_and_cancel_before_start_returns_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("fake_acp.js");
    fs::write(&script, ACP_JS).unwrap();
    let mut p = provider(&script, 8000);
    let session = p.start_session(&SessionRequest::new(".")).unwrap();
    let turn = p
        .send_turn(&session, &turn_req(&session.id, "hello"))
        .unwrap();
    let mut text = String::new();
    let mut done = None;
    let mut approval = false;
    for _ in 0..20 {
        let events = p.stream_events(&turn, Duration::from_secs(8)).unwrap();
        for ev in events {
            match ev {
                ProviderEvent::TextDelta { text: t, .. } => text.push_str(&t),
                ProviderEvent::ApprovalRequested(a) => {
                    p.respond_approval(&a.id, ApprovalDecision::Deny).unwrap();
                    approval = true;
                }
                ProviderEvent::TurnCompleted { status, .. } => done = Some(status),
                _ => {}
            }
        }
        if done.is_some() {
            break;
        }
    }
    assert!(approval);
    assert_eq!(text, "Working on reject_once_id");
    assert_eq!(done, Some(ProviderTurnStatus::Completed));

    let turn2 = p
        .send_turn(&session, &turn_req(&session.id, "hello"))
        .unwrap();
    p.abort(&turn2).unwrap();
    let events = p.stream_events(&turn2, Duration::from_secs(8)).unwrap();
    assert!(events.iter().any(|e| matches!(
        e,
        ProviderEvent::TurnCompleted {
            status: ProviderTurnStatus::Cancelled,
            ..
        }
    )));
}

#[test]
fn acp_explicit_model_is_required() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("fake_acp.js");
    fs::write(&script, ACP_JS).unwrap();
    let mut p = provider(&script, 8000);
    let session = p.start_session(&SessionRequest::new(".")).unwrap();
    let mut req = turn_req(&session.id, "hello");
    req.model = "".into();
    assert!(p.send_turn(&session, &req).is_err());
}
