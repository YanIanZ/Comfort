# Comfort Integrity memory and CPU measurements

Local release builds on macOS arm64, Rust 1.99.0, 2026-12-27. The final guard accepted all 126 million measured moves across nine rounds at each tier. Of these, 72 million ran at 20,000 sessions. Every round checked the response count, final authoritative positions and authenticated session count.

## Budget at 20,000 sessions

- Direct Integrity data occupied **838,976 bytes** in the sequential-ID test with all accounts, eight rules and full telemetry. The median resident memory difference against the original engine was **+0.860 MiB** in the separate movement test. The paired RSS differences ranged from +0.594 to +3.375 MiB. The 1 MB budget was exceeded in 3 of nine RSS comparisons. Both measurements exclude network sockets.
- The median CPU difference against the original engine was **+0.59%**. Comparing the current guarded path to the same engine's trusted movement gave **+0.55%**. At a simulated 20 Hz the latter corresponds to **+0.03% of one core**. The relative CPU target of less than 0.1% was missed. At 20K the original-engine comparison ranged from −0.75% to +2.43% across rounds.

## Memory accounting

Run `cargo test -p comfort-engine --locked sequential_20k -- --nocapture`. The test inserts 20,000 server-issued player IDs, binds the account field in each record, performs a valid action per player and fills the rule and event buffers. It counts inline data and allocated capacity, including unused slots.

| Component | Bytes |
|---|---:|
| 79 blocks × 256 records × 40 bytes | 808,960 |
| 128 block descriptors × 72 bytes including occupancy and generation metadata | 9,216 |
| 256 events × 80 bytes | 20,480 |
| Eight rule pointers and tags | 128 |
| Policy and table including collection headers | 192 |
| **Total** | **838,976** |

The earlier `faf077e` table alone allocated 1,135,616 bytes. Block allocations and descriptors now take 818,176 bytes, down 28%. The latest layout preserves every bit of the sequence, player ID, account ID and server tick. It stores one base ID per sequential block. Mixed generations add a full key array only in affected blocks. Simultaneous slot collisions use the fallback map. Sparse lifetimes, allocator metadata and process-wide residency can push memory above 1 MB. The direct storage test covers sequential IDs and zero overflow allocations.

## Final comparisons

Each cell reports the median of nine paired differences. Relative CPU divides the difference in process CPU seconds by the corresponding control. The one-core column divides the incremental CPU seconds by 100 seconds of simulated play. This estimate assumes the same average input rate at 20 Hz. The runs execute as fast as possible. Negative values reflect variability. RSS uses the higher of the two boundary samples for each process and can miss peaks.

### Against original engine `14b1526`

| Players | Relative CPU | One core at 20 Hz | Tick p50 | Tick p95 | Tick p99 | RSS MiB |
|---:|---:|---:|---:|---:|---:|---:|
| 5,000 | +0.00% | +0.00% | +0.35% | -0.57% | -0.83% | +0.203 |
| 10,000 | +0.00% | +0.00% | +0.70% | +0.87% | -3.00% | +0.468 |
| 20,000 | +0.59% | +0.03% | +1.10% | +0.76% | +2.91% | +0.860 |

### Against the same engine with trusted movement

| Players | Relative CPU | One core at 20 Hz | Tick p50 | Tick p95 | Tick p99 | RSS MiB |
|---:|---:|---:|---:|---:|---:|---:|
| 5,000 | +0.00% | +0.00% | +1.00% | -1.34% | -3.89% | -0.110 |
| 10,000 | +0.51% | +0.01% | +0.37% | +0.93% | +0.59% | -0.079 |
| 20,000 | +0.55% | +0.03% | +0.50% | +0.63% | +0.78% | -0.031 |

Trusted movement uses `move_player` for a diagnostic control. The engine still allocates the action table. This isolates the extra guarded movement work and shares the same single-step collision optimization. Client adapters must always use `move_intent`.

## Reproduction and limits

Run `python3 tools/integrity/compare.py --trusted-control --shared-window --rounds 9` from a checkout with the baseline. The [fixture](../../tools/integrity/workload.rs) warms up for 100 ticks and measures 2,000. One fifth of authenticated sessions move each tick, alternating horizontal quarter-tile displacements. At 20K this is 80,000 intents per simulated second. Each tier starts three builds together after warmup with rotating launch order. CPU includes ingress, engine work and reply draining. Tick samples cover `step_tick` and event clearing. The default policy has no custom rules in this run.

The local macOS process CPU samples have 0.01 s resolution. At five CPU seconds per round one sampling increment equals 0.2% relative CPU. Host scheduling adds further noise. Repeat with higher resolution and longer samples on a quiet release host before setting a 0.1% relative target. CPU, RSS and tick results concern in-process simulation only. Socket transport, hostile traffic, sparse reconnects and game-specific rules require separate qualification.

The [raw CSV](2026-12-27-integrity-small.csv) retains all rounds. Filter on `control` for the final nine-round tables. The other series record development trials. `preliminary` used a 40-byte state with an explicit 8-byte key before the sweep optimization. The final 20K round of that preliminary series overlapped a test build. `previous` compared the optimized sweep with explicit keys against `faf077e`. `direct` measured those explicit keys with the trusted control before shared base IDs were introduced. Its median RSS increase against the original engine at 20K was 1.078 MiB.
