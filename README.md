# Comfort Framework

**Comfort Framework**, powered by **Comfort Engine**, is an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

It delivers an authoritative simulation runtime, pre-validated TCP/UDP/ENet networking, conservation-safe WAL/SQLite/PostgreSQL storage, capability-sandboxed Lua/Luau scripting, a hardened `rustls` TLS 1.3 HTTPS gateway, and bounded anti-DDoS protection as a **single native process** with zero mandatory external services.

- **Repository**: `https://github.com/YanIanZ/Comfort`
- **Version**: `1.0.0` (qualified from `0.1.0`; see [`CHANGELOG.md`](CHANGELOG.md) and [`docs/src/progress.md`](docs/src/progress.md))
- **License**: Proposed `Apache-2.0` ([`LICENSE`](LICENSE) — pending owner approval prior to first public push)

---

## Architecture Overview

```text
+-------------------------------------------------------------------+
|               Downstream Multiplayer Game / Server                |
+---------------------------------+---------------------------------+
                                  |  use comfort::prelude::*;
+---------------------------------v---------------------------------+
|                     comfort (Public SDK Facade)                   |
+---------+---------------+-----------------+---------------+-------+
          |               |                 |               |
+---------v------+ +------v--------+ +------v--------+ +----v--------------+
| comfort-engine | |  comfort-net  | |comfort-storage| | comfort-security  |
| - Tick loop    | | - BufferPool  | | - KV CAS      | | - rustls 1.3/1.2  |
| - Worlds/AOI   | | - FrameCodec  | | - Economy     | | - ACME HTTP/ALPN  |
| - Swept AABB   | | - PacketBatch | |   Ledger      | | - CIDR Proxy Guard|
| - Inventory    | | - Fair Quantum| | - SHA-256 WAL | | - Shield LRU+TTL  |
| - Commands/DSL | | - TCP / UDP   | | - Audit Trail | | - Argon2id & RBAC |
+---------+------+ +------+--------+ +------+--------+ | - Sentinel Prom   |
          |               |                 |          +----+--------------+
          +---------------+--------+--------+               |
                                   |                        |
                          +--------v--------+               |
                          |  comfort-core   |<--------------+
                          |  IDs, Config,   |
                          |  Errors, Logger |
                          |  ModuleManager  |
                          +-----------------+

Optional Feature-Gated Adapters:
 - comfort-adapter-enet     : Stateless HMAC cookie anti-amplification + reliable/sequenced UDP
 - comfort-adapter-http     : Hyper 1.x + rustls HTTPS/WS gateway + loopback admin server
 - comfort-adapter-sqlite   : Worker-isolated bundled WAL SQLite persistence & atomic ledger
 - comfort-adapter-postgres : Async tokio-postgres with deadlock-ordered row locking
 - comfort-adapter-lua      : Fuel/memory-capped ComfortScriptVm + optional Roblox Luau VM
```

See [`ARCHITECTURE.md`](ARCHITECTURE.md) and [`docs/adr/`](docs/adr/) for full design rationale.

---

## Prerequisites & Supported Platforms

- **Rust**: `1.82+` (`stable` pinned in [`rust-toolchain.toml`](rust-toolchain.toml), `rustfmt`, `clippy`).
- **C Compiler** (*optional*): `clang`, `gcc`, or MSVC is required **only** when enabling bundled `sqlite` or `luau`. TLS uses `rustls` (OpenSSL is **never** required).
- **Platforms**:
  - **macOS (`aarch64-apple-darwin`)**: Verified locally + GitHub Actions CI.
  - **Linux (`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`)**: Configured in CI & Docker (`deploy/docker/Dockerfile`).
  - **Windows (`x86_64-pc-windows-msvc`)**: Configured in GitHub Actions cross-platform CI.

---

## Quickstart & Runnable Examples

All examples compile and self-verify out of the box with zero external daemons:

```bash
# 1. Minimal TCP server (476 KiB stripped minimal binary) — runs end-to-end client roundtrip
cargo run -p comfort-example-minimal-server -- --smoke-test

# 2. Independent 2D Tile Sandbox Game — worlds, collision, quests, scripting, dialog validation, SQLite trade
cargo run -p comfort-example-sandbox-game

# 3. Hardened TLS 1.3 HTTPS Gateway — Argon2id login, HSTS, ACME responder & loopback /readyz probe
cargo run -p comfort-example-https-gateway -- --smoke-test

# 4. Run full unit, integration, second-consumer (C7), property, fault-injection & security (S7) test suite
cargo test --workspace --all-targets

# 5. Run reproducible P0-P6 performance benchmarks
cargo run --release -p comfort-benches
```

---

## Cargo Feature Profiles (`comfort` Facade)

| Feature / Profile | Default | Description |
|---|---|---|
| `standard` | **Yes** | Enables `enet`, `http`, `sqlite`, and `lua` (`3.0 MiB` stripped gateway binary). |
| `minimal` | No | Pure-Rust core, engine, TCP/UDP, WAL storage, and Shield (`476 KiB` stripped `release-minimal`). |
| `extended` | No | `standard` + `postgres` (`tokio-postgres`) + `luau` (sandboxed Roblox Luau VM). |
| `experimental` | No | `extended` + experimental batch compute hooks. |
| `enet` | Via `standard` | Memory-safe reliable/sequenced UDP with stateless anti-amplification cookies. |
| `http` | Via `standard` | `hyper` + `tokio-rustls` HTTPS/WebSocket gateway and loopback admin API. |
| `sqlite` | Via `standard` | Bundled `WAL`-mode SQLite persistence & atomic economy ledger. |
| `postgres` | No | Async PostgreSQL persistence & deadlock-free double-entry ledger. |
| `lua` | Via `standard` | Pure-Rust fuel- and memory-bounded `ComfortScriptVm`. |
| `luau` | No | Capability-sandboxed Roblox Luau bytecode VM (`mlua`). |
| `testkit` | No | Deterministic `ManualClock`, `DeterministicRng`, `SimulatedNetwork`, `FaultInjector`. |

---

## Measured Footprint (Apple M2, `aarch64-apple-darwin`, Rust 1.99.0)

- **Stripped Minimal Binary (`release-minimal`)**: `476 KiB` (`624 KiB` standard `--release`)
- **Engine Cold Startup**: `5.29 ms`
- **Process RSS**: `2.5 MiB` idle -> `6.1 MiB` peak across full benchmark suite
- **250-Player Authoritative Tick Latency**: `p50 = 12.46 us`, `p95 = 16.33 us`, `p99 = 19.71 us`
- **`ShieldEngine` 50k-IP Churn Throughput**: `32.2M checks/sec` with bounded memory

See [`docs/src/benchmarks.md`](docs/src/benchmarks.md) for full methodology and caveats.

---

## Security Boundaries & Operational Limitations

1. **Not "DDoS-Proof" Against Link Saturation**: Comfort enforces strict memory bounds, stateless UDP cookies, rate limiting, deadlines, and hysteresis pre-auth shedding, but **no application or host firewall can stop volumetric L3/L4 floods that saturate upstream ISP/NIC bandwidth**. Pair production deployments with upstream network scrubbing.
2. **HTTPS Does Not Encrypt UDP/ENet**: `comfort-adapter-http` encrypts HTTPS and WebSocket control/login traffic via TLS 1.3/1.2. Direct UDP/ENet gameplay datagrams are cookie-authenticated against spoofing/amplification at handshake, not TLS-encrypted; transmit credentials exclusively over HTTPS.
3. **HTTP CDNs Do Not Proxy Raw UDP**: Standard HTTP reverse proxies/CDNs protect TCP `443`/`8443` only and do not protect direct UDP game ports unless paired with dedicated L4 UDP scrubbing and origin firewall rules (`deploy/`).

See [`SECURITY.md`](SECURITY.md) for vulnerability reporting and [`docs/src/threat-model.md`](docs/src/threat-model.md) for the complete S0–S8 security model.

---

## Documentation, Contributing & License

- **Developer Guide (`mdBook`)**: [`docs/src/SUMMARY.md`](docs/src/SUMMARY.md)
- **Contributing**: [`CONTRIBUTING.md`](CONTRIBUTING.md) | **Code of Conduct**: [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md)
- **License**: Proposed `Apache-2.0` ([`LICENSE`](LICENSE)).
