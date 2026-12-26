# Comfort 1.2.0-rc.1 LoadLab on Linux x86_64

**26 December 2026 · TCP loopback · commit `2328a38`**

All three trials passed the 5,000-session tier. Only the 16-vCPU trial passed the experimental 7,500-session tier. It reached 9,562 simultaneous sessions at the 10,000 target and failed with 438 client errors and a 94.743 ms tick p99. All three invocations exited with status 1 at their first failing tier.

| CPU affinity | Seconds per tier | Highest passing tier | Tick p99 at 5,000 | First failed tier | Peak sessions there | Client errors there |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0–3 | 30 | 5,000 | 12.561 ms | 7,500 | 5,908 | 1,592 |
| 0–15 | 10 | 7,500 | 28.044 ms | 10,000 | 9,562 | 438 |
| 0–7 | 10 | 5,000 | 26.692 ms | 7,500 | 7,319 | 181 |

All three 5,000-session results exceeded the [5.5 ms research target](../roadmap/PERFORMANCE_BUDGET.md) while remaining within the harness limit of 40 ms. Each configuration ran once. The 4-vCPU trial used a longer window, so these results cannot establish a scaling curve.

## Where the failures occurred

The first reported error in each failed tier was `TCP connect deadline`. The client allows 750 ms to connect. All tiers reported zero application admission rejections and zero inbound or outbound queue drops. Meeting the 95% peak-session floor alone does not pass an experimental tier. The harness also checks client errors, responses, latency and resource budgets.

During the two 10-second-per-tier trials, the guest's Linux TCP counters changed as follows. The listener showed a backlog of 128 in `ss -lntp`, and `net.core.somaxconn` was 4,096.

| Trial (UTC) | ListenOverflows | ListenDrops | TCPReqQFullDrop |
| --- | --- | --- | --- |
| 16 vCPUs, 09:09:19–09:10:41 | 1,596 → 2,045 | 1,596 → 2,045 | 0 → 0 |
| 8 vCPUs, 09:10:53–09:12:05 | 2,045 → 2,226 | 2,045 → 2,226 | 0 → 0 |

The [partial one-second trace](2026-12-26-rc1-loadlab-linux-x64-listen.csv) places the 16-vCPU counter rise during the final tier's connection ramp. These are guest-wide counters. They suggest pressure on the accept queue but cannot attribute each failed connection to it. A follow-up experiment should vary only the connection ramp, track accept queue depth and retain the same deadlines and pass criteria.

## All recorded tiers

### 4 vCPUs, 30 seconds per tier

[LoadLab output](2026-12-26-rc1-loadlab-linux-x64.txt) · [Process samples](2026-12-26-rc1-loadlab-linux-x64.csv) · Highest one-second CPU reading 360.8%

| Target | Peak sessions | Replies | Errors | Tick p99 (µs) | SQLite p99 (µs) | RSS (KiB) | CPU (ps %) | Result |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 100 | 100 | 14,999 | 0 | 188 | 480 | 6,520 | 25.0 | Pass |
| 250 | 250 | 37,348 | 0 | 334 | 515 | 9,512 | 34.6 | Pass |
| 500 | 500 | 74,399 | 0 | 542 | 451 | 13,636 | 47.1 | Pass |
| 1,000 | 1,000 | 147,490 | 0 | 1,240 | 540 | 22,136 | 68.4 | Pass |
| 2,500 | 2,500 | 369,313 | 0 | 4,475 | 540 | 46,732 | 110.0 | Pass |
| 5,000 | 5,000 | 737,132 | 0 | 12,561 | 1,119 | 88,540 | 150.0 | Pass |
| 7,500 | 5,908 | 873,469 | 1,592 | 17,356 | 1,283 | 106,180 | 179.0 | Fail |

### 16 vCPUs, 10 seconds per tier

[LoadLab output](2026-12-26-rc1-loadlab-linux-x64-16cpu.txt) · [Process samples](2026-12-26-rc1-loadlab-linux-x64-16cpu.csv) · Highest one-second CPU reading 1,040.3%

| Target | Peak sessions | Replies | Errors | Tick p99 (µs) | SQLite p99 (µs) | RSS (KiB) | CPU (ps %) | Result |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 100 | 100 | 4,999 | 0 | 143 | 484 | 5,512 | 28.0 | Pass |
| 250 | 250 | 12,348 | 0 | 342 | 473 | 8,216 | 36.7 | Pass |
| 500 | 500 | 24,395 | 0 | 748 | 534 | 13,100 | 54.2 | Pass |
| 1,000 | 1,000 | 47,487 | 0 | 1,321 | 502 | 21,880 | 89.0 | Pass |
| 2,500 | 2,500 | 119,324 | 0 | 6,189 | 738 | 46,184 | 204.0 | Pass |
| 5,000 | 5,000 | 237,267 | 0 | 28,044 | 837 | 87,120 | 321.0 | Pass |
| 7,500 | 7,500 | 356,312 | 0 | 36,847 | 994 | 133,272 | 405.0 | Pass |
| 10,000 | 9,562 | 453,799 | 438 | 94,743 | 1,074 | 164,048 | 476.0 | Fail |

### 8 vCPUs, 10 seconds per tier

[LoadLab output](2026-12-26-rc1-loadlab-linux-x64-8cpu.txt) · [Process samples](2026-12-26-rc1-loadlab-linux-x64-8cpu.csv) · Highest one-second CPU reading 609.6%

| Target | Peak sessions | Replies | Errors | Tick p99 (µs) | SQLite p99 (µs) | RSS (KiB) | CPU (ps %) | Result |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 100 | 100 | 4,996 | 0 | 194 | 482 | 5,764 | 29.0 | Pass |
| 250 | 250 | 12,348 | 0 | 383 | 501 | 9,028 | 39.6 | Pass |
| 500 | 500 | 24,394 | 0 | 735 | 602 | 13,264 | 58.3 | Pass |
| 1,000 | 1,000 | 47,487 | 0 | 1,381 | 469 | 21,400 | 89.9 | Pass |
| 2,500 | 2,500 | 119,346 | 0 | 5,832 | 620 | 46,604 | 157.0 | Pass |
| 5,000 | 5,000 | 237,268 | 0 | 26,692 | 812 | 89,048 | 221.0 | Pass |
| 7,500 | 7,319 | 348,170 | 181 | 33,260 | 438 | 132,836 | 275.0 | Fail |

## Reproduction

The VPS ran Ubuntu 22.04.5 x86_64 on Linux 5.15.0-181-generic, with 16 virtual CPUs (Xeon E5-2696 v4) and 32,089 MiB RAM. Each trial used an explicit CPU affinity mask. Other guest workloads could run concurrently. The release build used Rust 1.101.0 and GCC 11 from Ubuntu packages extracted under the test directory. The test required no change to host network settings or system packages.

At commit `2328a38f0c57855501712c35b54fc30372644925`, with the Cargo dependencies cached and a native compiler on PATH, run the following from the repository root.

```sh
cargo build --offline --locked --release -p comfort-loadlab -j 6
ulimit -Sn 65536
LC_ALL=C taskset -c 0-3 ./target/release/comfort-loadlab 10000 30 --loopback-sources
LC_ALL=C taskset -c 0-15 ./target/release/comfort-loadlab 10000 10 --loopback-sources
LC_ALL=C taskset -c 0-7 ./target/release/comfort-loadlab 10000 10 --loopback-sources
```

| Input | SHA-256 |
| --- | --- |
| `Cargo.lock` | `8872235f881d7cfa30aa41e92bceafb2ff26ec9269785e2030c8335df37b71c9` |
| [LoadLab source](../../tools/loadlab/src/main.rs) | `0fb71d5b0ee05ef71e02baad447f3339c76cc3c5b24d37f3d8ecaf16ec262e6a` |
| Tested executable | `8aab42cd989ba54edaf39fcbd64d2a4c1c30cce6da80fb7e0de74712664d0c36` |

## Reading the measurements

- One process runs both the TCP clients and server, with an in-memory SQLite checkpoint every 20 ticks. Clients connect over Linux loopback in groups of eight per source address. Each sends a 24-byte payload every 200 ms and verifies the echoed channel and bytes. The harness sets the per-IP connection quota to the tier size and the per-session queue capacity to eight.
- Each tier's time window includes the staggered connection ramp. Peak sessions count the largest simultaneous population sampled during a tick. The harness requires the full target through 5,000 and at least 95% at the two experimental tiers. It excludes certain address and file descriptor errors at those tiers and does not print that counter.
- The tick measurement covers engine stepping and event draining. The SQLite timing covers an in-memory write. Both p99 limits are 40,000 µs. Neither measures client round-trip latency or disk durability.
- The process RSS budget is 384 MiB. The CPU thresholds are 400% through 5,000 clients and 700% above that. With four logical CPUs available the higher threshold cannot be exercised. LoadLab takes the largest `ps` lifetime-average CPU reading sampled in each tier. The separate CSV uses deltas of process user and system CPU time from `/proc/<pid>/stat` over roughly one second. 100% represents one logical CPU.
- These runs cover synthetic loopback TCP only. They do not establish production concurrency, cross-transport play, or the [24-hour soak requirement](../roadmap/RELEASE_GATES.md).
