# Changelog

All notable changes to **Comfort Framework** and **Comfort Engine** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.1.0-alpha.2] - 2026-12-24

- Default the gateway to TLS 1.3. Deployments with TLS 1.2 clients can explicitly set `gateway.allow_tls12 = true`.
- Add bounded SNI certificate slots with validation, in-process rotation and earliest-expiry monitoring. Bound the PEM and ACME challenge inputs.
- Limit public TLS handshakes, active HTTPS requests and per-connection HTTP/2 streams. Drain active HTTP connections within a deadline during shutdown.
- Bound the Comfort reliable UDP output queue and combine pending acknowledgements per channel. Preserve the frames beyond the first packet when batching TCP and UDP sends.
- Generate nftables allowlist rules for IPv4 and IPv6. An isolated Linux namespace verified dry run, apply, reapply and rollback.
- Add an opt-in reference ENet probe. The Comfort UDP wire protocol rejected a real ENet 1.3.18 CONNECT datagram.

## [1.1.0-alpha.1] - 2026-12-24

- Fixed the mdBook build and added bounded CI parser fuzzing and explicit documentation tests.
- Updated bundled SQLite for RUSTSEC-2026-0459 and removed the unmaintained PEM parser. The workspace now requires Rust 1.89.
- Made session rotation atomic, bounded account revocation by the live session table, and removed internal vault data from Debug output.
- Repair an incomplete WAL tail before resuming writes, preserve complete corrupt records, and enforce a single writer.
- Added development release checks for reproducible binaries, per-binary CycloneDX reports, SHA-256 checksums and tag-scoped provenance.

## [1.0.0] - 2026-12-24

### Qualified
- Completed full **C0–C9**, **S0–S8**, and **P0–P6** qualification across all 16 workspace crates, adapters, examples, and benchmarks.
- Verified second independent consumer (`ArenaMatchmaker` PvP escrow + reliable/unreliable ENet simulation) alongside `comfort-example-sandbox-game` and `comfort-example-https-gateway`.
- Verified S7 security suite: live atomic `rustls` TLS 1.3 certificate rotation, ACME HTTP-01 & TLS-ALPN-01 responders, slowloris TLS deadline enforcement, client hostname verification, right-to-left CIDR `X-Forwarded-For` proxy spoofing mitigation, 10,000-IP bounded Shield memory & hysteresis pre-auth shedding with 100% authenticated session survival, Argon2id + session rotation + loopback admin RBAC, and seeded fuzz-corpus checks.
- Recorded P0–P6 release metrics on `aarch64-apple-darwin` (`rustc 1.99.0`): `476 KiB` `release-minimal` binary, `5.29 ms` cold startup, `2.5 MiB` idle / `6.1 MiB` peak RSS, `12.46 us` p50 / `19.71 us` p99 tick latency (250 players), `20.49M frames/s` packet batching, and `32.22M checks/s` Shield admission throughput.

## [0.1.0] - 2026-12-24

### Added
- Bootstrapped Cargo workspace (`comfort`, `comfort-core`, `comfort-testkit`, `comfort-net`, `comfort-storage`, `comfort-security`, `comfort-engine`) and optional adapters (`enet`, `http`, `sqlite`, `postgres`, `lua`).
- Typed IDs, validated `ComfortConfig`, structured `ComfortError`, secret-redacting `BoundedLogger`, and cycle-checked topological `ModuleManager` + `TypedRegistry`.
- `BufferPool`, zero-preallocation `FrameCodec` with MTU packet batching, quantum round-robin `ConnectionTable`, and generic async TCP/UDP transports.
- Pure-Rust `EnetEndpoint` reliable/unreliable-sequenced UDP adapter with stateless HMAC-SHA256 anti-amplification cookies.
- Chunked `WorldInstance`, `SpatialInterestGrid`, swept `Aabb2D` collision, 4-wide SoA batch AOI kernel, `ItemRegistry`, atomic `Inventory`, `CommandRouter`, validated `DialogSpec` DSL, `EventBus`, `QuestTracker`, and `ScheduledActivity`.
- `WalStorage` (SHA-256 crash-recoverable WAL), `SqliteStorage` (worker-isolated bundled WAL SQLite), and `PostgresStorage` (deadlock-ordered async PostgreSQL) implementing `KeyValueStore` and idempotent double-entry `EconomyLedger`.
- `TlsCertManager` (`rustls` TLS 1.3/1.2, atomic PEM hot-reload, X.509 expiry status, `AcmeChallengeStore` HTTP-01 & TLS-ALPN-01), `TrustedProxyPolicy`, `ShieldEngine` (bounded LRU+TTL IP/`/24`/`/64`/session limiters, `ReplayWindow`, hysteresis overload shedding), dry-run `FirewallPlanner` (`nftables`), `PasswordVault` (Argon2id), `AuthGuardVault` (HMAC-SHA256 session tokens + RBAC), and `SentinelMetrics` (Prometheus).
- Capability-sandboxed `ComfortScriptVm` and optional Roblox `LuauSandbox` (`--features luau`).
- Runnable examples (`minimal-server`, `sandbox-game`, `https-gateway`), integration/security/second-consumer test suite, `cargo-fuzz` targets, reproducible `comfort-benches`, Docker/systemd/proxy deployment profiles, GitHub Actions CI/Security/Release workflows, ADRs, and full `mdBook` developer documentation.
