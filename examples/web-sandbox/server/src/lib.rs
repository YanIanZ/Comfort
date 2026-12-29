#![forbid(unsafe_code)]
//! Shared loopback server for the browser example and its socket tests.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::time::{timeout, Instant};

use bytes::{Buf, Bytes, BytesMut};
use comfort::adapters::http::{
    spawn_gateway_with_limits_and_origins, GatewayHandler, GatewayRequest, GatewayResponse,
    GatewaySecurityContext, RunningGateway, WsOpcode, WsSession,
};
use comfort::engine::integrity::{Action, ActionState, Context};
use comfort::prelude::*;
use comfort::security::firewall::AppFirewallFallback;
use comfort_core::{GatewayConfig, GatewayLimits, ShieldConfig};
use comfort_protocol::{GameplayMessage, GameplayProtocol, MessageId};
use http::StatusCode;

const WORLD_TILES: u32 = 32;
const MOVE_SPEED: f32 = 0.5;

/// Authoritative player state tracked by the server.
struct Player {
    x: f32,
    y: f32,
}

const HISTORY: usize = 256;
const IDLE: Duration = Duration::from_secs(30);
const WRITE_LIMIT: Duration = Duration::from_secs(5);

/// Only the event stream and the ID allocator are shared. A player's connection
/// owns both its socket and authoritative position for the lifetime of the session.
struct WorldState {
    next_id: AtomicU64,
    events: broadcast::Sender<Bytes>,
}

impl WorldState {
    fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            events: broadcast::Sender::new(HISTORY),
        }
    }

    fn publish(&self, wire: Bytes) {
        // With no remaining subscribers there is nobody to notify.
        let _ = self.events.send(wire);
    }
}

/// Demo only. WebSocket upgrades do not authenticate accounts. Server-assigned
/// session IDs identify connections only. Do not proxy this listener publicly.
///
/// Starts the browser sandbox on IPv4 loopback. Pass port zero for an ephemeral
/// test listener accepting browser origins from the development port (8080).
///
/// ```no_run
/// # async fn example() -> comfort::prelude::ComfortResult<()> {
/// let shutdown = comfort::prelude::ShutdownController::new();
/// let gateway = comfort_example_web_sandbox::spawn_sandbox(0, shutdown.clone()).await?;
/// assert!(gateway.public_addr.ip().is_loopback());
/// shutdown.trigger();
/// # Ok(())
/// # }
/// ```
pub async fn spawn_sandbox(
    port: u16,
    shutdown: ShutdownController,
) -> ComfortResult<RunningGateway> {
    let world = Arc::new(WorldState::new());
    let ws_handler = Arc::new(move |session| handle_ws(session, Arc::clone(&world)));

    // Static file handler: serves the built browser client from client/public.
    let client_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../client/public");
    let static_handler = Arc::new(StaticHandler { client_dir });

    // Keep development traffic on loopback.
    let gateway = GatewayConfig {
        public_bind: ([127, 0, 0, 1], port).into(),
        admin_bind: "127.0.0.1:0".parse().expect("valid bind"),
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
    let origin_port = if port == 0 { 8080 } else { port };
    spawn_gateway_with_limits_and_origins(
        ctx,
        static_handler,
        Some(ws_handler),
        GatewayLimits::default(),
        vec![
            format!("http://127.0.0.1:{origin_port}"),
            format!("http://localhost:{origin_port}"),
        ],
        shutdown,
    )
    .await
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

async fn handle_ws(mut session: WsSession, world: Arc<WorldState>) -> ComfortResult<()> {
    if session.path() != "/ws" {
        return Ok(());
    }
    let protocol = GameplayProtocol::default();
    let Some((WsOpcode::Binary, bytes)) = session.recv_frame(Duration::from_secs(10)).await? else {
        return Ok(());
    };
    let handshake = protocol.decode(&bytes)?;
    if handshake.message_id != MessageId::Handshake {
        return Ok(());
    }
    let (version, _) = GameplayProtocol::decode_handshake(&handshake.payload)?;
    if version != comfort_protocol::PROTOCOL_VERSION {
        return Ok(());
    }

    // Do not recycle a wire ID when the v1 counter runs out.
    let id = u32::try_from(world.next_id.fetch_add(1, Ordering::Relaxed))
        .map_err(|_| ComfortError::limit_exceeded("sandbox session IDs exhausted"))?;
    let ack = frame(
        id,
        0,
        MessageId::HandshakeAck,
        &[version, 0, 0, 0, 0, 0, 0, 0],
    )?;
    send(&mut session, &ack).await?;

    let updates = world.events.subscribe();
    world.publish(frame(
        id,
        0,
        MessageId::PlayerJoined,
        format!("Player {id} joined").as_bytes(),
    )?);
    let result = play(&mut session, &world, updates, id).await;
    // Notify peers even on a read/write error, validation failure or slow consumer.
    world.publish(frame(
        id,
        0,
        MessageId::PlayerLeft,
        format!("Player {id} left").as_bytes(),
    )?);
    result
}

async fn play(
    session: &mut WsSession,
    world: &WorldState,
    mut updates: broadcast::Receiver<Bytes>,
    id: u32,
) -> ComfortResult<()> {
    let protocol = GameplayProtocol::default();
    let center = WORLD_TILES as f32 / 2.0;
    let mut player = Player {
        x: center,
        y: center,
    };
    // Unit-vector controls are clamped per axis. Charge a full step even for
    // short moves so sending extra packets cannot accelerate axial movement.
    // No event consumer lives in the socket task. Retain only bounded counters.
    let mut guard = Integrity::with_history(
        IntegrityConfig {
            speed: 0.71,
            fixed_step: true,
            ..IntegrityConfig::default()
        },
        0,
    )?;
    let mut actions = ActionState::default();
    let owner = SessionId::new(u64::from(id)).expect("nonzero handshake ID");
    let entity = PlayerId::new(u64::from(id)).expect("nonzero handshake ID");
    let start = Instant::now();
    let mut deadline = start + IDLE;
    loop {
        // Broadcasting never waits for a socket. Receiving other players' events
        // must not extend this client's idle deadline.
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        let incoming = tokio::select! {
            result = session.recv_frame(remaining) => result?,
            update = next_update(&mut updates) => {
                let wire = update?;
                send(session, &wire).await?;
                continue;
            }
        };
        let Some((WsOpcode::Binary, bytes)) = incoming else {
            return Ok(());
        };
        let mut msg = protocol.decode(&bytes)?;
        deadline = Instant::now() + IDLE;
        if msg.session_id != id {
            return Err(ComfortError::forbidden("session mismatch"));
        }
        let mut admit = |action| {
            guard
                .inspect(
                    &mut actions,
                    owner,
                    Context {
                        intent: Intent {
                            session: owner,
                            player: entity,
                            sequence: u64::from(msg.sequence),
                        },
                        tick: TickNumber(start.elapsed().as_millis() as u64 / 50),
                        action,
                        position: (player.x, player.y),
                    },
                )
                .is_ok()
        };
        match msg.message_id {
            MessageId::PlayerInput => {
                if msg.payload.len() != 8 {
                    return Err(ComfortError::validation("expected two movement deltas"));
                }
                let (dx, dy) = (msg.payload.get_f32(), msg.payload.get_f32());
                if !dx.is_finite() || !dy.is_finite() {
                    return Err(ComfortError::validation("invalid movement"));
                }
                let dx = dx.clamp(-MOVE_SPEED, MOVE_SPEED);
                let dy = dy.clamp(-MOVE_SPEED, MOVE_SPEED);
                if !admit(Action::Move(dx, dy)) {
                    continue;
                }
                let max = WORLD_TILES as f32 - 1.0;
                player.x = (player.x + dx).clamp(1.0, max);
                player.y = (player.y + dy).clamp(1.0, max);
                let body = [
                    id.to_be_bytes(),
                    player.x.to_be_bytes(),
                    player.y.to_be_bytes(),
                ]
                .concat();
                world.publish(frame(id, msg.sequence, MessageId::EntityState, &body)?);
            }
            MessageId::Chat => {
                if !admit(Action::Chat) {
                    continue;
                }
                let text = String::from_utf8_lossy(&msg.payload);
                if text.len() > 200 {
                    return Err(ComfortError::limit_exceeded("chat exceeds 200 bytes"));
                }
                let mut chat = BytesMut::with_capacity(4 + text.len());
                chat.extend_from_slice(&id.to_be_bytes());
                chat.extend_from_slice(text.as_bytes());
                world.publish(frame(id, msg.sequence, MessageId::Chat, &chat)?);
            }
            MessageId::Ping => {
                let pong = frame(id, msg.sequence, MessageId::Pong, &msg.payload)?;
                send(session, &pong).await?;
            }
            _ => {}
        }
    }
}

async fn next_update(updates: &mut broadcast::Receiver<Bytes>) -> ComfortResult<Bytes> {
    updates
        .recv()
        .await
        .map_err(|_| ComfortError::overloaded("sandbox client fell behind"))
}

async fn send(session: &mut WsSession, wire: &[u8]) -> ComfortResult<()> {
    timeout(WRITE_LIMIT, session.send_binary(wire))
        .await
        .map_err(|_| ComfortError::transport("sandbox write timed out"))?
}

/// The gameplay encoder expects exactly one ID prefix inside the wire payload.
fn frame(id: u32, sequence: u32, message_id: MessageId, body: &[u8]) -> ComfortResult<Bytes> {
    let mut payload = BytesMut::with_capacity(2 + body.len());
    payload.extend_from_slice(&(message_id as u16).to_be_bytes());
    payload.extend_from_slice(body);
    let msg = GameplayMessage {
        session_id: id,
        sequence,
        message_id,
        payload: payload.freeze(),
    };
    let mut wire = BytesMut::new();
    GameplayProtocol::default().encode(&msg, &mut wire)?;
    Ok(wire.freeze())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn slow_subscriber_cannot_block_or_discard_a_current_peers_frames() {
        let world = WorldState::new();
        let mut slow = world.events.subscribe();
        let mut active = world.events.subscribe();
        for i in 0..=HISTORY {
            let update = Bytes::copy_from_slice(&i.to_be_bytes());
            world.publish(update.clone());
            assert_eq!(next_update(&mut active).await.unwrap(), update);
        }
        assert_eq!(
            next_update(&mut slow).await.unwrap_err().kind(),
            ErrorKind::Overloaded
        );
    }
}
