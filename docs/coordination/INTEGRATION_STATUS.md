# Integration Status — Comfort 1.2.0 Stable Qualification

## Review update, 2026-12-27

[PR #32](https://github.com/YanIanZ/Comfort/pull/32) at `e53e33f` passed
[CI](https://github.com/YanIanZ/Comfort/actions/runs/52078225488),
[security](https://github.com/YanIanZ/Comfort/actions/runs/52078225453),
[docs](https://github.com/YanIanZ/Comfort/actions/runs/52078225376) and
[release builds](https://github.com/YanIanZ/Comfort/actions/runs/52078225451).
The [5K preflights](../benchmarks/2026-12-27-5k-soak.md) passed. The
24-hour loopback hold passed on 28 December.

The SOL storage implementation matches the PR at `f3d73cb`. ASTRA's lifecycle
implementation at `4635156` is present with minor comment and test differences.
FABLE at `7a5e50b` remains separate. Its `transition_player` removes the source
spatial entry before collision validation and skips the per-world player limit.
Require regression tests for both cases before integration.

## Historical snapshot at `ccfc9d6`

The following local checks predate the PR follow-up. See
[`AGENT_TASKS.md`](AGENT_TASKS.md) for ownership.

### Verified on this branch (local evidence)

| Area | Evidence | Result |
|---|---|---|
| Full workspace tests | `cargo test --workspace --all-features --locked` | Green (all suites pass, including the new N-01 regression) |
| Storage N-01 regression | `cargo test -p comfort-storage` (lib 5, failure_injection 6, idempotency_eviction 4, doc 1) | 16/16 pass |
| Formatting | `cargo fmt --all -- --check` | Clean |
| Strict clippy | `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` | Clean |
| Rustdoc | `cargo doc --workspace --all-features --no-deps --locked` | Clean |
| Docs gate | `tools/docs-check.sh` (python3.12) | 58 md files, 27 chapters, 3 Mermaid diagrams |
| Dependency audit | `cargo deny check` + `cargo audit` on `b571b27` | Both clean (advisories/bans/licenses/sources ok; 0 vulns across 263 deps) |
| Minimal server smoke | `cargo run -p minimal-server -- --smoke-test` | Pass |
| Web sandbox | `cargo test -p comfort-example-web-sandbox` | 5/5 pass |
| Integrity suite | 17 integration tests | Pass |
| Property tests | protocol 9, config 5, storage 5, inventory 7 | Pass |
| Engine lifecycle | 12 tests | Pass |
| Failure injection | 6 tests | Pass |

## Delivered reviews and audits

| Document | Verdict |
|---|---|
| `docs/audits/NEON_SECURITY_REVIEW.md` | Component review; N-01 blocking + N-02..N-06 non-blocking |
| `docs/audits/NEON_STORAGE_INTEGRITY.md` | N-01 mechanism, repro, remediation options |
| `docs/audits/NEON_RELEASE_VERDICT.md` | CHANGES REQUIRED; §5 records the N-01 fix disposition (confirmation pending) |
| `docs/audits/NEON_ARCHITECTURE_REVIEW.md`, `NEON_ANTICHEAT_REVIEW.md`, `NEON_PERFORMANCE_VALIDATION.md` | Clean |
| `docs/audits/DEEPSEEK_QUALITY_REPORT.md` | COMPLETE WITH DOCUMENTED LIMITATIONS |

## Open before Stable

1. **NEON confirmation of N-01 closure** — fix and regression are merged to
   `main` (95fe6f0/773fca7); the verdict upgrade is NEON's call (§4 step 4 of
   the verdict).
2. **Dedicated hardware** remains open. The 24-hour shared-host loopback test passed.
3. **Final candidate review** including independent review, fuzzing, browser
   coverage, public API compatibility and S-07 branch policy.
4. **Release checks** including final CI, audit, reproducible artifacts,
   checksums, SBOMs and owner approval. See [release gates](../roadmap/RELEASE_GATES.md).

## Known non-blocking debt

- NEON N-02..N-06 (P3/P4): gateway `admitted_total` double-count, ENet challenge
  budget reset, Shield session-bucket metric semantics, TCP accept-loop tight-loop,
  web-sandbox example auth. Next cycle.
- `durable_index_survives_restart_and_compaction` takes ~2–4 minutes in debug builds
  (32,768 individually synced appends). Deterministic, not flaky; documented in
  `docs/audits/DEEPSEEK_QUALITY_REPORT.md`.
- Public claims remain limited to measured loopback workloads.

## 1.3 development · 2026-12-27

Local patch rehearsal from 1792ba9 covers datagram ownership, listener
retry pacing, Shield accounting and repeated WAL recovery. See
[development gates](../roadmap/COMFORT_1.3_GATES.md).
Hosted qualification and release approval remain open. No version bump.

Reviewed source patches from 49f99a4, 3778500 and 758e086 plus QA evidence
8b35f36. Rehearsal 69b35b6 passed default workspace checks and MSRV.
No public declaration changes detected. Socket failures remain under
investigation. No remote PR, tag, merge or release authorization.

- 2ea0e65 follow-up passed 93 targeted checks including reactor fairness, datagram boundaries and activity timing. Four short socket reruns passed without concurrent builds. Earlier failures remain open. Draft PRs authorized for CI only.

- PR #46 follow-up through cde4c41. Shared TCP retry pacing, optional ENet challenge budget, serial equivalence through 128 worlds, pooled codec evidence and bounded gap traces. 117 targeted passes. R01 historical cause and R07 budgets still open. See COMFORT_1.3_GATES.md.
