<div align="center">

# Comfort Framework

**One Engine. Any Platform.**

A lightweight, modular multiplayer game server framework powered by Rust.

[![Version](https://img.shields.io/badge/version-1.2.0--beta.1-2563eb)](CHANGELOG.md)
[![Rust](https://img.shields.io/badge/Rust-1.89%2B-orange)](Cargo.toml)
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)
[![Restriction: A2NC 1.0](https://img.shields.io/badge/Restriction-A2NC_1.0-red.svg)](LICENSE)
[![Web](https://img.shields.io/badge/Web-SDK%20Preview-0d9488)](clients/typescript)

- **Repository**: `https://github.com/YanIanZ/Comfort`
- **Version**: `1.2.0-beta.1` (HyperCore B1). See the [1.2 roadmap](docs/roadmap/COMFORT_1.2_ROADMAP.md).
- **License**: `Apache-2.0` + A2NC restriction ([`LICENSE`](LICENSE))

[Quickstart](#quickstart) · [Architecture](#architecture) · [Performance](#performance) · [Roadmap](#roadmap) · [Documentation](#documentation)

</div>

## Overview

Comfort is an independent server framework and SDK for authoritative multiplayer games. It combines simulation, networking, persistence, scripting and defense-in-depth admission in a modular Rust workspace. The default deployment is a single native process; optional adapters extend it without requiring a distributed stack.

**HyperCore (1.2)** introduces a shared gameplay protocol, scheduler and memory improvements, and the first browser multiplayer preview. Comfort 2.0 aims to unify native and browser game development around the same authoritative engine.

> **Release status:** The current workspace is 1.2.0-beta.1. Browser APIs are previews. Stable 1.2 qualification, expanded load testing and release publication are separate milestones.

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
|## Performance

Performance is measured, not assumed. The following are repository-reported results from specific historical candidates and workloads, not a fresh Beta.1 benchmark.

| Measurement | Recorded result |
| --- | ---: |
| Minimal stripped binary (1.1 baseline) | 487,856 bytes |
| Reactor median simulated tick p50 (A1) | 7.71 → 5.12 µs (−34%) |
| Peak RSS, 250-player workload (A5) | −272 KiB (−4.3%) |
| TypeScript SDK core (B1) | ~3.3 KiB gzip |
| Prior isolated Linux ARM64 LoadLab (1.1) | 5,000 concurrent TCP sessions |
| Prior LoadLab tick p99 | 5.82 ms |
| Prior LoadLab peak RSS | 92,672 KiB |

A1 p99 improvement was inconclusive; multicore scaling and per-session memory targets require further qualification. Simulated ticks and socket workloads are not directly comparable. These figures do not establish production capacity.

[Benchmark reports](docs/benchmarks/) · [Methodology](docs/src/benchmarks.md) · [Performance budget](docs/roadmap/PERFORMANCE_BUDGET.md)

## Roadmap

| Milestone | Focus | Status |
| --- | --- | --- |
| 1.2 Alpha.1–5 | Reactor, multicore, Nexus, Bridge, memory | Implemented |
| 1.2 Beta.1 | Comfort Web preview | Implemented |
| 1.2 Beta.2 | LoadLab 2, mixed transports, scaling | Planned |
| 1.2 RC.1 / Stable | Security, compatibility, soak and release | Planned |
| 1.3–1.5 | Gameplay SDK, extensibility, persistence | Planned |
| 1.6–1.8 | Adaptive runtime, web networking, distributed engine | Planned |
| 1.9–2.0 | Universal platform consolidation | Planned |

The 10,000-session LoadLab objective is experimental. WebTransport and production-grade universal gameplay are future work.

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
| Architecture | [ARCHITECTURE.md](ARCHITECTURE.md) |
| Release history | [CHANGELOG.md](CHANGELOG.md) |
| Contribution guide | [CONTRIBUTING.md](CONTRIBUTING.md) |
| Code of conduct | [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) |

## License

Comfort is currently licensed under the [Apache License 2.0](LICENSE), as declared in the workspace manifest.

The proposed **A2NC (Apache 2.0 No Claude)** license is not currently in effect. Any future adoption requires a separate licensing change, rights review and updated package metadata. Existing Apache-2.0 grants remain unaffected.

---

<div align="center">

**Comfort Framework · Powered by Comfort Engine**

Built for efficient, secure and extensible multiplayer development.

</div>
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
