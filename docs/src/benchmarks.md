# Benchmarks & Release Profiles (P0–P6)

## RC1 TCP loopback trials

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

The two arguments set the highest concurrency tier and the seconds allowed per tier.
The driver advances through 100, 250, 500, 1,000, 2,500 and 5,000 clients until it
reaches the requested tier or stops at a failed threshold. It creates an ephemeral
TCP listener on IPv4 loopback. Each connected client sends paced movement and heartbeat
frames and checks exact replies. The Comfort engine drives the player state. An
in-memory SQLite checkpoint runs once per second through the storage adapter.

Output includes peak connected sessions, replies, errors, client and server payload
throughput, tick p99, SQLite checkpoint p99, and CPU/RSS samples from `ps`. Both
roles share a process, so CPU and memory samples cover the entire experiment. SQLite
measurements cover a worker-backed in-memory operation. The tick timer covers the
engine and event drain. The 40 ms p99 thresholds, 384 MiB RSS limit, 400% process CPU
limit and 750 ms client I/O deadlines are laboratory acceptance settings.

Use only an isolated host for qualification. Use `--loopback-sources` inside an isolated Linux network namespace to distribute at most eight clients per address in the loopback range while retaining the normal per-IP quota. The default single-address scenario exercises that quota. Peak concurrent sessions must reach the
tier, and dropped or invalid responses stop escalation. Host limits must accommodate
two sockets per client. Use independent hosts, database disk I/O, the intended security
front door, network impairments and longer runs for production-capacity decisions.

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
