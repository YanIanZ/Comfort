# NEON Architecture Review — Comfort Framework 1.2.0 "HyperCore"

- **Auditor:** NEON
- **Reviewed revision:** `cf04754` (source identical to `3f91e79` under `crates/` and `adapters/`; delta is test/bench/fuzz only)
- **Scope:** crate topology, dependency direction, runtime model, error handling, configuration, boundary design, and operational posture.

## 1. Crate topology

Workspace layout, reviewed bottom-up:

| Layer | Crates | Depends on |
|---|---|---|
| Foundation | `comfort-core` | (leaf) |
| Security | `comfort-security` (Shield) | core |
| Networking | `comfort-net` | core, security |
| Simulation | `comfort-engine` | core |
| Persistence | `comfort-storage` | core |
| Protocol | `comfort-protocol` | core, net |
| Facade | `comfort` | all of the above |
| Adapters | `http`, postgres, sqlite, ENet, Lua, WASM | facade-facing traits |
| Tooling | `testkit`, benches, fuzz, `tools/loadlab`, `tools/secret-scan.sh` | as needed |

Dependency direction is acyclic and layered; the facade crate is the only integration point, and adapters consume traits rather than concrete implementations. No adapter reaches into another adapter's internals. This is a clean hexagonal boundary and held up under review.

Notable structural properties verified in source:

- `#![forbid(unsafe_code)]` is enforced in every crate — the entire workspace contains no unsafe blocks.
- Release profile sets `panic = "abort"`, so panic-as-error-path assumptions are uniform; no code relies on unwind-based recovery.
- `rust-version = 1.89` declared at the workspace level.

## 2. Runtime model

- Single-threaded-per-world simulation with a parallel `step_worlds_parallel` path in the engine (bench B4 exercises 16 worlds / 1000 players; see NEON_PERFORMANCE_VALIDATION.md).
- Shared state in storage is guarded by a mutex whose poisoning is recovered via `into_inner()` with explicit in-variant recovery rather than propagating lock poisoning as a hard failure — reviewed, acceptable for an embedded embedded-WAL model, since every mutation is WAL-journaled and replayable.
- Async boundaries are kept to adapters (HTTP, Postgres); the engine core is synchronous, which keeps tick determinism auditable. Good.

## 3. Error handling

- Single `ComfortError` taxonomy with `ComfortResult` throughout; no `unwrap()`/`expect()` in library paths surfaced in review (tests aside).
- Error variants are bounded and non-generic; storage maps serialization and IO failures into explicit variants rather than stringly errors, with `ComfortError::storage(format!...)` used sparingly and only at boundaries.
- Overflow paths (`checked_add` on balances) map to `limit_exceeded` rather than wrapping — correct for an economy.

## 4. Configuration

- `comfort-core` config parsing is fully bounded: numeric ranges validated, AABBs validated, no unbounded collections. Property tests (`config_properties`, 5 cases via proptest) pass on this revision — these were added in `cf04754` and directly exercise config invariant edges.
- No configuration path accepts raw shell, SQL, or path traversal surface in the reviewed set.

## 5. Boundaries and trust model

- **Shield** (`comfort-security`) is the single admission authority: rate limits, replay windows, session buckets, firewall generation. Adapters consult Shield rather than implementing their own admission logic. Correct concentration of security policy.
- **Engine integrity** (`comfort-engine/src/integrity.rs`) is the anticheat authority; trusted-path movement bypass is explicitly documented in ADR 0007 as server-authoritative, reviewed and agreed.
- **Storage** is the idempotency authority for the economy; the N-01 defect (see NEON_STORAGE_INTEGRITY.md) is a bounded-window flaw in that authority, not a boundary leak.
- Sandboxes (Lua/WASM) are deny-by-default capability systems with fuel/memory/output budgets; plugin registry is deny-by-default and bounded. No host-function surface grants unreviewed capabilities.
- TLS config disables early data and bounds ACME stores; remote Postgres requires TLS.

## 6. Operational posture

- Observability: bounded-cardinality metrics (no label explosion); audit log in storage is bounded (8,192 entries) with the same eviction caveat class as N-01 but for audit visibility, not money — noted, not a finding.
- Load testing: `tools/loadlab` (uncommitted, additive) provides authenticated server + cohort generators; `benches/src/bin/opus-engine-qual.rs` provides macro benchmarks. Both are test/bench-only and do not ship in library paths.
- CI/branch protection: historical S-07 remains owner-dependent and BLOCKED; no hosted-CI evidence was available to this audit. The workspace quality gates (fmt/clippy/deny/audit/secret-scan/tests) all pass locally on `cf04754`.

## 7. Architecture verdict

The architecture is sound for its stated scope: strict layering, single security authority, no unsafe, bounded everything, deterministic engine core. The one architectural-level debt is the embedded WAL's in-memory idempotency cache (A-05 / N-01), which is an integrity defect at the storage boundary rather than a design flaw — but it must be resolved or explicitly windowed before a stable economy release.

Existing `docs/audits/ARCHITECTURE_AUDIT.md` (A-01..A-09) was reviewed as historical reference; its A-05 observation is re-confirmed live at this revision and elevated to finding N-01 in this review. No other A-item was found to have regressed.
