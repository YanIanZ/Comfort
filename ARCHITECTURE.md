# Comfort Framework & Comfort Engine Architecture

This document defines the component boundaries, invariants, threading model, and security design of **Comfort Framework**. Consequential design choices are recorded in [`docs/adr/`](docs/adr/).

The [Software Design Document](docs/src/SDD.md) traces the native and browser paths through the current implementation and maps design requirements to tests. The pipeline diagram below shows how an application can compose these components.

## Connection ownership in the 1.2 candidate

The engine installs a Shield policy on the connection table. One accepted socket has one owner and one writer notification. A second TCP stream cannot inherit the same endpoint's pending data or identity. The listener can distribute connections across independent Tokio runtimes while sharing the admission and fair scheduling budgets. The authoritative simulation consumes frames on its own tick. Read [the design contracts](docs/src/SDD.md#protected-loadlab) and [gameplay policy](docs/src/integrity.md).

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
| `crates/comfort-protocol` | Transport-independent gameplay framing, capability negotiation and structured protocol errors. |
| `crates/comfort-storage` | `KeyValueStore` (optimistic CAS) and `EconomyLedger` (`u64` conservation, `IdempotencyKey`, `StorageActor` authorization, `StorageAuditEntry`), plus SHA-256 checksummed crash-recoverable `WalStorage`. |
| `crates/comfort-security` | `TlsCertManager` (`rustls` 1.3/1.2, atomic PEM reload, X.509 expiry status, `AcmeChallengeStore` HTTP-01 & TLS-ALPN-01), `TrustedProxyPolicy` CIDR sanitizer, `ShieldEngine` (LRU+TTL IP/`/24`/`/64`/session buckets, `ReplayWindow`, hysteresis shedding), dry-run `FirewallPlanner` (`nftables`), `PasswordVault` (Argon2id), `AuthGuardVault` (HMAC-SHA256 tokens + deny-by-default RBAC), and `SentinelMetrics` (Prometheus). |
| `crates/comfort-engine` | Fixed-timestep `ComfortEngine`, chunked `WorldInstance`, `SpatialInterestGrid` (`SmallVec`), swept `Aabb2D` collision, 4-wide SoA radial AOI filter, `ItemRegistry`, atomic `Inventory`, `CommandRouter`, validated `DialogSpec` DSL, `EventBus`, `QuestTracker`, and `ScheduledActivity`. |
| `adapters/enet` | Pure-Rust reliable-ordered & unreliable-sequenced UDP endpoint with 48-byte padded `ClientHello` and stateless HMAC-SHA256 cookie anti-amplification. |
| `adapters/http` | `hyper` 1.x + `tokio-rustls` HTTPS gateway, bounded headers/bodies/deadlines/WebSockets, ACME HTTP-01 route, and loopback-isolated RBAC admin server (`/healthz`, `/readyz`, `/metrics`, `/admin/tls/reload`, `/admin/shield/override`). |
| `adapters/sqlite` | Bundled `WAL`-mode SQLite running `BEGIN IMMEDIATE` atomic transactions on a dedicated bounded worker thread. |
| `adapters/postgres` | Optional `tokio-postgres` + `tokio-postgres-rustls` async adapter with verified remote TLS and `ordered_lock_pair` deterministic `FOR UPDATE` row locking to prevent AB/BA transfer deadlocks. |
| `adapters/lua` | Capability-sandboxed `ComfortScriptVm` (zero C dependency), bounded `PluginRegistry`, out-of-process `SubprocessPluginSandbox`, and optional `--features luau` Roblox Luau VM (`LuauSandbox`). |
| `adapters/wasm` | Optional capability-sandboxed `wasmi` WebAssembly plugin runtime (`WasmSandbox`) enforcing instruction fuel, linear memory ceilings, host-output caps, and zero-WASI deny-by-default imports. |
| `tools/comfort-cli` | Developer CLI (`comfort`) for `DeploymentConfig` validation, `doctor` posture checks, dry-run `nftables` `firewall-plan` rendering, and `minimal`/`sandbox`/`https-gateway` project scaffolding. |
| `tools/loadlab` | Progressive socket-connected synthetic load harness (`100` to `5,000` concurrent TCP sessions) enforcing latency, CPU, and RSS stop thresholds. |

## Data Flow & Admission Pipeline

```mermaid
sequenceDiagram
    participant C as "Untrusted Client"
    participant G as "Transport / HTTPS Gateway"
    participant S as "ShieldEngine (LRU+TTL)"
    participant Q as "ConnectionTable (Quantum Fair)"
    participant E as "ComfortEngine (Authoritative Tick)"
    participant D as "Storage (WAL / SQLite / Postgres)"

    C->>G: Inbound Datagram / TLS Stream
    G->>G: Check AppFirewallFallback & Pre-Validate 8B Header / UDP Cookie / Proxy CIDR
    G->>S: check_pre_auth / check_authenticated_session
    S-->>G: Admitted (or 429 / 503 Pre-Auth Shed)
    G->>Q: push_inbound (Bounded Queue)
    E->>Q: poll_fair_inbound (Round-Robin Quantum)
    Q-->>E: Fair SessionEnvelope Batch
    E->>E: World Collision, Spatial AOI, Commands, Dialogs, Sandboxed Scripts
    E->>D: Async CAS / Idempotent EconomyLedger (No Locks Across Await)
    D-->>E: VersionToken / LedgerReceipt + Audit Record
```

## Architecture Decision Records

- [`docs/adr/0001-workspace-architecture.md`](docs/adr/0001-workspace-architecture.md)
- [`docs/adr/0002-security-and-tls-model.md`](docs/adr/0002-security-and-tls-model.md)
- [`docs/adr/0003-transport-and-anti-ddos.md`](docs/adr/0003-transport-and-anti-ddos.md)
- [`docs/adr/0004-storage-and-economy-invariants.md`](docs/adr/0004-storage-and-economy-invariants.md)
- [`docs/adr/0005-polyglot-and-scripting-boundaries.md`](docs/adr/0005-polyglot-and-scripting-boundaries.md)
- [`docs/adr/0006-wasm-runtime-evaluation.md`](docs/adr/0006-wasm-runtime-evaluation.md)

## HyperCore web preview

The browser example uses the HTTP adapter and shared gameplay framing; the TypeScript SDK is a preview. The server validates movement inputs and owns positions. Full native/browser shared-world gameplay, durable session recovery and browser/device qualification remain future verification work. See [browser development](docs/src/web.md).
