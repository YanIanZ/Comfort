# Comfort 5K Resource Budget

Status: PREPARATION. Server-side figures from split-process measurements on
the shared 16-vCPU VPS (docs/benchmarks/2026-12-27-split-process-vps.md).
Estimates are labeled.

## Server resource budget at 5,000 sessions

| Resource | Measured (5K split-process) | Budget | Headroom |
|---|---|---|---|
| Server CPU | 197% peak (2 cores of 16) | 400% (4 cores) | ~2x |
| Server RSS | 27.1 MiB peak | 384 MiB (harness limit) | ~14x |
| Reply p99 | 188 ms | 200 ms | tight; monitor |
| Tick p99 | 9.6 ms (10 s hold) | 40 ms (soak gate); 5.5 ms research target | 4x to gate |
| File descriptors | ~5,200 (sockets) | 65,535 | ~12x |
| WAL growth | unmeasured at production scale | 100 GB volume | measure |

## Per-session cost

- Memory: 5.5-6.8 KiB/session (in-process measurement, includes generator;
  server-only split-process RSS of 27.1 MiB / 5,000 = 5.4 KiB/session).
- Application bandwidth: 24 B x 5 Hz x 2 (request + echo) = 240 B/s/session
  = 1.2 MB/s or 9.6 Mbit/s for 5K before framing and transport overhead.
- File descriptors: 1 per session (socket) + listener + WAL + logs.

## Load generator budget

| Resource | Per generator | 2 generators (5K) |
|---|---|---|
| CPU | 1 dedicated core | 2 cores |
| RAM | 2 GiB | 4 GiB |
| File descriptors | 8,192 | 8,192 |

Generators must not share cores with the server during qualification.

## Storage budget

| Item | Estimate | Basis |
|---|---|---|
| WAL between compactions | 1-10 GiB | Depends on write rate and compaction interval; measure |
| Compaction working space | 2x WAL size | Compaction writes a new file |
| Logs (30 d) | 1-10 GiB | Rate-dependent |
| Backups (daily full) | 7x database size | Retention policy |

Total: 100 GB volume (recommended), 250 GB (headroom).

## Network budget

| Item | Estimate |
|---|---|
| Application traffic (5K x 5 Hz x 24 B x 2) | 9.6 Mbit/s |
| Protocol overhead (headers, TCP/IP, TLS) | measure on wire |
| Connection churn (reconnect storm) | burst; bounded by admission control |

## WAL key capacity

At 75 successful economy transfers/s with unique keys, the proposed mixed
profile needs 6,480,000 keys per day. An empty default WAL reaches its
1,048,576-key lifetime limit in about 3 h 53 min at that rate. Other writes
can shorten the interval. Compaction retains spent keys to prevent replay.
Before qualification, budget for retained keys, measure RSS and restart time,
and track remaining capacity and rejected writes. Avoid deleting spent keys
or disabling limits. Movement-only trials do not exercise this constraint.

## CPU allocation

| Process | Cores (recommended) |
|---|---|
| comfort-server | 4 dedicated (taskset 0-3) |
| OS / system | 1 |
| loadlab-generator (during qualification) | 2 dedicated (taskset 4-5) |
| headroom | remaining |

On the recommended 8-core host: server 4, generator 2, OS 1, spare 1.
On the 16-core headroom host: server 8, generator 4, OS 2, spare 2.
