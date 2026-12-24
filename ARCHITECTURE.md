# Comfort Framework & Comfort Engine Architecture

This document defines the component boundaries, invariants, threading model, and security design of **Comfort Framework**. Consequential design choices are recorded in [`docs/adr/`](docs/adr/).

## Design Goals

1. **Single Native Binary**: Run simulation, networking, TLS gateway, persistence, and metrics in one OS process without mandatory external brokers or runtimes.
2. **Memory Safety & Boundedness**: `#![forbid(unsafe_code)]` across all crates and adapters; explicit capacity ceilings on every buffer pool, session queue, HTTP body, WebSocket frame, rate-limiter table, and script VM.
3. **No Locks Across `.await`**: Synchronous mutexes protect short in-memory state transitions only and are never held across async I/O or external callbacks.
4. **Domain Neutrality**: Zero game-specific proprietary opcodes, hardcoded assets, or downstream coupling inside Comfort crates.

## Crate Responsibilities

| Crate / Adapter | Responsibility |
|---|---|
| `crates/comfort` | Public developer facade (`comfort::prelude::*`) and P6 Cargo feature profiles (`minimal`, `standard`, `extended`, `experimental`). |
| `crates/comfort-core` | Zero-I/O foundation: `PlayerId`/`AccountId`/`SessionId`/`WorldId`/`IdempotencyKey`/`VersionToken`, validated `ComfortConfig`, `ComfortError` (`ErrorKind`), secret-redacting `BoundedLogger`, topological `ModuleManager`, and instance-owned `TypedRegistry`. |
| `crates/comfort-testkit` | `ManualClock`, SplitMix64/Xoshiro256** `DeterministicRng`, MTU/loss/jitter `SimulatedNetwork`, and `FaultInjector`. |
| `crates/comfort-net` | Size-capped `BufferPool`, zero-prealloc `FrameCodec` with MTU packet batching, `ConnectionTable` with per-IP quotas and quantum round-robin `poll_fair_inbound`, async TCP/UDP listeners, and `ShutdownController`. |
| `crates/comfort-storage` | `KeyValueStore` (optimistic CAS) and `EconomyLedger` (`u64` conservation, `IdempotencyKey`, `StorageActor` authorization, `StorageAuditEntry`), plus SHA-256 checksummed crash-recoverable `WalStorage`. |
| `crates/comfort-security` | `TlsCertManager` (`rustls` 1.3/1.2, atomic PEM reload, X.509 expiry status, `AcmeChallengeStore` HTTP-01 & TLS-ALPN-01), `TrustedProxyPolicy` CIDR sanitizer, `ShieldEngine` (LRU+TTL IP/`/24`/`/64`/session buckets, `ReplayWindow`, hysteresis shedding), dry-run `FirewallPlanner` (`nftables`), `PasswordVault` (Argon2id), `AuthGuardVault` (HMAC-SHA256 tokens + deny-by-default RBAC), and `SentinelMetrics` (Prometheus). |
| `crates/comfort-engine` | Fixed-timestep `ComfortEngine`, chunked `WorldInstance`, `SpatialInterestGrid` (`SmallVec`), swept `Aabb2D` collision, 4-wide SoA radial AOI filter, `ItemRegistry`, atomic `Inventory`, `CommandRouter`, validated `DialogSpec` DSL, `EventBus`, `QuestTracker`, and `ScheduledActivity`. |
| `adapters/enet` | Pure-Rust reliable-ordered & unreliable-sequenced UDP endpoint with 48-byte padded `ClientHello` and stateless HMAC-SHA256 cookie anti-amplification. |
| `adapters/http` | `hyper` 1.x + `tokio-rustls` HTTPS gateway, bounded headers/bodies/deadlines/WebSockets, ACME HTTP-01 route, and loopback-isolated RBAC admin server (`/healthz`, `/readyz`, `/metrics`, `/admin/tls/reload`, `/admin/shield/override`). |
| `adapters/sqlite` | Bundled `WAL`-mode SQLite running `BEGIN IMMEDIATE` atomic transactions on a dedicated bounded worker thread. |
| `adapters/postgres` | Optional `tokio-postgres` async adapter using `ordered_lock_pair` deterministic `FOR UPDATE` row locking to prevent AB/BA transfer deadlocks. |
| `adapters/lua` | Capability-sandboxed `ComfortScriptVm` (zero C dependency) and optional `--features luau` Roblox Luau VM (`LuauSandbox`) with instruction fuel and memory ceilings. |

## Data Flow & Admission Pipeline

```text
Socket Accept / Datagram Recv
  -> AppFirewallFallback temporary block check
  -> Header pre-validation (magic, version, length <= max_frame_bytes BEFORE body alloc)
  -> [UDP] Stateless HMAC cookie verification (zero pre-auth amplification)
  -> [HTTP] TrustedProxyPolicy right-to-left CIDR X-Forwarded-For sanitization
  -> ShieldEngine bounded LRU+TTL rate limit & hysteresis overload check
  -> ConnectionTable per-session bounded queue
  -> Quantum round-robin poll_fair_inbound (prevents noisy-neighbor starvation)
  -> ComfortEngine::step_tick authoritative simulation & Module::on_tick
  -> Async WAL / SQLite / PostgreSQL persistence (optimistic CAS + IdempotencyKey)
```

## Architecture Decision Records

- [`docs/adr/0001-workspace-architecture.md`](docs/adr/0001-workspace-architecture.md)
- [`docs/adr/0002-security-and-tls-model.md`](docs/adr/0002-security-and-tls-model.md)
- [`docs/adr/0003-transport-and-anti-ddos.md`](docs/adr/0003-transport-and-anti-ddos.md)
- [`docs/adr/0004-storage-and-economy-invariants.md`](docs/adr/0004-storage-and-economy-invariants.md)
- [`docs/adr/0005-polyglot-and-scripting-boundaries.md`](docs/adr/0005-polyglot-and-scripting-boundaries.md)
