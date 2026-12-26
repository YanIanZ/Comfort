# Comfort v1.3 Performance Update Plan

**Owner:** implementation agent (this plan only; no source changes made here)
**Base state:** workspace v1.2.0-rc.1; 1.2 HyperCore milestones A1-A5, B1-B2, RC1 MERGED (see `docs/roadmap/PROGRESS.md`)
**Plan file:** `.kilo/plans/1798318779177-comfort-1-3-performance-plan.md`

## Goal

Prepare a v1.3 performance update using a **measurement-driven, incremental** approach: reproduce the 1.2.0-rc.1 baseline, profile to find hot functions, then apply one change at a time (listen backlog, decouple LoadLab from the server, delta/interest-based network updates, mimalloc + LTO), re-test, record numbers, and revert any change with no measurable difference.

All work must follow `AGENTS.md`: no new dependency without PR justification, deterministic tests with comfort-testkit fixtures, doc comments + examples on public API, CHANGELOG.md + docs/roadmap/PROGRESS.md updated with behavior changes, security-relevant changes need a threat-model note.

## Methodology (user-directed)

1. Profile first (`cargo flamegraph` or `perf`) before optimizing; do not optimize without knowing the hot functions.
2. Change one thing at a time; re-test and record numbers; revert if no difference.
3. Give the agent one task at a time, not everything at once.
4. Report every trial; aggregates use median; cold and warm stay separate; no production-capacity claims from local simulations.
5. Security protections stay enabled during all benchmarks; no weakened Shield protections.

## Scope (prioritized, user-directed)

| # | Area | Change | Rationale / evidence |
|---|------|--------|----------------------|
| 1 | Baseline | Reproduce 1.2.0-rc.1 numbers (tick p50/p99, Shield, FrameCodec, minimal binary, idle RSS, LoadLab 5k/7.5k) | Needed before any optimization; all trials recorded in `docs/benchmarks/` |
| 2 | Profiling | `cargo flamegraph` / `perf` on the engine tick + transport path | Find the actual hot functions before changing anything |
| 3 | Listen backlog | Raise TCP listen backlog (e.g. to 1024) | LoadLab RC.1 report showed listen backlog 128 with `ListenOverflows` rising; cheapest change matching test hints |
| 4 | LoadLab decoupling | Separate LoadLab client process from the server process | Currently one process runs both; they contend for CPU and skew numbers |
| 5 | Network | Delta/interest-based updates: combine packet sends per tick, send only changes, only to nearby players | Only nearby observers need updates; reduces per-tick bytes |
| 6 | Allocator / codegen | Try `mimalloc` and `lto = "fat"` if not already used | Easy to try; results may be small |
| 7 | Deferred (no evidence needed yet) | io_uring, clustering, sharding, LoadLab 10k/soak, cross-platform, storage I/O | Complicated; defer until profiling shows a need |

## Current performance baseline (1.2.0-rc.1, from PROGRESS.md + benchmarks)

| Dimension | 1.2.0-rc.1 measured | 1.2 budget | Source |
|---|---|---|---|
| Tick p99 warm (250p) | 5.04-6.83 us (4 clean; 60.96 us cold outlier) | <= 8.5 us p99 warm | docs/benchmarks/2026-12-25-baseline-1.1.1.md, 2026-12-25-a1-reactor.md |
| Shield throughput | 37.1-44.7M checks/s warm | >= 40M warm | PROGRESS.md Alpha.3 |
| FrameCodec | 18.3-50.4M fps | >= 48M fps | docs/benchmarks/2026-12-26-a3-nexus.md |
| Minimal binary | 487,840 B | <= 500,000 B | PROGRESS.md Alpha.3 |
| Idle RSS | 2,336 KiB | <= 2,512 KiB | PROGRESS.md Alpha.3 |
| LoadLab 5k tick p99 | 12.561 ms (4vCPU) / 28.044 ms (16vCPU) | <= 5.5 ms research target (missed) | docs/benchmarks/2026-12-26-rc1-loadlab-linux-x64.md |
| LoadLab 10k | not qualified (9,562 sessions, 438 errors, 94.743 ms p99) | experimental, document actual | same |

Note: the 5.5 ms LoadLab 5k research target was missed on all three 1.2 RC.1 trials. v1.3 treats it as a research objective, not a hard guarantee, pending new evidence.

## Performance surfaces (code locations)

- `crates/comfort-engine/src/runtime.rs` — `step_tick`, `step_worlds_parallel`, `inbound_scratch`, `activity_transitions_scratch`
- `crates/comfort-engine/src/world.rs` — `SpatialInterestGrid`, `move_and_collide`, SoA AOI `filter_entities_within_radius_soa`
- `crates/comfort-net/src/codec.rs` — `BufferPool` (Mutex-guarded `Vec<BytesMut>`), `FrameCodec` batching, `CHANNEL_BATCH_FLAG`
- `crates/comfort-net/src/transport.rs` — `TransportHub`, fair inbound polling, queue budgets, listen backlog
- `crates/comfort-security/src/shield.rs` — `ShieldEngine` admission/throttling/hysteresis (do not weaken)
- `tools/loadlab/src/main.rs` — harness tiers, client/server process coupling, listen backlog

## Milestones (ordered task list; one task at a time)

1. **Baseline reproduction** — Reproduce the 1.2.0-rc.1 baseline on this checkout; commit raw trials to `docs/benchmarks/` (all trials reported, median aggregates, cold/warm separate).
2. **Profiling** — Run `cargo flamegraph` / `perf` on engine tick + transport; record hot functions.
3. **Listen backlog** — Raise TCP listen backlog to ~1024; measure before/after; revert if no difference.
4. **LoadLab decoupling** — Separate LoadLab client from server process; re-run baseline to confirm cleaner numbers.
5. **Delta/interest network** — Combine per-tick packet sends; send only changes to nearby players; measure before/after; revert if no difference.
6. **mimalloc + LTO="fat"** — Try if not already used; measure; keep only if there's a clear win.
7. **Evidence + docs** — Before/after profiles in `docs/benchmarks/` per accepted change; update CHANGELOG.md ([Unreleased] Performance) and docs/roadmap/PROGRESS.md (v1.3 section); threat-model note if any security-protection change.
8. **Gates** — Universal gates (fmt, clippy -D warnings, tests, doc, benches, MSRV 1.89, deny/audit, minimal profile); independent review + owner approval for merge.

## Validation

- `cargo fmt --all -- --check` clean
- `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` clean
- `cargo test --workspace --all-targets --all-features --locked` green
- `cargo test --workspace --doc --all-features --locked` green
- `cargo doc --workspace --all-features --no-deps --locked` clean
- `cargo run --release -p comfort-benches` completed and recorded
- Minimal feature profile compiles + tests pass
- MSRV 1.89 check passes
- No unbounded queues/maps/buffers introduced; no `unsafe` without measured justification + review
- No weakened Shield/security protections

This plan is implementation-ready. Call `plan_exit` when you are ready to hand it to an implementation agent, or ask for refinements.
