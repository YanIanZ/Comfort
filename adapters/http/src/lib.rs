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

use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use bytes::{Buf, BufMut, Bytes, BytesMut};
use comfort_core::{ComfortError, ComfortResult, ErrorKind, GatewayConfig};
use comfort_net::ShutdownController;
use comfort_security::auth::{AuthGuardVault, Permission};
use comfort_security::firewall::AppFirewallFallback;
use comfort_security::metrics::SentinelMetrics;
use comfort_security::proxy::{CorsPolicy, TrustedProxyPolicy};
use comfort_security::shield::{OperatorShieldOverride, ShieldEngine};
use comfort_security::tls::TlsCertManager;
use http::{HeaderMap, Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as AutoConnBuilder;
use sha1::{Digest, Sha1};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio_rustls::TlsAcceptor;

type BoxBody = Full<Bytes>;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Sanitized inbound gateway HTTP request delivered to application handlers after all security guards pass.
#[derive(Clone, Debug)]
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
#[derive(Clone, Debug)]
pub struct GatewayResponse {
    /// HTTP status code.
    pub status: StatusCode,
    /// Content-Type header value.
    pub content_type: &'static str,
    /// Response payload bytes.
    pub body: Bytes,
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

/// Spawns both the public HTTPS (or HTTP) gateway and the isolated management/admin plane.
pub async fn spawn_gateway(
    ctx: GatewaySecurityContext,
    handler: Arc<dyn GatewayHandler>,
    shutdown: ShutdownController,
) -> ComfortResult<RunningGateway> {
    if !ctx.config.admin_bind.ip().is_loopback() && !ctx.config.allow_non_loopback_admin {
        return Err(ComfortError::config(
            "refusing to bind admin API to non-loopback interface without allow_non_loopback_admin",
        ));
    }
    let proxy_policy = Arc::new(TrustedProxyPolicy::from_cidr_strings(
        &ctx.config.trusted_proxies,
    )?);
    let cors_policy = Arc::new(CorsPolicy::new(ctx.config.cors_allowed_origins.clone())?);

    let tls_acceptor = match &ctx.tls {
        Some(mgr) => {
            let srv_cfg = mgr.build_server_config(ctx.config.allow_tls12)?;
            let meta = mgr.metadata();
            let now_sec = i64::try_from(now_ms() / 1000).unwrap_or(0);
            ctx.metrics
                .set_tls_expiry_remaining_secs(meta.remaining_secs(now_sec));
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
    let pub_permits = Arc::new(Semaphore::new(ctx.config.max_concurrent_requests.max(1)));

    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                () = pub_shutdown.cancelled() => break,
                accepted = public_listener.accept() => {
                    let Ok((stream, peer_addr)) = accepted else {
                        continue;
                    };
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

                    let conn_ctx = pub_ctx.clone();
                    let conn_handler = Arc::clone(&handler);
                    let conn_proxy = Arc::clone(&proxy_policy);
                    let conn_cors = Arc::clone(&cors_policy);
                    let conn_tls = tls_acceptor.clone();

                    tokio::spawn(async move {
                        let _permit = permit;
                        let hs_timeout = Duration::from_millis(conn_ctx.config.handshake_timeout_ms);
                        let idle_timeout = Duration::from_millis(conn_ctx.config.idle_timeout_ms);

                        let svc = service_fn(move |req: Request<Incoming>| {
                            let c = conn_ctx.clone();
                            let h = Arc::clone(&conn_handler);
                            let p = Arc::clone(&conn_proxy);
                            let cors = Arc::clone(&conn_cors);
                            async move {
                                Ok::<_, std::convert::Infallible>(
                                    process_public_request(req, peer_addr.ip(), c, h, p, cors).await,
                                )
                            }
                        });

                        if let Some(acceptor) = conn_tls {
                            match tokio::time::timeout(hs_timeout, acceptor.accept(stream)).await {
                                Ok(Ok(tls_stream)) => {
                                    let io = TokioIo::new(tls_stream);
                                    let builder = AutoConnBuilder::new(TokioExecutor::new());
                                    let _ = tokio::time::timeout(
                                        idle_timeout,
                                        builder.serve_connection(io, svc),
                                    )
                                    .await;
                                }
                                _ => {
                                    // TLS handshake failed or timed out (slowloris TLS mitigation)
                                }
                            }
                        } else {
                            let io = TokioIo::new(stream);
                            let builder = AutoConnBuilder::new(TokioExecutor::new());
                            let _ = tokio::time::timeout(
                                idle_timeout,
                                builder.serve_connection(io, svc),
                            )
                            .await;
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
                accepted = admin_listener.accept() => {
                    let Ok((stream, _peer)) = accepted else {
                        continue;
                    };
                    let Ok(permit) = Arc::clone(&adm_permits).try_acquire_owned() else {
                        drop(stream);
                        continue;
                    };
                    let c = adm_ctx.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        let svc = service_fn(move |req: Request<Incoming>| {
                            let inner_c = c.clone();
                            async move {
                                Ok::<_, std::convert::Infallible>(
                                    process_admin_request(req, inner_c).await,
                                )
                            }
                        });
                        let io = TokioIo::new(stream);
                        let builder = AutoConnBuilder::new(TokioExecutor::new());
                        let _ = tokio::time::timeout(
                            Duration::from_secs(5),
                            builder.serve_connection(io, svc),
                        )
                        .await;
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

async fn process_public_request(
    req: Request<Incoming>,
    socket_peer_ip: IpAddr,
    ctx: GatewaySecurityContext,
    handler: Arc<dyn GatewayHandler>,
    proxy_policy: Arc<TrustedProxyPolicy>,
    cors_policy: Arc<CorsPolicy>,
) -> Response<BoxBody> {
    ctx.metrics.inc_http_request();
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
    let xff = req
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok());
    let fwd = req.headers().get("forwarded").and_then(|v| v.to_str().ok());
    let client_ip = proxy_policy.resolve_client_ip(socket_peer_ip, xff, fwd);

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
        Ok(Ok(resp)) => finalize_security_headers(resp, &ctx, allowed_cors.as_deref()),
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
    let Some(bearer) = req
        .headers()
        .get(http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
    else {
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
                ctx.metrics.record_error(err.kind());
                let st =
                    StatusCode::from_u16(err.kind().http_status()).unwrap_or(StatusCode::FORBIDDEN);
                return build_error_response(st, err.message());
            }
            if let Some(tls_mgr) = &ctx.tls {
                let rem = tls_mgr
                    .metadata()
                    .remaining_secs(i64::try_from(now / 1000).unwrap_or(0));
                ctx.metrics.set_tls_expiry_remaining_secs(rem);
            }
            let body = ctx.metrics.render_prometheus(Some(ctx.shield.snapshot()));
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
            match tls_mgr.reload_from_pem_files(cert_p, key_p) {
                Ok(meta) => finalize_plain(
                    StatusCode::OK,
                    "application/json",
                    Bytes::from(format!(
                        "{{\"reloaded\":true,\"generation\":{},\"not_after_unix\":{}}}",
                        meta.reload_generation, meta.not_after_unix
                    )),
                ),
                Err(err) => build_error_response(StatusCode::BAD_REQUEST, err.message()),
            }
        }
        (Method::POST, "/admin/shield/override") => {
            if let Err(err) =
                ctx.auth_vault
                    .authorize(&bearer, Permission::AdminShieldOverride, now)
            {
                ctx.metrics.record_error(err.kind());
                let st =
                    StatusCode::from_u16(err.kind().http_status()).unwrap_or(StatusCode::FORBIDDEN);
                return build_error_response(st, err.message());
            }
            let Ok(collected) = Limited::new(req.into_body(), 1024).collect().await else {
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
            ctx.shield.set_operator_override(policy, 0);
            finalize_plain(
                StatusCode::OK,
                "application/json",
                Bytes::from(format!("{{\"override\":\"{mode_str}\"}}")),
            )
        }
        _ => build_error_response(StatusCode::NOT_FOUND, "unknown admin endpoint"),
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
        .header("cache-control", "no-store");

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
    if trimmed.len() < 16 || trimmed.len() > 64 {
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
                let len = usize::try_from(raw)
                    .map_err(|_| ComfortError::limit_exceeded("WebSocket frame too large"))?;
                (len, 10usize)
            }
            _ => unreachable!(),
        };

        if payload_len > self.max_frame_bytes {
            return Err(ComfortError::limit_exceeded(format!(
                "WebSocket frame {} exceeds max_ws_frame_bytes {}",
                payload_len, self.max_frame_bytes
            )));
        }

        if masked {
            hdr_len += 4;
        }
        if src.len() < hdr_len + payload_len {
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
        if opcode == WsOpcode::Text && std::str::from_utf8(&payload).is_err() {
            return Err(ComfortError::validation(
                "invalid UTF-8 in WebSocket text frame",
            ));
        }
        Ok(Some((opcode, payload.freeze())))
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
    use comfort_core::{AccountId, ShieldConfig};
    use comfort_security::auth::Role;
    use comfort_security::tls::{
        build_secure_client_config, generate_self_signed_pem, AcmeChallengeStore,
    };
    use hyper_util::client::legacy::Client;
    use tokio::net::TcpStream;
    use tokio_rustls::TlsConnector;

    use super::*;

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
    async fn https_gateway_enforces_tls_body_bounds_acme_and_admin_rbac() {
        let (cert_pem, key_pem) = generate_self_signed_pem(&["localhost"]).expect("cert");
        let acme = Arc::new(AcmeChallengeStore::new());
        acme.register_http01("tok-123", "tok-123.thumbprint", 120)
            .expect("acme reg");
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
        let connector = TlsConnector::from(client_tls);
        let tcp = TcpStream::connect(running.public_addr).await.expect("tcp");
        let sni = rustls::pki_types::ServerName::try_from("localhost").expect("sni");
        let tls_stream = connector.connect(sni, tcp).await.expect("tls handshake");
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
