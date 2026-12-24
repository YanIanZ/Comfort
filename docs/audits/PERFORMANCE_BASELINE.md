# Comfort 1.1 performance baseline

Source commit `cf39f3d`, Apple M2 MacBook Air (`Mac14,2`), 8 logical CPUs and 16 GiB RAM, macOS 27.0.1 (26A434), Rust 1.99.0 (Homebrew). Five sequential processes used the same binary on 2026-12-24. The host ran ordinary background processes.

```sh
cargo build --profile release-minimal --locked -p comfort-example-minimal-server
wc -c < target/release-minimal/comfort-example-minimal-server
cargo build --release --locked -p comfort-benches
for trial in 1 2 3 4 5; do target/release/comfort-bench; done
```

| Metric | Historical M2 | Re-run median | Re-run range |
| --- | ---: | ---: | ---: |
| Minimal binary | 476 KiB | 487,872 B (476.4 KiB) | Single build |
| Startup interval | 5.29 ms | 2.110 ms | 1.803–5.614 ms |
| Idle RSS | 2.5 MiB | 2,528 KiB | 2,512–2,544 KiB |
| Tick p99 | 19.71 µs | 8.46 µs | 8.25–27.50 µs |
| Shield admissions | 32.2 M/s | 41.07 M/s | 30.12–42.61 M/s |

The workload creates 250 simulated engine players and runs 500 ticks with 64 attempted moves per tick. The Shield workload calls the local admission API on 50,000 synthetic addresses. The SQLite workload uses an in-memory database. The startup interval includes launching `ps`, and the reported peak RSS is an end-of-workload sample. There were no connected clients, disk WAL transactions, continuous memory samples or packet-level network measurements. Trial ranges on the same source span the historical startup, tick and Shield results, so these measurements establish no improvement or regression against the historical reference.

[Raw trial output](../benchmarks/2026-12-24-cf39f3d-apple-m2.txt).

## Alpha comparison

The same hardware, Rust version and commands were used for `1.1.0-alpha.1`. Both benchmark sessions ran with background processes. Candidate trials overlapped other local builds, so the table reports observed differences without attributing them to code changes.

| Metric | Baseline median | Alpha median | Alpha range |
| --- | ---: | ---: | ---: |
| Minimal binary | 487,872 B | 487,872 B | Single build |
| Startup interval | 2.110 ms | 2.833 ms | 2.187–4.368 ms |
| Idle RSS | 2,528 KiB | 2,512 KiB | 2,512–2,544 KiB |
| Tick p99 | 8.46 µs | 29.62 µs | 21.67–41.00 µs |
| Shield admissions | 41.07 M/s | 37.47 M/s | 32.56–41.66 M/s |

The alpha p99, startup interval and admission-rate medians regressed in these samples. Controlled A/B runs and real socket workloads are pending before making performance claims. [Alpha raw output](../benchmarks/2026-12-24-f119ba4-apple-m2.txt).

## Alpha.2 paired run

Compared main `2dd175b` with alpha.2 `a5d6097`. Both benchmark binaries were built with Homebrew Rust 1.99.0 using `cargo build --release --locked -p comfort-benches`. On the same Apple M2 host, 12 serial pairs alternated binary order. Local build jobs had finished before sampling. Normal OS activity and the benchmark's process sampling overhead still apply.

| Metric | Alpha.1 median (range) | Alpha.2 median (range) |
| --- | ---: | ---: |
| Minimal binary | 487,872 B | 487,856 B |
| Startup sample | 2.014 ms (1.714–12.984) | 2.818 ms (1.690–7.188) |
| Idle RSS | 2,512 KiB (2,496–2,528) | 2,512 KiB (2,496–2,544) |
| Simulated tick p99 | 13.04 µs (8.50–42.21) | 9.65 µs (8.25–52.79) |
| FrameCodec batching | 36.04 M frames/s (25.13–37.49) | 47.98 M frames/s (40.70–48.60) |
| Shield admission | 41.90 M checks/s (27.09–44.68) | 41.47 M checks/s (29.48–45.27) |

In this microbenchmark the FrameCodec median rose by about 33%, consistent with removing a temporary encode buffer. Startup median rose and the largest per-trial tick p99 increased. Startup and Shield ranges overlap and the interval includes `ps` overhead. The workload uses in-process simulated players. Real socket throughput, p99 under socket load, and Shield throughput under concurrent traffic remain open.

[Raw paired trial output](../benchmarks/2026-12-24-alpha2-apple-m2.txt).
