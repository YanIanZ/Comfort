# comfort-adapter-http

Hardened HTTPS/HTTP gateway and loopback-isolated admin plane for **Comfort Framework**, built on `hyper` 1.x and `tokio-rustls`.

Part of [Comfort Framework](https://github.com/YanIanZ/Comfort), an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

## What's inside

- **Bounded everything**: header count, header bytes, streaming body cap (413), connection concurrency semaphore (503), handshake/read/write/idle deadlines.
- **Strict TLS**: TLS 1.3 default (1.2 opt-in via `gateway.allow_tls12`), rustls + ring backend, atomic SNI hot-reload.
- **ACME**: RFC 8555 client with ES256 JWS, HTTP-01 and TLS-ALPN-01 challenges, badNonce recovery, automated expiry-window renewal, mode-0600 key persistence.
- **WebSocket**: RFC 6455 `wss://` / `ws://` upgrades with dedicated connection budgets and bounded frame codec.
- **Spoof-resistant client IP**: `TrustedProxyPolicy` CIDR allowlist + pre-auth `ShieldEngine` check.
- **Loopback admin plane**: `/healthz`, `/readyz`, `/metrics`, `/admin/tls/reload`, `/admin/shield/override` — loopback by default, RBAC-protected by `AuthGuardVault`.
- **HSTS + safe CORS**: opt-in.

## Usage

Enable via the `comfort` facade:

```toml
[dependencies]
comfort = { version = "1.1.1", features = ["http"] }
```

Runnable example:

```bash
cargo run -p comfort-example-https-gateway -- --smoke-test
```

## Part of Comfort Framework

Depends on `comfort-net` and `comfort-security`. Exposed as `comfort::adapters::http` behind the `http` feature.

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
