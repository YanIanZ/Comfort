# Comfort LoadLab split-process screening (Ubuntu 22.04 VPS, 27 December 2026)

## Environment

- Intel Xeon E5-2696 v4 @ 2.20 GHz, 16 vCPU, 32 GiB RAM (shared virtual machine)
- Ubuntu 22.04, kernel 5.15.0-181-generic, loopback only
- net.core.somaxconn=4096, net.ipv4.tcp_max_syn_backlog=2048, ulimit -n 65535 (raised from the default 1024 during setup)
- Rust 1.101.0 release build, locked dependencies
- Split processes: one loadlab-server plus N loadlab-generator processes. Server CPU/RSS and generator CPU/RSS are reported separately.
- The archived reports do not identify an exact source revision. The historical launcher, `launch4.py`, is absent from this checkout.

## Workload and results

Each [archived report](split-2026-12-27/) specifies a 10-second active hold
at 5 Hz, 24-byte frames and 5 ms spacing. The ready time includes the ramp.
Tick p99 comes from the server. Reply p99 is the largest generator p99.
The verdict is the top-level `passed` flag in each report.

| Clients | Generators | Ready (ms) | Tick p99 (ms) | Reply p99 max (ms) | Peak server CPU | Peak server RSS | Frames held | Replies | Drops | Screen |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 5,000 | 2 | 25,009 | 9.616 | 188.2 | 197% | 27.1 MiB | 249,803 | 250,069 | 0 | Pass |
| 10,000 | 4 | 50,008 | 18.939 | 57.2 | 334% | 48.0 MiB | 499,986 | 499,885 | 0 | Pass |
| 15,000 | 8 | 75,208 | 35.976 | 225.7 | 507% | 73.4 MiB | 749,231 | 748,920 | 0 | Pass |
| 20,000 | 8 | 100,372 | 146.300 | 369.8 | 584% | 90.2 MiB | 795,000 | 787,523 | 0 | Fail |
| 25,000 | 8 | 125,317 | 108.300 | 296.5 | 603% | 107.4 MiB | 978,351 | 964,073 | 326,616 | Fail |

## Interpretation

At 20K the server maintained all sessions and reported no drops. The generators
received 787,523 replies out of 1,000,000 scheduled and reported short delivery
for every participant. At 25K the server dropped 326,616 frames and the
generators received 964,073 replies out of 1,250,000 scheduled. The shared
host and lack of a controlled comparison prevent attributing these failures
to a specific component.

The [1.2 soak](2026-12-27-5k-soak.md) uses a different driver and mixed
payload sizes. It requires separate evidence. The [20K ARM64 experiment](../adr/0008-qualification-scope.md)
is planned for 1.5.
