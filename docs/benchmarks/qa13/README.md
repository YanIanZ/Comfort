# Draft PR · Guard WAL key capacity and capture 1.3 socket smoke results

Base 1792ba9, branch `test/v1.3-qualification`. Test and evidence only. No dependency, runtime, schema or public interface changes.

## Threat and coverage

A retried credit must never execute twice after its receipt ages out. The existing eviction suite rotates the 32,768 receipts with another account and compacts once. The failure-injection budget test uses two recent receipts. Neither previously tested whether **a repeatedly compacted, expired key counts against a reduced recovery budget**.

The extended test compacts again after reopening. It expects a 32,768-key budget to fail recovery and 32,769 to succeed. At exact capacity, it checks a recent replay, an expired conflict, and a fresh rejection. Reopening under the default limit must preserve both balances and both replay outcomes. The original fresh checkpoint-name test then runs unchanged. This covers an orderly restart. It cannot establish power-loss safety or correctness of external databases.

Run `cargo test --locked -p comfort-storage --test idempotency_eviction`.

## Validation scope

The CI matrix declares Ubuntu x64 and ARM, macOS and Windows runners. Review actual runner architectures and results per PR. Require all-target and doc tests, feature profiles, Luau, live Postgres, examples and SDK checks alongside the separate security workflow. Review engine parallel-world equivalence, lifecycle, integrity, adapter regressions and wire compatibility on the integrated revision. A configured workflow provides no pass evidence.

## Socket reproduction

Apple M2, Darwin 27.0.0 arm64, Homebrew rustc 1.99.0, Cargo release, descriptor limit 4096. Local loopback, concurrent compilation possible. One short sample per tier screens for failures only.

```sh
cargo build -j2 --release --locked -p comfort-loadlab
python3 tools/loadlab/lab.py 16 5 target/qasplit
for n in 100 250 500 1000; do
  target/release/comfort-loadlab "$n" 5 --single-tier
done
```

Split mode uses one separate generator and reports sampled process peaks individually. Non-Linux hosts lack the runner's source aliases and cap this mode at 16. The combined TCP harness raises its single-IP quota, includes SQLite checkpoint work, and reports **combined** CPU and RSS. Do not compare the modes or interpret aggregate memory as server session cost. Missing counters, including OS packet losses, remain unknown. Hold time and full cohort retention matter independently of tick latency.

Use Linux split mode for 100, 250, 500, 1,000, 2,500 and 5,000. Advance to 10,000 only with measured headroom. Keep 20,000 experimental and 50,000 outside qualification. Require repeated trials with all raw samples, separated CPU/RSS, stable admission and authentication, no unexpected drops, complete responses, clean teardown and sustained holds before drawing performance conclusions.

## Verified smoke results on baseline runtime

[Split raw report](split.json) passed at 16 sessions with 400 of 400 responses, 80 responses/s, zero authentication errors or drops, and zero residual sessions or players. Server peak 3,488 KiB and 0.8% CPU, generator peak 3,264 KiB and 1.2% CPU. The server tick p50/p95/p99/p99.9 was 29/342/1270/1270 µs over 98 ticks. Generator response p99 reached 241.7 ms, including a run with 72.5 ms p99 schedule lag. This is unsuitable for latency qualification.

All combined runs retained their full cohort for 5,000 ms. Reported inbound, outbound and event drops, admission rejections and errors were zero. The harness permits 24 responses per client for five seconds at nominal 5 Hz. The 250 and 500 runs met that floor but returned fewer than the nominal 25 each on average. No dedicated authentication failure counter is available here. Tail percentiles on 99–100 ticks are close to the observed maximum.

| Raw combined run | Tick p50/p95/p99/p99.9 µs | Responses/s | Peak KiB | Peak KiB/client | Peak CPU |
|---|---|---:|---:|---:|---:|
| [100](100.txt) | 68/321/1149/3265 | 500 | 5920 | 59.20 | 3.1% |
| [250](250.txt) | 167/1151/3721/3721 | 1249.6 | 7264 | 29.06 | 8.2% |
| [500](500.txt) | 437/3844/6936/7433 | 2457.4 | 8896 | 17.79 | 14.7% |
| [1000](1000.txt) | 659/2211/5842/5842 | 5000 | 12704 | 12.70 | 22.7% |

No per-tier variance estimate or speedup claim is supported. The 4,096 descriptor limit precludes 2,500 client/server socket pairs in one process as configured.
