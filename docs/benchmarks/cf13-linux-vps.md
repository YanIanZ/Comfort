# Linux x86_64 paired benchmark · 2026-12-28

All 14 invocations exited successfully on a shared Ubuntu VPS at
06:08:34–06:08:36 UTC. [Raw trials](cf13-linux-vps.csv) include the
first pair (trial 0). The following medians exclude trial 0. Each tick
percentile describes 500 ticks with 250 simulated players and 64 movement
attempts per tick. The codec processes 50,000 four-frame batches.
The Shield scenario measures IP churn. No client capacity was measured.

| Warm median | Main | 1.3 working tree |
|---|---:|---:|
| Tick p50 (µs) | 12.900 | 12.815 |
| Tick p95 (µs) | 19.20 | 18.03 |
| Tick p99 (µs) | 35.72 | 33.93 |
| FrameCodec (frames/s) | 16,459,853 | 17,546,912.5 |
| AOI (µs/query) | 18.440 | 18.245 |
| Shield (checks/s) | 2,255,554.5 | 2,209,673 |
| SQLite p99 (µs) | 211.595 | 235.000 |
| Idle RSS (KiB) | 3,224 | 3,230 |
| Process peak RSS (KiB) | 8,150 | 8,150 |

Candidate tick p99 ranged from 16.20 to 43.73 µs and was lower in
three of six pairs. Both medians exceed the historical 8.5 µs objective.
Codec throughput was higher in five pairs. Shield throughput was lower
in five pairs and SQLite p99 was higher in four. These short, shared-host
trials cannot attribute the differences to a particular patch.

## Reproduction

- Main 1792ba9da7a2272ca5f1b455194c168d6529ed8c. Candidate
  abe99b0aaab3138049e366ca416b414ab07fc7a4 plus the local WAL and gameplay
  changes. SHA-256 of `git diff abe99b0 -- crates` was
  `58ccba6579703e3193d34af5b00988a7a1c26470668a5203a8df4602405e2cbe`.
  The local integration test changes do not enter the benchmark executable.
- Rust 1.101.0, Intel Xeon E5-2696 v4 virtual CPU. The lockfile and
  benches/src/main.rs compared byte-for-byte equal. Separate source
  trees shared a dependency target directory. Each build log confirmed
  recompilation of the workspace crates. Save each binary before the next build.
- Run the commands below under `taskset -c 2,3 nice -n 19 ionice -c3`.
  Alternate order by trial. Main first on even trials, candidate first on
  odd trials. Measure each saved benchmark with GNU time including the
  timeout wrapper. The CSV final RSS is the harness sample, while peak RSS
  comes from GNU time.

```sh
cargo build --release --frozen -j2 -p comfort-benches --bin comfort-bench \
  -p comfort-example-minimal-server --bin comfort-example-minimal-server
/usr/bin/time -f 'user=%U system=%S elapsed=%e rss_kib=%M exit=%x' \
  timeout 20 ./target/release/comfort-bench
cargo build --profile release-minimal --frozen -j2 -p comfort-example-minimal-server
```

Benchmark SHA-256, main then candidate

```text
edb00eadf9858a9b90b19e59227892e12522ba713ee027b08c47352b82e138c4
9514beabb6f3540a846d9ec7b2a1c72f554ac6ff691f13415405652ed78b9d49
```

## Concurrent workload

The earlier 1.2 soak at e53e33f continued on CPUs 8–15. CPU affinity
separates logical CPUs only. Build and benchmark activity shared host I/O,
memory and caches. Record the overlap when interpreting the soak. Its
sessions and duration do not count toward 1.3 qualification.

On 28 December 2026 the builds and measurements overlapped the soak
at approximately 06:04–06:10 UTC. Through elapsed second 78,874, all
7,664 server samples from second 29 onward reported 5,000 sessions.
Maximum sampled server RSS was 29,588 KiB and maximum queued bytes
were 548,400. The 1.2 run subsequently completed at 08:16:11 UTC with exit 0.
All 5,000 sessions remained active through the hold, with 2,159,999,884
replies against 2,160,000,000 scheduled, zero reported drops and
301 ms recovery. No sessions or players remained. This evidence applies
to e53e33f, whose Git tree matches main 1792ba9.

## Minimal binary

Ubuntu 22.04.5 LTS, release-minimal profile built separately from the
benchmark to avoid unifying features with its standard and testkit profile.
Main measured 595,880 bytes and the candidate 596,800 bytes (+920 bytes).
Both exceed the 500,000-byte objective. SHA-256 in the same order

```text
704c5b3ab6ba55a88343a3dcdd45a1e218075250b60cb466edbfc5017fe76a91
159c1d437e0c18598843557d036476e37f1445d2954783a834107689739972ce
```
