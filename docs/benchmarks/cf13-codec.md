# Local PR draft — consume owned datagrams in FrameCodec

## Scope and reproduction

The four frames mirror the Comfort bench fixture. Each case copies an encoded
packet into owned storage 2,000,000 times, then repeats with decode and drop.
The single frame case uses the first move. A screening run at baseline took
247555792 / 762300167 ns (copy / copy plus decode) for one frame and
186514167 / 1186477000 ns for four. The separate loops cannot isolate exact
decode costs. In bytes 1.12.2, nonempty Bytes::slice clones the handle,
which can allocate Shared metadata on the first clone of a promotable buffer.
Consuming the validated header via advance avoids that clone. Batch splitting
can still require shared ownership. No allocator counts were measured.

Use macOS 27.0.1 arm64, Apple M2, rustc 1.99.0 Homebrew, locked workspace
release profile (thin LTO, one codegen unit, panic abort). The original baseline used an unpublished intermediate commit. Recreate
that exact source tree using the public main revision and the identical
probe from PR #43. Use the same Cargo target settings for both builds.

    tmp=$(mktemp -d)
    git archive 1792ba9 | tar -x -C "$tmp"
    mkdir -p "$tmp/crates/comfort-net/examples"
    git show 310357b:crates/comfort-net/examples/codec-profile.rs > "$tmp/crates/comfort-net/examples/codec-profile.rs"
    (cd "$tmp" && cargo build --locked --release -p comfort-net --example codec-profile)
    cp "$tmp/target/release/examples/codec-profile" "$tmp/before"
    git show 310357b:crates/comfort-net/src/codec.rs > "$tmp/crates/comfort-net/src/codec.rs"
    cd "$tmp"


    cargo build --locked --release -p comfort-net --example codec-profile
    /usr/bin/time -l ./before
    /usr/bin/time -l target/release/examples/codec-profile

Run seven pairs alternating order starting with baseline first. Trial 0 is
cold, trials 1–6 warm. The CSV repeats process metrics on both frame rows
for each process. Process wall time includes spawn and wait. CPU is user plus
system divided by process wall time, RSS is Darwin peak bytes. Concurrent
builds and host load confound wall time. This measures owned packet decoding,
without sockets, server ticks, authentication, queues, database or generator.

## Review

Malformed packets still pass through the same header checks and exact length
comparison before advance. Empty payloads release backing storage. No new
dependency, unsafe operation, wire format, public signature or queue. The
shared input regression checks retained bytes and payload aliasing. Existing
batch tests cover the four-frame path alongside pre-timing equality checks.
Independent review, CI, and socket qualification remain open.

## Results

[Raw paired runs](cf13-codec.csv). Warm sample medians and sample variances
(in squared units). Wall measurements include preemption.

| Metric | Before | Variance | After | Variance |
|---|---:|---:|---:|---:|
| One frame copy ns |74.96|9413|81.92|118|
| One frame copy + decode ns |259.16|46640|133.91|2592|
| Four frames copy ns |81.19|17192|78.99|2301|
| Four frames copy + decode ns |425.37|23014|411.30|76234|
| Process CPU seconds |0.65910|0.00004879|0.57854|0.00017229|
| Process CPU % |34.93|179.2|39.85|143.8|
| Peak RSS bytes |1982464|930576247|2007040|366861790|

Combined median CPU time fell 12.2%. Every warm patched process used less CPU
time than every baseline process. Peak RSS rose by 24 KiB at the median.
High variance precludes reliable latency, throughput or memory savings claims.

A [second seven-pair series](cf13-instructions.csv) with /usr/bin/time -l
and the same order measured retired instructions across the whole process.
Median fell from 4,619,530,100 to 3,988,176,371.5 (13.7%), sample variances
4.346e13 and 2.418e13. This supports a CPU work reduction even under contention.
