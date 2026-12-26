# Threat Model & Residual Risks (S0)

## Trust Boundaries

1. **Public Internet -> Transport / HTTPS Gateway** (*Untrusted*): All TCP streams, UDP datagrams, TLS handshakes, HTTP headers/bodies, and WebSocket frames are treated as adversarial until validated.
2. **Trusted Reverse Proxy -> Gateway** (*Conditionally Trusted*): Forwarding headers (`X-Forwarded-For`, RFC 7239 `Forwarded`) are **ignored** unless the immediate TCP peer socket IP matches `gateway.trusted_proxies`.
3. **Authenticated Player Session -> Authoritative Engine** (*Semi-Trusted*): The vault binds a token to an account and roles. The game must bind the active player to that account and session, check permission on each sensitive operation and derive the debit actor from the authenticated account.
4. **Loopback Management Plane (`127.0.0.1:9100`)** (*Restricted Operator Plane*): Separated physically by socket bind and logically by deny-by-default RBAC (`Permission::AdminMetricsRead`, `AdminCertReload`, `AdminFirewallManage`, `AdminShieldOverride`).
5. **Guest Script Sandbox (`comfort-adapter-lua`)** (*Untrusted Guest Logic*): Enforces instruction fuel limits, heap ceilings, recursion bounds, and capability allowlists.

## Mitigated Threat Classes

| Threat Class | Mitigation in Comfort |
|---|---|
| **UDP Reflection / Amplification** | `EnetEndpoint` silently drops unpadded `< 48`-byte `ClientHello` packets and emits 43-byte stateless HMAC-SHA256 `CookieChallenge` replies (`reply <= request`), allocating zero session memory before cookie verification. |
| **Spoofed IP Rate-Limit Evasion** | `TrustedProxyPolicy::resolve_client_ip` ignores `X-Forwarded-For` from untrusted peers and traverses trusted hops right-to-left; `canonicalize_ip` unwraps `::ffff:` IPv4-mapped IPv6 addresses. |
| **High-Cardinality IP RAM Exhaustion** | `ShieldEngine` stores IP, subnet (`/24`, `/64`), and session token buckets in fixed-capacity second-chance maps with incremental expiry (`limiter_table_capacity`). |
| **Slowloris & Oversized Payload OOM** | `FrameCodec` and `BoundedWsCodec` validate declared payload length in the fixed header before allocating body buffers; `comfort-adapter-http` enforces `handshake_timeout_ms`, `request_timeout_ms`, `max_header_bytes`, and `http_body_util::Limited`. |
| **Credential & Session Abuse** | Argon2id password hashing (`PasswordVault`), 256-bit CSPRNG + HMAC-SHA256 tokens (`AuthGuardVault`), atomic token rotation (`rotate_session`), account-wide revocation, and `[REDACTED]` log filtering. |
| **Economy Duplication / Race Conditions** | Integer-only `u64` balances, mandatory `IdempotencyKey` checks within receipt retention, `StorageActor` authorization checks, SQLite `BEGIN IMMEDIATE` / Postgres `ordered_lock_pair` `FOR UPDATE` transactions. |
| **Runaway Gameplay Scripts** | `ComfortScriptVm` and `LuauSandbox` abort infinite loops via instruction fuel counters and enforce memory caps. |

## Explicit Residual Risks & Operational Limits

- **Volumetric Upstream Link Saturation**: Application-layer or host `nftables` drops cannot prevent an L3/L4 flood that saturates ISP transit bandwidth or NIC ring buffers before packets reach the host. Production deployments require upstream BGP/Anycast DDoS scrubbing or a dedicated UDP proxy spectrum layer.
- **HTTPS vs. UDP Confidentiality**: TLS termination on `comfort-adapter-http` encrypts HTTPS and WebSocket (`wss://`) traffic only. The Comfort ENet cookie handshake verifies return routability. Raw UDP and ENet 1.3 lack that cookie exchange. Send credentials through authenticated HTTPS and protect gameplay payloads independently.
- **HTTP CDN Origin Exposure**: Putting Cloudflare or an HTTP CDN in front of port `8443` does not protect direct UDP gameplay port `17091`, and leaks the origin IP if both reside on the same unprotected public IP without L3/L4 origin filtering.


## v1.2 transport and application boundaries

- Engine TCP and raw UDP listeners reserve a slot under the connection table lock. Shield charges new endpoints against canonical IP, subnet and global budgets in that order. A rejected source cannot drain a wider budget. Manual admissions remain the embedding application's responsibility.
- TCP requires a complete frame within the shorter of ten seconds and the idle deadline. A valid raw UDP datagram can create a session before address ownership is proven. Each accepted datagram contributes at most its wire size in reply credit, capped at 65,535 bytes per session. A queued reply consumes its standalone wire size. Only mark a UDP session authenticated after validating the source and account. Direct socket writes bypass hub accounting.
- Frame accounting uses one virtual timestamp per session. Queue rejection and stale ENet data grant no idle extension. The cookie endpoint rejects future timestamps and checks source-bound cookies. Reliable and sequenced delivery suppress duplicates within a live peer. Neither format authenticates application data. Reconnection needs fresh application authorization and operation IDs.
- The optional ENet 1.3 compatibility host allocates pending peers before address verification. Require an upstream source filter, rate limits and regular idle reaping. CONNECT verification responses fit the request. An ACK supplies protocol state, never account identity.
- Direct HTTP connections pay admission before parsing. Trusted proxy traffic shares the bounded handshake pool. Configure proxies to overwrite the chosen forwarding header. Mixed forwarding families and duplicate sensitive headers are ambiguous. Invalid chains fall back to the socket peer. Native WebSocket clients may omit Origin, so handlers must authenticate independently.
- Luau checks returned variables against StateVars and charges output. The subprocess adapter starts its deadline before writing stdin. A trusted worker executable must enforce OS isolation for untrusted native code. WASM compilation, guest fuel, linear memory and host output have separate budgets.
- Inventory operations require exclusive mutable access and preflight target capacity. The game owns player binding, transaction authorization and deduplication. WAL receipt eviction ends retry protection for old keys. Use durable retained receipts for operations requiring a longer retry horizon. Inventory and ledger updates in separate stores need an application transaction or recovery protocol.
