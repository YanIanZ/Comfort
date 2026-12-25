//! B1 Comfort Web: playable browser multiplayer sandbox example.
//!
//! Runs an HTTP/WS gateway serving the static browser client and an authoritative
//! 2D tile world over WebSocket using the versioned `comfort-protocol` binary framing.
//!
//! Run: cargo run -p comfort-example-web-sandbox -- --smoke-test
//! Open: http://127.0.0.1:8080/

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use comfort::adapters::http::{
    spawn_gateway_with_ws, GatewayHandler, GatewayRequest, GatewayResponse, GatewaySecurityContext,
    WsSession,
};
use comfort::prelude::*;
use comfort::security::firewall::AppFirewallFallback;
use comfort_core::{GatewayConfig, ShieldConfig};
use comfort_protocol::{GameplayMessage, GameplayProtocol, MessageId};
use http::StatusCode;

const WORLD_TILES: u32 = 32;
const MOVE_SPEED: f32 = 0.5;

/// Authoritative player state tracked by the server.
struct Player {
    x: f32,
    y: f32,
}

/// Shared authoritative world state.
#[derive(Default)]
struct WorldState {
    players: HashMap<u32, Player>,
    next_session: u32,
}

type SharedWorld = Arc<Mutex<WorldState>>;
type SharedSessions = Arc<tokio::sync::Mutex<HashMap<u32, WsSession>>>;

fn main() -> ComfortResult<()> {
    let args: Vec<String> = std::env::args().collect();
    let smoke = args.iter().any(|a| a == "--smoke-test");

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async_main(smoke))
}

async fn async_main(smoke: bool) -> ComfortResult<()> {
    let world: SharedWorld = Arc::new(Mutex::new(WorldState::default()));
    let sessions: SharedSessions = Arc::new(tokio::sync::Mutex::new(HashMap::new()));

    // Static file handler: serves the built browser client from client/public.
    let client_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../client/public");
    let static_handler = Arc::new(StaticHandler { client_dir });

    let ws_world = Arc::clone(&world);
    let ws_sessions = Arc::clone(&sessions);
    let ws_handler = Arc::new(move |session: WsSession| {
        let world = Arc::clone(&ws_world);
        let sessions = Arc::clone(&ws_sessions);
        async move { handle_ws(session, world, sessions).await }
    });

    // Development mode: plain HTTP on 8080 (TLS termination is a deployment concern).
    let gateway = GatewayConfig {
        public_bind: if smoke {
            "127.0.0.1:0".parse().expect("valid bind")
        } else {
            "127.0.0.1:8080".parse().expect("valid bind")
        },
        admin_bind: "127.0.0.1:0".parse().expect("valid bind"),
        // Browser Origin allowlist. Loopback dev pages served from this server send
        // Origin `http://127.0.0.1:8080` (or the smoke port); native clients send none.
        ws_allowed_origins: vec![
            "http://127.0.0.1:8080".to_string(),
            "http://localhost:8080".to_string(),
        ],
        ..GatewayConfig::default()
    };

    let ctx = GatewaySecurityContext {
        config: gateway,
        tls: None,
        shield: Arc::new(ShieldEngine::new(ShieldConfig::default(), 0)),
        firewall_fallback: Arc::new(AppFirewallFallback::new(256)),
        auth_vault: Arc::new(AuthGuardVault::new(4096)),
        metrics: Arc::new(SentinelMetrics::new()),
    };
    let shutdown = ShutdownController::new();

    let running =
        spawn_gateway_with_ws(ctx, static_handler, Some(ws_handler), shutdown.clone()).await?;

    println!(
        "web-sandbox listening on http://{} (ws at /ws), admin on {}",
        running.public_addr, running.admin_addr
    );

    if smoke {
        println!("smoke-test: gateway bound, shutting down");
        shutdown.trigger();
        return Ok(());
    }

    tokio::signal::ctrl_c().await.ok();
    shutdown.trigger();
    Ok(())
}

/// Serves the static browser client and /healthz.
struct StaticHandler {
    client_dir: std::path::PathBuf,
}

impl GatewayHandler for StaticHandler {
    fn handle(
        &self,
        req: GatewayRequest,
    ) -> Pin<Box<dyn Future<Output = ComfortResult<GatewayResponse>> + Send + '_>> {
        Box::pin(async move {
            if req.path == "/healthz" {
                return Ok(GatewayResponse::json_ok(r#"{"status":"ok"}"#));
            }
            let path = if req.path == "/" {
                "/index.html"
            } else {
                req.path.as_str()
            };
            if path.contains("..") {
                return Ok(GatewayResponse {
                    status: StatusCode::BAD_REQUEST,
                    content_type: "text/plain; charset=utf-8",
                    body: Bytes::from_static(b"bad path"),
                });
            }
            let file = self.client_dir.join(path.trim_start_matches('/'));
            let response = match std::fs::read(&file) {
                Ok(bytes) => {
                    let content_type = match file.extension().and_then(|e| e.to_str()) {
                        Some("html") => "text/html; charset=utf-8",
                        Some("js") => "application/javascript; charset=utf-8",
                        Some("css") => "text/css; charset=utf-8",
                        Some("json") => "application/json; charset=utf-8",
                        Some("svg") => "image/svg+xml",
                        Some("png") => "image/png",
                        _ => "application/octet-stream",
                    };
                    GatewayResponse {
                        status: StatusCode::OK,
                        content_type,
                        body: Bytes::from(bytes),
                    }
                }
                Err(_) => GatewayResponse {
                    status: StatusCode::NOT_FOUND,
                    content_type: "text/plain; charset=utf-8",
                    body: Bytes::from_static(b"not found"),
                },
            };
            Ok(response)
        })
    }
}

/// Drives one authenticated WSS gameplay session.
async fn handle_ws(
    mut session: WsSession,
    world: SharedWorld,
    sessions: SharedSessions,
) -> ComfortResult<()> {
    if session.path() != "/ws" {
        return Ok(());
    }
    let protocol = GameplayProtocol::default();

    // Handshake: expect the first frame to be a valid handshake with a version we accept.
    let first = session
        .recv_frame(std::time::Duration::from_secs(10))
        .await?;
    let Some((_, payload)) = first else {
        return Ok(());
    };
    let handshake = protocol.decode(&payload)?;
    if handshake.message_id != MessageId::Handshake {
        return Ok(());
    }
    let (client_version, _caps) = GameplayProtocol::decode_handshake(&handshake.payload)?;
    if client_version != comfort_protocol::PROTOCOL_VERSION {
        return Ok(());
    }

    // Assign a session ID and spawn the player at the world center.
    let session_id = {
        let mut w = world.lock().expect("world lock");
        w.next_session += 1;
        let sid = w.next_session;
        w.players.insert(
            sid,
            Player {
                x: WORLD_TILES as f32 / 2.0,
                y: WORLD_TILES as f32 / 2.0,
            },
        );
        sid
    };

    // Ack the handshake.
    let mut ack = bytes::BytesMut::new();
    let ack_msg = GameplayMessage {
        session_id,
        sequence: 0,
        message_id: MessageId::HandshakeAck,
        payload: Bytes::from_static(&[comfort_protocol::PROTOCOL_VERSION, 0, 0, 0, 0, 0, 0, 0]),
    };
    protocol.encode(&ack_msg, &mut ack)?;
    session.send_binary(&ack.freeze()).await?;

    // Register in the session map for broadcast.
    sessions.lock().await.insert(session_id, session);

    // Broadcast the join.
    broadcast(
        &sessions,
        &GameplayMessage {
            session_id,
            sequence: 0,
            message_id: MessageId::PlayerJoined,
            payload: Bytes::from(format!("Player {session_id} joined")),
        },
        None,
    )
    .await;

    // Main session loop: decode gameplay messages, apply authoritative movement,
    // broadcast entity state.
    loop {
        let frame_result = {
            let mut guard = sessions.lock().await;
            let session = guard
                .get_mut(&session_id)
                .expect("session registered above");
            session.recv_frame(std::time::Duration::from_secs(30)).await
        };
        let Some((_, payload)) = frame_result.ok().flatten() else {
            break;
        };
        let msg = match protocol.decode(&payload) {
            Ok(m) => m,
            Err(_) => break,
        };
        match msg.message_id {
            MessageId::PlayerInput => {
                // Payload: dx(4 BE f32) dy(4 BE f32), clamped server-side.
                if msg.payload.len() < 8 {
                    break;
                }
                let dx = f32::from_be_bytes([
                    msg.payload[0],
                    msg.payload[1],
                    msg.payload[2],
                    msg.payload[3],
                ]);
                let dy = f32::from_be_bytes([
                    msg.payload[4],
                    msg.payload[5],
                    msg.payload[6],
                    msg.payload[7],
                ]);
                let dx = dx.clamp(-MOVE_SPEED, MOVE_SPEED);
                let dy = dy.clamp(-MOVE_SPEED, MOVE_SPEED);
                {
                    let mut w = world.lock().expect("world lock");
                    if let Some(p) = w.players.get_mut(&session_id) {
                        p.x = (p.x + dx).clamp(1.0, WORLD_TILES as f32 - 1.0);
                        p.y = (p.y + dy).clamp(1.0, WORLD_TILES as f32 - 1.0);
                    }
                }
                // Broadcast the new entity state.
                let state = {
                    let w = world.lock().expect("world lock");
                    match w.players.get(&session_id) {
                        Some(p) => {
                            let mut state = bytes::BytesMut::new();
                            state.extend_from_slice(&session_id.to_be_bytes());
                            state.extend_from_slice(&p.x.to_be_bytes());
                            state.extend_from_slice(&p.y.to_be_bytes());
                            Some(state.freeze())
                        }
                        None => None,
                    }
                };
                if let Some(state) = state {
                    broadcast(
                        &sessions,
                        &GameplayMessage {
                            session_id,
                            sequence: msg.sequence,
                            message_id: MessageId::EntityState,
                            payload: state,
                        },
                        None,
                    )
                    .await;
                }
            }
            MessageId::Chat => {
                let text = String::from_utf8_lossy(&msg.payload).to_string();
                if text.len() > 200 {
                    break;
                }
                let mut chat = bytes::BytesMut::new();
                chat.extend_from_slice(&session_id.to_be_bytes());
                chat.extend_from_slice(text.as_bytes());
                broadcast(
                    &sessions,
                    &GameplayMessage {
                        session_id,
                        sequence: msg.sequence,
                        message_id: MessageId::Chat,
                        payload: chat.freeze(),
                    },
                    None,
                )
                .await;
            }
            MessageId::Ping => {
                let mut pong = bytes::BytesMut::new();
                pong.extend_from_slice(&(MessageId::Pong as u16).to_be_bytes());
                pong.extend_from_slice(&msg.payload);
                let mut guard = sessions.lock().await;
                if let Some(s) = guard.get_mut(&session_id) {
                    let _ = s.send_binary(&pong.freeze()).await;
                }
            }
            _ => {}
        }
    }

    // Cleanup: remove the player and broadcast the leave.
    world
        .lock()
        .expect("world lock")
        .players
        .remove(&session_id);
    sessions.lock().await.remove(&session_id);
    broadcast(
        &sessions,
        &GameplayMessage {
            session_id,
            sequence: 0,
            message_id: MessageId::PlayerLeft,
            payload: Bytes::from(format!("Player {session_id} left")),
        },
        None,
    )
    .await;
    Ok(())
}

/// Builds one wire-ready gameplay frame with the message ID prefix.
fn frame(protocol: &GameplayProtocol, msg: &GameplayMessage) -> Option<Bytes> {
    let mut dst = bytes::BytesMut::new();
    let mut payload = bytes::BytesMut::with_capacity(2 + msg.payload.len());
    payload.extend_from_slice(&(msg.message_id as u16).to_be_bytes());
    payload.extend_from_slice(&msg.payload);
    let framed = GameplayMessage {
        session_id: msg.session_id,
        sequence: msg.sequence,
        message_id: msg.message_id,
        payload: payload.freeze(),
    };
    protocol.encode(&framed, &mut dst).ok()?;
    Some(dst.freeze())
}

/// Broadcasts a binary gameplay message to every connected session except skip.
async fn broadcast(sessions: &SharedSessions, msg: &GameplayMessage, skip: Option<u32>) {
    let protocol = GameplayProtocol::default();
    let Some(payload) = frame(&protocol, msg) else {
        return;
    };
    let mut guard = sessions.lock().await;
    for (sid, session) in guard.iter_mut() {
        if Some(*sid) == skip {
            continue;
        }
        session.send_binary(&payload).await.expect("send broadcast");
    }
}
