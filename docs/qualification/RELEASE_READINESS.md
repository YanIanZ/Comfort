# Comfort 1.2.0 Stable Release Readiness

Status: PREPARATION (not ready). This document tracks the release decision.
Reviewed 2026-12-28. Evidence from 1.3 development is tracked separately from RC.1.

## Verdict: NOT READY

Comfort 1.2.0 Stable is not declared ready. The workspace compiles and tests
pass, but compilation is not a release criterion. The blockers below must
close.

## Readiness matrix

| Dimension | State | Evidence | Gate |
|---|---|---|---|
| Correctness | GREEN | workspace tests, fmt, clippy, doc tests, rustdoc, `cargo deny`, minimal profile clean at `main` 1792ba9 | C-01..C-10 |
| Performance | AMBER | Shared-host 24h loopback passed on e53e33f. Dedicated gameplay qualification remains open. | P-01..P-09 |
| Security | AMBER | N-01 fixed and merged; independent confirmation pending; N-02..N-06 non-blocking | S-01..S-09 |
| Data integrity | AMBER | N-01 remediated with regression tests; failure drills not run at scale | D-01..D-05 |
| Operational readiness | RED | No production deployment; runbooks are preparation documents | O-01..O-09 |
| Documentation | GREEN | Production and qualification documents complete (this set) | DOC-01..DOC-05 |
| Independent review | AMBER | NEON verdict: CHANGES REQUIRED pending re-audit of `main`; N-01 fix merged | R-01 |
| Owner approval | AMBER | Owner approved PR #32 merge (merged as 1792ba9); tag/release approval still separate | R-02 |

## Release blockers (must close)

| ID | Blocker | Owner | Status |
|---|---|---|---|
| B-01 | NEON confirmation of N-01 closure | NEON | Awaiting independent confirmation |
| B-02 | 24h 5K soak on dedicated host | CARBON | Open. Shared-host evidence recorded separately. |
| B-03 | Cross-platform CI on final candidate | Owner | Passed at e53e33f. Repeat for final candidate. |
| B-04 | Reproducible artifacts + SBOM + checksums | SOL | Repeat on final candidate |
| B-05 | Production infrastructure provisioned | SOL | Pending |
| B-06 | Representative gameplay workload implemented and validated | FABLE + DEEPSEEK | Offline schedule only. Live mixed workload pending. |
| B-07 | Storage failure injection + recovery at scale | SOL | Local recovery drill only. Scale and seven days of backup evidence pending. |

## Development evidence

[CI](https://github.com/YanIanZ/Comfort/actions/runs/52301674403) and
[security checks](https://github.com/YanIanZ/Comfort/actions/runs/52301674312)
passed on d0cd4c0. The [rehearsal](https://github.com/YanIanZ/Comfort/actions/runs/52298828125)
on 5276319 reproduced 16 checksums and eight SBOMs.

Run `cargo test --locked -p comfort-storage --test loaded_restore -- --nocapture`
to interrupt a child writer after 128–256 transfers, retry through 5,000,
compact offline and replay all receipts from a copy. This checks duplicate
debits after process loss on two accounts. Power loss, multi-client contention
and the [daily key budget](../production/RESOURCE_BUDGET.md#wal-key-capacity)
remain outside this test.

## Non-blocking debt (next cycle)

- NEON N-02..N-06 (P3/P4): gateway admitted_total double-count, ENet challenge
  budget reset, Shield session-bucket metric semantics, TCP accept-loop
  tight-loop, web-sandbox example auth.
- Browser matrix beyond headless Chrome (Firefox, Safari, Edge, mobile).
- Live Postgres integration test (adapter tests are in-process).
- Full libFuzzer nightly run on the qualification host.

## Universal gate verification (2026-12-27, `main` working tree at 1792ba9)

| Gate | Result |
|---|---|
| `cargo fmt --all -- --check` | clean |
| `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` | clean |
| `cargo test --workspace --all-targets --all-features --locked` | green |
| `cargo test --workspace --doc --all-features --locked` | green |
| `cargo doc --workspace --all-features --no-deps --locked` | clean |
| `cargo run --release -p comfort-benches` | completed (single cold run: tick p99 11.46 us, FrameCodec 25.7M fps, Shield 5.68M checks/s on a loaded laptop; not a capacity claim) |
| Minimal profile (`-p comfort --no-default-features --features minimal`) | tests green |
| MSRV 1.89 (`rustup run 1.89.0 cargo check --workspace --all-features --locked`) | clean |
| `cargo audit` / `cargo deny check` | clean |
| Cross-platform CI (PR #32 at e53e33f) | 27/27 checks pass |

## Public capacity claim

Current claim: 5,000 concurrent TCP loopback connections, short holds, Linux
x86_64 (RC.1 trial). This does not establish production player capacity.
The claim stays at 5,000 or lower until the 5K qualification (this plan)
completes. 20K is a future objective (v1.5, isolated Linux ARM64).

## Owner decisions required

1. Approve the 5K production hardware profile (recommended configuration).
2. Approve the qualification host (dedicated, quiet) and budget.
3. Approve the 5K workload profile as representative.
4. Set the production deployment date after gates close.
5. Approve the public capacity claim wording.
6. Authorize push/merge/tag when all gates close.

## Next execution phase

1. CARBON + DEEPSEEK: implement the gameplay workload mix; run Phases 1-4.
2. OPUS: profile tick latency under the mixed workload; identify the 5.5 ms
   research-target gap.
3. SOL: provision the production host; execute the deployment runbook;
   run backup/restore drills.
4. FABLE: validate integrity rules and economy correctness under load.
5. NEON: confirm N-01 closure; audit the production configuration.
6. Owner: review this readiness document; approve the next phase.
