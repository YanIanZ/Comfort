# ADR 0006 — Optional WebAssembly runtime evaluation

Status: Accepted & Qualified (`1.1.0-beta.1`). Selected default runtime: `wasmi 2.0.6` (`comfort-adapter-wasm`, optional `wasm` feature excluded from `minimal`); `Wasmtime 40.0.4` retained as a future opt-in candidate for measured compute-heavy plugins. Qualified in `adapters/wasm` for instruction fuel exhaustion, linear memory growth traps (`StoreLimitsBuilder`), deny-by-default/zero-WASI imports, host-output byte accounting, and `PluginRegistry` hook isolation.

Both engines offer fuel controls and per-store resource limits. Wasmi 2.0.6 is an
interpreter with a crate MSRV of Rust 1.86. Wasmtime offers a compiler-backed embedding,
fuel interrupts and optional epoch deadlines. Cargo selected Wasmtime 40.0.4 for the
workspace's Rust 1.89 MSRV during evaluation. Review maintenance and current advisories
for the exact release selected before adding a dependency.

| Criterion | Wasmi | Wasmtime |
| --- | --- | --- |
| Execution | Interpreter | Compiler-backed choices and portable interpretation |
| Termination | Bounded fuel per invocation | Fuel for deterministic tests, plus optional wall-clock epoch interrupt |
| Memory | Limit memory size and count, table sizes and counts, and instances independently | Limit memory size and count, table sizes and counts, and instances independently |
| Deployment | Candidate for lightweight optional workloads | Candidate for workloads that benefit measurably from compilation |

A Comfort embedding must reject undeclared imports and supply only capability-checked
host functions. Count both guest resources and host output, constrain module input size,
and verify that a trapped invocation leaves authoritative state consistent. Prefer one
memory and one instance per guest for the first ABI. Leave WASI disabled unless the
plugin contract explicitly requires a scoped resource.

Compare cold instantiation, warmed execution, peak RSS, binary size, and tick p99 with
the same guest operations and resource budgets. Qualify fuel exhaustion, memory growth,
forbidden imports, host-output accounting, and native platform support before selecting
an engine. Neither dependency enters the minimal profile.

- [Wasmi 2.0.6 metadata](https://crates.io/crates/wasmi/2.0.6)
- [Wasmi store limits](https://docs.rs/wasmi/latest/wasmi/struct.StoreLimitsBuilder.html)
- [Wasmtime 40.0.4 metadata](https://crates.io/crates/wasmtime/40.0.4)
- [Wasmtime store limits](https://docs.rs/wasmtime/latest/wasmtime/struct.StoreLimitsBuilder.html)
- [Wasmtime execution interrupts](https://docs.wasmtime.dev/examples-interrupting-wasm.html)

## Measurement (2026-12-24, Linux ARM64, Rust 1.89)

A standalone harness ran the same WAT module bytes (fuel-metered loop kernel, 10,000 calls,
5,000,000,000 fuel) in both runtimes, 5 trials:

| Runtime | compile (median) | cold instantiate (median) | 10k calls (median) | ns/call | steady RSS (median) |
| --- | --- | --- | --- | --- | --- |
| wasmi 2.0.6 | 2,043 us | 70 us | 1,346 us | 134 | 4,780 KiB |
| wasmtime 40.0.4 | 24,252 us | 41 us | 268 us | 26 | 10,540 KiB |

Wasmtime warms ~5x faster (26 vs 134 ns/call) but compiles ~12x slower and holds ~2.2x the
RSS. Wasmi's lower footprint and simpler interpreter surface suit the optional lightweight
profile; Wasmtime stays available for compute-heavy guests when measured demand appears.
Neither dependency enters the minimal profile.

Raw measurements: [2026-12-24 wasm runtime benchmark](../benchmarks/2026-12-24-wasm-runtime-linux-arm64.txt).
