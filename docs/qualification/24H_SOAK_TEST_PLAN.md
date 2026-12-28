# Comfort 24-Hour Soak Test Plan

Status: PREPARATION. RC gate: one uninterrupted 86,400-second hold with all
5,000 authenticated sessions. Owner: CARBON; automation: DEEPSEEK.

## Objective

Prove sustained stability under the representative 5K workload for 24
continuous hours: no memory growth, no queue exhaustion, no error accumulation,
no economy drift, and verified recovery from injected failures.

## Preconditions

- Phases 1-4 of 5K_LOAD_TEST_PLAN.md passed on the same host and binary.
- Host is dedicated and quiet (no concurrent builds, load avg < 1 at start).
- Disk space: >= 100 GB free on the WAL volume.
- Backups configured and verified (BACKUP_AND_RECOVERY.md).
- Monitoring live (MONITORING_AND_ALERTING.md).
- Git revision recorded; binaries hashed (SHA256SUMS).

## Execution

    bash tools/loadlab/soak5k.sh soak /tmp/5k_soak_<date>

- 5,000 sessions, 86,400 seconds, gameplay mix.
- 2 generators (dedicated cores), server on dedicated cores.
- Failure scenarios per GAMEPLAY_WORKLOAD_PROFILE.md at t=4h, 8h, 12h, 16h.
- Sample server CPU/RSS/queue depth every second.
- Snapshot WAL bytes and economy totals every 15 min.

## Pass criteria

| ID | Criterion |
|---|---|
| SOAK-01 | Completes 86,400 s uninterrupted (no crash, no harness timeout) |
| SOAK-02 | All 5,000 sessions authenticated and active at the end (>= 99% active) |
| SOAK-03 | Zero errors, zero drops, zero admission rejections (excluding injected scenario effects, which must recover) |
| SOAK-04 | Tick p99 < 40 ms for the entire run (per 5-min window) |
| SOAK-05 | Reply p99 < 200 ms for the entire run |
| SOAK-06 | Server RSS <= 384 MiB; no monotonic growth over the last 4 h |
| SOAK-07 | Queue depths bounded; no sustained growth |
| SOAK-08 | Economy totals conserved: sum of credits == sum of debits at start and end |
| SOAK-09 | Idempotency index bounded; no unbounded growth |
| SOAK-10 | Each injected failure recovers within its recovery window |
| SOAK-11 | WAL recovered record count and discarded tail are zero at the end (clean shutdown) or plausible if killed |
| SOAK-12 | ListenOverflows and ListenDrops do not increase during the run |

## Failure handling

If the soak fails:

1. Preserve all logs, summaries and core dumps.
2. Record: elapsed time, last metrics, error, host state.
3. Do not restart until the cause is identified.
4. Fix, then re-run from scratch (no partial credit).

## Evidence archive

docs/benchmarks/<date>-soak/:

- summary.json (final report).
- Per-5-min metric snapshots (CSV).
- server.log, generator logs.
- environment.txt, SHA256SUMS.
- Failure scenario records (each injection: time, method, result, recovery).
- Host load average and memory timeline.

## Interpretation rules

- Soak results apply to the exact binary, host and workload tested.
- Loopback results do not establish WAN capacity.
- A pass does not by itself authorize a production deployment (owner
  approval and remaining gates still apply).
