# Threat Model & Residual Risks (S0)

## Trust Boundaries

1. **Public Internet -> Transport / HTTPS Gateway** (*Untrusted*): All TCP streams, UDP datagrams, TLS handshakes, HTTP headers/bodies, and WebSocket frames are treated as adversarial until validated.
2. **Trusted Reverse Proxy -> Gateway** (*Conditionally Trusted*): Forwarding headers (`X-Forwarded-For`, RFC 7239 `Forwarded`) are **ignored** unless the immediate TCP peer socket IP matches `gateway.trusted_proxies`.
3. **Authenticated Player Session -> Authoritative Engine** (*Semi-Trusted*): Players hold `Role::Player` tokens scoped strictly to their own `AccountId` and `PlayerId`. Movement deltas, dialog form submissions, item transfers, and economy debits are re-validated on every tick.
4. **Loopback Management Plane (`127.0.0.1:9100`)** (*Restricted Operator Plane*): Separated physically by socket bind and logically by deny-by-default RBAC (`Permission::AdminMetricsRead`, `AdminCertReload`, `AdminFirewallManage`, `AdminShieldOverride`).
5. **Guest Script Sandbox (`comfort-adapter-lua`)** (*Untrusted Guest Logic*): Enforces instruction fuel limits, heap ceilings, recursion bounds, and capability allowlists.

## Mitigated Threat Classes

| Threat Class | Mitigation in Comfort |
|---|---|
| **UDP Reflection / Amplification** | `EnetEndpoint` silently drops unpadded `< 48`-byte `ClientHello` packets and emits 43-byte stateless HMAC-SHA256 `CookieChallenge` replies (`reply <= request`), allocating zero session memory before cookie verification. |
| **Spoofed IP Rate-Limit Evasion** | `TrustedProxyPolicy::resolve_client_ip` ignores `X-Forwarded-For` from untrusted peers and traverses trusted hops right-to-left; `canonicalize_ip` unwraps `::ffff:` IPv4-mapped IPv6 addresses. |
| **High-Cardinality IP RAM Exhaustion** | `ShieldEngine` stores IP, subnet (`/24`, `/64`), and session token buckets in fixed-capacity LRU+TTL maps (`limiter_table_capacity`). |
| **Slowloris & Oversized Payload OOM** | `FrameCodec` and `BoundedWsCodec` validate declared payload length in the fixed header before allocating body buffers; `comfort-adapter-http` enforces `handshake_timeout_ms`, `request_timeout_ms`, `max_header_bytes`, and `http_body_util::Limited`. |
| **Credential & Session Abuse** | Argon2id password hashing (`PasswordVault`), 256-bit CSPRNG + HMAC-SHA256 tokens (`AuthGuardVault`), atomic token rotation (`rotate_session`), account-wide revocation, and `[REDACTED]` log filtering. |
| **Economy Duplication / Race Conditions** | Integer-only `u64` balances, mandatory `IdempotencyKey` replay table, `StorageActor` authorization checks, SQLite `BEGIN IMMEDIATE` / Postgres `ordered_lock_pair` `FOR UPDATE` transactions. |
| **Runaway Gameplay Scripts** | `ComfortScriptVm` and `LuauSandbox` abort infinite loops via instruction fuel counters and enforce memory caps. |

## Explicit Residual Risks & Operational Limits

- **Volumetric Upstream Link Saturation**: Application-layer or host `nftables` drops cannot prevent an L3/L4 flood that saturates ISP transit bandwidth or NIC ring buffers before packets reach the host. Production deployments require upstream BGP/Anycast DDoS scrubbing or a dedicated UDP proxy spectrum layer.
- **HTTPS vs. UDP Confidentiality**: TLS termination on `comfort-adapter-http` encrypts HTTPS and WebSocket (`wss://`) traffic only. Raw UDP and `comfort-adapter-enet` datagrams are authenticated at handshake via HMAC cookies but are **not** payload-encrypted by HTTPS; sensitive login credentials must always traverse the HTTPS gateway, never cleartext UDP.
- **HTTP CDN Origin Exposure**: Putting Cloudflare or an HTTP CDN in front of port `8443` does not protect direct UDP gameplay port `17091`, and leaks the origin IP if both reside on the same unprotected public IP without L3/L4 origin filtering.
