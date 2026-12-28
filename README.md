<div align="center">

# Comfort Framework

**One Engine. Any Platform.**

A lightweight, modular multiplayer game server framework powered by Rust.

[![Version](https://img.shields.io/badge/version-1.2.0--rc.1-2563eb)](CHANGELOG.md)
[![Rust](https://img.shields.io/badge/Rust-1.89%2B-orange)](Cargo.toml)
[![License: A2NC 1.0](https://img.shields.io/badge/license-A2NC--1.0-red)](LICENSE)
[![Web](https://img.shields.io/badge/Web-SDK%20Preview-0d9488)](clients/typescript)

- **Repository**: `https://github.com/YanIanZ/Comfort`
- **Version**: `1.2.0-rc.1` (HyperCore release candidate). See the [1.2 roadmap](docs/roadmap/COMFORT_1.2_ROADMAP.md).
- **License**: [A2NC 1.0](LICENSE) (custom source-available license)

[Quickstart](#quickstart) · [Architecture](#architecture) · [Performance](#performance) · [Roadmap](#roadmap) · [Documentation](#documentation)

</div>

## 1.2 qualification

The [release checklist](docs/roadmap/RELEASE_GATES.md) tracks Stable. See [migration steps](docs/src/migrating-1.2.md) for listener admission, browser clients and gameplay authority. [LoadLab](docs/src/benchmarks.md#loadlab-loopback-qualification) reached **5,000 concurrent TCP connections** across three short RC.1 loopback trials. Higher tiers remain experimental. A sustained capacity claim requires three independent ten-minute holds with every client active, followed by separate soak evidence.

## Overview

Comfort is an independent server framework and SDK for authoritative multiplayer games. It combines simulation, networking, persistence, scripting and defense-in-depth admission in a modular Rust workspace. The default deployment is a single native process; optional adapters extend it without requiring a distributed stack.

**HyperCore (1.2)** introduces a shared gameplay protocol, scheduler and memory improvements, and the first browser multiplayer preview. Comfort 2.0 aims to unify native and browser game development around the same authoritative engine.

> **Release status:** The current workspace targets 1.2.0-rc.1. Browser APIs remain previews. The RC.1 release artifacts and GitHub packages were verified in the [release qualification report](docs/audits/RELEASE_QUALIFICATION.md); changes on main after that tag require separate verification. Stable 1.2 is not yet qualified.

## Capabilities

| Area | Capabilities |
| --- | --- |
| Simulation | Authoritative ticks, worlds, spatial interest, collision, commands, dialogs and parallel world execution |
| Networking | TCP, Comfort reliable UDP, reference ENet subset, HTTPS, HTTP/2 and WebSocket |
| Comfort Bridge | Versioned binary gameplay framing, capability negotiation and structured protocol errors |
| Persistence | Embedded WAL, SQLite and optional PostgreSQL; CAS storage and idempotent economy operations |
| Security | Comfort Shield, bounded queues, rate limits, TLS 1.3, ACME, Argon2id and RBAC |
| Extensibility | Rust modules, optional Lua/Luau and capability-bounded WASM plugins |
| Web preview | TypeScript client SDK, Canvas 2D multiplayer example, chat, reconnect and touch input |
| Developer tools | Comfort CLI, deterministic testkit, LoadLab and reproducible benchmarks |

## Quickstart

Install Rust 1.89 or newer and a native C compiler/linker. Optional Luau builds also require a C++ toolchain.

```bash
git clone https://github.com/YanIanZ/Comfort.git
cd Comfort
cargo run -p comfort-example-minimal-server -- --smoke-test
```

### Run a browser multiplayer game

Run `cargo test --locked -p comfort-example-web-sandbox --test loopback_regression` to verify the [live WebSocket exchange](docs/src/SDD.md#web-preview-regression-coverage) on loopback.

```bash
cargo run -p comfort-example-web-sandbox
```

Open [http://127.0.0.1:8080](http://127.0.0.1:8080/) in two browser tabs. Use WASD, arrow keys or touch to move. The example includes a 32 × 32 tile world, chat, latency display and reconnection. The server computes player positions and validates movement input.

- [Web sandbox guide](examples/web-sandbox/README.md)
- [TypeScript SDK preview](clients/typescript)
- [Shared gameplay protocol](crates/comfort-protocol)

The example binds to loopback and uses HTTP/WS for local development. Configure TLS and WSS before remote deployment. Native/browser codec interoperability is tested; full cross-transport gameplay qualification remains separate.

### More examples

```bash
cargo run -p comfort-example-sandbox-game
cargo run -p comfort-example-https-gateway -- --smoke-test
cargo run -p comfort-example-web-sandbox -- --smoke-test
```

## Architecture

```mermaid
flowchart TD
    Native["Native clients"] --> Net["TCP / UDP / ENet"]
    Browser["Browser clients"] --> HTTP["HTTPS / WebSocket"]
    Net --> Shield["Comfort Shield & bounded admission"]
    HTTP --> Shield
    Shield --> Bridge["Comfort Bridge / gameplay protocol"]
    Bridge --> Engine["Comfort Engine / Reactor"]
    Engine --> World["Worlds / entities / spatial interest"]
    Engine --> Storage["WAL / SQLite / PostgreSQL"]
    Engine --> Modules["Rust / Lua / Luau / WASM"]
    Core["Comfort Core / SDK facade"] --- Engine
    Tools["CLI / Testkit / LoadLab"] -.-> Engine
```

Conceptual target architecture; individual adapters and examples may expose different integration paths. See [architecture documentation](ARCHITECTURE.md) and [ADRs](docs/adr/) for implementation details.

| Component | Responsibility |
| --- | --- |
| `comfort-core` | Typed IDs, configuration, errors and module lifecycle |
| `comfort-engine` | Simulation, gameplay and world execution |
| `comfort-net` | Transport, framing, buffers and fairness |
| `comfort-protocol` | Shared gameplay wire protocol |
| `comfort-security` | Admission, TLS and authentication primitives |
| `comfort-storage` | Persistence and economy contracts |
| `comfort` | Public SDK facade |

## Cargo Feature Profiles (`comfort` Facade)

| Feature / Profile | Default | Description |
| --- | --- | --- |
| `minimal` | No | Core engine, TCP/UDP, WAL storage and Shield |
| `standard` | Yes | ENet, HTTP/TLS, SQLite and Lua adapters |
| `extended` | No | `standard` plus PostgreSQL, Luau and WASM |
| `experimental` | No | Alias for `extended` |

Individual opt-in features: `enet`, `http`, `sqlite`, `postgres`, `lua`, `luau`, `wasm`, `testkit`. Use `default-features = false` to select a smaller profile.

## Performance

**5,000 concurrent TCP connections in short loopback tests.** All three [RC.1 Linux x86_64 trials](docs/benchmarks/2026-12-26-rc1-loadlab-linux-x64.md) passed this tier over 10–30 seconds. Tick p99 ranged from 12.561 to 28.044 ms, within the 40 ms test limit but above the 5.5 ms research target. Production player capacity and sustained gameplay performance remain unverified.

The following measurements come from earlier builds and separate workloads.

| Measurement | Recorded result |
| --- | ---: |
| Minimal stripped binary (1.1 baseline) | 487,856 bytes |
| Reactor median simulated tick p50 (A1) | 7.71 → 5.12 µs (−34%) |
| Peak RSS, 250-player workload (A5) | −272 KiB (−4.3%) |
| TypeScript SDK core (B1) | ~3.3 KiB gzip |
| Prior isolated Linux ARM64 LoadLab (1.1) | 5,000 concurrent TCP sessions |
| Prior LoadLab tick p99 | 5.82 ms |
| Prior LoadLab peak RSS | 92,672 KiB |
| LoadLab 2 (B2, TCP loopback) | 5,000 sessions fully held |
| RC.1 minimal stripped binary | 487,840 bytes |

A1 p99 improvement was inconclusive. Multicore scaling and per-session memory targets still need verification. Simulated sessions measure engine overhead separately from live TCP connections.

[Benchmark reports](docs/benchmarks/) · [Methodology](docs/src/benchmarks.md) · [Performance budget](docs/roadmap/PERFORMANCE_BUDGET.md)

## Roadmap

Comfort 1.3 is in development. The primary qualification target is 5,000 active connections. Experiments at 10,000–20,000 and overload research at 25,000 or more are optional. The long-term 50,000 objective carries no release gate.

Comfort 1.2 is feature-frozen. The [RC.1 tests](docs/benchmarks/2026-12-26-rc1-loadlab-linux-x64.md) measured 5,000 simultaneous TCP loopback connections for 10–30 seconds. The separate [24-hour 5K loopback run](docs/benchmarks/2026-12-27-5k-soak.md) passed on e53e33f. Independent review remains open. Longer holds and larger cohorts are qualification goals. Production player capacity remains unmeasured.

| Version | Milestone | Goals |
| --- | --- | --- |
| v1.2 | Stable Foundation | Qualify 5,000 active loopback connections for 24 hours and verify recovery |
| v1.3 | Spatial interest and replication | Qualify 5,000 active connections and optionally profile dense observer queries at 10,000 |
| v1.4 | Scheduling | Target 15,000 connections and reduce multicore tail latency |
| v1.5 | Networking | Target 20,000 connections on isolated Linux ARM64 |
| v1.6 | Production & LTS | Improve reliability, deployment and backward compatibility, and pursue production certification |
| v2.0 | Universal Game Framework | Evaluate distributed simulation at 30,000+ connections alongside the shared native and web SDK |
| v2.5 | Distributed Game Engine | Support multi-region infrastructure, distributed simulation and elastic scaling |

[HyperCore roadmap](docs/roadmap/COMFORT_1.2_ROADMAP.md) · [Progress ledger](docs/roadmap/PROGRESS.md) · [Release gates](docs/roadmap/RELEASE_GATES.md)

## Security and deployment

- Comfort Shield provides bounded admission and application-layer defenses; it cannot prevent upstream link saturation.
- Direct Comfort UDP gameplay is not encrypted. Use HTTPS for credentials and appropriate secure transport for sensitive data.
- Standard HTTP CDNs do not proxy raw UDP. Use suitable upstream L4 protection for public UDP services.
- Keep administrative endpoints isolated and configure TLS, origin validation, quotas and resource limits for production.
- Native Rust modules are trusted in-process code; scripting isolation has distinct documented boundaries.

See [security policy](SECURITY.md) and [threat model](docs/src/threat-model.md).

## Development

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-targets --all-features --locked
cargo test --workspace --doc --all-features --locked
cargo run --release -p comfort-benches
```

Supported CI targets include macOS ARM64, Linux x64/ARM64 and Windows x64. Consult the qualification ledger for evidence on specific revisions.

## Documentation

| Resource | Link |
| --- | --- |
| Developer guide | [mdBook](docs/src/SUMMARY.md) |
| Software Design Document | [Design, runtime contracts and acceptance tests](docs/src/SDD.md) |
| Architecture | [ARCHITECTURE.md](ARCHITECTURE.md) |
| Release history | [CHANGELOG.md](CHANGELOG.md) |
| Contribution guide | [CONTRIBUTING.md](CONTRIBUTING.md) |
| Code of conduct | [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) |

## License

Comfort is distributed under [A2NC 1.0 (Apache 2.0 No Claude)](LICENSE) for the portions covered by that license. A2NC retains Apache 2.0 terms with an additional restriction on Claude usage; it is custom source-available, not an unmodified Apache or OSI-approved open-source license. Existing rights granted under prior licenses and third-party dependency licenses are unaffected.

---

<div align="center">

**Comfort Framework · Powered by Comfort Engine**

Built for efficient, secure and extensible multiplayer development.

</div>
