# Comfort 1.3 development · Linux 5K qualification

**24-hour result pending.** The wrapper started 2026-12-28 12:27:50 UTC.
The 86,400-second hold excludes the ramp and both earlier trials. This
shared Ubuntu 22.04 x86_64 VPS tests TCP loopback only. It cannot establish
production capacity or substitute for hardware isolation.

## Preflights on 28 December

| 30 s workload | Minimum active | Replies / 750,000 | Tick p50 / p95 / p99 / p99.9 (ms) | Peak server RSS (KiB) | Sampled queue high (bytes) | Recovery (ms) |
|---|---:|---:|---|---:|---:|---:|
| [Fixed](cf13-5k-screen.json) | 5,000 | 749,973 | 5.491 / 7.208 / 8.225 / 14.036 | 27,752 | 182,528 | 300 |
| [250 reconnects](cf13-5k-reconnect.json) | 4,844 | 749,971 | 5.641 / 7.438 / 8.331 / 9.808 | 28,052 | 172,760 | 301 |

Both exited 0. The lower population during replacement is permitted only
in the reconnect trial. Both generators completed 2,500 clients each
with at least 149 replies per client. Maximum generator reply p99 was
51.6 ms in both trials. Peak server CPU was 145.07% and 146.00%.
Each server movement count matched the sum of both generator reply counts.
The schedule is a target. The difference from replies does not establish
packet loss. No reported errors, drops, invalid moves, admission rejections,
listen overflows or remaining players or sessions in either run.

## Inputs and reproduction

Source abe99b0aaab3138049e366ca416b414ab07fc7a4 plus local WAL and protocol
changes. SHA-256 of `git diff abe99b0 -- crates` was
`58ccba6579703e3193d34af5b00988a7a1c26470668a5203a8df4602405e2cbe`.
Rust 1.101.0. Use the [wrapper](../../tools/loadlab/soak5k.sh) with fresh
output directories. Each run creates a loopback-only network namespace
and uses a separate server and two generators, 5 ms join spacing,
24/64/256-byte payloads, five scheduled movements per client per second,
and a descriptor limit of 8,192.

```bash
set -e
cargo build --release --frozen -j4 -p comfort-loadlab --bin loadlab-server --bin loadlab-generator
for mode in screen reconnect soak; do
  taskset -c 8-15 nice -n 5 bash tools/loadlab/soak5k.sh "$mode" "../$mode"
done
```

| Artifact | SHA-256 |
|---|---|
| Server | `c5b6f5b52896d045673bae64c31f8d000a692a340e9eb2f6feaabdeb2d75067a` |
| Generator | `f41492e354091a149aa5655ac904a24e1affd6c4d2aa49550f712de41098371d` |
| Driver | `d539557915888787137af00156b976af1d2c44e70ffb0fa7d5f2abdec098ea2e` |
| Wrapper | `39f337cd8df23dcac4be479af207591cf0a79806a8a2f7b6846a8b8496ce3390` |

Before recording a pass, verify the wrapper exit code and duration,
cross-check both generator reports against the server, inspect queue and
resident memory trends, and verify complete cleanup. Retain incomplete
or failed trials alongside successful evidence.
