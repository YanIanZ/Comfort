# Benchmarks & Release Profiles (P0–P6)

## RC1 TCP loopback trials

**5,000 concurrent TCP connections** is the highest tier that passed on all three tested configurations. Each tier ran for 10–30 seconds. Larger counts are experimental. In-process Shield and gameplay simulations measure CPU and tick overhead separately from network capacity.

The [Linux x86_64 report and raw data](https://github.com/YanIanZ/Comfort/blob/main/docs/benchmarks/2026-12-26-rc1-loadlab-linux-x64.md) cover three CPU configurations at commit `2328a38`. At 5,000 sessions, tick p99 ranged from 12.561 to 28.044 ms. All trials passed the 40 ms harness limit and missed the 5.5 ms research target. The 16-vCPU trial passed 7,500 sessions and failed at 10,000. The trials used short windows and a local TCP echo workload. Browser traffic and production capacity remain unmeasured.

## Methodology & Recorded Environment (P0)

The P0–P6 measurements below were executed locally using seeded deterministic workloads (`DeterministicRng::from_seed(0xBE4C_2026)`) via:

```bash
cargo run --release -p comfort-benches
```

- **Hardware**: Apple M2 (8 cores, 16 GiB unified RAM)
- **OS / Kernel**: macOS (`aarch64-apple-darwin`, Darwin 27.0.0)
- **Toolchain**: `rustc 1.99.0 (b94084d7 2026-09-28)`, `cargo 1.99.0`
- **Release Profile**: `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`, `panic = "abort"`

## Measured Runtime & Kernel Metrics (P0–P4)

| Metric / Workload | Measured Result | Notes |
|---|---|---|
| **Engine Cold Startup** (`ComfortEngine::new` + `start`) | **5,289 us** (~5.29 ms) | Includes config validation, module init, buffer pool, Shield |
| **Process RSS (Idle -> Peak)** | **2,528 KiB -> 6,240 KiB** | ~2.5 MiB idle, ~6.1 MiB peak after 250 players + 10k entities + SQLite + 50k IP churn |
| **Authoritative Tick Latency** (250 players, 64 swept collisions/tick) | **p50 = 12.46 us \| p95 = 16.33 us \| p99 = 19.71 us** | < 0.04% of a 50,000 us (20 Hz) tick budget |
| **`FrameCodec` MTU Packet Batching** (4 frames/batch encode+decode) | **20,488,829 frames/sec** | Zero-preallocation header guard + `SmallVec` unpack |
| **SoA 4-Wide Radial AOI Kernel** (10,000 entities) | **12.21 us/query** | Safe 4-lane vectorizable `filter_entities_within_radius_soa` |
| **`ShieldEngine` 50,000-IP Churn** | **32,219,962 checks/sec** | Bounded LRU+TTL map (`tracked_ips = 1,249 <= 16,384`) |
| **SQLite `WAL` Atomic Transfer** (`BEGIN IMMEDIATE` + idempotency + audit) | **p50 = 30.00 us \| p95 = 37.21 us \| p99 = 45.54 us** | Worker-thread isolated; zero locks across `.await` |

## Polyglot & Accelerator Evaluation Summary (P2–P5)

- **P1 (Rust Data Structures)**: `Bytes`/`BytesMut` (`BufferPool`), `SmallVec<[PlayerId; 8]>` (`SpatialInterestGrid`), `SmallVec<[WireFrame; 4]>`, and 4-wide SoA coordinate layout keep tick p99 under `20 us` in 100% safe Rust.
- **P2 (Zig / Native SIMD FFI)**: Evaluated against the `12.21 us` 10k-entity SoA Rust kernel; FFI marshaling overhead was unnecessary for default builds because LLVM auto-vectorizes the 4-lane safe Rust loop without `unsafe` FFI unwinding risks.
- **P3 (Sandboxed Scripting)**: `ComfortScriptVm` (zero C dependency) and optional `luau` (`--features luau`, Roblox Luau bytecode VM) enforce strict instruction fuel and memory bounds.
- **P4 (GPU / WGSL Batch Compute)**: Deferred as non-default because CPU SoA AOI completes in `12.21 us` (faster than PCIe/command-buffer dispatch overhead for typical server entity counts).
- **P5 (External Tooling / DBs)**: No mandatory Node.js, Python, or Redis daemon; embedded `WalStorage` and `SqliteStorage` cover single-node persistence, with optional `PostgresStorage` for shared relational deployments.

## Release Profile Comparison (P6)

| Profile | Cargo Invocation | Stripped Binary Size (`aarch64-apple-darwin`) | Included Capabilities |
|---|---|---|---|
| **`release-minimal` (`minimal`)** | `cargo build --profile release-minimal -p comfort-example-minimal-server` | **476 KiB** | Core, Engine, TCP/UDP, WAL Storage, Shield (`opt-level = "z"`, `lto = "fat"`) |
| **`release` (`minimal`)** | `cargo build --release -p comfort-example-minimal-server` | **624 KiB** | Core, Engine, TCP/UDP, WAL Storage, Shield (`opt-level = 3`, `lto = "thin"`) |
| **`release` (`standard`)** | `cargo build --release -p comfort-example-https-gateway` | **3.0 MiB** | Full `rustls` TLS 1.3/1.2, Hyper HTTP/1.1+H2, ACME, Argon2id, RBAC, Bundled SQLite, Admin Prometheus |
| **`extended`** | `cargo test -p comfort --no-default-features --features extended` | Verified via `cargo test` | Adds `tokio-postgres` TLS async adapter, sandboxed Roblox `Luau` VM, and `wasmi` WebAssembly plugin sandbox |

> **Note**: Benchmark figures reflect local single-machine measurements on Apple M2 and do **not** constitute production internet capacity or volumetric DDoS guarantees.

## LoadLab loopback qualification

```sh
cargo run --release --locked -p comfort-loadlab -- 100 15
```

The first argument selects the highest tier. Test inputs include 100, 250, 500, 1,000, 2,500, 5,000, 7,500, 10,000, 12,500, 15,000, 17,500 and 20,000. The second argument is the full hold in seconds (5–86,400). By default the driver stops at the first failed tier. Use a fresh process for each qualification trial.

```sh
# Dedicated Linux host with at least 65,536 available file descriptors.
ulimit -n 65536
cargo build --release --locked -p comfort-loadlab
./target/release/comfort-loadlab 5000 600 --single-tier --loopback-sources
```

The Linux option spreads sockets in groups of eight over IPv4 loopback, preserving default per-IP quotas. The ramp admits up to 200 new clients per second. Single-source development uses 20 per second and a test-only per-IP allowance. The transport ceiling is 150% of the requested population to keep Shield's adaptive headroom. The engine processes up to the greater of 4,096 or three eighths of the client count per tick. Frame sizes are capped at 512 bytes, with eight queue slots per session.

A client sends one 24-byte frame every 200 ms and verifies the channel and payload of each response. Every fifth frame is a heartbeat. Movement uses ordered server-side intent checks. The hold begins after every client has a verified reply. Missing sessions, timeouts, queue or event drops, admission failures and corrupt replies fail the run. The driver stops at the first error. `errors=1` records the stop reason, not an estimate of all affected clients. Require at least five replies per second per client over the window, allowing one reply at its boundary, and at least 99% of scheduled ticks.

Tick latency covers engine stepping and event drain. The histogram rounds up to microseconds through 40 ms and uses 100 µs bins above 40 ms, saturating at 1.04 seconds. Tick and in-memory SQLite checkpoint p99 must each stay at or below 40 ms. I/O and maximum reply gap deadlines are 750 ms. RSS includes client and server, with a 384 MiB ceiling. Linux uses VmHWM and interval CPU from process user and system counters. Other Unix hosts use sampled ps values. Three consecutive samples at or above 400% CPU through 5,000 clients or 700% above that fail the tier. Qualifying the experimental 20,000-connection target requires three separate holds of at least 600 seconds. Measure a representative 24-hour soak independently.

## Comfort 1.2 soak

The 28 December 2026 result on e53e33f passed with 5,000 authenticated sessions for 86,400 seconds, tick p99 of 11.440 ms, zero reported drops and no remaining sessions or players. See `docs/benchmarks/2026-12-27-5k-soak.md` in the repository.

Use the split-process driver on a quiet Linux host. The commands below need
unprivileged user and network namespaces, `ip`, Python 3, Bash and GNU coreutils.
Use a fresh output directory per run. Keep ticket files outside the evidence.

```sh
cargo build --release --locked -p comfort-loadlab --bin loadlab-server --bin loadlab-generator
export CARGO_TARGET_DIR="$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
git rev-parse HEAD > revision.txt
bash tools/loadlab/soak5k.sh screen screen-5k &&
bash tools/loadlab/soak5k.sh reconnect reconnect-5k &&
bash tools/loadlab/soak5k.sh soak soak-5k
```

The first two holds last 30 seconds. The second replaces every twentieth
connection once, for 250 reconnects. The last hold lasts 24 hours without
replacements. Each trial runs two generators and a separate server in a new
loopback namespace. The ramp staggers starts by 5 ms and stays outside the
hold. Each authenticated participant schedules five movement requests per
second with 24, 64 and 256 byte payloads. Shield and gameplay checks stay on.

Require at least 95% of scheduled replies per generator, at least 99% of
20 Hz ticks, tick p99 below 40 ms and server peak RSS at most 384 MiB.
Require zero unexpected errors, drops, rejected moves or admissions, and no
remaining sessions or players after teardown. The reconnect trial permits
a temporary population dip. Do not count it toward the continuous hold.

Keep `started.utc`, `finished.utc`, `environment.txt`, `SHA256SUMS`, `exit-code`
and the entire `run/` directory. Check the wrapper exit code as well as
`run/summary.json`. Review `run/server.log` for queue growth and
`run/samples.jsonl` for RSS trends. The server log reports peak RSS.
The last value for each task in the samples is resident pages shared by
threads of the same process. Use one task per process. A running process
or partial log cannot establish a pass.

## Historical Linux ARM64 run

Use the reproduction container for the multiflow scenario:

```sh
docker build --platform linux/arm64 -f tools/loadlab/Dockerfile \
  -t comfort-loadlab-qualification:local .
docker run --rm --network none --platform linux/arm64 \
  --ulimit nofile=16384:16384 --memory 768m --cpus 4 \
  comfort-loadlab-qualification:local 5000 10 --loopback-sources
```

The 10-second Linux ARM64 tier run reached 5,000 simultaneous TCP sessions, with
237,399 verified replies, zero client errors, and zero admission rejections in
the last tier. The last tier measured 10.18 ms tick p99, 1.34 ms SQLite checkpoint
p99, 93,828 KiB peak sampled RSS, and 1,117,439 payload bytes per second. The result
applies to the specified in-process loopback workload and ten-second tiers.

A third run on the integrated `1.1.0-beta.2` stack ([raw output](../benchmarks/2026-12-25-loadlab-beta2-linux-arm64.txt))
re-verified all six tiers with `DeploymentConfig`, shared transport frame-queue byte budgets,
and the plugin registry integrated: at 5,000 simultaneous sessions, 237,421 replies completed
with zero errors, drops, or rejections (`5.82 ms` tick p99, `0.31 ms` SQLite p99,
`92,672 KiB` peak RSS, `74.5%` peak CPU, and `1,117,749` payload bytes/sec).

## HyperCore 1.2 evidence

A1 median simulated tick p50 improved from 7.71 to 5.12 µs (34%); p99 was inconclusive. A5 peak RSS decreased by 272 KiB (4.3%) in a 250-player workload. Beta.1 SDK core is reported at approximately 3.3 KiB gzip. These are separate workload measurements, not a fresh integrated Beta.1 benchmark. The 10,000-session B2 objective and per-session memory/scaling targets remain unverified. See [raw benchmark reports](https://github.com/YanIanZ/Comfort/tree/main/docs/benchmarks).

## Comfort 1.3 soak

The [24-hour report](https://github.com/YanIanZ/Comfort/blob/v1.3.0/docs/benchmarks/cf13-5k-soak.md)
covers 5,000 authenticated sessions on Linux TCP loopback. The 20 Hz server
recorded tick p50/p95/p99/p99.9 of 5.606/8.535/10.348/14.557 ms with
2,159,994,971 replies. Reported errors and drops were zero. All sessions
departed. Peak server RSS was 29,804 KiB. Hourly means rose late in the run.
This workload does not qualify real player data or mixed production traffic.
