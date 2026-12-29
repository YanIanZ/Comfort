# Comfort 1.3 local benchmark execution · 2026-12-28

Shared macOS ARM64 host, rustc 1.99.0. One invocation per working tree
with `cargo run --locked --release -p comfort-benches`. Both use abe99b0
plus local changes. These runs overlapped other host work. The load varied
substantially and the builds were not paired. Do not attribute differences
to the patches. Both tick p99 values exceeded the historical 8.5 µs target.
This harness simulates 250 players. Shield churn measures IP checks.
Neither run measures authenticated connections or qualifies 5K.

## WAL follow-up

SHA-256 of `git diff abe99b0 -- crates` was `4ee106cabd20fe38b97ef524677705fecd05e6369265794a733f83ae57a2c8a7`.

```text
=== Comfort Engine P0-P6 Reproducible Benchmark Report ===
OS / Arch           : macos / aarch64
Startup Latency     : 9002 us
Pure Engine Boot    : 106 us
RSS (Before/Idle/Pk): 2336 KiB / 2592 KiB / 10096 KiB
Tick Latency (250p) : p50=11.54 us | p95=14.79 us | p99=61.33 us
FrameCodec Batching : 12926961 frames/sec
SoA 10k Entity AOI  : 28.37 us/query (total hits=497000)
Shield 50k-IP Churn : 1697622 checks/sec (bounded tracked_ips=16384)
SQLite Atomic Tx    : p50=77.12 us | p95=338.62 us | p99=1102.46 us
```

## WAL and gameplay follow-up

SHA-256 of `git diff abe99b0 -- crates` was `58ccba6579703e3193d34af5b00988a7a1c26470668a5203a8df4602405e2cbe`.

```text
=== Comfort Engine P0-P6 Reproducible Benchmark Report ===
OS / Arch           : macos / aarch64
Startup Latency     : 4468 us
Pure Engine Boot    : 99 us
RSS (Before/Idle/Pk): 2336 KiB / 2592 KiB / 9584 KiB
Tick Latency (250p) : p50=9.12 us | p95=31.88 us | p99=46.29 us
FrameCodec Batching : 19944321 frames/sec
SoA 10k Entity AOI  : 13.84 us/query (total hits=497000)
Shield 50k-IP Churn : 3003101 checks/sec (bounded tracked_ips=16384)
SQLite Atomic Tx    : p50=60.04 us | p95=138.92 us | p99=174.83 us
```
