# Comfort Integrity integration handoff

Local feature branch `feat/v1.2-gameplay-integrity` starts at `14b1526`. Intended for Agent 1’s 1.2 stable integration. The workspace version remains under release management. No dependency or protocol framing change.

## Release assessment

**Local gameplay checks passed. Combined release qualification remains open.** The [latest benchmark](benchmarks/2026-12-27-integrity-small.md) separates guarded input cost from simulation changes. It retains the earlier [compact](benchmarks/2026-12-27-integrity.md) and [dense](benchmarks/2026-12-26-integrity.md) comparisons for context.

## Shared block keys (2026-12-27)

The latest action state occupies 40 bytes on arm64. The sequential 20K allocation regression counts 838,976 bytes including full telemetry, eight rules and account bindings. A block shares the base player ID and tracks occupancy in a bitmap. A mixed block records all keys. Live collisions remain separate. Despawn clears the account, cursor, score and timers. The timing study covers simulated movement. The 1 MB target applies to sequential guard data. Allocator overhead, sparse IDs and process RSS need separate headroom. Nine paired rounds at 20K measured median RSS +0.860 MiB, relative CPU +0.59% and tick p99 +2.91% against the original engine. The same-engine trusted control gave +0.55% relative CPU. The projected increase at 20 Hz was 0.03% of one core. The stricter 0.1% relative CPU target was missed. The final candidate accepted all 126 million measured moves across all three tiers.

## Compact revision (2026-12-27)

At `faf077e`, the engine allocated blocks of up to 256 slots on demand and released their storage when empty. At that revision `ActionState` occupied 48 bytes. The account binding reuses the nonzero ID invariant. Direct table allocations for 20K sequential IDs fell from 2.75 MiB to 1.083 MiB on arm64. `Integrity::with_history` supports zero to 256 events. Zero keeps mandatory checks and counters without an event queue. `register_history_rule` exposes movement credit and action counts under the shared eight-rule cap. `inspect` returns typed rejections without allocating an error string.

Tests cover block reclamation, zero-history allocation, a 65,535-tick cooldown and ordered/unordered replay agreement. A separate restricted sandbox reported "Operation not permitted" on loopback bind. The local workspace run passed the gateway, sandbox, libenet, CLI and transport checks, and a subsequent loopback rerun passed all five tests.

## Integration boundaries

- **Agent 1** — Keep the movement handler on `EngineState::move_intent` using the transport session, server-resolved player, and existing LoadLab little-endian action counter. Preserve the guarded call and error propagation when changing the tier driver. Acknowledgements follow acceptance. The separate [paired benchmark](benchmarks/2026-12-27-integrity-small.md) exercises the engine and in-process transport table. Requalify the combined release with the socket workload and record rejected actions.
- **Agent 2** — Preserve listener admission, connection limits, gateway origin policy, authentication and Shield. Keep `OrderedReplay::is_fresh` shared between the engine and `ReplayWindow::accept_ordered`. The unordered packet API retains its bitmap behavior. Do not trust identifiers from gameplay payloads. Bind the principal after authentication and revalidate it on payment submission.
- **Game developers** — Follow the [SDK guide](src/integrity.md) and [threat model](adr/0007-gameplay-integrity.md). Trusted simulation code is outside the client-input boundary. Despawn players when sessions close. Use a new player identity on reconnect. Retain server-only authority over teleports, knockback and respawn. Browser clients must increment movement and chat sequences.

## Local checks

- Seventeen integrity integration tests and three storage regressions include two identical 12,000-input traces with no hard rejection, replay and ownership, wall corrections, bounded lag credit, score saturation and decay, temporary throttling, inventory conservation, concurrent settlement retries, cleanup, state isolation across slot collisions and public player literal compatibility.
- Web loopback exercises negotiated identity, movement correction, stale chat, duplicate movement, malformed deltas and peer isolation.
- Workspace build, workspace tests and doctests, formatting, strict Clippy, Rustdoc, browser JS syntax and native and web smoke checks passed. Before the compact revision, a 5-second debug LoadLab run with 100 TCP clients returned 2,342 responses, no client errors, no admission rejections and no queue drops. It **failed** the 40 ms p99 timing gate at 53.356 ms under heavy host contention. After the lookup optimization the same test passed with 2,257 responses, zero errors or drops and 22.775 ms p99. Scheduling varied between runs. Both debug runs are separate from the release-mode simulation.
- The engine and Shield changes passed a read-only `git apply --check` against the security worktree from `14b1526` and the incremental patch against the release worktree from `faf077e`. The release driver stages its own control and differs from this branch. Keep the release driver and reconcile `--trusted-control` and `--rounds` separately. These results cover the feature branch only.
- Qualification is local and synthetic. The CPU and tick target is at most 5% incremental cost. The memory target is at most 16 MiB at 20,000 simulated clients. Confirm on an uncontended release host before treating these targets as release evidence. Do not infer public service capacity.

Owner approval is required before public push or merge.
