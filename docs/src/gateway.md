# Gateway Bounds, Trusted Proxies & WebSockets (S2)

## Request Bounds & Deadlines (`comfort-adapter-http`)

Every public gateway connection enforces:
- **Concurrency limits**. The public socket count and active request count each use `max_concurrent_requests`. Excess sockets are closed and excess requests receive HTTP 503. TLS negotiation also has a limit of 64 concurrent handshakes, and each public connection supports up to 32 concurrent HTTP/2 streams.
- **Deadlines**. `handshake_timeout_ms` bounds TLS negotiation. `request_timeout_ms` bounds body collection, handler execution and shutdown drain. `idle_timeout_ms` currently caps the ordinary connection lifetime.
- **Header & Body Caps**: Rejects requests exceeding `max_headers` or `max_header_bytes` (`431`), wraps inbound bodies in `http_body_util::Limited::new(incoming, max_body_bytes)` (`413 Payload Too Large`), and caps buffered outbound handler payloads at `max_response_body_bytes` (`502 Bad Gateway`).
- **Safe CORS**: `CorsPolicy::new` rejects wildcard `"*"` origins at config validation time and echoes `Access-Control-Allow-Origin` + `Vary: Origin` only for explicitly listed origins.

## Trusted Proxy CIDR Sanitization (`TrustedProxyPolicy`)

Never trust `X-Forwarded-For` blindly:
- When `gateway.trusted_proxies` is empty (the default), `X-Forwarded-For` and `Forwarded` headers are ignored completely.
- When `trusted_proxies` lists reverse-proxy CIDRs (e.g. `["127.0.0.1/32", "10.10.0.0/16"]`), `resolve_client_ip` checks if the direct TCP peer belongs to a trusted CIDR, then traverses the `X-Forwarded-For` chain **right-to-left**, returning the rightmost non-trusted IP so attacker-prepended headers (`X-Forwarded-For: 1.1.1.1`) cannot spoof source addresses.

## Secure WebSocket Upgrades (`spawn_gateway_with_ws` & `BoundedWsCodec`)

- `spawn_gateway_with_ws` validates RFC 6455 `Upgrade: websocket`, `Sec-WebSocket-Version: 13`, and `Sec-WebSocket-Key` after applying `TrustedProxyPolicy`, `AppFirewallFallback`, and `ShieldEngine` admission checks, enforcing a dedicated `max_websocket_connections` semaphore budget.
- Browser upgrades must carry exactly one allowlisted `Origin` header. Malformed,
  duplicate, opaque or unlisted values are rejected. Native clients may omit Origin;
  authenticate them separately. Pass explicit browser origins via
  `spawn_gateway_with_limits_and_origins` rather than adding fields to the legacy
  `GatewayConfig` struct.
- Public handler responses carry a restrictive CSP: same-origin scripts and styles,
  no inline scripts/styles, no plugin objects, no framing, and same-origin connections.
- `WsSession` wraps the upgraded TLS/TCP stream with `BoundedWsCodec::new_server(max_ws_frame_bytes)` — enforcing client-to-server masking, control-frame `<= 125`-byte limits, UTF-8 text validation, non-zero RSV rejection, automatic `Ping` -> `Pong` replies, and bounded frame deadlines.

## Loopback Management Plane Isolation

`ComfortConfig::validate()` rejects any non-loopback `gateway.admin_bind` unless `allow_non_loopback_admin = true`.
- `GET /healthz` and `GET /readyz` expose minimal JSON probes (`{"status":"ok"}`, `{"ready":true}`).
- `GET /metrics`, `POST /admin/tls/reload`, and `POST /admin/shield/override` require `Authorization: Bearer <token>` authorized via `AuthGuardVault` with admin-specific `Permission` grants.

## Browser gameplay preview

The web sandbox uses the existing gateway and binary gameplay protocol. Local HTTP/WS is for loopback development only. Configure TLS/WSS and explicit origin policies for remote play; see [browser quickstart](web.md).
