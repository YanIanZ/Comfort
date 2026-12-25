# Comfort Framework

**Comfort Framework**, powered by **Comfort Engine**, is an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

It provides an authoritative simulation runtime, TCP and UDP transports, WAL/SQLite/PostgreSQL adapters, opt-in scripting, a TLS 1.3 HTTPS gateway and bounded traffic admission. The default deployment runs as a single native process.

- **Repository**: `https://github.com/YanIanZ/Comfort`
- **Version**: `1.1.1` (current stable patch of 1.1). See the [1.1 qualification roadmap](docs/roadmap/COMFORT_1.1_ROADMAP.md).
- **License**: `Apache-2.0` + A2NC restriction ([`LICENSE`](LICENSE))

---

## Architecture Overview

```mermaid
flowchart TD
    Game["Downstream Multiplayer Game / Server"] -->|"use comfort::prelude::*"| Facade["comfort (Public SDK Facade)"]

    Facade --> Engine["comfort-engine<br/>Tick Loop, Worlds, AOI, Collision, Commands, Dialogs"]
    Facade --> Net["comfort-net<br/>BufferPool, FrameCodec, Batching, Quantum Fairness, TCP/UDP"]
    Facade --> Storage["comfort-storage<br/>CAS KeyValueStore, Idempotent EconomyLedger, SHA-256 WAL"]
    Facade --> Security["comfort-security<br/>rustls Hot-Reload, ACME, CIDR Proxy, Shield, Argon2id, RBAC, Sentinel"]

    Facade -.->|"feature: enet"| AdapterEnet["comfort-adapter-enet<br/>Stateless HMAC Cookies & Reliable UDP"]
    Facade -.->|"feature: http"| AdapterHttp["comfort-adapter-http<br/>Hyper + rustls HTTPS/WS & Loopback Admin"]
    Facade -.->|"feature: sqlite"| AdapterSqlite["comfort-adapter-sqlite<br/>Worker-Isolated WAL SQLite"]
    Facade -.->|"feature: postgres"| AdapterPg["comfort-adapter-postgres<br/>Async PostgreSQL & Ordered Locks"]
    Facade -.->|"feature: lua / luau"| AdapterLua["comfort-adapter-lua<br/>Fuel, Memory & Subprocess Sandboxed Scripting"]
    Facade -.->|"feature: wasm"| AdapterWasm["comfort-adapter-wasm<br/>wasmi Fuel & Linear-Memory WASM Sandbox"]
    Facade -.->|"feature: testkit"| Testkit["comfort-testkit<br/>ManualClock, DeterministicRng, SimulatedNetwork"]

    AdapterEnet --> Net
    AdapterHttp --> Security
    AdapterHttp --> Net
    AdapterSqlite --> Storage
    AdapterPg --> Storage
    AdapterLua --> Engine
    AdapterWasm --> AdapterLua

    Engine --> Net
    Engine --> Storage
    Engine --> Security

    Net --> Core["comfort-core<br/>Typed IDs, Validated Config, Structured Errors, BoundedLogger, ModuleManager"]
    Storage --> Core
    Security --> Core
    Engine --> Core
    Testkit --> Core
```

### Defense-in-Depth Admission & Tick Pipeline

```mermaid
flowchart LR
    Client["Untrusted Client<br/>(TCP / UDP / HTTPS / WS)"] --> FW["Firewall Fallback &<br/>Concurrency Semaphore"]
    FW --> PreVal["Zero-Prealloc Header Guard<br/>& UDP HMAC Cookie / Proxy CIDR"]
    PreVal --> Shield["Comfort Shield<br/>Bounded LRU+TTL & Hysteresis"]
    Shield --> Queue["Bounded Session Queue &<br/>Quantum Fair Scheduler"]
    Queue --> Tick["ComfortEngine::step_tick<br/>Authoritative Worlds & Modules"]
    Tick --> Persist["Async Persistence<br/>WAL / SQLite / PostgreSQL"]
```

See [`ARCHITECTURE.md`](ARCHITECTURE.md) and [`docs/adr/`](docs/adr/) for full design rationale.

---

## Prerequisites & Supported Platforms

- **Rust**: `1.89+` (`stable` selected in [`rust-toolchain.toml`](rust-toolchain.toml), `rustfmt`, `clippy`).
- **Native toolchain**: Install your platform C compiler and linker for `ring`. Bundled SQLite also uses C, and Luau uses C++. TLS uses `rustls` with the ring backend.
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
| `minimal` | No | Core, engine, TCP/UDP, WAL storage, and Shield (`476 KiB` stripped `release-minimal`). |
| `extended` | No | `standard` + `postgres` (`tokio-postgres`) + `luau` (sandboxed Roblox Luau VM) + `wasm` (`wasmi` WebAssembly plugin sandbox). |
| `experimental` | No | Alias for `extended`. |
| `enet` | Via `standard` | Comfort reliable/sequenced UDP with stateless anti-amplification cookies. The same crate exposes the separate `Enet13Host` API for the reference ENet subset. |
| `http` | Via `standard` | `hyper` + `tokio-rustls` HTTPS and HTTP/2 gateway with RFC 8555 ACME lifecycle, WebSocket upgrades (`wss://`), and a loopback admin API. |
| `sqlite` | Via `standard` | Bundled `WAL`-mode SQLite persistence & atomic economy ledger. |
| `postgres` | No | Async PostgreSQL persistence with verified TLS (`tokio-postgres-rustls`) and ordered account locking. |
| `lua` | Via `standard` | Pure-Rust fuel- and memory-bounded `ComfortScriptVm`, bounded `PluginRegistry`, and out-of-process `SubprocessPluginSandbox`. |
| `luau` | No | Capability-sandboxed Roblox Luau bytecode VM (`mlua`). |
| `wasm` | No | Capability-sandboxed WebAssembly plugin runtime (`wasmi` 2.0, zero-WASI deny-by-default imports). |
| `testkit` | No | Deterministic `ManualClock`, `DeterministicRng`, `SimulatedNetwork`, `FaultInjector`. |

---

## Historical Measurements (Apple M2, `aarch64-apple-darwin`, Rust 1.99.0)

- **Stripped Minimal Binary (`release-minimal`)**: `476 KiB` (`624 KiB` standard `--release`)
- **Engine Startup Sample**: `5.29 ms`
- **Process RSS**: `2.5 MiB` idle -> `6.1 MiB` end-of-workload sample
- **Simulated 250-Player Tick Latency**: `p50 = 12.46 us`, `p95 = 16.33 us`, `p99 = 19.71 us`
- **`ShieldEngine` 50k-IP Churn Throughput**: `32.2M checks/sec` with bounded memory

See [`docs/src/benchmarks.md`](docs/src/benchmarks.md) for full methodology and caveats.

---

## Security Boundaries & Operational Limitations

1. **Not "DDoS-Proof" Against Link Saturation**: Comfort bounds configured queues and applies stateless UDP cookies, rate limits, deadlines, and hysteresis pre-auth shedding, but **no application or host firewall can stop volumetric L3/L4 floods that saturate upstream ISP/NIC bandwidth**. Pair production deployments with upstream network scrubbing.
2. **Direct UDP gameplay is unencrypted**: `comfort-adapter-http` encrypts its own HTTP traffic. The Comfort UDP handshake uses cookies for address validation. Send credentials over HTTPS.
3. **HTTP CDNs Do Not Proxy Raw UDP**: Standard HTTP reverse proxies/CDNs protect TCP `443`/`8443` only and do not protect direct UDP game ports unless paired with dedicated L4 UDP scrubbing and origin firewall rules (`deploy/`).

See [`SECURITY.md`](SECURITY.md) for vulnerability reporting and [`docs/src/threat-model.md`](docs/src/threat-model.md) for the complete S0–S8 security model.

---

## Documentation, Contributing & License

- **Developer Guide (`mdBook`)**: [`docs/src/SUMMARY.md`](docs/src/SUMMARY.md)
- **Contributing**: [`CONTRIBUTING.md`](CONTRIBUTING.md) | **Code of Conduct**: [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md)
- **License**: `Apache-2.0` + A2NC restriction ([`LICENSE`](LICENSE)).
