# NEON Performance Validation — Comfort Framework 1.2.0 "HyperCore"

- **Auditor:** NEON
- **Reviewed revision:** `cf04754` (source parity with `3f91e79`)
- **Environment:** local aarch64-apple-darwin, release profile (`panic = "abort"`, `profile.release-debug` added in working tree for loadlab).
- **Nature of this document:** independent macro-benchmark validation for release context. It does NOT supersede or qualify historical `PERFORMANCE_BASELINE.md` (which documents older commits); it is current-revision evidence.

## 1. Benchmarks executed

`benches/src/bin/opus-engine-qual.rs` (release build) — full log retained at `/tmp/opus-qual.log`:

| Bench | Scenario | p99 |
|---|---|---|
| B1 | tick (empty) | 0.33 µs |
| B3 | move, 250 players | 6.9 ms |
| B3 | move, 4000 players | 84.6 ms |
| B4 | `step_worlds_parallel`, 16 worlds / 1000 players | 227 ms |
| B6 | drain, 2000 events | 42.9 ms |
| B7 | spawn + despawn | 1.38 µs |

## 2. Interpretation

- **B1 (0.33 µs empty tick)** confirms negligible per-tick overhead when idle; the tick loop itself is not a cost center.
- **B3** scales sub-linearly in the player count tested (250 → 4000 is 16× players for ~12× p99), consistent with the engine's synchronous per-world model.
- **B4 (16 worlds / 1000 players, 227 ms p99)** is the macro upper bound; this is a throughput-oriented batch step, not a frame-time guarantee, and should be read as capacity context rather than an SLA.
- **B6 drain (2000 events, 42.9 ms p99)** bounds event-queue drain cost; the queue is bounded by design.
- **B7 (1.38 µs spawn+despawn)** confirms entity lifecycle cost is negligible per operation.

These are macro-benchmarks on a single local host with no network hop. They are useful context for capacity planning; they are not proof of production capacity, and per project rules no DDoS-proof or production-capacity claims are made from local simulations.

## 3. Load tooling

`tools/loadlab` (present in the working tree, uncommitted, additive-only): authenticated load server + generator split with cohort reporting. It was reviewed as test/bench-only tooling; it does not ship in library paths and does not alter audited source.

## 4. Verdict

Performance at `cf04754` is consistent with the architecture's design goals: bounded queues, deterministic tick, parallel world stepping, negligible idle and lifecycle costs. No performance regression or pathological scaling was observed in the executed benchmarks. This document validates the current revision's behavior as context; formal capacity/SLA claims remain out of scope for a local audit.

Historical `PERFORMANCE_BASELINE.md` remains a separate record for its own commits and was not used as evidence here.
