# Progress Ledger

Statuses: DONE / REVIEW / PARTIAL / BLOCKED / UNVERIFIED.
Evidence links point to tests, docs or commits in this repository.

## C0-C9 framework roadmap

| Milestone | Status | Evidence |
|-----------|--------|----------|
| C0 audit, provenance, threat model, repo bootstrap | PARTIAL | this repo; docs/src/threat-model.md (draft) |
| C1 workspace, config, lifecycle, errors, logging, testkit, minimal server | PARTIAL | crates/comfort-core, examples/minimal-server |
| C2 engine runtime, scheduler, transport, bounded queues, shutdown | PARTIAL | crates/comfort-engine, crates/comfort-net |
| C3 world/tile/chunk, sessions, inventory, item registry | UNVERIFIED | planned |
| C4 storage, economy, idempotency, crash recovery | PARTIAL | crates/comfort-storage |
| C5 commands, dialogs, events, scripting | UNVERIFIED | planned |
| C6 HTTPS gateway + Shield S0-S8 | PARTIAL | crates/comfort-security |
| C7 second consumer, SDK ergonomics | UNVERIFIED | planned |
| C8 docs site, deployment profiles, CI | PARTIAL | .github/workflows/ci.yml |
| C9 benchmark, fuzz, review, release qualification | UNVERIFIED | planned |

## S0-S8 security and networking

| Milestone | Status | Evidence |
|-----------|--------|----------|
| S0 threat model | PARTIAL | docs/src/threat-model.md (draft) |
| S1 TLS (rustls) | PARTIAL | crates/comfort-security/src/tls.rs |
| S2 gateway hardening | PARTIAL | crates/comfort-security/src/gateway.rs |
| S3 Shield rate limiting | PARTIAL | crates/comfort-security/src/shield.rs |
| S4 firewall integration | BLOCKED | needs Linux nftables; cross-platform fallback planned |
| S5 Auth/Guard/Vault | PARTIAL | crates/comfort-security/src/auth.rs |
| S6 Sentinel/Pulse metrics | PARTIAL | crates/comfort-engine/src/metrics.rs |
| S7 verification suite | UNVERIFIED | planned |
| S8 operations runbooks | PARTIAL | docs/src/operations.md (draft) |

## P0-P6 polyglot optimization

| Milestone | Status | Evidence |
|-----------|--------|----------|
| P0 baseline measurements | UNVERIFIED | planned |
| P1 scheduler/buffer optimization | UNVERIFIED | planned |
| P2 Zig SIMD | BLOCKED | no measured hotspot yet |
| P3 Lua/Luau/WASM sandbox | BLOCKED | adapters planned, not implemented |
| P4 wgpu compute | BLOCKED | experimental, not scheduled |
| P5 TS dashboard / Python tooling | BLOCKED | separate deliverable, later |
| P6 release profiles | PARTIAL | Cargo.toml profiles |

## Notes

- Windows CI: planned (needs runner validation).
- ACME: planned, staging tests only.
- ENet adapter: planned behind feature flag.
