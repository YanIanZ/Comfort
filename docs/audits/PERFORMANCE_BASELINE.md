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

## Alpha.3 controlled comparison

On the same Apple M2 system, ran three revisions sequentially after all qualification
compilers and LoadLab processes finished. The 12 groups covered all six revision orders
twice. All binaries use Homebrew Rust 1.99.0 and the release benchmark profile.
The Alpha.1 cached benchmark matched all 47 checked source and manifest files against
`2dd175b`. Built Alpha.2 at `134464d` and the Alpha.3 engine and storage changes at `7b25867`
with the same benchmark workload.

| Metric | Alpha.1 median (range) | Alpha.2 median (range) | Alpha.3 median (range) |
| --- | --- | --- | --- |
| Startup sample | 2.545 ms (1.887–6.152) | 2.353 ms (1.894–3.113) | 2.391 ms (1.923–3.000) |
| Idle RSS | 2,512 KiB (2,496–2,560) | 2,512 KiB (2,496–2,544) | 2,496 KiB (2,480–2,512) |
| Simulated tick p99 | 13.82 µs (8.79–32.75) | 12.75 µs (9.62–32.75) | 8.67 µs (5.38–38.67) |
| Shield checks | 32.12 M/s (26.04–41.44) | 31.63 M/s (28.18–40.62) | 33.61 M/s (29.52–40.48) |

The Alpha.3 `release-minimal` executable measured 487,840 bytes and passed a native
round trip. The simulated tick median fell, while the slowest trial p99 increased.
The Shield ranges overlap across all three revisions, and Alpha.2 and Alpha.3 use
identical Shield source. The reported 19.08M-to-17.66M regression did not recur at that
magnitude in this run. The 35M checks per second target remains unmet by the Alpha.3
median. Shield measurements count API invocations, including rejected requests.

The benchmark starts one process per trial and measures internal startup with `ps`
overhead. Cold end-to-end startup and p99 under representative multiplayer demand
remain separate measurements. The preliminary run that overlapped multiple builds was
excluded from the comparison.

[Raw three-revision output](../benchmarks/2026-12-24-alpha3-apple-m2.txt).

## Release Candidate (`1.1.0-rc.1`) Uncontended Verification

On the same Apple M2 host (`rustc 1.99.0`), after all Docker, LoadLab, and SBOM builds completed, six sequential uncontended trials of `comfort-bench` ran on the integrated `1.1.0-rc.1` candidate (including `Pure Engine Boot` isolated from `/bin/ps` fork overhead alongside the legacy `Startup Latency` interval):

| Metric | Research Target | `1.1.0-rc.1` Median | `1.1.0-rc.1` Range (6 trials) | Gate Status |
| --- | ---: | ---: | ---: | --- |
| `release-minimal` binary | `< 500 KiB` (`512,000 B`) | **487,856 B** (`476.4 KiB`) | Single deterministic build | **PASS** |
| Idle RSS | `< 3 MiB` (`3,072 KiB`) | **2,512 KiB** (`2.45 MiB`) | `2,496–2,528 KiB` | **PASS** |
| Startup interval (incl. `ps`) | `< 5 ms` (`5,000 µs`) | **1,818 µs** (`1.82 ms`) | `1,725–5,023 µs` | **PASS** |
| Pure `ComfortEngine` boot | `< 5 ms` (`5,000 µs`) | **15 µs** (`0.015 ms`) | `14–76 µs` | **PASS** |
| Simulated 250-player tick `p99` | `< 15 µs` | **5.77 µs** | `5.58–14.83 µs` | **PASS** |
| `FrameCodec` 4-frame batching | — | **46.04 M frames/s** | `22.70–46.61 M frames/s` | Recorded |
| SoA 10k-entity AOI query | — | **7.25 µs/query** | `6.94–11.65 µs/query` | Recorded |
| `ShieldEngine` 50k-IP churn | `> 35 M checks/s` | **38.90 M checks/s** | `26.14–40.18 M/s` (warm 2–6: `37.90–40.18 M/s`) | **PASS** |
| Mandatory external services | `0` | **0** | Embedded WAL / SQLite | **PASS** |

Raw trial output: [2026-12-25-rc1-apple-m2.txt](../benchmarks/2026-12-25-rc1-apple-m2.txt). Socket-connected 5,000-session measurements are recorded separately in [PLATFORM_QUALIFICATION.md](PLATFORM_QUALIFICATION.md).
