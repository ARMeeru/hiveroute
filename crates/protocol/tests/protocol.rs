//! Protocol tests: written before implementation (TDD).

use hive_protocol::*;

#[test]
fn hello_same_version_is_compatible_and_intersects_known_capabilities() {
    let hello = ClientHello {
        protocol_version: PROTOCOL_VERSION,
        client_name: "desktop-test".into(),
        capabilities: vec![
            "swarm".into(),
            "router_explain".into(),
            "attachments".into(),
            "teleportation".into(),
        ],
    };
    let server = negotiate(&hello).expect("same version must negotiate");
    assert!(server.compatible);
    assert!(!server.degraded);
    assert_eq!(server.protocol_version, PROTOCOL_VERSION);
    assert_eq!(server.server_version, env!("CARGO_PKG_VERSION"));
    assert!(server.capabilities.contains(&Capability::Swarm));
    assert!(server.capabilities.contains(&Capability::Stats));
    assert_eq!(
        server.accepted_capabilities,
        vec![
            Capability::Swarm,
            Capability::RouterExplain,
            Capability::Attachments
        ]
    );
    assert!(server.message.to_lowercase().contains("ok"));
}

#[test]
fn hello_unknown_capabilities_are_ignored_not_fatal() {
    let hello = ClientHello {
        protocol_version: PROTOCOL_VERSION,
        client_name: "future-client".into(),
        capabilities: vec!["warp_drive".into(), "SWARM".into(), "".into()],
    };
    let server = negotiate(&hello).unwrap();
    assert!(server.compatible);
    assert_eq!(server.accepted_capabilities, vec![Capability::Swarm]);
}

#[test]
fn hello_version_mismatch_degrades_with_clear_message() {
    let hello = ClientHello {
        protocol_version: PROTOCOL_VERSION + 99,
        client_name: "ancient-client".into(),
        capabilities: vec!["swarm".into()],
    };
    let server = negotiate(&hello).unwrap();
    assert!(!server.compatible);
    assert!(server.degraded);
    assert!(server.accepted_capabilities.is_empty());
    assert!(server
        .message
        .contains(&(PROTOCOL_VERSION + 99).to_string()));
    assert!(server.message.contains(&PROTOCOL_VERSION.to_string()));
}

#[test]
fn hello_with_empty_name_is_rejected() {
    let hello = ClientHello {
        protocol_version: PROTOCOL_VERSION,
        client_name: "   ".into(),
        capabilities: vec![],
    };
    let err = negotiate(&hello).unwrap_err();
    assert!(matches!(err, ProtocolError::InvalidHello(_)));
}

#[test]
fn capability_roundtrip_strings() {
    for cap in Capability::all() {
        let s = cap.as_str();
        let parsed: Capability = s.parse().expect("capability parses");
        assert_eq!(parsed, *cap);
        let json = serde_json::to_string(cap).unwrap();
        assert_eq!(json, format!("\"{s}\""));
    }
    assert!("unknown".parse::<Capability>().is_err());
}

#[test]
fn client_message_json_uses_snake_case_tag_and_camel_case_fields() {
    let msg = ClientMessage::SubmitTask {
        request_id: "req-1".into(),
        project_id: None,
        goal: "Fix bug".into(),
        mode: Some(RoutingMode::Balanced),
        provider: None,
        model: None,
        effort: None,
        attachments: vec![AttachmentRef {
            id: "att-1".into(),
            name: "shot.png".into(),
            mime_type: "image/png".into(),
            sha256: "abc".into(),
            size_bytes: 42,
        }],
        urgent: false,
    };
    let v = serde_json::to_value(&msg).unwrap();
    assert_eq!(v["type"], "submit_task");
    assert_eq!(v["requestId"], "req-1");
    assert_eq!(v["mode"], "balanced");
    assert!(v["projectId"].is_null());
    let back: ClientMessage = serde_json::from_value(v).unwrap();
    assert_eq!(back, msg);
}

#[test]
fn approval_decision_roundtrip() {
    let msg = ClientMessage::ApprovalDecision {
        request_id: "r1".into(),
        approval_id: "a1".into(),
        decision: ApprovalDecision::AllowForSession,
        scope: Some(ApprovalScope {
            command_pattern: Some("cargo test".into()),
            duration_secs: 600,
        }),
    };
    let json = serde_json::to_string(&msg).unwrap();
    let back: ClientMessage = serde_json::from_str(&json).unwrap();
    assert_eq!(back, msg);
    assert!(json.contains("allow_for_session"));
}

#[test]
fn server_event_roundtrip_all_variants() {
    let events = vec![
        ServerEvent::Ack {
            request_id: "r".into(),
            accepted: true,
            message: "queued".into(),
        },
        ServerEvent::AgentStatus {
            task_id: "t".into(),
            thread_id: Some("th".into()),
            role: "coder".into(),
            status: AgentRunStatus::Running,
            provider: Some("codex".into()),
            model: Some("runtime-model".into()),
            effort: Some(Effort::Medium),
            progress: 0.5,
            current_action: Some("editing src/lib.rs".into()),
            tokens: 1200,
            est_cost_pct: 1.2,
            elapsed_ms: 3400,
        },
        ServerEvent::ApprovalRequested {
            approval_id: "a".into(),
            task_id: "t".into(),
            kind: ApprovalKind::CommandExecution,
            risk: RiskLevel::Write,
            summary: "Run cargo test".into(),
            details: "{\"command\":\"cargo test\"}".into(),
            diff: None,
            can_allow_for_session: true,
            expires_in_secs: Some(300),
        },
        ServerEvent::LimitUpdate {
            limits: vec![LimitWindowDto {
                duration_mins: 300,
                used_pct: 12.5,
                remaining_pct: 87.5,
                resets_at: Some("2026-12-18T18:00:00Z".into()),
            }],
        },
        ServerEvent::SwarmPlan {
            run_id: "run".into(),
            tasks: vec![SwarmTaskDto {
                id: "t1".into(),
                title: "Explore".into(),
                role: "explorer".into(),
                deps: vec![],
                status: "ready".into(),
                provider: None,
                model: None,
                claimed_files: vec![],
                progress: 0.0,
                est_cost_pct: 0.4,
            }],
            critical_path: vec!["t1".into()],
            est_cost_low_pct: 0.3,
            est_cost_high_pct: 0.6,
        },
        ServerEvent::Pong {
            request_id: "p".into(),
        },
    ];
    for ev in events {
        let json = serde_json::to_string(&ev).unwrap();
        let back: ServerEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(back, ev, "roundtrip failed for {json}");
    }
}

#[test]
fn exported_schema_and_typescript_are_deterministic_and_contain_roots() {
    let a = protocol_schema_json();
    let b = protocol_schema_json();
    assert_eq!(a, b);
    let text = serde_json::to_string(&a).unwrap();
    for needle in [
        "ClientHello",
        "ServerHello",
        "ClientMessage",
        "ServerEvent",
        "ApprovalDecision",
        "RouterDecisionDto",
        "Capability",
    ] {
        assert!(text.contains(needle), "schema missing {needle}");
    }
    let ts = typescript_bindings();
    assert!(ts.contains("export interface ClientHello"));
    assert!(ts.contains("export type ClientMessage"));
    assert!(ts.contains("export type ServerEvent"));
    assert!(ts.contains("export type ApprovalDecision"));
    assert!(ts.contains("protocolVersion: number"));
    assert!(!ts.contains("any;"), "no loose any in generated TS");
    // Deterministic output.
    assert_eq!(ts, typescript_bindings());
}

#[test]
fn schema_roundtrip_rejects_unknown_type_tag() {
    let bad = r#"{"type":"definitely_not_a_message","requestId":"x"}"#;
    assert!(serde_json::from_str::<ClientMessage>(bad).is_err());
}
