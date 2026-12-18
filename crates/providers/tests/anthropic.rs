//! Contract tests for the Anthropic Messages API provider using a real loopback HTTP server.

use hive_providers::{
    drain_turn, AnthropicConfig, AnthropicProvider, ApprovalDecision, Provider, ProviderError,
    ProviderEvent, ProviderTurnStatus, SessionRequest, TurnRequest,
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

fn sse(events: &[&str]) -> String {
    let mut out = String::new();
    for event in events {
        out.push_str("event: ignored\n");
        out.push_str("data: ");
        out.push_str(event);
        out.push_str("\n\n");
    }
    out
}

fn provider(server: &MockServer, key: Option<&str>) -> AnthropicProvider {
    let mut cfg = AnthropicConfig::new("anthropic-test", key.map(str::to_string));
    cfg.base_url = server.base_url.clone();
    cfg.request_timeout = Duration::from_secs(5);
    cfg.default_context_window = 8192;
    AnthropicProvider::new(cfg)
}

fn turn_req(session: &str, prompt: &str, model: &str) -> TurnRequest {
    TurnRequest {
        session: session.into(),
        prompt: prompt.into(),
        model: model.into(),
        effort: "high".into(),
        cwd: None,
        attachments: vec![],
        sandbox: None,
        approval_policy: None,
    }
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
fn lists_models_with_anthropic_headers() {
    let body = r#"{"data":[
        {"id":"model-zeta","display_name":"Zeta","max_input_tokens":65536},
        {"id":"model-alpha","context_window":4096}
    ]}"#;
    let server = MockServer::start(vec![(200, "application/json".into(), body.to_string())]);
    let mut p = provider(&server, Some("test-key"));
    let models = p.list_models().expect("list models");
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "model-alpha");
    assert_eq!(models[0].context_window, 4096);
    assert_eq!(models[0].provider, "anthropic-test");
    assert_eq!(models[0].supported_efforts, vec!["low", "medium", "high"]);
    assert!(models[0].supports_tools && models[0].supports_vision);
    assert_eq!(models[0].strength_hint, 4);
    assert_eq!(models[1].id, "model-zeta");
    assert_eq!(models[1].display_name, "Zeta");
    assert_eq!(models[1].context_window, 65536);

    wait_for_requests(&server, 1);
    let reqs = server.recorded.requests.lock().unwrap();
    assert!(reqs[0].0.starts_with("GET /v1/models "));
    let headers = reqs[0].1.to_ascii_lowercase();
    assert!(headers.contains("x-api-key: test-key"));
    assert!(headers.contains("anthropic-version: 2023-06-01"));
}

#[test]
fn streams_messages_sse_with_explicit_model_and_usage() {
    let body = sse(&[
        r#"{"type":"message_start","message":{"id":"msg_1","usage":{"input_tokens":7,"output_tokens":1}}}"#,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":" world"}}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}"#,
        r#"{"type":"message_stop"}"#,
    ]);
    let server = MockServer::start(vec![(200, "text/event-stream".into(), body)]);
    let mut p = provider(&server, Some("test-key"));
    assert!(p.auth_state().is_logged_in());
    let session = p.start_session(&SessionRequest::new(".")).unwrap();
    let req = turn_req(&session.id, "hi", "explicit-model");
    let turn = p.send_turn(&session, &req).unwrap();
    let events = drain_turn(&mut p, &turn, Duration::from_secs(5), |_| {}).unwrap();
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            ProviderEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Hello world");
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
        .expect("terminal event");
    assert_eq!(done.0, ProviderTurnStatus::Completed);
    assert_eq!(done.1.as_deref(), Some("tokens=12"));
    assert!(done.2.is_none());

    wait_for_requests(&server, 1);
    let reqs = server.recorded.requests.lock().unwrap();
    assert!(reqs[0].0.starts_with("POST /v1/messages "));
    let headers = reqs[0].1.to_ascii_lowercase();
    assert!(headers.contains("x-api-key: test-key"));
    assert!(headers.contains("anthropic-version: 2023-06-01"));
    let body_json: serde_json::Value = serde_json::from_str(&reqs[0].2).unwrap();
    assert_eq!(body_json["model"], "explicit-model");
    assert_eq!(body_json["stream"], true);
    assert_eq!(body_json["max_tokens"], 4096);
    assert_eq!(body_json["messages"][0]["role"], "user");
    assert_eq!(body_json["messages"][0]["content"], "hi");

    let bad = turn_req(&session.id, "hi", "   ");
    assert!(p.send_turn(&session, &bad).is_err());
}

#[test]
fn maps_http_and_stream_errors() {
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
        (
            200,
            "text/event-stream".into(),
            sse(&[r#"{"type":"error","error":{"type":"rate_limit_error","message":"slow down"}}"#]),
        ),
    ]);
    let mut p = provider(&server, Some("k"));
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
    let turn = p
        .send_turn(&session, &turn_req(&session.id, "hi", "m"))
        .unwrap();
    assert!(matches!(
        p.stream_events(&turn, Duration::from_secs(5)),
        Err(ProviderError::RateLimited(_))
    ));
    assert!(p.respond_approval("nope", ApprovalDecision::Allow).is_err());
}

#[test]
fn abort_before_stream_cancels_without_network_and_usage_is_unavailable() {
    let server = MockServer::start(vec![]);
    let mut p = provider(&server, Some("k"));
    let usage = p.usage().unwrap();
    assert!(!usage.available);
    assert!(usage.limits.is_empty());
    assert!(usage.note.is_some());

    let session = p.start_session(&SessionRequest::new(".")).unwrap();
    let turn = p
        .send_turn(&session, &turn_req(&session.id, "hi", "m"))
        .unwrap();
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

    let mut anon = provider(&server, None);
    assert!(!anon.auth_state().is_logged_in());
}

#[test]
fn validates_base_url_https_or_loopback_http() {
    let mut remote = AnthropicConfig::new("remote", Some("k".into()));
    remote.base_url = "http://example.com/v1".into();
    assert!(remote.validate().is_err());

    let mut bad = AnthropicConfig::new("bad", None);
    bad.base_url = "ftp://127.0.0.1/v1".into();
    assert!(bad.validate().is_err());

    let server = MockServer::start(vec![(
        200,
        "application/json".into(),
        r#"{"data":[]}"#.to_string(),
    )]);
    let mut local = AnthropicConfig::new("local", None);
    local.base_url = format!("{}/", server.base_url);
    local.request_timeout = Duration::from_secs(5);
    assert!(local.validate().is_ok());
    let mut p = AnthropicProvider::new(local);
    assert!(p.list_models().unwrap().is_empty());
}
