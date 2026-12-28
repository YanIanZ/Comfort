# Comfort 1.2 Performance Budget

Baseline: docs/benchmarks/2026-12-25-baseline-1.1.1.md (commit e3d2db5, Apple M2, release).

| Dimension | 1.1.1 baseline | 1.2 budget | Measurement |
|---|---|---|---|
| Tick latency (250p, warm) | p99 13.00 us cold-run (5.04-6.83 us warm historical) | <= 8.5 us p99 warm | 6+ warm trials, report all |
| Tick latency (250p, cold) | 60.96 us outlier historical | <= 45 us first-trial | cold process, report separately |
| Idle RSS | 2,512 KiB | <= 2,512 KiB | benches report |
| Peak RSS (250p) | 6,272 KiB | <= 6,272 KiB | benches report |
| Memory per session (LoadLab) | ~90.5 MiB @ 5k sessions historical | -15% to -25% | LoadLab peak RSS / sessions |
| Shield throughput | 36.8M checks/s single run (37.1-44.7M warm historical) | >= 40M warm | 6+ warm trials |
| FrameCodec | 40.1M fps single run (18.3-50.4M historical) | >= 48M fps | 6+ trials |
| Minimal binary | 487,856 B | <= 500,000 B | release-minimal stripped |
| LoadLab 5k tick p99 | 5.82 ms historical | < 40 ms for the split-process soak, <= 5.5 ms research target | 24h at 5 Hz per connection |
| LoadLab 10k | experimental | dense interest queries and replication | v1.3 |
| LoadLab 15k | experimental | scheduler and multicore tail latency | v1.4 |
| LoadLab 20k | unqualified | isolated Linux ARM64 | v1.5 |

Rules:
- Never cherry-pick trials. Report every trial; aggregates use median.
- Cold and warm stay separate.
- Simulated tick latency is never equated with socket gameplay latency.
- Security protections stay enabled during all benchmarks.
- Failed objectives are documented, not hidden.
