# Integration Status — Comfort 1.2.0 Stable Qualification

## Review update, 2026-12-27

[PR #32](https://github.com/YanIanZ/Comfort/pull/32) at `588fa26` passed the
security, documentation and reproducibility workflows. [CI](https://github.com/YanIanZ/Comfort/actions/runs/52068310412)
passed all four platform suites but failed to select a release benchmark.
See [the engineering ledger](../PROGRESS.md) for local fixes and the 20K result.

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

1. **NEON confirmation of N-01 closure** — fix and regression are in; the verdict
   upgrade is NEON's call (§4 step 4 of the verdict).
2. **20K LoadLab split-process qualification** — needs the isolated Linux ARM64 host.
   The macOS host can only screen; existing x86_64 VPS baseline docs do not satisfy
   the release-gate workload contract.
3. **24h soak** on a representative workload (RC gate).
   - Two attempts on the shared macOS host produced no result. Attempt #1 failed at
     elapsed_s=960 with `[overloaded] client activity gap`; attempt #2 (launched
     2026-12-27 ~08:48, PID 87873) was gone by 12:12 with its output file lost, so no
     completion metrics were recorded. Comfort-side signals were clean both times
     (tick p99 well under 40ms, zero drops, zero admission rejections); host load
     spiked 10–13 during concurrent builds with swap pressure. Disposition: the host
     is unsuitable, not Comfort. Re-run only on a quiet/dedicated host.
4. **Cross-platform CI** — rerun the complete gate on the updated candidate (S-07).
5. **cargo deny / cargo audit re-run** on the final revision.
   - RESOLVED locally: `cargo deny check` (advisories, bans, licenses, sources all ok)
     and `cargo audit` (exit 0, 1691 advisories scanned, 263 deps) both clean on
     `b571b27`. Historical PR #30 runs predate the branch; the owner re-runs on CI
     for the cross-platform gate (S-07).
6. **Reproducible artifacts + SBOM + checksums** regeneration.
7. **Wureta readiness report + downstream integration example** (C7 follow-up).
   - RESOLVED locally: `docs/src/wureta-readiness.md` landed at `b571b27`; the
     integration example was compile-verified and executed against the public SDK
     before the report was committed.
8. **Owner approval** for push/merge/tag (unconditional).

## Known non-blocking debt

- NEON N-02..N-06 (P3/P4): gateway `admitted_total` double-count, ENet challenge
  budget reset, Shield session-bucket metric semantics, TCP accept-loop tight-loop,
  web-sandbox example auth. Next cycle.
- `durable_index_survives_restart_and_compaction` takes ~2–4 minutes in debug builds
  (32,768 individually synced appends). Deterministic, not flaky; documented in
  `docs/audits/DEEPSEEK_QUALITY_REPORT.md`.
- Public connection claim stays at the RC.1 5,000-connection loopback result until the
  20K qualification lands. Higher tiers are roadmap targets, not achievements.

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
