# Introduction

**Comfort Framework**, powered by **Comfort Engine**, is an independent, lightweight, memory-safe multiplayer game server framework written in Rust.

It is designed from first principles around five engineering commitments:

1. **Single Native Process Deployment**: Boot an authoritative simulation loop, TCP/UDP/ENet transport, embedded WAL/SQLite persistence, hardened `rustls` HTTPS gateway, and loopback Prometheus metrics endpoint as one native binary—zero mandatory Redis, Node.js, Python, or external message brokers.
2. **Bounded Everything**: Every socket read buffer, frame decoder, per-session queue, HTTP header/body stream, WebSocket frame, rate-limiter hash table, and script sandbox enforces explicit compile- and config-time memory and deadline bounds.
3. **Defense-in-Depth Networking (`S0–S8`)**: Built-in TLS 1.3 / 1.2 termination with atomic zero-downtime certificate hot-reload, ACME HTTP-01 and TLS-ALPN-01 challenge responders, spoof-resistant reverse-proxy CIDR validation, stateless HMAC UDP anti-amplification cookies, NAT-aware `/24` & `/64` token-bucket rate limiters, hysteresis overload shedding, Argon2id password hashing, and deny-by-default RBAC.
4. **Conservation-Safe Persistence (`C4`)**: Lock-free-across-`.await` `KeyValueStore` and double-entry `EconomyLedger` traits with `IdempotencyKey` replay protection, optimistic `VersionToken` compare-and-swap, SHA-256 checksummed WAL crash recovery, bundled SQLite (`WAL` mode), and optional deadlock-ordered PostgreSQL.
5. **Ergonomic Public Facade (`comfort`)**: Build complete multiplayer games importing a single crate (`use comfort::prelude::*;`) and opt into adapters (`enet`, `http`, `sqlite`, `postgres`, `lua`, `luau`) via Cargo feature profiles (`minimal`, `standard`, `extended`).

## HyperCore 1.2

The 1.2.0-rc.1 workspace includes deterministic world scheduling, pooled UDP receive buffers, lazy inventory storage and a shared gameplay protocol. [Comfort Web](web.md) introduces a browser multiplayer example and TypeScript SDK preview. The release candidate adds gateway hardening and experimental LoadLab 2 results. Stable qualification remains pending. Current Comfort-owned distributions use [A2NC 1.0](https://github.com/YanIanZ/Comfort/blob/main/LICENSE) for covered portions; previously granted rights and third-party licenses remain unaffected. The long-term goal is one authoritative engine for native and web games.
