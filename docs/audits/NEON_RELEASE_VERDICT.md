# NEON Release Verdict — Comfort Framework 1.2.0 "HyperCore"

- **Auditor:** NEON (independent principal security auditor)
- **Reviewed revision:** `cf04754` on `perf/opus-reactor-engine` (source under `crates/`/`adapters/` identical to `3f91e79`)
- **Target release:** 1.2.0 stable (workspace version currently `1.2.0-rc.1`)
- **Date:** 2026-12-27

# Verdict: CHANGES REQUIRED

The release is **not approved** in its current state. Exactly one confirmed code defect blocks it: **N-01 (P2) — WAL idempotency-cache eviction double-credit**, reproduced on this revision. No P0/P1 findings were identified; everything else is green or non-blocking.

This verdict is conditional and mechanical: once N-01 is fixed with the regression test below and the local gate suite re-run, the disposition becomes **APPROVED WITH DOCUMENTED LIMITATIONS** (limitations = S-07 branch-protection evidence remains owner-dependent, and full libFuzzer nightly run was not executed on this host).

## 1. Blocking item

| ID | Severity | Item | Required change |
|---|---|---|---|
| N-01 | P2 | WAL idempotency-cache eviction re-executes stale retries → double-credit (reproduced; `crates/comfort-storage/src/lib.rs:289,300,911/971/1037`) | Persist receipts durably or return a deterministic "key expired" error on cache miss with documented window; add `crates/comfort-storage/tests/idempotency_eviction.rs` regression test |

Owner: storage maintainers. Full detail and repro: `NEON_STORAGE_INTEGRITY.md`.

## 2. Non-blocking findings (fix next cycle)

| ID | Severity | Item |
|---|---|---|
| N-02 | P3 | Gateway `admitted_total` double-counts (pre-auth + session paths) |
| N-03 | P3 | ENet challenge budget resets on `drain_outbound_datagrams` |
| N-04 | P4 | Shield session buckets not IP-bound (deliberate; document metric semantics) |
| N-05 | P4 | TCP accept-loop `continue` on persistent errors can tight-loop |
| N-06 | P4 | web-sandbox example WS handshake has no real auth (example-only) |

## 3. Evidence state at this revision

**Green (executed locally on `cf04754`):**
- `cargo fmt --check` PASS
- `cargo clippy --workspace --all-targets -- -D warnings` PASS
- `cargo build --workspace` PASS
- `cargo test --workspace` 160/0; extended 161/0; minimal 77/0; luau 7/0; wasm 4/0; postgres 3/0; sqlite 3/0; storage 6/0; security+http+enet+testkit 41/0; engine+net+protocol 66/0; cli 1/0
- `cargo audit` PASS; `cargo deny check` PASS; `tools/secret-scan.sh` PASS
- proptest `config_properties` 5 cases PASS
- Fuzz corpus smoke (41 inputs through real target logic) PASS
- `#![forbid(unsafe_code)]` workspace-wide; `panic = "abort"` release profile

**Blocked / NOT TESTED (does not qualify this revision):**
- Hosted CI and branch-protection evidence (historical S-07): owner-dependent, remains BLOCKED.
- Full libFuzzer nightly run: nightly toolchain not installed on this host; NOT TESTED. Corpus smoke was used as substitute evidence and is labeled as such.
- Live Postgres integration: no live DB in this environment; adapter tests are in-process.

**Historical documents reviewed but not treated as evidence for this revision:**
- `SECURITY_AUDIT.md` (S-01..S-12), `v1.2-shield.md` — references only.
- `PERFORMANCE_BASELINE.md` — older commits; superseded by `NEON_PERFORMANCE_VALIDATION.md`.
- `RELEASE_QUALIFICATION.md` — v1.2.0-rc.1 tag artifacts, 16 commits / 164 files behind HEAD.
- `RELEASE_GATES.md` — itself states "Independent release review remains open"; S-07 BLOCKED. This review does not change that gate's owner-dependent status.

## 4. Path to approval

1. Fix N-01 (preferred: durable receipts; alternative: deterministic expired-key error with documented window).
2. Add the eviction regression test to `crates/comfort-storage/tests/`.
3. Re-run: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo deny check && cargo audit`.
4. Confirm N-01 closed against this document; verdict then upgrades to APPROVED WITH DOCUMENTED LIMITATIONS with the two limitations in §3 recorded.

## 5. Remediation disposition (maintainer note, 2026-12-27 — not an approval)

Steps 1 and 2 are complete as of `773fca7` (with `ac7bd7d` recording the intermediate
WAL-scan approach that was reverted):

- `crates/comfort-storage/src/lib.rs` now keeps a durable append-only idempotency index
  (`CoreState.idempotency_seq`, re-emitted on compaction as `IdempotencyMarker` records so
  the index rebuilds after restart). A cache-missed key resolves through
  `resolve_stale_key`: inside the replay window it is rejected deterministically, beyond
  the window it fails with the documented `IDEMPOTENCY_KEY_EXPIRED` conflict. It never
  re-executes.
- `crates/comfort-storage/tests/idempotency_eviction.rs` implements the regression NEON
  specified: evicted credit and transfer keys cannot double-apply, the expired-key
  conflict is deterministic and documented, and the index survives restart and
  compaction. All four tests pass (`cargo test -p comfort-storage`, 2026-12-27).

This note records the fix for NEON's confirmation only. The verdict remains
**CHANGES REQUIRED** until NEON confirms closure per step 4; the S-07 branch-protection
limitation is unchanged. No merge, publish, or tag is authorized.

No merge, publish, or tag is authorized by this review. The S-07 branch-protection gate remains an owner action independent of this audit.
