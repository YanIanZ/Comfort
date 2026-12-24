# Gateway Bounds, Trusted Proxies & WebSockets (S2)

## Request Bounds & Deadlines (`comfort-adapter-http`)

Every public gateway connection enforces:
- **Concurrency limits**. The public socket count and active request count each use `max_concurrent_requests`. Excess sockets are closed and excess requests receive HTTP 503. TLS negotiation also has a limit of 64 concurrent handshakes, and each public connection supports up to 32 concurrent HTTP/2 streams.
- **Deadlines**. `handshake_timeout_ms` bounds TLS negotiation. `request_timeout_ms` bounds body collection, handler execution and shutdown drain. `idle_timeout_ms` currently caps the ordinary connection lifetime.
- **Header & Body Caps**: Rejects requests exceeding `max_headers` or `max_header_bytes` (`431`) and wraps bodies in `http_body_util::Limited::new(incoming, max_body_bytes)` (`413 Payload Too Large`).
- **Safe CORS**: `CorsPolicy::new` rejects wildcard `"*"` origins at config validation time and echoes `Access-Control-Allow-Origin` + `Vary: Origin` only for explicitly listed origins.

## Trusted Proxy CIDR Sanitization (`TrustedProxyPolicy`)

Never trust `X-Forwarded-For` blindly:
- When `gateway.trusted_proxies` is empty (the default), `X-Forwarded-For` and `Forwarded` headers are ignored completely.
- When `trusted_proxies` lists reverse-proxy CIDRs (e.g. `["127.0.0.1/32", "10.10.0.0/16"]`), `resolve_client_ip` checks if the direct TCP peer belongs to a trusted CIDR, then traverses the `X-Forwarded-For` chain **right-to-left**, returning the rightmost non-trusted IP so attacker-prepended headers (`X-Forwarded-For: 1.1.1.1`) cannot spoof source addresses.

## Standalone WebSocket Framing (`BoundedWsCodec`)

- `compute_websocket_accept_key` computes RFC 6455 `Sec-WebSocket-Accept` headers.
- `BoundedWsCodec::new_server(max_ws_frame_bytes)` enforces client-to-server masking, control-frame `<= 125`-byte limits, UTF-8 text validation, non-zero RSV rejection, and rejects oversized declared frame lengths before reading payload bytes.

The frame codec is available to embedders. The built-in gateway currently serves HTTP/1.1 and HTTP/2 handlers. WebSocket upgrade handling requires separate integration.

## Loopback Management Plane Isolation

`ComfortConfig::validate()` rejects any non-loopback `gateway.admin_bind` unless `allow_non_loopback_admin = true`.
- `GET /healthz` and `GET /readyz` expose minimal JSON probes (`{"status":"ok"}`, `{"ready":true}`).
- `GET /metrics`, `POST /admin/tls/reload`, and `POST /admin/shield/override` require `Authorization: Bearer <token>` authorized via `AuthGuardVault` with admin-specific `Permission` grants.
