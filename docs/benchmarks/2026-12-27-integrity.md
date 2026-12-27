# Compact Comfort Integrity measurements

Local release-mode screening on 2026-12-27, macOS arm64, Rust 1.99.0. The [raw readings](2026-12-27-integrity.csv) include all three complete series. The compact guard accepted all 42 million measured valid movement intents per series, including 24 million at 20K. No warmup action failed. These are synthetic in-process sessions.

## Memory

An arm64 layout probe measured 48 bytes for `ActionState` and 56 bytes per occupied or vacant slot, down from 80 and 88. The test suite guards those ceilings. At 20,000 sequential IDs the previous flat vector grew to 32,768 slots (2,883,584 bytes). The compact table allocated 79 blocks of 256 slots (1,132,544 bytes) and 128 block descriptors of 24 bytes (3,072 bytes). That totals **1.083 MiB, down 60.6%** for the table allocations. Empty blocks release their slot storage. This excludes allocator metadata, fixed engine fields and any live ID collisions. The fixture had no overflow entries.

The default 256-event history holds up to 20 KiB of element storage at 80 bytes per event. Web preview sockets retain no event buffer, even after repeated invalid actions. The stripped benchmark executable was 463,216 bytes for both guarded builds. The savings are in runtime memory.

## Comparison on the quieter host

The final series ran at 03:48 WIB with one-minute load averages of 4.58 and 5.41 at the boundaries. Each tier used three concurrent builds synchronized after warmup, with three rounds and rotating launch order. The median paired deltas against the original unguarded `14b1526` workload were within the 5% CPU and tick thresholds at each tier.

| Sessions | CPU | Tick p50 | Tick p95 | Tick p99 | RSS MiB |
|---:|---:|---:|---:|---:|---:|
| 5,000 | -1.79% | -1.46% | -1.43% | -3.59% | +0.312 |
| 10,000 | -1.38% | +0.88% | -4.31% | -4.20% | -0.797 |
| 20,000 | +1.49% | +2.96% | +2.91% | +1.55% | +1.110 |

Against the prior Integrity build `f28723e`, the compact build reduced sampled memory at every tier. CPU and median tick cost improved at 5K and 10K, with a small increase at 20K. The 20K p99 improved.

| Sessions | CPU | Tick p50 | Tick p95 | Tick p99 | RSS MiB |
|---:|---:|---:|---:|---:|---:|
| 5,000 | -1.79% | -1.06% | -0.23% | -2.36% | -0.203 |
| 10,000 | -1.90% | -1.87% | -3.26% | -7.03% | -2.000 |
| 20,000 | +1.49% | +2.37% | +2.15% | -4.22% | -2.343 |

## Sensitivity to scheduling

The earlier concurrent series ran at 00:18 WIB under higher load. Relative to the unguarded build, median tick p50 at 5K and p99 at 20K exceeded the target.

| Sessions | CPU | Tick p50 | Tick p95 | Tick p99 | RSS MiB |
|---:|---:|---:|---:|---:|---:|
| 5,000 | +3.23% | +5.48% | +4.29% | +2.67% | +0.078 |
| 10,000 | +1.59% | +2.07% | +2.90% | -0.64% | -0.390 |
| 20,000 | +1.66% | +3.84% | +4.81% | +6.11% | +1.969 |

The sequential series ran one variant at a time. Relative to the unguarded build, 10K p95 exceeded the target. At 20K baseline process CPU time varied from 2.99 to 7.15 seconds between rounds. Host conditions changed too much to attribute all timing differences to the implementation.

| Sessions | CPU | Tick p50 | Tick p95 | Tick p99 | RSS MiB |
|---:|---:|---:|---:|---:|---:|
| 5,000 | +0.00% | -1.46% | -1.34% | -0.57% | +0.375 |
| 10,000 | +2.73% | +0.88% | +18.05% | +3.71% | +0.563 |
| 20,000 | -7.55% | -11.38% | +1.61% | -6.37% | +1.109 |

## Reproduction and limits

Run `python3 tools/integrity/compare.py --compare-compact --shared-window` for synchronized rounds and omit `--shared-window` for sequential trials. The Git history must contain `14b1526` and `f28723e`. The driver stages identical fixtures with the engine and Shield sources of each build. These measurements reused locally built release executables. The compact executable includes the current runtime code. Subsequent test-only additions do not enter that executable.

Each session alternates ±0.25 tiles with a strictly increasing sequence every five ticks. The driver warms 100 ticks, measures 2,000 and verifies acknowledgements and final positions. For each tier and metric, take the median of the three within-round percentage changes, or absolute differences for RSS. CPU includes frame ingress and response draining. Wall time covers the engine tick plus event clearing. RSS is the larger of two process samples, so transient peaks can be missed. Negative deltas do not prove a general speedup.

Keep release qualification open for the combined build, socket soak and representative workloads including churn, invalid inputs and game-specific rules. The local movement results do not establish deployment capacity.
