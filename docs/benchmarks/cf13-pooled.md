# R04 — pooled UDP decode

The [owned probe](cf13-codec.md) used fresh packet storage. This follow-up
uses the default TransportHub pool and repeats the UDP listener's acquire,
extend, split, freeze, decode, release and recycle sequence. Split storage
already shares ownership, so avoiding a slice clone has a different cost.
The probe drops decoded frames before recycling, matching the buffer lifetime
when the default bounded queue detaches payloads. It excludes actual queue
copies, connection admission, sockets, engine ticks and concurrent pool users.
Before timing, each process checks the exact decoded frames. It verifies one
buffer remains in the pool after 2,000,000 iterations.

## Reproduction

Apple M2, macOS 27.0.1 arm64, rustc 1.99.0 Homebrew, release profile with
thin LTO, one codegen unit, panic abort. Other team builds paused during
sampling. Use the revision containing this report as HEAD. The only runtime
difference between builds is crates/comfort-net/src/codec.rs.

    export CARGO_BUILD_JOBS=2
    tmp=$(mktemp -d)
    git archive HEAD | tar -x -C "$tmp"
    git show 1792ba9:crates/comfort-net/src/codec.rs > "$tmp/crates/comfort-net/src/codec.rs"
    (cd "$tmp" && cargo build --locked --release -p comfort-net --example codec-profile)
    cp "$tmp/target/release/examples/codec-profile" "$tmp/before"
    git show HEAD:crates/comfort-net/src/codec.rs > "$tmp/crates/comfort-net/src/codec.rs"
    (cd "$tmp" && cargo build --locked --release -p comfort-net --example codec-profile)
    python3 scripts/codec-pairs.py "$tmp/before" "$tmp/target/release/examples/codec-profile"

## Results

[Raw data](cf13-pooled.csv) includes the initial pair (trial 0) per size.
Trials 1–6 alternate order. Each trial uses fresh processes for both variants.
Sample variances are in squared units. Process CPU includes startup and exit.
CPU % uses user plus system time divided by elapsed time including launch.

| Frames | Metric | Baseline median | Variance | Revised median | Variance |
|---|---|---:|---:|---:|---:|
|1|Loop ms|86.471|21.056|81.905|9.053|
|1|CPU ms|82.227|3.094|76.642|1.387|
|1|CPU %|88.89|10.75|87.73|4.24|
|1|Peak RSS bytes|1843200|80530637|1851392|44739243|
|4|Loop ms|149.016|96.829|142.866|65.113|
|4|CPU ms|137.343|10.992|132.117|7.733|
|4|CPU %|88.31|12.46|90.01|15.03|
|4|Peak RSS bytes|1843200|80530637|1851392|71582788|

Median CPU time fell 6.8% for one frame and 3.8% for four. The revised code
used less CPU in six of six and five of six respective warm pairs. Peak RSS
rose 8 KiB at both medians. These measurements support lower CPU cost in
the isolated pooled path. Server throughput and packet loss remain unmeasured
by this probe.
