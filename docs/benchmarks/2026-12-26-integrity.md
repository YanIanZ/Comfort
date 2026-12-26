# Comfort Integrity paired native benchmark

## Method

Run `python3 tools/integrity/compare.py` at the repository root with a Git history containing the baseline, stable Rust, Python 3.8+, tar and Linux `/proc` or macOS `ps`. The driver extracts `14b15264301b8e79d8c22a4cdcb5ae3de5be501f` into a temporary directory and builds two release examples with the baseline lockfile. The Integrity arm replaces `comfort-engine/src` and `comfort-security/src/shield.rs` with the local candidate, then replaces the fixture's trusted `move_player` call with `move_intent` using default policy. Other transport or adapter changes stay out of the measurement.

Each fresh process admits concurrent synthetic sessions through TransportHub, marks them authenticated and binds one player per session, 1,000 per world. A manual 20 Hz clock advances without sleeping. A fifth of the sessions move every tick, so each player alternates +0.25 and −0.25 tiles every 250 ms with increasing sequence numbers. Acknowledgements only follow successful movement. Assertions cover inbound counts, responses, session counts and final X positions.

The first 100 ticks warm caches. Another 2,000 ticks provide one sample each of wall time for `step_tick` plus event clearing, including fair polling, session lookup, collision, spatial updates and response enqueue. Process CPU includes synthetic ingress and response draining, excludes setup and warmup, and is sampled in seconds. Resident memory uses the larger of the two readings at measurement boundaries. It can miss transient peaks. The default driver runs three pairs per tier. Trials alternate baseline first, guarded first and baseline first. Percent changes are medians of three paired ratios, and memory uses median paired differences.

For a shorter smoke run use `python3 tools/integrity/compare.py --quick`. It uses one pair, 20 warmup ticks and 200 measured ticks.

This is a local movement regression check. It excludes actual sockets, network jitter, account authentication, database work, adversarial traffic and optional game rules. It cannot establish production capacity.

## Local screening

The tests ran on arm64 Darwin 27.0.0 with rustc 1.99.0. Concurrent builds drove the one-minute load average above 250 on eight cores. CPU seconds measure work scheduled on the CPU and exclude waiting for a time slice. Cache contention, processor frequency and memory pressure still affect CPU time. Tick wall time includes scheduling delays. The absolute tick times and individual negative deltas cannot establish a speedup or qualify deployment.

For the shared runs use `python3 tools/integrity/compare.py --shared-window`. It launches all six processes together. Each pair waits for both processes to finish warmup before sampling starts. Each run below reports one full-length pair per tier, followed by changes relative to the baseline. The fixture's intent count excludes warmup. A failed warmup action also fails the process.

## Dense action table candidate

The candidate used SHA-256 prefixes `cffd8c0861c6` for runtime.rs, `c0318bd879c1` for integrity.rs and `c2b3bb01f89d` for shield.rs. The direct slots cover sequential player IDs in this workload. The engine regression suite checks live ID collisions, despawn and reuse. The timing fixture excludes churn and overflow lookups.

All **14 million measured valid intents** received acknowledgements. CPU increases fell within the 5% target in this sample. **Tick latency missed the target** at p50 and p99 for 5K, and p95 for 10K and 20K. The sampled 20K RSS difference fell under 16 MiB. Its negative sign illustrates measurement noise, since the action table itself consumes memory. Neither this RSS sample nor the CPU sample provides a firm upper bound. Repeat on an idle host before release qualification.

| Sessions | Arm | Valid intents | Rejected | CPU s | p50 ms | p95 ms | p99 ms | RSS MiB |
|---:|---|---:|---:|---:|---:|---:|---:|---:|
| 5,000 | baseline | 2,000,000 | 0 | 3.14 | 9.785 | 108.605 | 164.429 | 9.969 |
| 5,000 | integrity | 2,000,000 | 0 | 3.25 | 11.124 | 110.891 | 186.003 | 10.469 |
| 10,000 | baseline | 4,000,000 | 0 | 7.25 | 27.024 | 158.420 | 242.763 | 16.531 |
| 10,000 | integrity | 4,000,000 | 0 | 7.45 | 25.612 | 167.058 | 243.320 | 17.750 |
| 20,000 | baseline | 8,000,000 | 0 | 15.50 | 23.373 | 135.329 | 252.085 | 29.969 |
| 20,000 | integrity | 8,000,000 | 0 | 15.74 | 21.616 | 147.538 | 261.073 | 29.250 |

| Sessions | CPU | p50 | p95 | p99 | RSS MiB |
|---:|---:|---:|---:|---:|---:|
| 5,000 | +3.5% | +13.7% | +2.1% | +13.1% | +0.500 |
| 10,000 | +2.8% | -5.2% | +5.5% | +0.2% | +1.219 |
| 20,000 | +1.5% | -7.5% | +9.0% | +3.6% | -0.719 |

### Allocation check

A layout probe against the local arm64 build measured 88 bytes for `Option<(PlayerId, ActionState)>`. Replaying the same incremental `Vec::resize_with` growth for 20,000 consecutive slots yielded capacity 32,768, or **2.75 MiB** of slot storage. No live IDs collide in this fixture. A full 256-event history adds 20 KiB of element storage at 80 bytes per event. This calculation excludes allocator overhead, transient growth, custom rule allocations and any overflow entries under churn. It is independent of the process RSS samples.

## Preliminary measurements with a per-player hash map

The first candidate used SHA-256 prefixes `7c82176a1caa` for runtime.rs, `bf71a5aec686` for integrity.rs and `c2b3bb01f89d` for shield.rs. CPU cost exceeded the 5% target at every tier in both runs. The repeated signal justified testing a dense table for the common case. These measurements do not isolate the cost of an individual operation.

### Initial scheduling

Baseline tiers ran serially during the candidate build. We then launched the three candidate tiers together. The asymmetric scheduling makes this run particularly noisy.

| Sessions | Arm | Valid intents | Rejected | CPU s | p50 ms | p95 ms | p99 ms | RSS MiB |
|---:|---|---:|---:|---:|---:|---:|---:|---:|
| 5,000 | baseline | 2,000,000 | 0 | 3.21 | 21.082 | 123.089 | 202.635 | 8.406 |
| 5,000 | integrity | 2,000,000 | 0 | 3.47 | 12.245 | 79.677 | 133.634 | 10.281 |
| 10,000 | baseline | 4,000,000 | 0 | 7.13 | 46.961 | 243.816 | 376.948 | 11.438 |
| 10,000 | integrity | 4,000,000 | 0 | 7.93 | 53.558 | 215.795 | 307.463 | 19.828 |
| 20,000 | baseline | 8,000,000 | 0 | 16.23 | 122.452 | 369.852 | 526.810 | 19.719 |
| 20,000 | integrity | 8,000,000 | 0 | 17.24 | 114.533 | 333.347 | 461.925 | 30.359 |

| Sessions | CPU | p50 | p95 | p99 | RSS MiB |
|---:|---:|---:|---:|---:|---:|
| 5,000 | +8.1% | -41.9% | -35.3% | -34.1% | +1.875 |
| 10,000 | +11.2% | +14.0% | -11.5% | -18.4% | +8.390 |
| 20,000 | +6.2% | -6.5% | -9.9% | -12.3% | +10.640 |

### Concurrent scheduling

We reused the same executables and synchronized the start of each pair after warmup. The last part of the initial 20K candidate also overlapped this run.

| Sessions | Arm | Valid intents | Rejected | CPU s | p50 ms | p95 ms | p99 ms | RSS MiB |
|---:|---|---:|---:|---:|---:|---:|---:|---:|
| 5,000 | baseline | 2,000,000 | 0 | 3.09 | 9.208 | 86.241 | 137.959 | 8.875 |
| 5,000 | integrity | 2,000,000 | 0 | 3.48 | 14.328 | 90.005 | 148.344 | 11.234 |
| 10,000 | baseline | 4,000,000 | 0 | 6.98 | 24.612 | 117.118 | 171.042 | 14.156 |
| 10,000 | integrity | 4,000,000 | 0 | 7.62 | 28.400 | 126.477 | 190.839 | 14.844 |
| 20,000 | baseline | 8,000,000 | 0 | 15.14 | 30.523 | 147.437 | 234.105 | 22.547 |
| 20,000 | integrity | 8,000,000 | 0 | 16.72 | 39.337 | 162.171 | 240.281 | 25.312 |

| Sessions | CPU | p50 | p95 | p99 | RSS MiB |
|---:|---:|---:|---:|---:|---:|
| 5,000 | +12.6% | +55.6% | +4.4% | +7.5% | +2.359 |
| 10,000 | +9.2% | +15.4% | +8.0% | +11.6% | +0.688 |
| 20,000 | +10.4% | +28.9% | +10.0% | +2.6% | +2.765 |
