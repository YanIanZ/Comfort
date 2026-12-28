# Comfort 5K Load Test Plan

Status: PREPARATION. Executed by CARBON with DEEPSEEK automation and OPUS
profiling. Uses tools/loadlab (split-process server + generators).

## Host requirements

- Dedicated (quiet) Linux host; no concurrent builds or unrelated load.
- Recommended: 8 dedicated cores, 16 GiB RAM, SSD, 1 Gbps.
- Server and generators on separate cores (taskset) or separate hosts.
- ulimit -n 65535 (server), 8192 (generators).
- Kernel: net.core.somaxconn=4096, net.ipv4.tcp_max_syn_backlog=2048.

## Build

    cargo build --release --locked -p comfort-loadlab
    # binaries: target/release/loadlab-server, target/release/loadlab-generator

## Test phases

### Phase 1: Baseline (screen)

    bash tools/loadlab/soak5k.sh screen /tmp/5k_screen_<date>

30-second hold, 5,000 sessions, movement+echo at 5 Hz. Purpose: confirm the
host produces a clean baseline before the mixed workload.

Pass: zero errors, zero drops, zero admission rejections, tick p99 < 40 ms,
reply p99 < 200 ms, RSS <= 384 MiB.

### Phase 2: Mixed workload (gameplay profile)

Run the GAMEPLAY_WORKLOAD_PROFILE.md mix (movement, chat, inventory, economy,
world transitions, churn) at 5,000 sessions for 10 minutes.

Pass: same gates as Phase 1, plus: economy operations all accounted (no
unexplained failures), integrity events within expected bounds, reconnections
complete.

### Phase 3: Repeated controlled trials

6+ warm runs of Phase 2. Same seed, same host, same binary. Report every
trial; aggregate = median; no cherry-picking.

Pass: median tick p99 < 40 ms; all trials within 2x of the median (variance
check); no trial with errors or drops.

### Phase 4: Reconnection storm

1,000 of 5,000 sessions reconnect within 60 s. Measure: reconnection success
rate, admission latency, tick p99 during the storm, zero drops.

Pass: >= 99% reconnect within 60 s; tick p99 < 40 ms during the storm; zero
admission rejections.

### Phase 5: 24-hour soak

    bash tools/loadlab/soak5k.sh soak /tmp/5k_soak_<date>

86,400 seconds, all 5,000 authenticated sessions, gameplay mix, failure
scenarios at t=4h/8h/12h/16h (GAMEPLAY_WORKLOAD_PROFILE.md).

Pass: P-07, P-08, P-09 in 5K_ACCEPTANCE_CRITERIA.md.

### Phase 6: Resource measurement (server-only)

During Phases 2-5, sample server CPU/RSS every second via /proc/<pid>/stat
and /proc/<pid>/status. Report:

- CPU p50/p95/p99 (percent of one core).
- RSS p50/p95/p99 and monotonic growth check.
- WAL bytes over time.
- Queue depths and drops.

## Failure injection

Separate drills in BACKUP_AND_RECOVERY.md (storage) and
GAMEPLAY_WORKLOAD_PROFILE.md (network interruption, restart, generator
failover). Each drill has its own record.

## Evidence archive

Per trial, archive in docs/benchmarks/<date>-<phase>/:

- summary.json (machine-readable report).
- server.log, generator logs.
- environment.txt (host profile, CPU, kernel, ulimits, load average).
- SHA256SUMS (binaries, scripts, config).
- process samples CSV.
- revision (git commit) and binary hashes.

## Regression automation (DEEPSEEK)

- CI job runs the Phase 1 screen on every release candidate.
- Alert if tick p99 regresses > 20% from the recorded baseline.
- Alert if RSS at 5K regresses > 10% from the recorded baseline.
- Store summaries as artifacts; compare against the previous run.

## Prohibited

- Cherry-picking trials or tiers.
- Sharing cores between server and generators during measurement.
- Running on a host with concurrent builds or unrelated load.
- Comparing simulated tick latency to socket gameplay latency.
- Claiming production capacity from loopback results.
