use hive_core::loopback::*;
use hive_protocol::{Capability, ClientHello, ClientMessage, ServerEvent, PROTOCOL_VERSION};
use std::time::Duration;
use tungstenite::Message;

fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn headers_require_valid_bearer_token_and_allowed_origin() {
    let token = "test-token-abcdef0123456789";
    let allowed = default_allowed_origins();
    let good = headers(&[
        ("Authorization", &format!("Bearer {token}")),
        ("Origin", "http://localhost:1420"),
    ]);
    check_headers(&good, token, &allowed).unwrap();
    // Header names and origin are case-insensitive; trailing slash is tolerated.
    let mixed = headers(&[
        ("AUTHORIZATION", &format!("Bearer {token}")),
        ("ORIGIN", "TAURI://LOCALHOST/"),
    ]);
    check_headers(&mixed, token, &allowed).unwrap();

    assert_eq!(
        check_headers(
            &headers(&[("Origin", "http://localhost:1420")]),
            token,
            &allowed
        ),
        Err(LoopbackError::MissingToken)
    );
    assert_eq!(
        check_headers(
            &headers(&[
                ("Authorization", "Bearer wrong-token-abcdef0123456789"),
                ("Origin", "http://localhost:1420")
            ]),
            token,
            &allowed
        ),
        Err(LoopbackError::BadToken)
    );
    assert_eq!(
        check_headers(
            &headers(&[
                ("Authorization", &format!("Basic {token}")),
                ("Origin", "http://localhost:1420")
            ]),
            token,
            &allowed
        ),
        Err(LoopbackError::BadToken)
    );
    // Same length but different token (constant-time compare still rejects).
    assert_eq!(
        check_headers(
            &headers(&[
                ("Authorization", "Bearer test-token-abcdef012345678X"),
                ("Origin", "http://localhost:1420")
            ]),
            token,
            &allowed
        ),
        Err(LoopbackError::BadToken)
    );
    assert_eq!(
        check_headers(
            &headers(&[("Authorization", &format!("Bearer {token}"))]),
            token,
            &allowed
        ),
        Err(LoopbackError::BadOrigin)
    );
    assert_eq!(
        check_headers(
            &headers(&[
                ("Authorization", &format!("Bearer {token}")),
                ("Origin", "https://evil.example")
            ]),
            token,
            &allowed
        ),
        Err(LoopbackError::BadOrigin)
    );
    // Empty allowlist denies everything; empty token never matches.
    assert_eq!(
        check_headers(&good, token, &[]),
        Err(LoopbackError::BadOrigin)
    );
    assert_eq!(
        check_headers(
            &headers(&[
                ("Authorization", "Bearer "),
                ("Origin", "http://localhost:1420")
            ]),
            "",
            &allowed
        ),
        Err(LoopbackError::BadToken)
    );
    assert!(constant_time_eq("abc", "abc"));
    assert!(!constant_time_eq("abc", "abd"));
    assert!(!constant_time_eq("abc", "abcd"));
}

#[test]
fn server_rejects_bad_clients_and_never_binds_non_loopback() {
    // Non-loopback bind addresses are refused.
    let cfg = LoopbackConfig::generate();
    let err = LoopbackServer::start("0.0.0.0:0", cfg.clone())
        .err()
        .expect("non-loopback bind must fail");
    assert!(matches!(err, hive_core::CoreError::Invalid(_)));

    let mut server = LoopbackServer::start(
        "127.0.0.1:0",
        LoopbackConfig::generate().with_token("secret-token-0123456789"),
    )
    .unwrap();
    assert!(server.addr.ip().is_loopback());
    assert!(server.token.len() >= 16);
    let url = server.url();
    assert!(url.starts_with("ws://127.0.0.1:"));

    // Wrong token -> handshake error.
    let bad = tungstenite::connect(client_request(
        &url,
        "definitely-wrong-token",
        "http://localhost:1420",
    ));
    assert!(bad.is_err(), "bad token must be rejected");
    // Wrong origin -> handshake error.
    let bad = tungstenite::connect(client_request(&url, &server.token, "https://evil.example"));
    assert!(bad.is_err(), "bad origin must be rejected");
    // Missing origin -> handshake error.
    let req = tungstenite::http::Request::builder()
        .uri(&url)
        .header(
            "Host",
            url.trim_start_matches("ws://").split('/').next().unwrap(),
        )
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header("Authorization", format!("Bearer {}", server.token))
        .body(())
        .unwrap();
    assert!(
        tungstenite::connect(req).is_err(),
        "missing origin must be rejected"
    );
    server.shutdown();
}

#[test]
fn server_negotiates_protocol_and_handles_messages() {
    let config = LoopbackConfig::generate().with_token("secret-token-0123456789");
    let mut server = LoopbackServer::start("127.0.0.1:0", config).unwrap();
    let url = server.url();
    let (mut ws, _resp) =
        tungstenite::connect(client_request(&url, &server.token, "tauri://localhost")).unwrap();
    if let tungstenite::stream::MaybeTlsStream::Plain(stream) = ws.get_mut() {
        stream.set_read_timeout(Some(Duration::from_secs(3))).ok();
    }

    let hello = ClientHello {
        protocol_version: PROTOCOL_VERSION,
        client_name: "loopback-test".into(),
        capabilities: vec![
            "swarm".into(),
            "router_explain".into(),
            "unknown_cap".into(),
        ],
    };
    ws.send(Message::Text(serde_json::to_string(&hello).unwrap()))
        .unwrap();
    let msg = ws.read().unwrap();
    let Message::Text(text) = msg else {
        panic!("expected text, got {msg:?}")
    };
    let ev: ServerEvent = serde_json::from_str(&text).unwrap();
    match ev {
        ServerEvent::Hello { hello } => {
            assert!(hello.compatible);
            assert!(!hello.degraded);
            assert_eq!(hello.protocol_version, PROTOCOL_VERSION);
            assert!(hello.capabilities.contains(&Capability::Swarm));
            assert_eq!(
                hello.accepted_capabilities,
                vec![Capability::Swarm, Capability::RouterExplain]
            );
        }
        other => panic!("expected Hello, got {other:?}"),
    }

    // Ping -> Pong with matching request id.
    let ping = ClientMessage::Ping {
        request_id: "req-ping".into(),
    };
    ws.send(Message::Text(serde_json::to_string(&ping).unwrap()))
        .unwrap();
    let reply: ServerEvent =
        serde_json::from_str(&ws.read().unwrap().into_text().unwrap()).unwrap();
    assert_eq!(
        reply,
        ServerEvent::Pong {
            request_id: "req-ping".into()
        }
    );

    // ListStats -> Ack. SubmitTask is acknowledged but reports the v0.1 bridge limitation.
    ws.send(Message::Text(
        serde_json::to_string(&ClientMessage::ListStats {
            request_id: "stats".into(),
        })
        .unwrap(),
    ))
    .unwrap();
    let reply: ServerEvent =
        serde_json::from_str(&ws.read().unwrap().into_text().unwrap()).unwrap();
    assert!(
        matches!(reply, ServerEvent::Ack { ref request_id, accepted: true, .. } if request_id == "stats")
    );

    let submit = ClientMessage::SubmitTask {
        request_id: "sub-1".into(),
        project_id: None,
        goal: "Fix parser".into(),
        mode: None,
        provider: None,
        model: None,
        effort: None,
        attachments: vec![],
        urgent: false,
    };
    ws.send(Message::Text(serde_json::to_string(&submit).unwrap()))
        .unwrap();
    let reply: ServerEvent =
        serde_json::from_str(&ws.read().unwrap().into_text().unwrap()).unwrap();
    match reply {
        ServerEvent::Ack {
            request_id,
            accepted,
            message,
        } => {
            assert_eq!(request_id, "sub-1");
            assert!(!accepted);
            assert!(message.contains("bridge"));
        }
        other => panic!("expected Ack, got {other:?}"),
    }

    // Malformed message -> structured recoverable error, connection stays usable.
    ws.send(Message::Text("not json".into())).unwrap();
    let reply: ServerEvent =
        serde_json::from_str(&ws.read().unwrap().into_text().unwrap()).unwrap();
    assert!(
        matches!(reply, ServerEvent::Error { ref code, recoverable: true, .. } if code == "bad_message")
    );
    ws.send(Message::Text(
        serde_json::to_string(&ClientMessage::Ping {
            request_id: "after-error".into(),
        })
        .unwrap(),
    ))
    .unwrap();
    let reply: ServerEvent =
        serde_json::from_str(&ws.read().unwrap().into_text().unwrap()).unwrap();
    assert_eq!(
        reply,
        ServerEvent::Pong {
            request_id: "after-error".into()
        }
    );

    ws.close(None).ok();
    server.shutdown();
}

#[test]
fn server_version_mismatch_degrades_with_clear_message_and_closes() {
    let config = LoopbackConfig::generate().with_token("secret-token-0123456789");
    let mut server = LoopbackServer::start("127.0.0.1:0", config).unwrap();
    let (mut ws, _) = tungstenite::connect(client_request(
        &server.url(),
        &server.token,
        "http://localhost:1420",
    ))
    .unwrap();
    if let tungstenite::stream::MaybeTlsStream::Plain(stream) = ws.get_mut() {
        stream.set_read_timeout(Some(Duration::from_secs(3))).ok();
    }
    let hello = ClientHello {
        protocol_version: PROTOCOL_VERSION + 10,
        client_name: "old-client".into(),
        capabilities: vec!["swarm".into()],
    };
    ws.send(Message::Text(serde_json::to_string(&hello).unwrap()))
        .unwrap();
    let text = ws.read().unwrap().into_text().unwrap();
    let ev: ServerEvent = serde_json::from_str(&text).unwrap();
    match ev {
        ServerEvent::Hello { hello } => {
            assert!(!hello.compatible);
            assert!(hello.degraded);
            assert!(hello.accepted_capabilities.is_empty());
            assert!(hello.message.contains(&(PROTOCOL_VERSION + 10).to_string()));
            assert!(hello.message.contains(&PROTOCOL_VERSION.to_string()));
        }
        other => panic!("expected Hello, got {other:?}"),
    }
    // Server sends a close frame after an incompatible hello (or drops the connection).
    let closed = matches!(
        ws.read(),
        Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::Protocol(_))
            | Ok(Message::Close(_))
    );
    assert!(closed, "server should close after incompatible version");
    server.shutdown();
}
