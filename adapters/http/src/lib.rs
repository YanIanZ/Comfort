#![forbid(unsafe_code)]
//! # `comfort-adapter-http`
//!
//! Hardened HTTPS/HTTP gateway and loopback-isolated management plane built on `hyper` 1.x and
//! `tokio-rustls` (**S1 + S2 + S3 + S5 + S6**):
//! - Bounded header count, header byte size, and streaming body byte cap (`413 Payload Too Large`)
//! - Strict TLS handshake, request read/write, and idle connection deadlines
//! - Bounded concurrency semaphore (`503 Service Unavailable`)
//! - Spoof-resistant client IP resolution via [`TrustedProxyPolicy`] + pre-auth [`ShieldEngine`] checks
//! - ACME HTTP-01 `/.well-known/acme-challenge/<token>` responder & optional HTTP->HTTPS redirector
//! - Opt-in `Strict-Transport-Security` (HSTS) and safe CORS headers
//! - RFC 6455 WebSocket handshake accept-key computation & bounded WebSocket frame codec
//! - Separate loopback-by-default Admin Server (`/healthz`, `/readyz`, `/metrics`, `/admin/tls/reload`,
//!   `/admin/shield/override`) protected by [`AuthGuardVault`] RBAC!

pub mod acme;

use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use bytes::{Buf, BufMut, Bytes, BytesMut};
use comfort_core::{ComfortError, ComfortResult, ErrorKind, GatewayConfig, GatewayLimits};
use comfort_net::{transport::accept_with_retry, ShutdownController};
use comfort_security::auth::{AuthGuardVault, Permission};
use comfort_security::firewall::AppFirewallFallback;
use comfort_security::metrics::{SecurityEvent, SentinelMetrics};
use comfort_security::proxy::{CorsPolicy, TrustedProxyPolicy, WebSocketOriginPolicy};
use comfort_security::shield::{OperatorShieldOverride, ShieldEngine};
use comfort_security::tls::{TlsCertManager, ALPN_ACME_TLS_1};
use http::{HeaderMap, Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as AutoConnBuilder;
use sha1::{Digest, Sha1};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio_rustls::TlsAcceptor;

pub use acme::{
    spawn_acme_renewal_worker, AcmeAccountKey, AcmeChallengeKind, AcmeClient, AcmeClientConfig,
    IssuedCertificate,
};

type BoxBody = Full<Bytes>;

const MAX_PUBLIC_H2_STREAMS: u32 = 32;
const MAX_ADMIN_H2_STREAMS: u32 = 4;
const MAX_TLS_HANDSHAKES: usize = 64;

fn http_builder(max_streams: u32, max_header_bytes: usize) -> AutoConnBuilder<TokioExecutor> {
    let mut builder = AutoConnBuilder::new(TokioExecutor::new());
    builder.http1().max_buf_size(max_header_bytes.max(8192));
    builder
        .http2()
        .max_concurrent_streams(max_streams)
        .max_header_list_size(u32::try_from(max_header_bytes).unwrap_or(u32::MAX));
    builder
}

async fn serve_until_shutdown<I, S>(
    builder: AutoConnBuilder<TokioExecutor>,
    io: I,
    service: S,
    mut shutdown: ShutdownController,
    lifetime: Duration,
    drain_timeout: Duration,
) where
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
    S: hyper::service::Service<
        Request<Incoming>,
        Response = Response<BoxBody>,
        Error = std::convert::Infallible,
    >,
    S::Future: Send + 'static,
{
    let connection = builder.serve_connection_with_upgrades(io, service);
    tokio::pin!(connection);
    tokio::select! {
        _ = &mut connection => {}
        () = tokio::time::sleep(lifetime) => {}
        () = shutdown.cancelled() => {
            connection.as_mut().graceful_shutdown();
            let _ = tokio::time::timeout(drain_timeout, connection).await;
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Sanitized inbound gateway HTTP request delivered to application handlers after all security guards pass.
#[derive(Clone)]
pub struct GatewayRequest {
    /// HTTP method.
    pub method: Method,
    /// Request URI path.
    pub path: String,
    /// Optional URI query string.
    pub query: Option<String>,
    /// Verified client IP (direct peer IP unless peer matched `TrustedProxyPolicy`).
    pub client_ip: IpAddr,
    /// Request headers (verified within `max_headers` and `max_header_bytes`).
    pub headers: HeaderMap,
    /// Bounded request body (`<= max_body_bytes`).
    pub body: Bytes,
}

/// Gateway HTTP response returned by an application handler.
#[derive(Clone)]
pub struct GatewayResponse {
    /// HTTP status code.
    pub status: StatusCode,
    /// Content-Type header value.
    pub content_type: &'static str,
    /// Response payload bytes.
    pub body: Bytes,
}

impl std::fmt::Debug for GatewayRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewayRequest")
            .field("header_count", &self.headers.len())
            .field("body_bytes", &self.body.len())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for GatewayResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewayResponse")
            .field("status", &self.status)
            .field("body_bytes", &self.body.len())
            .finish_non_exhaustive()
    }
}

impl GatewayResponse {
    /// Builds a JSON `200 OK` response.
    pub fn json_ok(body: impl Into<Bytes>) -> Self {
        Self {
            status: StatusCode::OK,
            content_type: "application/json; charset=utf-8",
            body: body.into(),
        }
    }

    /// Builds a plain-text response.
    pub fn text(status: StatusCode, body: impl Into<Bytes>) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8",
            body: body.into(),
        }
    }
}

/// Application handler trait for public HTTPS/HTTP gateway routes.
pub trait GatewayHandler: Send + Sync + 'static {
    /// Handles a validated, rate-limited [`GatewayRequest`].
    fn handle(
        &self,
        req: GatewayRequest,
    ) -> Pin<Box<dyn Future<Output = ComfortResult<GatewayResponse>> + Send + '_>>;
}

impl<F, Fut> GatewayHandler for F
where
    F: Fn(GatewayRequest) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ComfortResult<GatewayResponse>> + Send + 'static,
{
    fn handle(
        &self,
        req: GatewayRequest,
    ) -> Pin<Box<dyn Future<Output = ComfortResult<GatewayResponse>> + Send + '_>> {
        Box::pin((self)(req))
    }
}

/// Shared security dependencies wired into the public HTTPS gateway and loopback admin plane.
#[derive(Clone)]
pub struct GatewaySecurityContext {
    /// Gateway limits and bind configuration.
    pub config: GatewayConfig,
    /// Optional TLS certificate manager (`Some` for HTTPS, `None` for plain HTTP behind local trusted proxy).
    pub tls: Option<Arc<TlsCertManager>>,
    /// Anti-DDoS Shield rate limiter.
    pub shield: Arc<ShieldEngine>,
    /// Application-level temporary IP blocklist fallback.
    pub firewall_fallback: Arc<AppFirewallFallback>,
    /// Session & RBAC vault.
    pub auth_vault: Arc<AuthGuardVault>,
    /// Bounded Sentinel metrics collector.
    pub metrics: Arc<SentinelMetrics>,
}

impl std::fmt::Debug for GatewaySecurityContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewaySecurityContext")
            .field("public_bind", &self.config.public_bind)
            .field("admin_bind", &self.config.admin_bind)
            .field("tls_enabled", &self.tls.is_some())
            .finish()
    }
}

/// Running gateway handles reporting actual bound addresses.
#[derive(Clone, Copy, Debug)]
pub struct RunningGateway {
    /// Bound public HTTPS/HTTP address.
    pub public_addr: SocketAddr,
    /// Bound management/admin plane address.
    pub admin_addr: SocketAddr,
}

/// Upgraded RFC 6455 WebSocket session enforcing [`BoundedWsCodec`] frame limits and deadlines.
pub struct WsSession {
    io: TokioIo<hyper::upgrade::Upgraded>,
    codec: BoundedWsCodec,
    read_buf: BytesMut,
    write_buf: BytesMut,
    client_ip: IpAddr,
    path: String,
    io_timeout: Duration,
}

impl std::fmt::Debug for WsSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WsSession").finish_non_exhaustive()
    }
}

impl WsSession {
    /// Verified remote client IP address.
    pub const fn client_ip(&self) -> IpAddr {
        self.client_ip
    }

    /// Upgraded HTTP URI path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Receives the next application (`Text` or `Binary`) frame within `timeout`,
    /// automatically responding to `Ping` with `Pong` and returning `Ok(None)` on `Close` or EOF.
    /// If cancellation interrupts a control reply, subsequent writes fail closed.
    /// Drop the session on a transport error.
    pub async fn recv_frame(
        &mut self,
        timeout: Duration,
    ) -> ComfortResult<Option<(WsOpcode, Bytes)>> {
        tokio::time::timeout(timeout.min(self.io_timeout), async {
            loop {
                if let Some((opcode, payload)) = self.codec.decode_frame(&mut self.read_buf)? {
                    match opcode {
                        WsOpcode::Ping => {
                            self.send_raw(WsOpcode::Pong, &payload).await?;
                            continue;
                        }
                        WsOpcode::Pong => continue,
                        WsOpcode::Close => {
                            let _ = self.send_raw(WsOpcode::Close, &[]).await;
                            return Ok(None);
                        }
                        WsOpcode::Text | WsOpcode::Binary => return Ok(Some((opcode, payload))),
                    }
                }
                let mut tmp = [0u8; 4096];
                let remaining = self
                    .codec
                    .max_frame_bytes
                    .saturating_add(14)
                    .saturating_sub(self.read_buf.len());
                if remaining == 0 {
                    return Err(ComfortError::limit_exceeded(
                        "WebSocket receive budget exhausted",
                    ));
                }
                let limit = remaining.min(tmp.len());
                let read = self.io.read(&mut tmp[..limit]).await?;
                if read == 0 {
                    return Ok(None);
                }
                self.read_buf.extend_from_slice(&tmp[..read]);
            }
        })
        .await
        .map_err(|_| ComfortError::transport("WebSocket frame receive timed out"))?
    }

    /// Sends an unmasked server UTF-8 text frame.
    pub async fn send_text(&mut self, text: &str) -> ComfortResult<()> {
        self.send_raw(WsOpcode::Text, text.as_bytes()).await
    }

    /// Sends an unmasked server binary frame.
    pub async fn send_binary(&mut self, payload: &[u8]) -> ComfortResult<()> {
        self.send_raw(WsOpcode::Binary, payload).await
    }

    /// Sends a clean RFC 6455 `Close` control frame.
    pub async fn close(&mut self) -> ComfortResult<()> {
        self.send_raw(WsOpcode::Close, &[]).await
    }

    async fn send_raw(&mut self, opcode: WsOpcode, payload: &[u8]) -> ComfortResult<()> {
        // A select! branch can cancel recv_frame during an automatic Pong or
        // Close. Never append a new frame after a potentially partial write.
        if !self.write_buf.is_empty() {
            return Err(ComfortError::transport("incomplete WebSocket write"));
        }
        self.codec
            .encode_server_frame(opcode, payload, &mut self.write_buf)?;
        tokio::time::timeout(self.io_timeout, async {
            self.io.write_all(&self.write_buf).await?;
            self.io.flush().await
        })
        .await
        .map_err(|_| ComfortError::transport("WebSocket write deadline exceeded"))??;
        self.write_buf.clear();
        Ok(())
    }
}

/// Application handler trait for upgraded `wss://` / `ws://` connections.
pub trait GatewayWebSocketHandler: Send + Sync + 'static {
    /// Returns `true` if `path` accepts RFC 6455 WebSocket upgrades.
    fn accepts_path(&self, _path: &str) -> bool {
        true
    }

    /// Drives an upgraded, rate-limited, bounded [`WsSession`].
    fn handle_ws(
        &self,
        session: WsSession,
    ) -> Pin<Box<dyn Future<Output = ComfortResult<()>> + Send + '_>>;
}

impl<F, Fut> GatewayWebSocketHandler for F
where
    F: Fn(WsSession) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ComfortResult<()>> + Send + 'static,
{
    fn handle_ws(
        &self,
        session: WsSession,
    ) -> Pin<Box<dyn Future<Output = ComfortResult<()>> + Send + '_>> {
        Box::pin((self)(session))
    }
}

/// Spawns both the public HTTPS (or HTTP) gateway and the isolated management/admin plane.
pub async fn spawn_gateway(
    ctx: GatewaySecurityContext,
    handler: Arc<dyn GatewayHandler>,
    shutdown: ShutdownController,
) -> ComfortResult<RunningGateway> {
    spawn_gateway_with_ws(ctx, handler, None, shutdown).await
}

/// Spawns the public HTTPS/HTTP gateway (with optional `wss://` / `ws://` RFC 6455 WebSocket
/// upgrade support) and the isolated management/admin plane.
pub async fn spawn_gateway_with_ws(
    ctx: GatewaySecurityContext,
    handler: Arc<dyn GatewayHandler>,
    ws_handler: Option<Arc<dyn GatewayWebSocketHandler>>,
    shutdown: ShutdownController,
) -> ComfortResult<RunningGateway> {
    spawn_gateway_with_limits(ctx, handler, ws_handler, GatewayLimits::default(), shutdown).await
}

/// Spawns the gateway with explicit response and WebSocket admission limits.
pub async fn spawn_gateway_with_limits(
    ctx: GatewaySecurityContext,
    handler: Arc<dyn GatewayHandler>,
    ws_handler: Option<Arc<dyn GatewayWebSocketHandler>>,
    limits: GatewayLimits,
    shutdown: ShutdownController,
) -> ComfortResult<RunningGateway> {
    spawn_gateway_with_limits_and_origins(ctx, handler, ws_handler, limits, Vec::new(), shutdown)
        .await
}

/// Spawns the gateway with explicit resource limits and a browser WebSocket origin allowlist.
///
/// Use `DeploymentConfig::ws_allowed_origins` for TOML-configured deployments. An empty list
/// permits only Origin-less native clients; browser origins must match an explicit entry.
/// Origin validation is not authentication.
pub async fn spawn_gateway_with_limits_and_origins(
    ctx: GatewaySecurityContext,
    handler: Arc<dyn GatewayHandler>,
    ws_handler: Option<Arc<dyn GatewayWebSocketHandler>>,
    limits: GatewayLimits,
    ws_allowed_origins: Vec<String>,
    shutdown: ShutdownController,
) -> ComfortResult<RunningGateway> {
    spawn_configured(
        ctx,
        handler,
        ws_handler,
        limits,
        ws_allowed_origins,
        shutdown,
        None,
    )
    .await
}

/// Starts a TLS 1.3 gateway with mandatory client authentication for private services.
/// Every certificate under the supplied CA can reach the handler. Apply RBAC too.
/// The management socket remains separate. See [spawn_gateway_with_limits_and_origins].
pub async fn spawn_mtls_gateway(
    ctx: GatewaySecurityContext,
    handler: Arc<dyn GatewayHandler>,
    limits: GatewayLimits,
    shutdown: ShutdownController,
    client_ca_pem: &[u8],
) -> ComfortResult<RunningGateway> {
    spawn_configured(
        ctx,
        handler,
        None,
        limits,
        Vec::new(),
        shutdown,
        Some(client_ca_pem),
    )
    .await
}

async fn spawn_configured(
    ctx: GatewaySecurityContext,
    handler: Arc<dyn GatewayHandler>,
    ws_handler: Option<Arc<dyn GatewayWebSocketHandler>>,
    limits: GatewayLimits,
    ws_allowed_origins: Vec<String>,
    shutdown: ShutdownController,
    client_ca: Option<&[u8]>,
) -> ComfortResult<RunningGateway> {
    if ctx.tls.is_none()
        && (client_ca.is_some()
            || ctx.config.enable_hsts
            || ctx.config.tls_cert_path.is_some()
            || ctx.config.tls_key_path.is_some()
            || !ctx.config.public_bind.ip().is_loopback())
    {
        return Err(ComfortError::config(
            "TLS manager required for secure or non-loopback HTTP listener",
        ));
    }
    limits.validate()?;
    if !ctx.config.admin_bind.ip().is_loopback() && !ctx.config.allow_non_loopback_admin {
        return Err(ComfortError::config(
            "refusing to bind admin API to non-loopback interface without allow_non_loopback_admin",
        ));
    }
    let concurrency = ctx.config.max_concurrent_requests.max(1);
    if concurrency > Semaphore::MAX_PERMITS {
        return Err(ComfortError::config(
            "gateway.max_concurrent_requests exceeds semaphore capacity",
        ));
    }
    let proxy_policy = Arc::new(TrustedProxyPolicy::from_cidr_strings(
        &ctx.config.trusted_proxies,
    )?);
    let cors_policy = Arc::new(CorsPolicy::new(ctx.config.cors_allowed_origins.clone())?);
    let ws_origin_policy = Arc::new(WebSocketOriginPolicy::new(ws_allowed_origins)?);

    let tls_acceptor = match &ctx.tls {
        Some(mgr) => {
            let srv_cfg = match client_ca {
                Some(ca) => mgr.build_mtls_server_config(ca)?,
                None => mgr.build_server_config(ctx.config.allow_tls12)?,
            };
            let now_sec = i64::try_from(now_ms() / 1000).unwrap_or(0);
            ctx.metrics
                .set_tls_expiry_remaining_secs(mgr.earliest_expiry_remaining_secs(now_sec));
            Some(TlsAcceptor::from(srv_cfg))
        }
        None => None,
    };

    let public_listener = TcpListener::bind(ctx.config.public_bind).await?;
    let public_addr = public_listener.local_addr()?;

    let admin_listener = TcpListener::bind(ctx.config.admin_bind).await?;
    let admin_addr = admin_listener.local_addr()?;

    let pub_ctx = ctx.clone();
    let mut pub_shutdown = shutdown.clone();
    let pub_permits = Arc::new(Semaphore::new(concurrency));
    let request_permits = Arc::new(Semaphore::new(concurrency));
    let ws_permits = Arc::new(Semaphore::new(limits.max_websocket_connections));
    let handshake_permits = Arc::new(Semaphore::new(concurrency.min(MAX_TLS_HANDSHAKES)));
    let max_streams = u32::try_from(concurrency)
        .unwrap_or(u32::MAX)
        .min(MAX_PUBLIC_H2_STREAMS);

    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                () = pub_shutdown.cancelled() => {
                    pub_ctx.metrics.set_ready(false);
                    break;
                }
                (stream, peer_addr) = accept_with_retry(&public_listener) => {
                    let _ = stream.set_nodelay(true);
                    let now = now_ms();
                    if pub_ctx.firewall_fallback.is_blocked(peer_addr.ip(), now) {
                        drop(stream);
                        continue;
                    }
                    let Ok(permit) = Arc::clone(&pub_permits).try_acquire_owned() else {
                        pub_ctx.metrics.inc_http_rejected();
                        pub_ctx.metrics.record_error(ErrorKind::Overloaded);
                        drop(stream);
                        continue;
                    };

                    // Charge direct clients before TLS or HTTP parsing. Proxy
                    // traffic shares the handshake semaphore until hop validation.
                    if !proxy_policy.is_trusted(peer_addr.ip()) {
                        if let Err(err) = pub_ctx.shield.check_pre_auth(peer_addr.ip(), 1, now) {
                            pub_ctx.metrics.inc_http_rejected();
                            pub_ctx.metrics.record_error(err.kind());
                            continue;
                        }
                    }
                    let handshake_permit = if tls_acceptor.is_some() {
                        match Arc::clone(&handshake_permits).try_acquire_owned() {
                            Ok(permit) => Some(permit),
                            Err(_) => {
                                pub_ctx.metrics.inc_http_rejected();
                                pub_ctx.metrics.record_error(ErrorKind::Overloaded);
                                continue;
                            }
                        }
                    } else {
                        None
                    };
                    let mut conn_shutdown = pub_shutdown.clone();
                    let conn_ctx = pub_ctx.clone();
                    let conn_handler = Arc::clone(&handler);
                    let conn_ws = ws_handler.clone();
                    let conn_ws_permits = Arc::clone(&ws_permits);
                    let conn_proxy = Arc::clone(&proxy_policy);
                    let conn_cors = Arc::clone(&cors_policy);
                    let conn_ws_origins = Arc::clone(&ws_origin_policy);
                    let conn_tls = tls_acceptor.clone();
                    let conn_requests = Arc::clone(&request_permits);

                    tokio::spawn(async move {
                        let _permit = permit;
                        let hs_timeout = Duration::from_millis(conn_ctx.config.handshake_timeout_ms);
                        let lifetime = Duration::from_millis(conn_ctx.config.idle_timeout_ms);
                        let drain_timeout = Duration::from_millis(conn_ctx.config.request_timeout_ms);

                        let max_header_bytes = conn_ctx.config.max_header_bytes;
                        let svc = service_fn(move |req: Request<Incoming>| {
                            let requests = Arc::clone(&conn_requests);
                            let ws_sem = Arc::clone(&conn_ws_permits);
                            let ws_h = conn_ws.clone();
                            let c = conn_ctx.clone();
                            let h = Arc::clone(&conn_handler);
                            let p = Arc::clone(&conn_proxy);
                            let cors = Arc::clone(&conn_cors);
                            let ws_origins = Arc::clone(&conn_ws_origins);
                            async move {
                                Ok::<_, std::convert::Infallible>(
                                    process_public_request(
                                        req,
                                        peer_addr.ip(),
                                        c,
                                        h,
                                        ws_h,
                                        &ws_sem,
                                        p,
                                        cors,
                                        ws_origins,
                                        &requests,
                                        limits,
                                    )
                                    .await,
                                )
                            }
                        });

                        let builder = http_builder(max_streams, max_header_bytes);
                        if let Some(acceptor) = conn_tls {
                            let handshake = tokio::select! {
                                biased;
                                () = conn_shutdown.cancelled() => return,
                                result = tokio::time::timeout(hs_timeout, acceptor.accept(stream)) => result,
                            };
                            drop(handshake_permit);
                            if let Ok(Ok(mut tls_stream)) = handshake {
                                // RFC 8737 Section 4: `acme-tls/1` is strictly a validation handshake
                                // and MUST NOT be dispatched to application HTTP/WebSocket handlers.
                                if tls_stream.get_ref().1.alpn_protocol() == Some(ALPN_ACME_TLS_1) {
                                    let _ = tls_stream.shutdown().await;
                                    return;
                                }
                                serve_until_shutdown(builder, TokioIo::new(tls_stream), svc,
                                    conn_shutdown, lifetime, drain_timeout).await;
                            }
                        } else {
                            serve_until_shutdown(builder, TokioIo::new(stream), svc,
                                conn_shutdown, lifetime, drain_timeout).await;
                        }
                    });
                }
            }
        }
    });

    // Spawn Loopback Admin & Observability Plane:
    let adm_ctx = ctx;
    let mut adm_shutdown = shutdown;
    let adm_permits = Arc::new(Semaphore::new(64));

    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                () = adm_shutdown.cancelled() => break,
                (stream, _peer) = accept_with_retry(&admin_listener) => {
                    let Ok(permit) = Arc::clone(&adm_permits).try_acquire_owned() else {
                        drop(stream);
                        continue;
                    };
                    let c = adm_ctx.clone();
                    let conn_shutdown = adm_shutdown.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        let max_header_bytes = c.config.max_header_bytes;
                        let svc = service_fn(move |req: Request<Incoming>| {
                            let inner_c = c.clone();
                            async move {
                                Ok::<_, std::convert::Infallible>(
                                    process_admin_request(req, inner_c).await,
                                )
                            }
                        });
                        let builder = http_builder(MAX_ADMIN_H2_STREAMS, max_header_bytes);
                        serve_until_shutdown(builder, TokioIo::new(stream), svc,
                            conn_shutdown, Duration::from_secs(5), Duration::from_secs(5)).await;
                    });
                }
            }
        }
    });

    Ok(RunningGateway {
        public_addr,
        admin_addr,
    })
}

fn ingress_ip(policy: &TrustedProxyPolicy, peer: IpAddr, headers: &HeaderMap) -> Option<IpAddr> {
    if !policy.is_trusted(peer) {
        return policy.checked_client_ip(peer, None, None);
    }
    let read = |key| headers.get(key).map(|v| v.to_str()).transpose().ok();
    policy.checked_client_ip(peer, read("x-forwarded-for")?, read("forwarded")?)
}

#[allow(clippy::too_many_arguments)]
async fn process_public_request(
    mut req: Request<Incoming>,
    socket_peer_ip: IpAddr,
    ctx: GatewaySecurityContext,
    handler: Arc<dyn GatewayHandler>,
    ws_handler: Option<Arc<dyn GatewayWebSocketHandler>>,
    ws_permits: &Arc<Semaphore>,
    proxy_policy: Arc<TrustedProxyPolicy>,
    cors_policy: Arc<CorsPolicy>,
    ws_origin_policy: Arc<WebSocketOriginPolicy>,
    requests: &Semaphore,
    limits: GatewayLimits,
) -> Response<BoxBody> {
    ctx.metrics.inc_http_request();
    let Ok(_permit) = requests.try_acquire() else {
        ctx.metrics.inc_http_rejected();
        ctx.metrics.record_error(ErrorKind::Overloaded);
        return build_error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "gateway request capacity reached",
        );
    };
    let now = now_ms();

    // 1. Enforce header count & total header byte bounds immediately:
    if req.headers().len() > ctx.config.max_headers {
        ctx.metrics.inc_http_rejected();
        ctx.metrics.record_error(ErrorKind::LimitExceeded);
        return build_error_response(
            StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
            "too many headers",
        );
    }
    let header_bytes: usize = req
        .headers()
        .iter()
        .map(|(k, v)| k.as_str().len() + v.as_bytes().len() + 4)
        .sum();
    if header_bytes > ctx.config.max_header_bytes {
        ctx.metrics.inc_http_rejected();
        ctx.metrics.record_error(ErrorKind::LimitExceeded);
        return build_error_response(
            StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
            "header block exceeds max_header_bytes",
        );
    }

    // 2. Sanitize client IP through trusted reverse-proxy CIDR allowlist:
    for name in [
        "origin",
        "authorization",
        "upgrade",
        "sec-websocket-version",
        "sec-websocket-key",
        "forwarded",
        "x-forwarded-for",
    ] {
        if req.headers().get_all(name).iter().nth(1).is_some() {
            ctx.metrics.inc_http_rejected();
            ctx.metrics.record_error(ErrorKind::Validation);
            return build_error_response(StatusCode::BAD_REQUEST, "duplicate security header");
        }
    }
    let Some(client_ip) = ingress_ip(&proxy_policy, socket_peer_ip, req.headers()) else {
        ctx.metrics.inc_http_rejected();
        ctx.metrics.record_error(ErrorKind::Validation);
        return build_error_response(StatusCode::BAD_REQUEST, "invalid forwarding headers");
    };

    if ctx.firewall_fallback.is_blocked(client_ip, now) {
        ctx.metrics.inc_http_rejected();
        return build_error_response(StatusCode::FORBIDDEN, "temporarily blocked");
    }

    // 3. Shield rate-limit & hysteresis overload check:
    if let Err(err) = ctx.shield.check_pre_auth(client_ip, 1, now) {
        ctx.metrics.inc_http_rejected();
        ctx.metrics.record_error(err.kind());
        let status =
            StatusCode::from_u16(err.kind().http_status()).unwrap_or(StatusCode::TOO_MANY_REQUESTS);
        return build_error_response(status, err.message());
    }

    // 4. Built-in ACME HTTP-01 challenge responder (`GET /.well-known/acme-challenge/<token>`):
    let path = req.uri().path().to_owned();
    if req.method() == Method::GET {
        if let Some(token) = path.strip_prefix("/.well-known/acme-challenge/") {
            if let Some(tls_mgr) = &ctx.tls {
                if let Some(key_auth) = tls_mgr.acme_store().resolve_http01(token) {
                    return finalize_security_headers(
                        GatewayResponse::text(StatusCode::OK, Bytes::from(key_auth)),
                        &ctx,
                        None,
                    );
                }
            }
            return build_error_response(StatusCode::NOT_FOUND, "unknown ACME challenge");
        }
    }

    // 4.5. Optional RFC 6455 Secure WebSocket (`wss://` / `ws://`) Upgrade:
    let wants_ws_upgrade = req.method() == Method::GET
        && req
            .headers()
            .get(http::header::UPGRADE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    if wants_ws_upgrade {
        if let Err(err) = ctx.shield.check_endpoint(1, 2, now) {
            ctx.metrics.inc_http_rejected();
            ctx.metrics.record_error(err.kind());
            return build_error_response(StatusCode::TOO_MANY_REQUESTS, "upgrade budget exceeded");
        }
        let Some(ws_h) = ws_handler.filter(|h| h.accepts_path(&path)) else {
            return build_error_response(
                StatusCode::BAD_REQUEST,
                "WebSocket upgrade not enabled on this route",
            );
        };
        let ws_version_ok = req
            .headers()
            .get("sec-websocket-version")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim() == "13");
        let conn_upgrade_ok = req
            .headers()
            .get(http::header::CONNECTION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| {
                v.split(',')
                    .any(|tok| tok.trim().eq_ignore_ascii_case("upgrade"))
            });
        let ws_key = req
            .headers()
            .get("sec-websocket-key")
            .and_then(|v| v.to_str().ok())
            .and_then(|k| compute_websocket_accept_key(k).ok());
        if !ws_version_ok || !conn_upgrade_ok || ws_key.is_none() {
            ctx.metrics.inc_http_rejected();
            ctx.metrics.record_error(ErrorKind::Validation);
            return build_error_response(
                StatusCode::BAD_REQUEST,
                "invalid RFC 6455 WebSocket upgrade headers",
            );
        }
        if !allows_websocket_origin(req.headers(), &ws_origin_policy) {
            ctx.metrics.inc_http_rejected();
            ctx.metrics.record_error(ErrorKind::Validation);
            return build_error_response(
                StatusCode::FORBIDDEN,
                "WebSocket origin not allowed by gateway policy",
            );
        }
        let Ok(ws_permit) = Arc::clone(ws_permits).try_acquire_owned() else {
            ctx.metrics.inc_http_rejected();
            ctx.metrics.record_error(ErrorKind::Overloaded);
            return build_error_response(
                StatusCode::SERVICE_UNAVAILABLE,
                "WebSocket connection budget exhausted",
            );
        };
        let accept_key = ws_key.unwrap_or_default();
        let on_upgrade = hyper::upgrade::on(&mut req);
        let max_ws_bytes = ctx.config.max_ws_frame_bytes;
        let ws_idle = Duration::from_millis(ctx.config.idle_timeout_ms);
        let ws_metrics = Arc::clone(&ctx.metrics);
        tokio::spawn(async move {
            let _ws_permit = ws_permit;
            if let Ok(Ok(upgraded)) = tokio::time::timeout(ws_idle, on_upgrade).await {
                let session = WsSession {
                    io: TokioIo::new(upgraded),
                    codec: BoundedWsCodec::new_server(max_ws_bytes),
                    read_buf: BytesMut::with_capacity(4096),
                    write_buf: BytesMut::with_capacity(4096),
                    client_ip,
                    path,
                    io_timeout: ws_idle,
                };
                if let Err(err) = ws_h.handle_ws(session).await {
                    ws_metrics.record_error(err.kind());
                }
            }
        });
        return Response::builder()
            .status(StatusCode::SWITCHING_PROTOCOLS)
            .header(http::header::CONNECTION, "Upgrade")
            .header(http::header::UPGRADE, "websocket")
            .header("sec-websocket-accept", accept_key)
            .body(Full::new(Bytes::new()))
            .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
    }

    let origin_hdr = req
        .headers()
        .get(http::header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let allowed_cors = origin_hdr
        .as_deref()
        .and_then(|o| cors_policy.evaluate_origin(o))
        .map(str::to_owned);

    // 5. Read request body with strict byte limit + deadline (mitigates slow-POST & OOM bombs):
    let (parts, incoming_body) = req.into_parts();
    let req_timeout = Duration::from_millis(ctx.config.request_timeout_ms);
    let limited = Limited::new(incoming_body, ctx.config.max_body_bytes);
    let collected = match tokio::time::timeout(req_timeout, limited.collect()).await {
        Ok(Ok(c)) => c.to_bytes(),
        Ok(Err(_)) => {
            ctx.metrics.inc_http_rejected();
            ctx.metrics.record_error(ErrorKind::LimitExceeded);
            return build_error_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request body exceeds max_body_bytes",
            );
        }
        Err(_) => {
            ctx.metrics.inc_http_rejected();
            ctx.metrics.record_error(ErrorKind::Transport);
            return build_error_response(
                StatusCode::REQUEST_TIMEOUT,
                "request body read timed out",
            );
        }
    };

    let gw_req = GatewayRequest {
        method: parts.method,
        path,
        query: parts.uri.query().map(str::to_owned),
        client_ip,
        headers: parts.headers,
        body: collected,
    };

    match tokio::time::timeout(req_timeout, handler.handle(gw_req)).await {
        Ok(Ok(resp)) => {
            if resp.body.len() > limits.max_response_body_bytes {
                ctx.metrics.record_error(ErrorKind::LimitExceeded);
                return build_error_response(
                    StatusCode::BAD_GATEWAY,
                    "response body exceeds max_response_body_bytes",
                );
            }
            finalize_security_headers(resp, &ctx, allowed_cors.as_deref())
        }
        Ok(Err(err)) => {
            ctx.metrics.record_error(err.kind());
            let status = StatusCode::from_u16(err.kind().http_status())
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            build_error_response(status, err.message())
        }
        Err(_) => {
            ctx.metrics.record_error(ErrorKind::Overloaded);
            build_error_response(StatusCode::GATEWAY_TIMEOUT, "handler deadline exceeded")
        }
    }
}

async fn process_admin_request(
    req: Request<Incoming>,
    ctx: GatewaySecurityContext,
) -> Response<BoxBody> {
    let path = req.uri().path().to_owned();
    let method = req.method().clone();

    // Unauthenticated liveness & readiness probes (safe minimal boolean payload, zero internal leak):
    if method == Method::GET && path == "/healthz" {
        return finalize_plain(
            StatusCode::OK,
            "application/json",
            Bytes::from_static(b"{\"status\":\"ok\"}"),
        );
    }
    if method == Method::GET && path == "/readyz" {
        if ctx.metrics.is_ready() {
            return finalize_plain(
                StatusCode::OK,
                "application/json",
                Bytes::from_static(b"{\"ready\":true}"),
            );
        }
        return finalize_plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "application/json",
            Bytes::from_static(b"{\"ready\":false}"),
        );
    }

    // All other admin endpoints are DENY-BY-DEFAULT and require explicit RBAC bearer token!
    if req
        .headers()
        .get_all(http::header::AUTHORIZATION)
        .iter()
        .nth(1)
        .is_some()
    {
        ctx.metrics
            .record_security(SecurityEvent::AuthDenied, now_ms());
        ctx.metrics.record_error(ErrorKind::Unauthorized);
        return build_error_response(StatusCode::UNAUTHORIZED, "ambiguous authorization");
    }
    let Some(bearer) = req
        .headers()
        .get(http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
    else {
        ctx.metrics
            .record_security(SecurityEvent::AuthDenied, now_ms());
        ctx.metrics.record_error(ErrorKind::Unauthorized);
        return build_error_response(StatusCode::UNAUTHORIZED, "missing admin Bearer token");
    };
    let bearer = bearer.trim().to_owned();
    let now = now_ms();

    match (method, path.as_str()) {
        (Method::GET, "/metrics") => {
            if let Err(err) = ctx
                .auth_vault
                .authorize(&bearer, Permission::AdminMetricsRead, now)
            {
                ctx.metrics
                    .record_security(SecurityEvent::AuthDenied, now_ms());
                ctx.metrics.record_error(err.kind());
                let st =
                    StatusCode::from_u16(err.kind().http_status()).unwrap_or(StatusCode::FORBIDDEN);
                return build_error_response(st, err.message());
            }
            if let Some(tls_mgr) = &ctx.tls {
                let rem =
                    tls_mgr.earliest_expiry_remaining_secs(i64::try_from(now / 1000).unwrap_or(0));
                ctx.metrics.set_tls_expiry_remaining_secs(rem);
            }
            let body = ctx.metrics.render_prometheus_with_shield(&ctx.shield);
            finalize_plain(
                StatusCode::OK,
                "text/plain; version=0.0.4; charset=utf-8",
                Bytes::from(body),
            )
        }
        (Method::POST, "/admin/tls/reload") => {
            if let Err(err) = ctx
                .auth_vault
                .authorize(&bearer, Permission::AdminCertReload, now)
            {
                ctx.metrics
                    .record_security(SecurityEvent::AuthDenied, now_ms());
                ctx.metrics.record_error(err.kind());
                let st =
                    StatusCode::from_u16(err.kind().http_status()).unwrap_or(StatusCode::FORBIDDEN);
                return build_error_response(st, err.message());
            }
            let (Some(tls_mgr), Some(cert_p), Some(key_p)) = (
                &ctx.tls,
                &ctx.config.tls_cert_path,
                &ctx.config.tls_key_path,
            ) else {
                return build_error_response(
                    StatusCode::BAD_REQUEST,
                    "TLS file paths not configured",
                );
            };
            // The permit lives inside the blocking job even if the HTTP task is canceled.
            static RELOAD: Semaphore = Semaphore::const_new(1);
            let Ok(permit) = RELOAD.try_acquire() else {
                return build_error_response(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "certificate reload busy",
                );
            };
            let manager = Arc::clone(tls_mgr);
            let (cert, key) = (cert_p.clone(), key_p.clone());
            match tokio::task::spawn_blocking(move || {
                let _permit = permit;
                manager.reload_from_pem_files(&cert, &key)
            })
            .await
            {
                Ok(Ok(meta)) => {
                    ctx.metrics
                        .record_security(SecurityEvent::CertReload, now_ms());
                    finalize_plain(
                        StatusCode::OK,
                        "application/json",
                        Bytes::from(format!(
                            "{{\"reloaded\":true,\"generation\":{},\"not_after_unix\":{}}}",
                            meta.reload_generation, meta.not_after_unix
                        )),
                    )
                }
                Ok(Err(_)) => {
                    build_error_response(StatusCode::BAD_REQUEST, "certificate reload rejected")
                }
                Err(_) => build_error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "certificate worker unavailable",
                ),
            }
        }
        (Method::POST, "/admin/shield/override") => {
            if let Err(err) =
                ctx.auth_vault
                    .authorize(&bearer, Permission::AdminShieldOverride, now)
            {
                ctx.metrics
                    .record_security(SecurityEvent::AuthDenied, now_ms());
                ctx.metrics.record_error(err.kind());
                let st =
                    StatusCode::from_u16(err.kind().http_status()).unwrap_or(StatusCode::FORBIDDEN);
                return build_error_response(st, err.message());
            }
            let Ok(body) = tokio::time::timeout(
                Duration::from_millis(ctx.config.request_timeout_ms),
                Limited::new(req.into_body(), 1024).collect(),
            )
            .await
            else {
                return build_error_response(
                    StatusCode::REQUEST_TIMEOUT,
                    "override deadline exceeded",
                );
            };
            let Ok(collected) = body else {
                return build_error_response(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "override body too large",
                );
            };
            let mode_str = String::from_utf8_lossy(&collected.to_bytes())
                .trim()
                .to_owned();
            let policy = match mode_str.as_str() {
                "auto" => OperatorShieldOverride::Auto,
                "force_normal" => OperatorShieldOverride::ForceNormal,
                "force_shed" => OperatorShieldOverride::ForceShedPreAuth,
                _ => {
                    return build_error_response(
                        StatusCode::BAD_REQUEST,
                        "expected 'auto', 'force_normal', or 'force_shed'",
                    )
                }
            };
            let applied = now_ms();
            if ctx
                .auth_vault
                .authorize(&bearer, Permission::AdminShieldOverride, applied)
                .is_err()
            {
                ctx.metrics
                    .record_security(SecurityEvent::AuthDenied, applied);
                ctx.metrics.record_error(ErrorKind::Unauthorized);
                return build_error_response(
                    StatusCode::UNAUTHORIZED,
                    "override permission expired",
                );
            }
            ctx.shield.set_operator_override(policy, 0);
            ctx.metrics.record_security(
                match policy {
                    OperatorShieldOverride::Auto => SecurityEvent::OverrideAuto,
                    OperatorShieldOverride::ForceNormal => SecurityEvent::OverrideNormal,
                    OperatorShieldOverride::ForceShedPreAuth => SecurityEvent::OverrideShed,
                },
                applied,
            );
            finalize_plain(
                StatusCode::OK,
                "application/json",
                Bytes::from(format!("{{\"override\":\"{mode_str}\"}}")),
            )
        }
        _ => build_error_response(StatusCode::NOT_FOUND, "unknown admin endpoint"),
    }
}

// Distinguish an absent Origin (native client) from malformed or duplicate headers.
fn allows_websocket_origin(headers: &HeaderMap, policy: &WebSocketOriginPolicy) -> bool {
    let all_origins = headers.get_all(http::header::ORIGIN);
    let mut origins = all_origins.iter();
    match (origins.next(), origins.next()) {
        (None, _) => policy.allows(None),
        (Some(value), None) => value
            .to_str()
            .is_ok_and(|origin| policy.allows(Some(origin))),
        (Some(_), Some(_)) => false,
    }
}

fn finalize_security_headers(
    resp: GatewayResponse,
    ctx: &GatewaySecurityContext,
    cors_origin: Option<&str>,
) -> Response<BoxBody> {
    let mut builder = Response::builder()
        .status(resp.status)
        .header(http::header::CONTENT_TYPE, resp.content_type)
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "DENY")
        .header("cache-control", "no-store")
        .header("referrer-policy", "no-referrer")
        .header(
            "content-security-policy",
            concat!(
                "default-src 'none'; script-src 'self'; style-src 'self'; ",
                "object-src 'none'; form-action 'none'; ",
                "connect-src 'self'; frame-ancestors 'none'; base-uri 'none';"
            ),
        );

    if ctx.tls.is_some() && ctx.config.enable_hsts {
        builder = builder.header(
            "strict-transport-security",
            "max-age=31536000; includeSubDomains",
        );
    }
    if let Some(origin) = cors_origin {
        builder = builder
            .header(http::header::ACCESS_CONTROL_ALLOW_ORIGIN, origin)
            .header(http::header::VARY, "Origin");
    }
    builder
        .body(Full::new(resp.body))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

fn finalize_plain(
    status: StatusCode,
    content_type: &'static str,
    body: Bytes,
) -> Response<BoxBody> {
    Response::builder()
        .status(status)
        .header(http::header::CONTENT_TYPE, content_type)
        .header("x-content-type-options", "nosniff")
        .body(Full::new(body))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

fn build_error_response(status: StatusCode, msg: &str) -> Response<BoxBody> {
    let body = serde_json::json!({
        "error": status.canonical_reason().unwrap_or("error"),
        "status": status.as_u16(),
        "detail": msg,
    });
    finalize_plain(
        status,
        "application/json; charset=utf-8",
        Bytes::from(body.to_string()),
    )
}

/// Computes RFC 6455 `Sec-WebSocket-Accept` response header from a client `Sec-WebSocket-Key`.
pub fn compute_websocket_accept_key(sec_websocket_key: &str) -> ComfortResult<String> {
    let trimmed = sec_websocket_key.trim();
    if trimmed.len() != 24
        || !matches!(base64::engine::general_purpose::STANDARD.decode(trimmed), Ok(bytes) if bytes.len() == 16)
    {
        return Err(ComfortError::validation("invalid Sec-WebSocket-Key length"));
    }
    let mut sha = Sha1::new();
    sha.update(trimmed.as_bytes());
    sha.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    Ok(base64::engine::general_purpose::STANDARD.encode(sha.finalize()))
}

/// RFC 6455 WebSocket frame opcode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WsOpcode {
    /// UTF-8 text frame (`0x1`).
    Text,
    /// Binary payload frame (`0x2`).
    Binary,
    /// Connection close control frame (`0x8`).
    Close,
    /// Ping control frame (`0x9`).
    Ping,
    /// Pong control frame (`0xA`).
    Pong,
}

/// Bounded RFC 6455 WebSocket frame encoder/decoder enforcing max frame size and client masking rules.
#[derive(Clone, Copy, Debug)]
pub struct BoundedWsCodec {
    max_frame_bytes: usize,
    require_client_mask: bool,
}

impl BoundedWsCodec {
    /// Creates a WebSocket frame guard (`require_client_mask = true` for server receivers per RFC 6455).
    pub const fn new_server(max_frame_bytes: usize) -> Self {
        Self {
            max_frame_bytes,
            require_client_mask: true,
        }
    }

    /// Decodes a single unfragmented WebSocket frame, rejecting oversized headers BEFORE reading body bytes.
    pub fn decode_frame(&self, src: &mut BytesMut) -> ComfortResult<Option<(WsOpcode, Bytes)>> {
        if src.len() < 2 {
            return Ok(None);
        }
        let b0 = src[0];
        let b1 = src[1];
        if (b0 & 0x70) != 0 {
            return Err(ComfortError::validation("WebSocket RSV bits must be 0"));
        }
        if (b0 & 0x80) == 0 {
            return Err(ComfortError::limit_exceeded(
                "fragmented unbounded WebSocket streams are disallowed",
            ));
        }
        let opcode = match b0 & 0x0F {
            0x1 => WsOpcode::Text,
            0x2 => WsOpcode::Binary,
            0x8 => WsOpcode::Close,
            0x9 => WsOpcode::Ping,
            0xA => WsOpcode::Pong,
            _ => return Err(ComfortError::validation("unsupported WebSocket opcode")),
        };
        let is_control = matches!(opcode, WsOpcode::Close | WsOpcode::Ping | WsOpcode::Pong);
        let masked = (b1 & 0x80) != 0;
        if self.require_client_mask && !masked {
            return Err(ComfortError::validation(
                "client-to-server WebSocket frames must be masked per RFC 6455",
            ));
        }

        let len_code = (b1 & 0x7F) as usize;
        if is_control && len_code > 125 {
            return Err(ComfortError::validation(
                "WebSocket control frame exceeds 125 bytes",
            ));
        }

        let (payload_len, mut hdr_len) = match len_code {
            0..=125 => (len_code, 2usize),
            126 => {
                if src.len() < 4 {
                    return Ok(None);
                }
                (u16::from_be_bytes([src[2], src[3]]) as usize, 4usize)
            }
            127 => {
                if src.len() < 10 {
                    return Ok(None);
                }
                let raw = u64::from_be_bytes([
                    src[2], src[3], src[4], src[5], src[6], src[7], src[8], src[9],
                ]);
                if raw > i64::MAX as u64 {
                    return Err(ComfortError::validation("invalid WebSocket length"));
                }
                let len = usize::try_from(raw)
                    .map_err(|_| ComfortError::limit_exceeded("WebSocket frame too large"))?;
                (len, 10usize)
            }
            _ => unreachable!(),
        };

        if (len_code == 126 && payload_len < 126) || (len_code == 127 && payload_len <= 65535) {
            return Err(ComfortError::validation("noncanonical WebSocket length"));
        }
        if payload_len > self.max_frame_bytes {
            return Err(ComfortError::limit_exceeded(format!(
                "WebSocket frame {} exceeds max_ws_frame_bytes {}",
                payload_len, self.max_frame_bytes
            )));
        }

        if masked {
            hdr_len += 4;
        }
        if src
            .len()
            .checked_sub(hdr_len)
            .is_none_or(|available| available < payload_len)
        {
            return Ok(None);
        }

        src.advance(hdr_len - if masked { 4 } else { 0 });
        let mask_key = if masked {
            let k = [src[0], src[1], src[2], src[3]];
            src.advance(4);
            Some(k)
        } else {
            None
        };

        let mut payload = src.split_to(payload_len);
        if let Some(mask) = mask_key {
            for (i, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[i & 3];
            }
        }
        Self::validate_payload(opcode, &payload)?;
        Ok(Some((opcode, payload.freeze())))
    }

    fn validate_payload(opcode: WsOpcode, payload: &[u8]) -> ComfortResult<()> {
        if matches!(opcode, WsOpcode::Close | WsOpcode::Ping | WsOpcode::Pong)
            && payload.len() > 125
        {
            return Err(ComfortError::validation(
                "oversized WebSocket control frame",
            ));
        }
        let text = match opcode {
            WsOpcode::Text => payload,
            WsOpcode::Close if !payload.is_empty() => {
                let [hi, lo, reason @ ..] = payload else {
                    return Err(ComfortError::validation("missing WebSocket close code"));
                };
                if !matches!(u16::from_be_bytes([*hi, *lo]), 1000..=1003 | 1007..=1014 | 3000..=4999)
                {
                    return Err(ComfortError::validation("invalid WebSocket close code"));
                }
                reason
            }
            _ => return Ok(()),
        };
        std::str::from_utf8(text)
            .map_err(|_| ComfortError::validation("invalid WebSocket UTF-8"))?;
        Ok(())
    }

    /// Encodes a server-to-client (unmasked) WebSocket frame.
    pub fn encode_server_frame(
        &self,
        opcode: WsOpcode,
        payload: &[u8],
        dst: &mut BytesMut,
    ) -> ComfortResult<()> {
        if payload.len() > self.max_frame_bytes {
            return Err(ComfortError::limit_exceeded(
                "outbound WS frame exceeds limit",
            ));
        }
        Self::validate_payload(opcode, payload)?;
        let op_byte = match opcode {
            WsOpcode::Text => 0x81,
            WsOpcode::Binary => 0x82,
            WsOpcode::Close => 0x88,
            WsOpcode::Ping => 0x89,
            WsOpcode::Pong => 0x8A,
        };
        dst.put_u8(op_byte);
        if payload.len() <= 125 {
            dst.put_u8(u8::try_from(payload.len()).unwrap_or(0));
        } else if let Ok(len16) = u16::try_from(payload.len()) {
            dst.put_u8(126);
            dst.put_u16(len16);
        } else {
            dst.put_u8(127);
            dst.put_u64(payload.len() as u64);
        }
        dst.extend_from_slice(payload);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn trusted_ingress_rejects_invalid_identity_before_shield() {
        use http::HeaderValue;
        let policy = TrustedProxyPolicy::from_cidr_strings(&["10.0.0.0/8".into()]).unwrap();
        let peer = IpAddr::from([10, 0, 0, 1]);
        let direct = IpAddr::from([192, 0, 2, 4]);
        let mut headers = HeaderMap::new();
        assert_eq!(ingress_ip(&policy, peer, &headers), Some(peer));
        for raw in [
            b"for=bad".as_slice(),
            b"for=192.0.2.4;for=10.0.0.2",
            br#"host="a;for=192.0.2.4;b=c""#,
            &[0xff],
        ] {
            headers.insert("forwarded", HeaderValue::from_bytes(raw).unwrap());
            assert_eq!(ingress_ip(&policy, peer, &headers), None);
            assert_eq!(ingress_ip(&policy, direct, &headers), Some(direct));
        }
        headers.insert(
            "forwarded",
            HeaderValue::from_static("for=192.0.2.4;proto=https"),
        );
        assert_eq!(ingress_ip(&policy, peer, &headers), Some(direct));
        headers.insert("x-forwarded-for", HeaderValue::from_static("192.0.2.4"));
        assert_eq!(ingress_ip(&policy, peer, &headers), None);
    }

    use comfort_core::{AccountId, ShieldConfig};
    #[test]
    fn reject_invalid_upgrade_and_noncanonical_control_frames() {
        assert!(compute_websocket_accept_key(&"!".repeat(24)).is_err());
        assert!(compute_websocket_accept_key(&"A".repeat(24)).is_err());
        let codec = BoundedWsCodec::new_server(usize::MAX);
        for packet in [
            &[0x82, 254, 0, 7][..],
            &[0x82, 255, 255, 255, 255, 255, 255, 255, 255, 255],
            &[0x88, 129, 0, 0, 0, 0, 0],
            &[0x88, 130, 0, 0, 0, 0, 3, 237],
            &[0x88, 131, 0, 0, 0, 0, 3, 232, 255],
        ] {
            assert!(codec.decode_frame(&mut BytesMut::from(packet)).is_err());
        }
        let mut dst = BytesMut::new();
        assert!(codec
            .encode_server_frame(WsOpcode::Ping, &[0; 126], &mut dst)
            .is_err());
        assert!(dst.is_empty());
    }

    #[test]
    fn ws_origin_policy_blocks_unlisted_and_accepts_native_or_listed() {
        // Empty allowlist: native (no Origin) passes, browsers rejected.
        let default = WebSocketOriginPolicy::new(Vec::new()).unwrap();
        assert!(default.allows(None));
        assert!(!default.allows(Some("https://evil.example")));

        // Explicit allowlist: exact browser origin passes, others fail.
        let listed =
            WebSocketOriginPolicy::new(vec!["https://sandbox.comfort.dev".to_string()]).unwrap();
        assert!(listed.allows(Some("https://sandbox.comfort.dev")));
        assert!(listed.allows(None));
        assert!(!listed.allows(Some("https://evil.example")));
    }

    use comfort_security::auth::Role;
    use comfort_security::tls::{
        build_secure_client_config, generate_self_signed_pem, AcmeChallengeStore, ALPN_ACME_TLS_1,
    };
    use hyper_util::client::legacy::Client;
    use tokio::net::TcpStream;
    use tokio_rustls::TlsConnector;

    use super::*;

    #[test]
    fn websocket_origin_headers_fail_closed() {
        use http::HeaderValue;

        let policy = WebSocketOriginPolicy::new(vec!["https://game.example".to_owned()]).unwrap();
        let mut headers = HeaderMap::new();
        assert!(allows_websocket_origin(&headers, &policy));
        let allowed = HeaderValue::from_static("https://game.example");
        let denied = HeaderValue::from_static("https://other.example");
        headers.insert(http::header::ORIGIN, allowed);
        assert!(allows_websocket_origin(&headers, &policy));
        headers.append(http::header::ORIGIN, denied.clone());
        assert!(!allows_websocket_origin(&headers, &policy));
        let malformed = HeaderValue::from_bytes(&[0xff]).unwrap();
        headers.insert(http::header::ORIGIN, malformed);
        assert!(!allows_websocket_origin(&headers, &policy));
        headers.insert(http::header::ORIGIN, HeaderValue::from_static("null"));
        assert!(!allows_websocket_origin(&headers, &policy));
        headers.insert(http::header::ORIGIN, denied);
        assert!(!allows_websocket_origin(&headers, &policy));
    }

    #[test]
    fn websocket_accept_key_and_bounded_masked_codec_enforce_rfc6455() {
        let accept = compute_websocket_accept_key("dGhlIHNhbXBsZSBub25jZQ==").expect("rfc vector");
        assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");

        let codec = BoundedWsCodec::new_server(64);
        // Unmasked client frame must fail:
        let mut unmasked = BytesMut::from(&[0x81, 0x02, b'h', b'i'][..]);
        assert!(codec.decode_frame(&mut unmasked).is_err());

        // Oversized header (>64 bytes) rejected immediately:
        let mut huge = BytesMut::from(&[0x82, 0x80 | 126, 0x04, 0x00][..]);
        assert!(codec.decode_frame(&mut huge).is_err());

        // Valid masked client text frame "ok" with mask [1,2,3,4]:
        let mut valid = BytesMut::from(&[0x81, 0x82, 1, 2, 3, 4, b'o' ^ 1, b'k' ^ 2][..]);
        let (op, body) = codec
            .decode_frame(&mut valid)
            .expect("decode")
            .expect("some");
        assert_eq!(op, WsOpcode::Text);
        assert_eq!(&body[..], b"ok");
    }

    #[tokio::test]
    async fn tls12_requires_explicit_opt_in() {
        use rustls::pki_types::{pem::PemObject, CertificateDer, ServerName};

        let (cert, key) = generate_self_signed_pem(&["localhost"]).expect("fixture");
        let manager = TlsCertManager::from_pem_bytes(
            cert.as_bytes(),
            key.as_bytes(),
            Arc::new(AcmeChallengeStore::new()),
        )
        .expect("TLS fixture");
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_slice(cert.as_bytes()).expect("DER"))
            .expect("fixture trust");
        let tls12_config = manager
            .build_server_config(true)
            .expect("configured provider");
        let client = Arc::new(
            rustls::ClientConfig::builder_with_provider(Arc::clone(tls12_config.crypto_provider()))
                .with_protocol_versions(&[&rustls::version::TLS12])
                .expect("TLS 1.2 client support")
                .with_root_certificates(roots)
                .with_no_client_auth(),
        );
        assert!(!GatewayConfig::default().allow_tls12);

        for enabled in [false, true] {
            let (client_io, server_io) = tokio::io::duplex(4096);
            let connector = TlsConnector::from(Arc::clone(&client));
            let acceptor =
                TlsAcceptor::from(manager.build_server_config(enabled).expect("server config"));
            let name = ServerName::try_from("localhost").expect("name");
            let (client_result, server_result) =
                tokio::time::timeout(Duration::from_secs(2), async {
                    tokio::join!(
                        connector.connect(name, client_io),
                        acceptor.accept(server_io)
                    )
                })
                .await
                .expect("TLS handshake deadline");
            assert_eq!(client_result.is_ok(), enabled);
            assert_eq!(server_result.is_ok(), enabled);
            if let Ok(stream) = client_result {
                assert_eq!(
                    stream.get_ref().1.protocol_version(),
                    Some(rustls::ProtocolVersion::TLSv1_2)
                );
            }
        }
    }

    #[tokio::test]
    async fn https_http2_sheds_requests_across_connections_and_recovers() {
        let (cert, key) = generate_self_signed_pem(&["localhost"]).expect("fixture");
        let tls = TlsCertManager::from_pem_bytes(
            cert.as_bytes(),
            key.as_bytes(),
            Arc::new(AcmeChallengeStore::new()),
        )
        .expect("TLS manager");
        let (old_cert, old_key) = generate_self_signed_pem(&["other.test"]).expect("named fixture");
        let (rotated_cert, rotated_key) =
            generate_self_signed_pem(&["other.test"]).expect("replacement");
        assert!(tls
            .set_domain_certificate("other.test", cert.as_bytes(), key.as_bytes())
            .is_err());
        let original = tls
            .set_domain_certificate("OTHER.TEST", old_cert.as_bytes(), old_key.as_bytes())
            .expect("register named certificate");
        let replacement = tls
            .set_domain_certificate(
                "other.test",
                rotated_cert.as_bytes(),
                rotated_key.as_bytes(),
            )
            .expect("replace named certificate");
        assert_eq!(
            replacement.reload_generation,
            original.reload_generation + 1
        );

        let cfg = GatewayConfig {
            public_bind: "127.0.0.1:0".parse().expect("address"),
            admin_bind: "127.0.0.1:0".parse().expect("address"),
            max_concurrent_requests: 2,
            ..GatewayConfig::default()
        };
        let shutdown = ShutdownController::new();
        let entered = Arc::new(Semaphore::new(0));
        let release = Arc::new(Semaphore::new(0));
        let metrics = Arc::new(SentinelMetrics::new());
        metrics.set_ready(true);
        let listener = spawn_gateway(
            GatewaySecurityContext {
                config: cfg,
                tls: Some(tls),
                shield: Arc::new(ShieldEngine::new(ShieldConfig::default(), now_ms())),
                firewall_fallback: Arc::new(AppFirewallFallback::new(64)),
                auth_vault: Arc::new(AuthGuardVault::new(64)),
                metrics: Arc::clone(&metrics),
            },
            Arc::new({
                let entered = Arc::clone(&entered);
                let release = Arc::clone(&release);
                move |request: GatewayRequest| {
                    let entered = Arc::clone(&entered);
                    let release = Arc::clone(&release);
                    async move {
                        if request.path == "/hold" {
                            entered.add_permits(1);
                            release.acquire().await.expect("test gate").forget();
                        }
                        Ok(GatewayResponse::text(StatusCode::OK, "done"))
                    }
                }
            }),
            shutdown.clone(),
        )
        .await
        .expect("gateway");
        let trusted = format!("{cert}{rotated_cert}");
        let config = build_secure_client_config(Some(trusted.as_bytes())).expect("client trust");
        let connector = TlsConnector::from(config);
        let connect = |name: &'static str| {
            let connector = connector.clone();
            async move {
                let tcp = TcpStream::connect(listener.public_addr)
                    .await
                    .expect("TCP connection");
                let domain = rustls::pki_types::ServerName::try_from(name).expect("valid SNI");
                let stream = connector
                    .connect(domain, tcp)
                    .await
                    .expect("TLS connection");
                assert_eq!(stream.get_ref().1.alpn_protocol(), Some(b"h2".as_slice()));
                let (sender, conn) = hyper::client::conn::http2::handshake(
                    TokioExecutor::new(),
                    TokioIo::new(stream),
                )
                .await
                .expect("HTTP/2 handshake");
                tokio::spawn(conn);
                sender
            }
        };
        let make_request = |path| {
            Request::builder()
                .uri(format!("https://localhost{path}"))
                .body(Full::new(Bytes::new()))
                .expect("request")
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            let mut first = connect("localhost").await;
            let mut second = connect("other.test").await;
            let mut parallel = first.clone();
            let pending =
                tokio::spawn(async move { first.send_request(make_request("/hold")).await });
            let pending_parallel =
                tokio::spawn(async move { parallel.send_request(make_request("/hold")).await });
            entered
                .acquire_many(2)
                .await
                .expect("both handlers entered")
                .forget();

            let denied = second
                .send_request(make_request("/fast"))
                .await
                .expect("overload response");
            assert_eq!(denied.status(), StatusCode::SERVICE_UNAVAILABLE);
            release.add_permits(2);
            assert_eq!(
                pending.await.expect("task").expect("response").status(),
                StatusCode::OK
            );
            assert_eq!(
                pending_parallel
                    .await
                    .expect("task")
                    .expect("response")
                    .status(),
                StatusCode::OK
            );
            let recovered = second
                .send_request(make_request("/fast"))
                .await
                .expect("recovered response");
            assert_eq!(recovered.status(), StatusCode::OK);

            let draining =
                tokio::spawn(async move { second.send_request(make_request("/hold")).await });
            entered
                .acquire()
                .await
                .expect("request entering drain")
                .forget();
            shutdown.trigger();
            while metrics.is_ready() {
                tokio::task::yield_now().await;
            }
            release.add_permits(1);
            assert_eq!(
                draining
                    .await
                    .expect("drained task")
                    .expect("drained response")
                    .status(),
                StatusCode::OK
            );
        })
        .await
        .expect("HTTP/2 test deadline");
        shutdown.trigger();
    }

    #[tokio::test]
    async fn https_gateway_enforces_tls_body_bounds_acme_and_admin_rbac() {
        let (cert_pem, key_pem) = generate_self_signed_pem(&["localhost"]).expect("cert");
        let acme = Arc::new(AcmeChallengeStore::new());
        acme.register_http01("tok-123", "tok-123.thumbprint", 120)
            .expect("acme reg");
        acme.register_tls_alpn01("localhost", "test.thumbprint", 120)
            .expect("ACME TLS challenge");
        let tls_mgr = TlsCertManager::from_pem_bytes(cert_pem.as_bytes(), key_pem.as_bytes(), acme)
            .expect("tls mgr");

        let cfg = GatewayConfig {
            public_bind: "127.0.0.1:0".parse().expect("addr"),
            admin_bind: "127.0.0.1:0".parse().expect("addr"),
            max_body_bytes: 64,
            enable_hsts: true,
            ..Default::default()
        };

        let shield = Arc::new(ShieldEngine::new(ShieldConfig::default(), now_ms()));
        let fw = Arc::new(AppFirewallFallback::new(64));
        let vault = Arc::new(AuthGuardVault::new(64));
        let metrics = Arc::new(SentinelMetrics::new());
        metrics.set_ready(true);

        let ctx = GatewaySecurityContext {
            config: cfg,
            tls: Some(tls_mgr),
            shield,
            firewall_fallback: fw,
            auth_vault: Arc::clone(&vault),
            metrics,
        };

        let shutdown = ShutdownController::new();
        let running = spawn_gateway(
            ctx,
            Arc::new(|req: GatewayRequest| async move {
                Ok(GatewayResponse::json_ok(format!(
                    "{{\"path\":\"{}\",\"len\":{}}}",
                    req.path,
                    req.body.len()
                )))
            }),
            shutdown.clone(),
        )
        .await
        .expect("spawn gateway");

        // Connect real TLS 1.3 client verifying hostname "localhost" against cert_pem!
        let client_tls = build_secure_client_config(Some(cert_pem.as_bytes())).expect("client tls");
        let mut client_tls = client_tls.as_ref().clone();
        client_tls.alpn_protocols = vec![b"http/1.1".to_vec(), ALPN_ACME_TLS_1.to_vec()];
        let connector = TlsConnector::from(Arc::new(client_tls));
        let tcp = TcpStream::connect(running.public_addr).await.expect("tcp");
        let sni = rustls::pki_types::ServerName::try_from("localhost").expect("sni");
        let tls_stream = connector
            .connect(sni, tcp)
            .await
            .expect("regular TLS certificate");
        assert_eq!(
            tls_stream.get_ref().1.protocol_version(),
            Some(rustls::ProtocolVersion::TLSv1_3)
        );
        assert_eq!(
            tls_stream.get_ref().1.alpn_protocol(),
            Some(b"http/1.1".as_slice())
        );
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls_stream))
            .await
            .expect("http1 handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });

        // 1. Verify ACME HTTP-01 challenge + HSTS header over real TLS:
        let acme_req = Request::builder()
            .method(Method::GET)
            .uri("/.well-known/acme-challenge/tok-123")
            .header("host", "localhost")
            .body(Full::new(Bytes::new()))
            .expect("req");
        let acme_res = sender.send_request(acme_req).await.expect("send acme");
        assert_eq!(acme_res.status(), StatusCode::OK);
        assert!(acme_res.headers().contains_key("strict-transport-security"));
        let csp = acme_res.headers()["content-security-policy"]
            .to_str()
            .unwrap();
        assert!(csp.contains("script-src 'self'"));
        assert!(csp.contains("style-src 'self'"));
        assert!(!csp.contains("unsafe-inline"));
        assert_eq!(acme_res.headers()["referrer-policy"], "no-referrer");
        let acme_body = acme_res
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        assert_eq!(&acme_body[..], b"tok-123.thumbprint");

        // 2. Verify oversized POST (> 64 bytes) rejected with 413 Payload Too Large:
        let big_req = Request::builder()
            .method(Method::POST)
            .uri("/login")
            .header("host", "localhost")
            .body(Full::new(Bytes::from(vec![b'A'; 128])))
            .expect("big req");
        let big_res = sender.send_request(big_req).await.expect("send big");
        assert_eq!(big_res.status(), StatusCode::PAYLOAD_TOO_LARGE);

        // 3. Verify loopback Admin Plane denies unauthenticated & Player tokens, allows MetricsReader:
        let http_client = Client::builder(TokioExecutor::new()).build_http::<Full<Bytes>>();
        let metrics_uri: http::Uri = format!("http://{}/metrics", running.admin_addr)
            .parse()
            .expect("uri");
        let unauth = http_client.get(metrics_uri.clone()).await.expect("unauth");
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        let player_tok = vault
            .issue_session(
                AccountId::new(1).expect("id"),
                vec![Role::Player],
                60_000,
                now_ms(),
            )
            .expect("ptok");
        let p_req = Request::builder()
            .method(Method::GET)
            .uri(metrics_uri.clone())
            .header(
                "authorization",
                format!(
                    "Bearer {}",
                    std::str::from_utf8(player_tok.expose_bytes()).expect("u")
                ),
            )
            .body(Full::new(Bytes::new()))
            .expect("preq");
        let p_res = http_client.request(p_req).await.expect("pres");
        assert_eq!(p_res.status(), StatusCode::FORBIDDEN);

        let admin_tok = vault
            .issue_session(
                AccountId::new(99).expect("id"),
                vec![Role::SecurityAdmin],
                60_000,
                now_ms(),
            )
            .expect("atok");
        let a_req = Request::builder()
            .method(Method::GET)
            .uri(metrics_uri)
            .header(
                "authorization",
                format!(
                    "Bearer {}",
                    std::str::from_utf8(admin_tok.expose_bytes()).expect("u")
                ),
            )
            .body(Full::new(Bytes::new()))
            .expect("areq");
        let a_res = http_client.request(a_req).await.expect("ares");
        assert_eq!(a_res.status(), StatusCode::OK);
        let prom = a_res.into_body().collect().await.expect("body").to_bytes();
        assert!(std::str::from_utf8(&prom)
            .expect("utf8")
            .contains("comfort_http_requests_total"));

        shutdown.trigger();
    }
}
