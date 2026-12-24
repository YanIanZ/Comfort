# ADR 0001: Workspace Architecture and Dependency Layering

- **Status**: Accepted
- **Date**: 2026-12-24

## Context
Multiplayer game servers frequently degrade into monolithic codebases where transport parsing, TLS termination, game rules, database locks, and scripting callbacks are tightly tangled. Conversely, over-engineered frameworks introduce mandatory external brokers (Redis, Kafka), global mutable service locators, or excessive trait indirection.

## Decision
Comfort uses a strictly acyclic Cargo workspace with a single ergonomic public facade (`crates/comfort`):

1. `comfort-core`: Zero-I/O foundational types — generational/typed IDs, validated configuration, structured errors, bounded structured logger, deterministic module lifecycle (`Module`, `ModuleRegistry`), and core domain value types.
2. `comfort-testkit`: Deterministic clock, seeded PRNG, simulated packet network with loss/jitter/reordering, and fault-injecting storage test harnesses.
3. `comfort-net`: Bounded frame codecs, reusable buffer pools, generic TCP/UDP transports, connection table, per-session bounded channels, packet batching, and fair round-robin session scheduling.
4. `comfort-storage`: Lock-free-across-await storage traits (`KeyValueStore`, `WorldRepository`, `EconomyLedger`), idempotent double-entry economy transfers, optimistic concurrency version tokens, and CRC/SHA-256 append-only WAL crash recovery.
5. `comfort-security`: TLS certificate management (`rustls`), proxy trust & header sanitization, Shield rate limiting & overload shedding, dry-run `nftables` firewall planner, Argon2id + RBAC auth vault, and bounded-cardinality Sentinel metrics.
6. `comfort-engine`: Fixed-timestep authoritative tick runtime, graceful shutdown coordinator, chunk/tile world state, spatial hash interest manager, AABB/tile collision, player/inventory management, typed commands, declarative dialog DSL, event bus, and quest/activity state machines.
7. Optional `adapters/*` (`enet`, `http`, `sqlite`, `postgres`, `lua`): Opt-in integrations gated via Cargo features on `comfort`.

## Consequences
- Minimal deployment is a single static/native binary with zero mandatory external services.
- Downstream games depend only on `comfort` and select features (`minimal`, `standard`, `extended`).
- Zero circular dependencies and zero global mutable state.
