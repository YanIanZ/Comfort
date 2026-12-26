# comfort-security

Defense-in-depth security primitives for **Comfort Framework**: TLS hot-reload, ACME challenges, trusted-proxy CIDR sanitization, the bounded `ShieldEngine` anti-abuse scheduler, nftables dry-run planner, Argon2id RBAC `Vault`, and Sentinel metrics.

Part of [Comfort Framework](https://github.com/YanIanZ/Comfort), an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

## What's inside

- **Shield** (`shield.rs`): `ShieldEngine` — bounded LRU+TTL IP tracking, hysteresis overload modes (`OverloadMode`), pre-auth connection admission (`check_pre_auth`, `check_connection_admission`, `check_authenticated_session`), replay window, operator override. Not a substitute for upstream volumetric scrubbing.
- **TLS** (`tls.rs`): rustls-backed TLS 1.3 (1.2 opt-in) server config with atomic SNI hot-reload and expiry-window renewal.
- **Auth** (`auth.rs`): `AuthGuardVault` — Argon2id password hashing, RBAC sessions, rate-limited login.
- **Proxy** (`proxy.rs`): `TrustedProxyPolicy` — spoof-resistant client IP resolution behind reverse proxies (CIDR allowlist).
- **Firewall** (`firewall.rs`): nftables rule planner with dry-run apply/reapply/rollback (Linux).
- **Metrics** (`metrics.rs`): `SentinelMetrics` — bounded counters/snapshots for the admin plane.

## Usage

```rust
use comfort_security::shield::{ShieldEngine, ShieldConfig};

let shield = ShieldEngine::new(ShieldConfig::default(), now_ms);
shield.check_pre_auth(source_ip, cost, now_ms)?;
```

## Part of Comfort Framework

Used by `comfort-engine` and `comfort-adapter-http`. Exposed as `comfort::security`.

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
