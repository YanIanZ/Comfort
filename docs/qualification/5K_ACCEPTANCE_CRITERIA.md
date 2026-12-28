# Comfort 5K Acceptance Criteria

Status: PREPARATION. These criteria define "ready for a 5K production
deployment". All must pass. No criterion may be waived without owner approval
and a documented rationale.

## Correctness

| ID | Criterion | Verification |
|---|---|---|
| C-01 | cargo test --workspace --all-features --locked: 0 failures | CI + local |
| C-02 | cargo fmt --all -- --check clean | CI + local |
| C-03 | cargo clippy --workspace --all-targets --all-features --locked -- -D warnings clean | CI + local |
| C-04 | cargo doc --workspace --all-features --no-deps --locked clean | CI + local |
| C-05 | Minimal feature profile compiles and tests pass | local |
| C-06 | MSRV 1.89 check passes | CI |
| C-07 | cargo deny check + cargo audit clean on the final revision | CI + local |
| C-08 | Secret scan clean | local |
| C-09 | Inventory conservation property tests pass (no item creation/destruction outside ledger) | local |
| C-10 | Economy double-entry conservation verified across restart and compaction | local |

## Performance

| ID | Criterion | Verification |
|---|---|---|
| P-01 | 5K baseline: 5,000 authenticated sessions, zero errors, zero drops, zero admission rejections | LoadLab on dedicated host |
| P-02 | 5K baseline tick p99 < 40 ms (soak gate); research target <= 5.5 ms (not a gate) | LoadLab report |
| P-03 | 5K baseline reply p99 < 200 ms | LoadLab report |
| P-04 | Server RSS <= 384 MiB at 5K | LoadLab report |
| P-05 | Server CPU <= 400% at 5K sustained | LoadLab report |
| P-06 | 6+ repeated controlled trials; all reported; median aggregate; no cherry-picking | LoadLab reports |
| P-07 | 24-hour soak: one uninterrupted 86,400-second hold, all 5,000 authenticated sessions | tools/loadlab/soak5k.sh soak |
| P-08 | Soak RSS and queue trends stable (no monotonic growth) | Soak report |
| P-09 | Soak recovery verified (sessions reconnect and complete) | Soak report |

## Security

| ID | Criterion | Verification |
|---|---|---|
| S-01 | NEON confirms N-01 closure; verdict upgrades to APPROVED WITH DOCUMENTED LIMITATIONS | NEON_RELEASE_VERDICT.md step 4 |
| S-02 | No open critical/high findings | NEON audit |
| S-03 | Shield enabled during all benchmarks and soak | LoadLab config |
| S-04 | Gameplay validation (Integrity) enabled during all benchmarks and soak | LoadLab config |
| S-05 | TLS provisioning and expiry alerting verified | DEPLOYMENT_ARCHITECTURE.md |
| S-06 | nftables plan applied with rollback ready | firewall dry-run + apply |
| S-07 | Cross-platform CI passed on the final candidate | GitHub Actions |
| S-08 | Branch protection evidence (owner-side) | owner |
| S-09 | Fuzz testing repeated on the final candidate (historical 200k runs/target, 0 crashes) | fuzz targets |

## Data integrity

| ID | Criterion | Verification |
|---|---|---|
| D-01 | Storage failure injection: disk full, torn tail, corruption, restore | BACKUP_AND_RECOVERY.md drills |
| D-02 | Kill -9 under load: WAL recovery, no partial economy transaction | drill |
| D-03 | Idempotency index survives restart and compaction (no double-credit) | idempotency_eviction tests + drill |
| D-04 | Full restore from backup verified (balances + receipts) | drill |
| D-05 | Daily backup + 15-min WAL shipping operational for 7 days before release | backup logs |

## Operational readiness

| ID | Criterion | Verification |
|---|---|---|
| O-01 | Installation procedure verified end-to-end on a clean host | runbook execution |
| O-02 | Health checks operational (liveness, TCP, HTTPS, metrics) | runbook execution |
| O-03 | Metrics scraped; dashboards live | Prometheus |
| O-04 | Structured logs flowing; 30-day retention | runbook |
| O-05 | Alert rules fire correctly (test with synthetic conditions) | alert test |
| O-06 | Graceful shutdown verified (SIGTERM drain + WAL flush) | runbook |
| O-07 | Rolling restart (maintenance window) verified | runbook |
| O-08 | Rollback procedure verified (binary + data format) | drill |
| O-09 | Incident response runbook reviewed by owner | review |

## Documentation

| ID | Criterion | Verification |
|---|---|---|
| DOC-01 | All docs/production/ and docs/qualification/ documents complete | this set |
| DOC-02 | CHANGELOG.md updated with behavior changes | review |
| DOC-03 | docs/PROGRESS.md updated | review |
| DOC-04 | Migration guide and release notes drafted | review |
| DOC-05 | Public capacity claim <= 5,000 until qualified | review |

## Independent review and approval

| ID | Criterion | Verification |
|---|---|---|
| R-01 | NEON independent approval (APPROVED WITH DOCUMENTED LIMITATIONS or better) | verdict |
| R-02 | Owner approval for merge, tag, publication and deployment | owner sign-off |

## Blocking dependencies

B-01..B-07 in docs/production/COMFORT_5K_PRODUCTION_PLAN.md must close before
R-01 and R-02.
