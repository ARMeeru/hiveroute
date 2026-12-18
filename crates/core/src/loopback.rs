//! Authenticated loopback WebSocket endpoint implementing the versioned HiveRoute protocol.
//!
//! Security: binds 127.0.0.1 only, requires a per-launch bearer token compared in constant time,
//! validates an Origin allowlist, and negotiates protocol version + capabilities via
//! `ClientHello`/`ServerEvent::Hello`.

use crate::error::CoreError;
use hive_protocol::{negotiate, ClientHello, ClientMessage, ServerEvent, PROTOCOL_VERSION};
use rand::RngCore;
use serde_json::json;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use thiserror::Error;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::Message;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum LoopbackError {
    #[error("missing bearer token")]
    MissingToken,
    #[error("invalid bearer token")]
    BadToken,
    #[error("missing or disallowed Origin")]
    BadOrigin,
}

#[derive(Debug, Clone)]
pub struct LoopbackConfig {
    pub token: String,
    pub allowed_origins: Vec<String>,
}

impl LoopbackConfig {
    /// Generate a random 256-bit per-launch token and default desktop/dev origins.
    pub fn generate() -> Self {
        let mut bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut bytes);
        Self {
            token: hex::encode(bytes),
            allowed_origins: default_allowed_origins(),
        }
    }

    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = token.into();
        self
    }
}

pub fn default_allowed_origins() -> Vec<String> {
    vec![
        "tauri://localhost".into(),
        "http://tauri.localhost".into(),
        "https://tauri.localhost".into(),
        "http://localhost:1420".into(),
        "http://127.0.0.1:1420".into(),
    ]
}

/// Constant-time comparison for equal-length secrets; length mismatch returns false.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

fn normalize_origin(origin: &str) -> String {
    origin.trim().trim_end_matches('/').to_ascii_lowercase()
}

/// Validate Authorization (Bearer token) and Origin headers. Header names are case-insensitive.
pub fn check_headers(
    headers: &[(String, String)],
    token: &str,
    allowed_origins: &[String],
) -> Result<(), LoopbackError> {
    let mut auth: Option<&str> = None;
    let mut origin: Option<&str> = None;
    for (k, v) in headers {
        match k.to_ascii_lowercase().as_str() {
            "authorization" => auth = Some(v.as_str()),
            "origin" => origin = Some(v.as_str()),
            _ => {}
        }
    }
    let Some(auth) = auth else {
        return Err(LoopbackError::MissingToken);
    };
    let Some(token_part) = auth
        .strip_prefix("Bearer ")
        .or_else(|| auth.strip_prefix("bearer "))
    else {
        return Err(LoopbackError::BadToken);
    };
    if token.is_empty() || !constant_time_eq(token_part.trim(), token) {
        return Err(LoopbackError::BadToken);
    }
    let Some(origin) = origin else {
        return Err(LoopbackError::BadOrigin);
    };
    let norm = normalize_origin(origin);
    let allowed = allowed_origins.iter().any(|o| normalize_origin(o) == norm);
    if !allowed {
        return Err(LoopbackError::BadOrigin);
    }
    Ok(())
}

pub struct LoopbackServer {
    pub addr: SocketAddr,
    pub token: String,
    pub allowed_origins: Vec<String>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl LoopbackServer {
    /// Bind a loopback WebSocket server. `bind` should be `127.0.0.1:0` (ephemeral port).
    pub fn start(bind: &str, config: LoopbackConfig) -> Result<Self, CoreError> {
        let listener = TcpListener::bind(bind)?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        if !addr.ip().is_loopback() {
            return Err(CoreError::Invalid(
                "loopback server must bind to a loopback address".into(),
            ));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stop_loop = stop.clone();
        let token = config.token.clone();
        let allowed = config.allowed_origins.clone();
        let join = thread::Builder::new()
            .name("hive-loopback".into())
            .spawn(move || {
                while !stop_loop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _peer)) => {
                            let token = token.clone();
                            let allowed = allowed.clone();
                            let stop_conn = stop_loop.clone();
                            let _ =
                                thread::Builder::new()
                                    .name("hive-ws".into())
                                    .spawn(move || {
                                        let _ =
                                            handle_connection(stream, &token, &allowed, &stop_conn);
                                    });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => thread::sleep(Duration::from_millis(20)),
                    }
                }
            })
            .map_err(CoreError::Io)?;
        Ok(Self {
            addr,
            token: config.token,
            allowed_origins: config.allowed_origins,
            stop,
            join: Some(join),
        })
    }

    pub fn url(&self) -> String {
        format!("ws://{}/ws", self.addr)
    }

    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for LoopbackServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn handle_connection(
    stream: TcpStream,
    token: &str,
    allowed_origins: &[String],
    stop: &AtomicBool,
) -> Result<(), CoreError> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let token_owned = token.to_string();
    let allowed_owned = allowed_origins.to_vec();
    let callback = move |req: &Request, response: Response| -> Result<Response, ErrorResponse> {
        let headers: Vec<(String, String)> = req
            .headers()
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        match check_headers(&headers, &token_owned, &allowed_owned) {
            Ok(()) => Ok(response),
            Err(e) => {
                let mut err = ErrorResponse::new(Some(e.to_string()));
                *err.status_mut() = if matches!(e, LoopbackError::BadOrigin) {
                    tungstenite::http::StatusCode::FORBIDDEN
                } else {
                    tungstenite::http::StatusCode::UNAUTHORIZED
                };
                Err(err)
            }
        }
    };
    let mut websocket = tungstenite::accept_hdr(stream, callback)
        .map_err(|e| CoreError::Protocol(format!("websocket handshake failed: {e}")))?;
    websocket
        .get_mut()
        .set_read_timeout(Some(Duration::from_millis(200)))
        .ok();

    // First message must be a ClientHello.
    let mut hello_done = false;
    while !stop.load(Ordering::SeqCst) {
        match websocket.read() {
            Ok(Message::Text(text)) => {
                if !hello_done {
                    let hello: ClientHello = match serde_json::from_str(&text) {
                        Ok(h) => h,
                        Err(e) => {
                            let _ = websocket.send(Message::Text(
                                json!({"type":"error","code":"bad_hello","message":format!("invalid ClientHello: {e}"),"recoverable":false}).to_string(),
                            ));
                            let _ = websocket.close(None);
                            break;
                        }
                    };
                    let server_hello = match negotiate(&hello) {
                        Ok(h) => h,
                        Err(e) => {
                            let _ = websocket.send(Message::Text(
                                json!({"type":"error","code":"bad_hello","message":e.to_string(),"recoverable":false}).to_string(),
                            ));
                            let _ = websocket.close(None);
                            break;
                        }
                    };
                    let event = ServerEvent::Hello {
                        hello: server_hello.clone(),
                    };
                    let _ = websocket.send(Message::Text(
                        serde_json::to_string(&event).unwrap_or_default(),
                    ));
                    if !server_hello.compatible {
                        let _ = websocket.close(None);
                        break;
                    }
                    hello_done = true;
                    continue;
                }
                let msg: ClientMessage = match serde_json::from_str(&text) {
                    Ok(m) => m,
                    Err(e) => {
                        let _ = websocket.send(Message::Text(
                            json!({"type":"error","code":"bad_message","message":format!("invalid ClientMessage: {e}"),"recoverable":true}).to_string(),
                        ));
                        continue;
                    }
                };
                let reply = match msg {
                    ClientMessage::Ping { request_id } => ServerEvent::Pong { request_id },
                    ClientMessage::CancelTask { request_id, task_id } => ServerEvent::Ack {
                        request_id,
                        accepted: true,
                        message: format!("cancel requested for {task_id}"),
                    },
                    ClientMessage::ApprovalDecision {
                        request_id,
                        approval_id,
                        decision,
                        ..
                    } => ServerEvent::Ack {
                        request_id,
                        accepted: true,
                        message: format!("approval {approval_id}: {decision:?}"),
                    },
                    ClientMessage::ListStats { request_id } => ServerEvent::Ack {
                        request_id,
                        accepted: true,
                        message: "use `hive stats --json` or the desktop bridge for statistics".into(),
                    },
                    ClientMessage::PlanRequest { request_id, .. } => ServerEvent::Ack {
                        request_id,
                        accepted: true,
                        message: "plan requests are handled by the CLI/desktop bridge in v0.1".into(),
                    },
                    ClientMessage::SubmitTask { request_id, .. } => ServerEvent::Ack {
                        request_id,
                        accepted: false,
                        message: "task execution is bridged through the CLI/desktop in v0.1; loopback supports control/negotiation".into(),
                    },
                };
                let _ = websocket.send(Message::Text(
                    serde_json::to_string(&reply).unwrap_or_default(),
                ));
            }
            Ok(Message::Ping(payload)) => {
                let _ = websocket.send(Message::Pong(payload));
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => break,
            Err(_) => break,
        }
    }
    Ok(())
}

/// Convenience helper for tests/clients: build a websocket handshake request with token/origin.
pub fn client_request(url: &str, token: &str, origin: &str) -> tungstenite::http::Request<()> {
    tungstenite::http::Request::builder()
        .uri(url)
        .header(
            "Host",
            url.trim_start_matches("ws://")
                .split('/')
                .next()
                .unwrap_or("127.0.0.1"),
        )
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header("Authorization", format!("Bearer {token}"))
        .header("Origin", origin)
        .body(())
        .expect("valid request")
}

pub fn protocol_version() -> u32 {
    PROTOCOL_VERSION
}
