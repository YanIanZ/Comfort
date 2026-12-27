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
