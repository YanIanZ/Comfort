# Agent Coordination — Comfort 1.2.0 Stable Qualification

Tracking sheet for the parallel agent lanes driving the 1.2.0 stable release.
Pair with `INTEGRATION_STATUS.md` (what is merged/verified vs. what is open).
Nothing here authorizes a push, merge, tag, or publication: owner approval is a
separate gate (`docs/roadmap/RELEASE_GATES.md`).

## Lanes

| Lane | Agent | Scope | Status |
|---|---|---|---|
| Architecture / integration | Principal (this session) | Branch hygiene, NEON finding disposition, coordination docs, release-gate ledger | Active |
| Performance (Carbon 4) | Carbon 4 | 20K LoadLab split-process qualification, opus reactor benchmarks | Partial (macOS host cannot produce the required Linux ARM64 evidence) |
| Security audit | NEON | Independent component review, N-01 blocker verdict | Delivered (N-01 fixed, awaiting NEON confirmation) |
| Quality / tooling | DEEPSEEK 1214 | Property/lifecycle/failure-injection tests, fuzz targets, dev tooling | Delivered (`docs/audits/DEEPSEEK_QUALITY_REPORT.md`) |

## Current work items

| ID | Item | Owner | State | Evidence |
|---|---|---|---|---|
| W-01 | Fix NEON N-01 (idempotency-cache eviction double-credit) + regression test | Principal | Done | `773fca7`, `ac7bd7d`; `crates/comfort-storage/tests/idempotency_eviction.rs` 4/4 pass; disposition note in `docs/audits/NEON_RELEASE_VERDICT.md` §5 |
| W-02 | NEON verdict confirmation (N-01 closed → APPROVED WITH DOCUMENTED LIMITATIONS) | NEON | Blocked on NEON | `docs/audits/NEON_RELEASE_VERDICT.md` §4 step 4 |
| W-03 | 20K LoadLab qualification on isolated Linux ARM64 host | Carbon 4 | Open | `docs/PROGRESS.md` qualification contract; needs the Linux guest (macOS loopback results are screening only) |
| W-04 | Wureta readiness report + downstream integration example | Principal | Done | `docs/src/wureta-readiness.md`; example compile-verified against the SDK (`cargo build` + run, exit 0) |
| W-05 | Coordination ledger (`AGENT_TASKS.md`, `INTEGRATION_STATUS.md`) | Principal | Done (this file + sibling) | `docs/coordination/` |
| W-06 | 24h soak on representative workload | Unassigned | Open | RC gate |
| W-07 | Cross-platform CI evidence on this revision | Owner | Open (S-07) | Historical PR #30 runs predate this branch |
| W-08 | Non-blocking NEON findings N-02..N-06 | Next cycle | Open | `docs/audits/NEON_RELEASE_VERDICT.md` §2 |

## Working agreements

- Branch: `perf/opus-reactor-engine` (local; ahead of `origin/main` at `14b1526`; nothing pushed).
- Every behavior change updates `CHANGELOG.md` and `docs/PROGRESS.md`; security-relevant
  changes carry a threat-model note in the commit message.
- Commit discipline: compact-then-fmt; `cargo fmt --all -- --check` and
  `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` must be
  clean before any commit lands.
- Wureta is read-only reference: never modify, migrate, or depend on it from this repo.
- No credentials, private source, player data, or proprietary assets in commits.
- The 20K objective is not "achieved" until Carbon 4 produces reproducible Linux ARM64
  evidence; do not relax the 5,000-connection public claim in the meantime.
- Owner (YanIanZ) approval is required before any public push, merge, or deployment.
