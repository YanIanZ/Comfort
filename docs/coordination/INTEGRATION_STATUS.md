# Integration Status — Comfort 1.2.0 Stable Qualification

Point-in-time snapshot: 2026-12-27, branch `perf/opus-reactor-engine` at `823028d`
(18 commits ahead of `origin/main` `14b1526`; nothing pushed). Diff against
`docs/coordination/AGENT_TASKS.md` for ownership and work items.

## Verified on this branch (local evidence)

| Area | Evidence | Result |
|---|---|---|
| Full workspace tests | `cargo test --workspace --all-features --locked` | Green (all suites pass, including the new N-01 regression) |
| Storage N-01 regression | `cargo test -p comfort-storage` (lib 5, failure_injection 6, idempotency_eviction 4, doc 1) | 16/16 pass |
| Formatting | `cargo fmt --all -- --check` | Clean |
| Strict clippy | `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` | Clean |
| Rustdoc | `cargo doc --workspace --all-features --no-deps --locked` | Clean |
| Docs gate | `tools/docs-check.sh` (python3.12) | 57 md files, 26 chapters, 3 Mermaid diagrams |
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
4. **Cross-platform CI on this revision** — historical PR #30 runs predate the branch
   (S-07, owner-dependent).
5. **cargo deny / cargo audit re-run** on the final revision.
6. **Reproducible artifacts + SBOM + checksums** regeneration.
7. **Wureta readiness report + downstream integration example** (C7 follow-up;
   `docs/src/compatibility.md` already maps the contracts).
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
