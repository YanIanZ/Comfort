# Comfort Integrity integration handoff

Local feature branch `feat/v1.2-gameplay-integrity` starts at `14b1526`. Intended for Agent 1’s 1.2 stable integration. The workspace version remains under release management. No dependency or protocol framing change.

## Release assessment

**Gameplay checks passed locally. Tick latency remains open.** In the final [paired simulation](benchmarks/2026-12-26-integrity.md), all 14 million measured intents were acknowledged. CPU time increased 3.5%, 2.8% and 1.5% at 5K, 10K and 20K. At 20K the direct slots occupied 2.75 MiB. RSS sampling was noisy. Tick p50 and p99 exceeded the 5% overhead target at 5K, as did p95 at 10K and 20K. Repeat on an uncontended host before release.

## Integration boundaries

- **Agent 1** — Keep the movement handler on `EngineState::move_intent` using the transport session, server-resolved player, and existing LoadLab little-endian action counter. Preserve the guarded call and error propagation when changing the tier driver. Acknowledgements follow acceptance. The separate [paired benchmark](benchmarks/2026-12-26-integrity.md) exercises the engine and in-process transport table. Requalify the combined release with the socket workload and record rejected actions.
- **Agent 2** — Preserve listener admission, connection limits, gateway origin policy, authentication and Shield. The only Shield addition here is `ReplayWindow::accept_ordered`. The existing unordered packet API retains its behavior. Do not trust identifiers from gameplay payloads. Bind the principal after authentication and revalidate it on payment submission.
- **Game developers** — Follow the [SDK guide](src/integrity.md) and [threat model](adr/0007-gameplay-integrity.md). Trusted simulation code is outside the client-input boundary. Despawn players when sessions close. Use a new player identity on reconnect. Retain server-only authority over teleports, knockback and respawn. Browser clients must increment movement and chat sequences.

## Local checks

- Eleven deterministic engine regressions include two identical 12,000-input traces with no hard rejection, replay and ownership, wall corrections, bounded lag credit, score saturation and decay, temporary throttling, inventory conservation, concurrent settlement retries, cleanup, state isolation across slot collisions and public player literal compatibility.
- Web loopback exercises negotiated identity, movement correction, stale chat, duplicate movement, malformed deltas and peer isolation.
- Workspace build, 121 workspace tests and doctests, formatting, strict Clippy, Rustdoc, browser JS syntax and native and web smoke checks passed. A 5-second debug LoadLab run with 100 TCP clients returned 2,342 responses, no client errors, no admission rejections and no queue drops. It **failed** the 40 ms p99 timing gate at 53.356 ms under heavy host contention. After the lookup optimization the same test passed with 2,257 responses, zero errors or drops and 22.775 ms p99. Scheduling varied between runs. Both debug runs are separate from the release-mode simulation.
- The gameplay source patch passed a read-only `git apply --check` against both the concurrent release and security worktrees. This does not test a combined build.
- Qualification is local and synthetic. The CPU and tick target is at most 5% incremental cost. The memory target is at most 16 MiB at 20,000 simulated clients. Confirm on an uncontended release host before treating these targets as release evidence. Do not infer public service capacity.

Owner approval is required before public push or merge.
