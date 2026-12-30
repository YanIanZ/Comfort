# Comfort 1.2 engineering ledger

## Fortress 1.4 · 30 December 2026

The [24-hour 5K TCP loopback run](https://github.com/YanIanZ/Comfort/blob/v1.4.0/docs/benchmarks/cf14-5k-soak.md) passed.
Tick p99 regressed by 1.323 ms compared with 1.3. Real player data,
mixed network qualification and higher capacity remain separate gates.
The post-soak review corrected expired-key guidance and added a balance regression assertion. Earlier entries are historical.

Comfort 1.3.0 · [release notes and migration](https://github.com/YanIanZ/Comfort/blob/v1.3.0/docs/releases/1.3.0.md). Browser APIs remain previews. Earlier entries reflect the status at the time of testing.

## 1.3 development · 2026-12-28

- Added an offline 5K workload calculator and a 5,000-transfer WAL recovery
  test. Live mixed qualification still needs a measured key retention budget.

[Windows on 3abea56](https://github.com/YanIanZ/Comfort/actions/runs/52298740616/job/161741432973)
rejected UDP binds on TCP-selected ports with WSAEACCES. The shared-hub
fixture now reserves both sockets before connecting, retries at most 16
candidates and fails on unrelated errors. Both protocols still use the
same source address and must receive distinct sessions. Runtime unchanged.

The [four-platform rebuild](https://github.com/YanIanZ/Comfort/actions/runs/52298828125)
passed at 5276319, the same Git tree as fcabf2f. All 16 downloaded checksums
matched. Eight CycloneDX documents contained comfort-core. Only the gateway
included rusqlite. Both macOS binaries passed smoke tests. Tagged provenance
and release approval remain open.


[Desktop browser automation and native interoperability](src/SDD.md#web-preview-regression-coverage) passed at 72f16b2. Mobile devices remain untested.

[1.3 Linux 5K preflights](benchmarks/cf13-5k-soak.md) passed with fixed sessions and 250 reconnects. The separate shared-host 24-hour hold is pending.

[Linux VPS paired benchmark](benchmarks/cf13-linux-vps.md) completed 14 runs.
Tick p99 and minimal binary size remain above their objectives. The concurrent
1.2 soak is separate from 1.3 qualification.

Local follow-up to abe99b0 passed 190 workspace tests and 30 doctests,
four feature profiles, MSRV, strict Clippy, rustdoc, both dependency scans
and 800,000 final fuzz iterations. Live PostgreSQL was unconfigured.
[Shared-host benchmark evidence](benchmarks/cf13-local-gates.md) records
execution only. RC.1 status remains unchanged.

Fuzz seed 1301 exposed a noncanonical gameplay frame. Rust and TypeScript now check flags and length consistently. A loopback HTTP integration test also verifies deployment origins during WebSocket upgrade.

Added bounded ENet challenge fuzz coverage across sender changes, drains and clock rollback. Checked the browser encoder against the TypeScript upgrade. See [local gate evidence](roadmap/COMFORT_1.3_GATES.md).

Reproduced sibling file loss during WAL compaction on abe99b0. The local follow-up uses exclusive creation and retains the original handle during rename. See the [security review](audits/COMFORT_1.3_SECURITY.md). Windows replacement and power-loss behavior still need verification.

**Release held at 1.2.0-rc.1** pending [release gates](roadmap/RELEASE_GATES.md).

## 5K qualification, 2026-12-27

[ADR 0008](adr/0008-qualification-scope.md) freezes features and sets a 5,000
session loopback target for 1.2. The [Linux preflights](benchmarks/2026-12-27-5k-soak.md)
passed with and without 250 reconnects. The separate 24-hour hold passed on 28 December with 5,000 active
sessions, 11.440 ms tick p99, zero reported drops and 301 ms recovery.
All sessions and players were released.

## PR #32 review, 2026-12-27

[CI at 588fa26](https://github.com/YanIanZ/Comfort/actions/runs/52068310412)
failed to select a release benchmark. The package now sets `default-run`.
[CI at e53e33f](https://github.com/YanIanZ/Comfort/actions/runs/52078225488)
passed all four platforms and the benchmark.

The CLI test previously redirected only `CARGO_TARGET_DIR`. A global Cargo
`build-dir` keyed by workspace path left separate caches behind for each
temporary project. The test now sets `CARGO_BUILD_BUILD_DIR` too and checks
cleanup of the shared temporary directory.

The local spatial prototype overwrote unread IDs when merging runs. Regression
tests cover interleaved buckets, moves, removals, output reuse and the fallback
sort for fragmented neighborhoods.

The N-01 restart test previously used KV writes, which never evicted a ledger
receipt. It now rotates the full cache with ledger credits and reopens the
compacted file. Compaction preserves receipts in transaction order and writes
standalone balance checkpoints for accounts without cached receipts.

**Threat model.** Distinct caller keys can exhaust memory. Evicting a spent key
would allow a second mutation. Enforce a lifetime key budget on recovery and
before append, preserve replay at capacity, and reject excess keys without
changing balances. See the [storage upgrade notes](src/storage.md).

Local split-process reports cover 10-second holds at 5 Hz. The 5K, 10K and 15K
runs passed. At 20K the server processed 795,000 of 1,000,000 target frames with
146.3 ms tick p99. At 25K it dropped 326,616 frames. These runs do not qualify
20K or change the published 5K loopback claim. Independent review, isolated
qualification and a representative 24-hour soak remain open.

Local macOS verification passed 202 Rust tests including doctests with all
features, plus five subprocess isolation checks. The revised CLI fixture also
passed separately with an empty temporary directory after the run. Workspace
build, formatting, strict all-target Clippy, Rustdoc, mdBook, documentation
checks, secret scan, minimal server and the CI release benchmark passed. The
B9 comparison found zero mismatches across 2,000 queries. A separate FABLE
patch against `7a5e50b` passed all 17 gameplay correctness tests in isolation.

## M0 reconciliation, 2026-12-27

Fetched upstream main at `14b1526`. No open pull requests. Main CI 51968706044 and security 51968705911 passed on that revision. These runs predate this work. Integrated the Shield changes through `04f00fb`, Integrity through `521fa44`, and reviewed local runtime, transport and qualification changes from the release and reconciliation worktrees. Retained the idle scan guard, outbound notifications, full replay range, 128 backlog, extended tier limits and reusable event storage. Separate worktrees remain untouched. The legacy process harness still supports the existing tier interface.

Reviewed all workspace members, feature wiring, deployment limits, protocols, auth, storage, gateways, scripting adapters, client examples, releases, CI, benchmark and roadmap files. Findings are scoped to source review and the checks listed here. See [Shield review](audits/v1.2-shield.md), [Integrity decision](adr/0007-gameplay-integrity.md) and [release gates](roadmap/RELEASE_GATES.md).

| Priority | Finding | Status and acceptance |
|---|---|---|
| P0 | Release evidence for the combined candidate is missing. | Hold Stable for independent review, cross-platform CI, reproducible artifacts, authorized signing, security disposition and 24-hour soak. |
| P0 | Listener admission, bounded pre-auth traffic, replay and origin isolation must survive reconciliation. | Integrated the security branch, retained mandatory server authority and ran engine, net and security tests. |
| P1 | RC.1 recorded connect deadline failures and listen queue pressure above 5K. A single process measured both ends. | Separate the drivers. Measure errors and throughput at fixed rates. The historical cause remains open. |
| P1 | Fixed cohort joins lack teardown for replacement players and the first frame is treated as identity. | Require a bounded authenticated benchmark session, expire abandoned handshakes and verify reclamation after churn. |
| P1 | At 20 Hz the default 4,096 commands per tick serve at most 81,920 commands/s. 20K at five requests/s requires 100,000. | Preserve production defaults. Size benchmark command budget explicitly and count backlog and drops. |
| P1 | The TCP reader resets its first-frame timer on decoded data. Framing alone cannot enforce application auth. | Keep the generic echo API and enforce an absolute auth deadline for opt-in authenticated listeners. |
| P2 | Process samples conflate client and server, timer distributions mask offered-load shortfalls. | Add separate measurements and acceptance checks for completed work. |
| P2 | Original bounded rules have a shared threshold and no independent sampling or review interface. | Add bounded rule policies without sampling authoritative validation. |
| P3 | Reactor sharding, affinity, io_uring and distributed scale beyond the current target. | Defer until profiling and v1.2 acceptance. |

The 18 [backlog trials](benchmarks/2026-12-27-backlog.md) establish a scheduling constraint. With 5 ms spacing the last start is at 4,999 × 5 ms = 24,995 ms. This accounts for almost all of 25,064–25,068 ms. The 500 simultaneous cohort is a different workload. Neither establishes the cause of failed x86_64 trials.

## Experimental 1.5 qualification contract for 20K

Linux ARM64 isolated loopback, default Shield token rates and 16 connections/IP, eight sockets per source, 128 listen backlog, 20 Hz ticks. Test 1K, 5K, 10K, 15K and 20K with 25K overload. Five requests/s per participant, including gameplay, with 24–256 byte payloads. Use a separate ramp and at least five seconds of full-cohort active traffic. A short screening pass requires the full authenticated cohort, at least 95% of scheduled replies, zero unexpected errors or drops, tick p99 below 40 ms and each I/O operation within 750 ms. Record stress scenarios separately. An idle connection or a rejected action is never a successful move. Longer holds, deployment budgets and the full release matrix remain independent gates.

## Historical Comfort Integrity integration handoff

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
- NEON's N-01 storage-integrity finding (evicted idempotency key re-executes, double-credit) is fixed by a durable append-only idempotency index that survives cache eviction, restart and compaction; the four-test `idempotency_eviction.rs` regression passes. See `docs/audits/NEON_RELEASE_VERDICT.md` §5 for the maintainer disposition note awaiting NEON confirmation.
- Web loopback exercises negotiated identity, movement correction, stale chat, duplicate movement, malformed deltas and peer isolation.
- Workspace build, workspace tests and doctests, formatting, strict Clippy, Rustdoc, browser JS syntax and native and web smoke checks passed. Before the compact revision, a 5-second debug LoadLab run with 100 TCP clients returned 2,342 responses, no client errors, no admission rejections and no queue drops. It **failed** the 40 ms p99 timing gate at 53.356 ms under heavy host contention. After the lookup optimization the same test passed with 2,257 responses, zero errors or drops and 22.775 ms p99. Scheduling varied between runs. Both debug runs are separate from the release-mode simulation.
- The engine and Shield changes passed a read-only `git apply --check` against the security worktree from `14b1526` and the incremental patch against the release worktree from `faf077e`. The release driver stages its own control and differs from this branch. Keep the release driver and reconcile `--trusted-control` and `--rounds` separately. These results cover the feature branch only.
- Qualification is local and synthetic. The CPU and tick target is at most 5% incremental cost. The memory target is at most 16 MiB at 20,000 simulated clients. Confirm on an uncontended release host before treating these targets as release evidence. Do not infer public service capacity.

Owner approval is required before public push or merge.

### M4 listener and player lifecycle

Opt-in TCP authentication deadline covers reads, blocked writes and attempts to authenticate after the deadline. The existing listener interface remains available for non-game transports. Opt-in departure tracking reserves one admission slot per pending authenticated player until the game drains it. This bounds cleanup even if simulation stops. Applications verify session ownership before despawn. Tests include late marks after valid frames, idle reap, queue saturation and quota recovery.

## M1 independent LoadLab processes

The server and generator binaries share the existing codec and TransportHub. The server provisions one-use synthetic tickets with AuthGuardVault. Each authenticated participant receives a common future measurement window. Reports separate scheduling lag, join latency, per-process resources, tick time, replies and errors. The Python runner verifies the aggregate counters, retains failures and collects Linux scheduler counters. The older SQLite combined harness remains available. Windows synchronization uses a disposable detached worktree.

## 1.3 development · 2026-12-27

Local patch rehearsal from 1792ba9 covers datagram ownership, listener
retry pacing, Shield accounting and repeated WAL recovery. See
[development gates](roadmap/COMFORT_1.3_GATES.md).
Hosted qualification and release approval remain open. No version bump.

- 2ea0e65 follow-up passed 93 targeted checks including reactor fairness, datagram boundaries and activity timing. Four short socket reruns passed without concurrent builds. Earlier failures remain open. Draft PRs authorized for CI only.

- PR #46 follow-up through cde4c41. Shared TCP retry pacing, optional ENet challenge budget, serial equivalence through 128 worlds, pooled codec evidence and bounded gap traces. 117 targeted passes. R01 historical cause and R07 budgets still open. See COMFORT_1.3_GATES.md.
