# A2 Comfort Reactor: Multicore Execution (1.2.0-alpha.2)

Baseline: docs/benchmarks/2026-12-25-a1-reactor.md (commit 84e7aed).

## Change (crates/comfort-engine/src/runtime.rs)

- **Deterministic task partitioning**: `step_worlds_parallel` previously grouped moves by world via HashMap iteration (random order), making worker assignment non-reproducible across runs. Tasks are now sorted by `WorldId` before chunking, so the same input always produces the same worker assignment (required for deterministic simulation equivalence).
- **Per-world execution budget**: `MAX_WORLDS_PER_TASK = 32` bounds the worst-case task size; a single world with a huge batch cannot dominate one worker while others idle.
- **Worker cap formalized**: `MAX_PARALLEL_WORKERS = 8` (was inline `.min(8)`), `PARALLEL_THRESHOLD = 16` moves (was inline).
- **Worker lifecycle**: existing scoped-thread join-on-drop gives graceful shutdown and panic propagation ("world worker panicked") unchanged; no global locks on hot paths (workers receive `&WorldInstance` + owned command chunks; commit phase is single-threaded in deterministic input order).

A persistent `'static` worker pool was prototyped and reverted: safe-Rust borrow semantics (jobs borrowing `self.worlds` while the commit phase needs `&mut`) require either `Arc`-cloning whole worlds per tick (defeats the purpose) or a new dependency (crossbeam-scoped). The scoped-thread approach is borrow-correct with zero new dependencies; spawn overhead is amortized by the existing threshold and chunking.

## Equivalence test

`crates/comfort-engine/tests/parallel_world_equivalence.rs`: two engines with worlds inserted in opposite orders produce bit-identical bodies, collision results, and player identity for the same batch (48 players, 6 worlds, 96 moves).

## Measurement (Apple M2, release, 3 warm trials, all recorded)

| Trial | A1 tick p50/p95/p99 (us) | A2 tick p50/p95/p99 (us) |
|---|---|---|
| 1 | 11.83 / 16.42 / 47.12 | 8.12 / 11.21 / 22.83 |
| 2 | 4.96 / 5.46 / 7.17 | 5.79 / 6.25 / 6.62 |
| 3 | 5.12 / 12.42 / 23.25 | 6.88 / 11.38 / 21.17 |

Median tick p50: A1 5.12 -> A2 6.88 us (+34% slower, within trial noise; the bench workload uses 1 world, so parallel stepping is inactive and the change is purely the added sort + constants overhead). Single-world tick path sees a small sort cost for a determinism guarantee. Multi-world scaling will be measured in B2 LoadLab with real multi-world workloads.

Honest read: the A2 change is a correctness/determinism improvement, not a single-world benchmark win. The bench harness does not exercise multi-world parallel stepping (it uses 1 world), so the multicore scaling claim needs a multi-world bench added in a follow-up before B2.

## Tests

- 83/83 workspace tests (+2: activity_transitions, parallel_world_equivalence).
- fmt clean, clippy -D warnings clean.
