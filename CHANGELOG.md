# Changelog

All notable changes to **Comfort Framework** and **Comfort Engine** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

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
