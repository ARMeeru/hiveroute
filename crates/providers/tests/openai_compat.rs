//! Contract tests for the OpenAI-compatible / local HTTP provider using a real loopback HTTP
//! server (no external network).

use hive_providers::{
    drain_turn, ApprovalDecision, OpenAiCompatConfig, OpenAiCompatProvider, Provider,
    ProviderError, ProviderEvent, ProviderTurnStatus, SessionRequest, TurnRequest,
};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Default)]
struct Recorded {
    requests: Mutex<Vec<(String, String, String)>>, // request line, headers, body
}

struct MockServer {
    base_url: String,
    recorded: Arc<Recorded>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockServer {
    fn start(responses: Vec<(u16, String, String)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let recorded = Arc::new(Recorded::default());
        let stop = Arc::new(AtomicBool::new(false));
        let rec = recorded.clone();
        let stop_flag = stop.clone();
        let handle = thread::spawn(move || {
            let mut idx = 0usize;
            while !stop_flag.load(Ordering::SeqCst) && idx < responses.len() {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let mut reader = BufReader::new(stream.try_clone().unwrap());
                        let mut request_line = String::new();
                        if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
                            continue;
                        }
                        let mut headers = String::new();
                        let mut content_length = 0usize;
                        loop {
                            let mut line = String::new();
                            if reader.read_line(&mut line).unwrap_or(0) == 0
                                || line == "\r\n"
                                || line == "\n"
                            {
                                break;
                            }
                            if let Some(v) =
                                line.to_ascii_lowercase().strip_prefix("content-length:")
                            {
                                content_length = v.trim().parse().unwrap_or(0);
                            }
                            headers.push_str(&line);
                        }
                        let mut body = vec![0u8; content_length];
                        let _ = reader.read_exact(&mut body);
                        let body = String::from_utf8_lossy(&body).to_string();
                        rec.requests.lock().unwrap().push((
                            request_line.trim().to_string(),
                            headers.clone(),
                            body,
                        ));
                        let (code, content_type, resp_body) = &responses[idx];
                        idx += 1;
                        let mut stream = stream;
                        let reason = match code {
                            200 => "OK",
                            401 => "Unauthorized",
                            402 => "Payment Required",
                            404 => "Not Found",
                            429 => "Too Many Requests",
                            500 => "Internal Server Error",
                            _ => "Error",
                        };
                        let head = format!(
                            "HTTP/1.1 {code} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            resp_body.len()
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(resp_body.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            base_url: format!("http://127.0.0.1:{}/v1", addr.port()),
            recorded,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn sse(chunks: &[&str]) -> String {
    let mut out = String::new();
    for c in chunks {
        out.push_str("data: ");
        out.push_str(c);
        out.push_str("\n\n");
    }
    out.push_str("data: [DONE]\n\n");
    out
}

fn provider(server: &MockServer, local: bool, key: Option<&str>) -> OpenAiCompatProvider {
    let mut cfg = if local {
        OpenAiCompatConfig::local(server.base_url.clone(), "local-test")
    } else {
        OpenAiCompatConfig::paid(
            server.base_url.clone(),
            "compat-test",
            key.map(str::to_string),
        )
    };
    cfg.supports_vision = true;
    cfg.default_context_window = 8192;
    let _ = &mut cfg;
    OpenAiCompatProvider::new(cfg)
}

fn wait_for_requests(server: &MockServer, n: usize) {
    for _ in 0..200 {
        if server.recorded.requests.lock().unwrap().len() >= n {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn lists_models_from_runtime_catalog() {
    let body = r#"{"data":[
        {"id":"zeta-model","context_length":32768},
        {"id":"alpha-model","context_window":4096,"architecture":{"input_modalities":["text","image"]}}
    ]}"#;
    // paid config builds endpoint as base_url + "/models"; caller must pass host root as base_url
    let server = MockServer::start(vec![(200, "application/json".into(), body.to_string())]);
    let mut cfg = OpenAiCompatConfig::paid(&server.base_url, "compat-test", Some("sk-test".into()));
    cfg.request_timeout = Duration::from_secs(5);
    let mut p = OpenAiCompatProvider::new(cfg);
    let models = p.list_models().expect("list models");
    assert_eq!(models.len(), 2);
    // sorted by id
    assert_eq!(models[0].id, "alpha-model");
    assert_eq!(models[0].context_window, 4096);
    assert!(models[0].supports_vision);
    assert_eq!(models[1].id, "zeta-model");
    assert_eq!(models[1].context_window, 32768);
    assert!(models.iter().all(|m| m.provider == "compat-test"));

    wait_for_requests(&server, 1);
    let reqs = server.recorded.requests.lock().unwrap();
    assert!(reqs[0].0.starts_with("GET /v1/models "));
    assert!(reqs[0]
        .1
        .to_ascii_lowercase()
        .contains("authorization: bearer sk-test"));
}

#[test]
fn streams_chat_completion_with_explicit_model_and_reports_usage() {
    let body = sse(&[
        r#"{"choices":[{"delta":{"content":"Hello"}}]}"#,
        r#"{"choices":[{"delta":{"content":" world"}}]}"#,
        r#"{"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"total_tokens":42}}"#,
    ]);
    let server = MockServer::start(vec![(200, "text/event-stream".into(), body)]);
    let mut p = provider(&server, true, None);
    let caps = p.capabilities();
    assert!(caps.local && caps.streaming && !caps.paid_api);
    let session = p.start_session(&SessionRequest::new(".")).unwrap();
    let mut turn_req = TurnRequest {
        session: session.id.clone(),
        prompt: "hi".into(),
        model: "explicit-model-id".into(),
        effort: "high".into(),
        cwd: None,
        attachments: vec![],
        sandbox: None,
        approval_policy: None,
    };
    let turn = p.send_turn(&session, &turn_req).unwrap();
    let events = drain_turn(&mut p, &turn, Duration::from_secs(5), |_| {}).unwrap();
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            ProviderEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Hello world");
    let completed = events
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
        .expect("terminal event");
    assert_eq!(completed.0, ProviderTurnStatus::Completed);
    assert_eq!(completed.1.as_deref(), Some("tokens=42"));
    assert!(completed.2.is_none());

    wait_for_requests(&server, 1);
    let reqs = server.recorded.requests.lock().unwrap();
    assert!(reqs[0].0.starts_with("POST /v1/chat/completions "));
    let body_json: serde_json::Value = serde_json::from_str(&reqs[0].2).unwrap();
    assert_eq!(body_json["model"], "explicit-model-id");
    assert_eq!(body_json["stream"], true);
    assert_eq!(body_json["messages"][0]["content"], "hi");
    // local provider must not require an Authorization header
    assert!(!reqs[0].1.to_ascii_lowercase().contains("authorization:"));

    // Explicit model is required every turn.
    turn_req.model = "  ".into();
    assert!(p.send_turn(&session, &turn_req).is_err());
}

#[test]
fn maps_http_errors_and_handles_stream_error_objects() {
    let err_body = r#"{"error":{"message":"slow down, rate limit hit"}}"#.to_string();
    let server = MockServer::start(vec![
        (
            429,
            "application/json".into(),
            r#"{"error":{"message":"rate limited"}}"#.to_string(),
        ),
        (
            401,
            "application/json".into(),
            r#"{"error":{"message":"bad key"}}"#.to_string(),
        ),
        (
            500,
            "application/json".into(),
            r#"{"error":{"message":"boom"}}"#.to_string(),
        ),
        (200, "text/event-stream".into(), sse(&[err_body.as_str()])),
    ]);

    let paid = |server: &MockServer| {
        let mut cfg = OpenAiCompatConfig::paid(&server.base_url, "compat-test", Some("k".into()));
        cfg.request_timeout = Duration::from_secs(5);
        OpenAiCompatProvider::new(cfg)
    };

    let mut p = paid(&server);
    assert!(matches!(
        p.list_models(),
        Err(ProviderError::RateLimited(_))
    ));
    assert!(matches!(
        p.list_models(),
        Err(ProviderError::NotAuthenticated(_))
    ));
    assert!(matches!(p.list_models(), Err(ProviderError::Overloaded(_))));

    let session = p.start_session(&SessionRequest::new(".")).unwrap();
    let turn_req = TurnRequest {
        session: session.id.clone(),
        prompt: "hi".into(),
        model: "m".into(),
        effort: "low".into(),
        cwd: None,
        attachments: vec![],
        sandbox: None,
        approval_policy: None,
    };
    let turn = p.send_turn(&session, &turn_req).unwrap();
    assert!(matches!(
        p.stream_events(&turn, Duration::from_secs(5)),
        Err(ProviderError::RateLimited(_))
    ));
    assert!(p.respond_approval("nope", ApprovalDecision::Allow).is_err());
}

#[test]
fn rejects_plain_http_for_remote_provider_and_validates_base_url() {
    let mut cfg = OpenAiCompatConfig::paid("http://example.com/v1", "remote", Some("k".into()));
    cfg.request_timeout = Duration::from_millis(50);
    let mut p = OpenAiCompatProvider::new(cfg);
    assert!(matches!(
        p.list_models(),
        Err(ProviderError::NotInstalled(_))
    ));

    let mut bad = OpenAiCompatConfig::local("ftp://127.0.0.1/v1", "bad");
    bad.request_timeout = Duration::from_millis(50);
    let mut p = OpenAiCompatProvider::new(bad);
    assert!(matches!(
        p.list_models(),
        Err(ProviderError::NotInstalled(_))
    ));

    // Local http loopback is allowed.
    let server = MockServer::start(vec![(
        200,
        "application/json".into(),
        r#"{"data":[]}"#.into(),
    )]);
    let mut local = OpenAiCompatConfig::local(format!("{}/", server.base_url), "local");
    local.request_timeout = Duration::from_secs(5);
    let mut p = OpenAiCompatProvider::new(local);
    assert!(p.list_models().unwrap().is_empty());
}

#[test]
fn abort_before_stream_cancels_without_network_and_usage_is_explicitly_unavailable() {
    let server = MockServer::start(vec![]);
    let mut p = provider(&server, false, Some("k"));
    let usage = p.usage().unwrap();
    assert!(!usage.available);
    assert!(usage.limits.is_empty());
    assert!(usage.note.is_some());

    let session = p.start_session(&SessionRequest::new(".")).unwrap();
    let req = TurnRequest {
        session: session.id.clone(),
        prompt: "hi".into(),
        model: "m".into(),
        effort: "low".into(),
        cwd: None,
        attachments: vec![],
        sandbox: None,
        approval_policy: None,
    };
    let turn = p.send_turn(&session, &req).unwrap();
    p.abort(&turn).unwrap();
    let events = p.stream_events(&turn, Duration::from_secs(1)).unwrap();
    assert!(matches!(
        events.as_slice(),
        [ProviderEvent::TurnCompleted {
            status: ProviderTurnStatus::Cancelled,
            ..
        }]
    ));
    assert!(server.recorded.requests.lock().unwrap().is_empty());

    // Auth state tracks key presence without leaking it.
    assert!(p.auth_state().is_logged_in());
    let mut anon = provider(&server, false, None);
    assert!(!anon.auth_state().is_logged_in());
}

#[test]
fn loopback_probe_reports_closed_ports_without_panicking() {
    let results = hive_providers::probe_local_endpoints(Duration::from_millis(50));
    assert_eq!(results.len(), 3);
    assert!(results
        .iter()
        .any(|(name, port, _)| name == "ollama" && *port == 11434));
}
