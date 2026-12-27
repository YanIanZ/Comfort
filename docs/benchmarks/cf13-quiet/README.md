# Rechecking the activity gap

On 27 December 2026, run the unchanged binaries from 69b35b6 on Apple M2,
macOS ARM64, rustc 1.99.0 without concurrent project builds. Same combined
server, SQLite and generator, 750 ms activity deadline and default cadence.
One five-second hold per cell, in the order below. Files include host load
averages at start. CPU and RSS include the generator. No OS packet counters.

|Profile|Clients|Tick p99 µs|Result|
|---|---:|---:|---|
|[Release](release-100.txt)|100|321|pass|
|[Release](release-1000.txt)|1000|1361|pass|
|[Debug](debug-100.txt)|100|1346|pass|
|[Debug](debug-1000.txt)|1000|1582|pass|

Run target/{release,debug}/comfort-loadlab N 5 --single-tier after
cargo build --locked -p comfort-loadlab with the appropriate profile.
All four cohorts completed with zero reported errors, admission rejections
or queue drops. These short checks cannot establish sustained reliability.
[Earlier failures](../cf13-integrated/README.md) remain unexplained.
Host contention is plausible, unproven. This TCP harness does not exercise
the owned UDP datagram change.

Subsequent diagnostic commit 2ea0e65 records elapsed time before sending,
wake delay relative to the scheduled tick and exchange duration on failure.
Wake delay can overlap the preceding exchange. Do not sum all three.
The exchange includes client scheduling, transport and server processing.
A deterministic test checks the exact deadline and both delay patterns.

## R01 · Align coordinator and client timing on failure

The earlier tick histogram starts **after** the coordinator wakes and
ends before SQLite checkpoints and resource sampling. A small p99
therefore cannot exclude a scheduling delay or a slow sample. On macOS
the resource sampler invokes `ps` synchronously. The coordinator also
awaits SQLite once per second. Neither is a proven cause of earlier gaps.

Capture both streams with `target/release/comfort-loadlab 1000 5 --single-tier > run.log 2>&1`.
When the loop records an error, the trace retains at most 32 completed
samples (nominally 1.6 s at 20 Hz). It is printed to stderr after shutdown.
Errors returned directly through `?` and failures of final aggregate
thresholds do not trigger this trace. Success summaries are unchanged.

- Subtract `gap_us` from `received_at_us` to locate the previous response
  and subtract `exchange_us` to locate the send. All timestamps share a
  monotonic origin within this run. Durations are truncated to microseconds.
- Compare that interval with `tick_at_us` starts, `tick_wake_late_us` versus
  scheduled time, engine `work_us`, checkpoint `sqlite_us` and resource
  sampling `probe_us`. A zero sample duration can mean no sample was due.
  These clocks overlap. A slow probe can delay the next tick.
- `coordinator_failure_at_us` marks observation, which can lag the client.
  A long exchange with timely coordinator ticks still includes transport,
  queuing, shared worker scheduling and client work. The trace cannot
  attribute latency to one component or recover earlier unsampled runs.

Check with `cargo test --locked -p comfort-loadlab --bin comfort-loadlab`.
Synthetic instants test the 750 ms boundary, client timestamps, delayed
coordinator wake independent of work, and eviction of the oldest sample.

### Controlled failure injection

With the updated release binary on macOS ARM64 (Apple M2, Rust 1.99.0),
launch a fresh combined 100-client, five-second run for each trial. For the
first three, pause only that child process three seconds after launch for
690 ms. Keep the final control running. Other compilation was in progress.
No threshold or timeout changed. The combined process contains both sides.

|Log|Gap µs|Last tick wake delay µs|Result|
|---|---:|---:|---|
|[0](gap-0.txt)|873387|673097|expected failure|
|[1](gap-1.txt)|889727|687508|expected failure|
|[2](gap-2.txt)|860360|660209|expected failure|
|[control](gap-3.txt)|no violation|unreported|100 completed|

Each failure retained 32 ticks. The interval includes time before sending
plus the exchange. A pause shorter than 750 ms can therefore exceed the
deadline between responses. This reproduces the symptom without establishing
why the original runs failed. Timing depends on process launch and tick phase.

```python
import signal, subprocess, time
for pause in [True, True, True, False]:
    with subprocess.Popen(["target/release/comfort-loadlab", "100", "5", "--single-tier"]) as child:
        if pause:
            time.sleep(3)
            child.send_signal(signal.SIGSTOP)
            try:
                time.sleep(0.690)
            finally:
                child.send_signal(signal.SIGCONT)
        print(child.wait(timeout=30))
```
