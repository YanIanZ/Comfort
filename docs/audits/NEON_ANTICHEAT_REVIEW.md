# NEON Anticheat Review — Comfort Framework 1.2.0 "HyperCore"

- **Auditor:** NEON
- **Reviewed revision:** `cf04754` (source parity with `3f91e79`)
- **Scope:** `crates/comfort-engine/src/integrity.rs`, engine tick/movement paths, Shield admission interplay, net-level rate limiting, ENet challenge budget.

## 1. Anticheat architecture

The anticheat surface is concentrated in `crates/comfort-engine/src/integrity.rs`:

- **`ActionState`** — per-player action tracking fed by the simulation.
- **`Integrity::inspect`** — the inspection entry point evaluating action state for anomalies.
- **Replay detection** — flags repeated identical action sequences.
- **Throttling** — bounds action rates per player within a window.

All structures are bounded; inspection is deterministic and synchronous inside the tick, so results are reproducible for a given input sequence. No unbounded queues or maps were found in the integrity path.

## 2. Trusted-path movement

`move_player` on the trusted (server-authoritative) path deliberately bypasses `Integrity::inspect`. This is documented in ADR 0007 and reviewed as correct: the server is the authority for trusted movement, and inspecting the server's own decisions would be redundant work on the hot path. Untrusted client-proposed movement goes through validation before reaching the engine.

This is not a finding.

## 3. Rate limiting layers

Defense in depth, reviewed at each layer:

| Layer | Mechanism | Verdict |
|---|---|---|
| Connection admission | Shield admission limits (session buckets, replay windows) | Pass; see N-04 note on IP semantics |
| Frame rate | `comfort-net` session debt-based limiter (bounded connection table) | Pass |
| ENet challenges | Challenge budget with queue bound | Pass with N-03 edge: budget resets on `drain_outbound_datagrams`, so enforcement is per-drain-interval, not strictly per-window. Exploitable only by a caller draining in a tight loop; recommended follow-up, not a blocker. |
| Engine actions | `Integrity` throttling + replay detection | Pass |

## 4. Findings

No P0–P2 anticheat findings. Anticheat-relevant notes carried in NEON_SECURITY_REVIEW.md:

- **N-03 (P3)** — ENet challenge budget reset-on-drain.
- **N-04 (P4)** — Shield session buckets not IP-bound (deliberate; metric semantics only).

## 5. Verification

- `cargo test -p` engine + net + protocol suites: 66/0 pass on this revision.
- Engine behavior under fuzz: `fuzz_gameplay_decode` target exercises the gameplay decode path; corpus roundtrip fix in the working tree (additive, uncommitted) corrected a re-encode roundtrip bug in the harness itself, not in production code.
- Full libFuzzer nightly run: NOT RUN (no nightly toolchain installed). Corpus smoke test (39 frame-codec + 2 ENet datagram inputs through real logic) passed. This is substitute evidence, marked as such.

## 6. Verdict

The anticheat layer is fit for purpose for this release: deterministic, bounded, layered with Shield and net-level limiting, and its documented trusted-path exception is sound. The N-03 edge is a hardening item for the next cycle, not a release blocker.
