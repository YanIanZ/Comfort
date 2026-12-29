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
| Production prep | ASTRA 6.3 (orchestration) | 5K production plan, hardware profile, deployment/ops runbooks, qualification criteria | Delivered (docs/production/, docs/qualification/) |

## Current work items

| ID | Item | Owner | State | Evidence |
|---|---|---|---|---|
| W-01 | Fix NEON N-01 (idempotency-cache eviction double-credit) + regression test | Principal | Done | `773fca7`, `ac7bd7d`; `crates/comfort-storage/tests/idempotency_eviction.rs` 4/4 pass; disposition note in `docs/audits/NEON_RELEASE_VERDICT.md` §5 |
| W-02 | NEON verdict confirmation (N-01 closed → APPROVED WITH DOCUMENTED LIMITATIONS) | NEON | Blocked on NEON | `docs/audits/NEON_RELEASE_VERDICT.md` §4 step 4 |
| W-03 | 20K isolated Linux ARM64 experiment | Carbon 4 | Deferred to 1.5 | [ADR 0008](../adr/0008-qualification-scope.md) |
| W-04 | Wureta readiness report + downstream integration example | Principal | Done | `docs/src/wureta-readiness.md`; example compile-verified against the SDK (`cargo build` + run, exit 0) |
| W-05 | Coordination ledger (`AGENT_TASKS.md`, `INTEGRATION_STATUS.md`) | Principal | Done (this file + sibling) | `docs/coordination/` |
| W-06 | 5K Linux loopback soak | Principal | Passed on e53e33f | [Preflight and run record](../benchmarks/2026-12-27-5k-soak.md). Neither previous macOS attempt completed. |
| W-07 | Cross-platform CI evidence | Owner | Passed at `e53e33f` | [PR #32 CI](https://github.com/YanIanZ/Comfort/actions/runs/52078225488) includes all four platforms and the release benchmark. Verify again if the candidate changes. S-07 branch policy remains separate. |
| W-08 | Non-blocking NEON findings N-02..N-06 | Next cycle | Open | `docs/audits/NEON_RELEASE_VERDICT.md` §2 |
| W-09 | 5K production preparation documents | ASTRA 6.3 | Done | `docs/production/` (8 documents) + `docs/qualification/` (5 documents); docs gate PASS (59 files); readiness verdict NOT READY pending B-01..B-07 |
| W-10 | Implement and validate the 5K gameplay workload mix | FABLE + DEEPSEEK | Open | `docs/qualification/GAMEPLAY_WORKLOAD_PROFILE.md`; replaces movement+echo-only synthetic profile |
| W-11 | Provision the production host and execute the deployment runbook | SOL | Open | `docs/production/DEPLOYMENT_ARCHITECTURE.md`, `docs/production/HARDWARE_REQUIREMENTS.md` |

## Qualification update, 2026-12-28

The 1.2 Linux loopback run passed at e53e33f. Dedicated hardware and
representative gameplay remain open. See [ADR 0008](../adr/0008-qualification-scope.md).

## Working agreements

- [PR #32](https://github.com/YanIanZ/Comfort/pull/32) targets `main` from `perf/opus-reactor-engine`. The soak uses `e53e33f`.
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
- QA · test/v1.3-qualification · independent WAL replay and split LoadLab smoke in progress on 1792ba9.
- 1.3 security audit in progress on security/v1.3-shield. Counters are in Shield and challenge logic is in adapters/enet. Storage regression running.

## 1.3 local tracks from 1792ba9
- Lead engineering/v1.3 owns gates, integration rehearsal and release documentation.
- Performance perf/v1.3-profiling owns baseline, protocol and measurement.
- Security security/v1.3-shield owns NEON review and gateway.
- QA test/v1.3-qualification owns independent WAL and LoadLab checks.
- Append evidence below. No publication or merge authorized.

- Performance (perf/v1.3-profiling) — profiling owned datagram slicing in comfort-net, 1 and 4 frames with copy-only control. Release build in progress.
- Performance 49f99a4 — cargo test --release -p comfort-net --lib passed 18/18, cargo fmt --check -p comfort-net passed. See docs/benchmarks/cf13-codec.md. CPU time median down 12.2% in isolated codec workload, RSS median up 24 KiB. Reactor, broader profiling and socket qualification open.
- Security M5 local validation passed on 7ec8316 including N-01 restart/compaction. N-03 temporal policy and N-06 account auth remain open. See docs/audits/COMFORT_1.3_SECURITY.md.
- QA · 758e086 + 8b35f36 · Verified macOS arm64 release N-01 (cargo test -j2 --locked --release -p comfort-storage --test idempotency_eviction) 4/4 in 127.63s, including second compaction and budget recovery. Baseline LoadLab five-second smoke split 16 and combined 100/250/500/1000 retained full cohorts. See docs/benchmarks/qa13/README.md for raw evidence and limits. Integrated reruns, CI and sustained qualification pending.
- Lead · 69b35b6 · 204 workspace passes, MSRV and minimal passed. Integrated smoke failures retained in docs/benchmarks/cf13-integrated. Follow up with isolated client and server scheduling measurements.
- M3 fairness regression staged on perf/v1.3-profiling. Existing one-batch noisy-peer test supplemented with 48 one-frame ticks across three continually ready peers. Awaiting quiet-window end for tests.
- M5 source review of 69b35b6 found no new codec security regression. Rejection-boundary and listener recovery tests remain gaps. See docs/audits/COMFORT_1.3_INTEGRATION_SECURITY_REVIEW.md on security/v1.3-shield. No builds during measurement.
- M3 engine test extends historical A2 six-world serial case to 33 worlds for two-worker eligibility, with an explicit caller-order assertion. Execution pending integrated test.
- QA · 3b88fd3 · independent source and CI review of 69b35b6 against 1792ba9. Signatures unchanged, admission counter and retry timing observable. Baseline checks historical only. Candidate unavailable remotely. See docs/audits/COMFORT_1.3_QA_COMPATIBILITY.md for MSRV, all-feature, size and benchmark gaps.

- 2ea0e65 follow-up passed 93 targeted checks including reactor fairness, datagram boundaries and activity timing. Four short socket reruns passed without concurrent builds. Earlier failures remain open. Draft PRs authorized for CI only.
- R05 added EnetEndpoint::with_challenge_rate_limit(per_second, burst) on security/v1.3-shield. Existing defaults preserved. Threat model and clock/drain tests added. Integration validation pending.
- R01 · 6e33764 · test/v1.3-gaps based on fee6454. Bounded 32-tick failure trace aligns wake, work, SQLite and resource timing with client activity. No deadline changes. rustfmt and diff check passed. Lead validation pending. Earlier causes remain unverified.
- R04 b45fc9d — pooled UDP probe, 6 warm pairs per size, median CPU -6.8% single / -3.8% batch, median RSS +8 KiB both. docs/benchmarks/cf13-pooled.md. Release example strict Clippy and comfort-net fmt passed. No runtime change.

- PR #46 follow-up through cde4c41. Shared TCP retry pacing, optional ENet challenge budget, serial equivalence through 128 worlds, pooled codec evidence and bounded gap traces. 117 targeted passes. R01 historical cause and R07 budgets still open. See COMFORT_1.3_GATES.md.
