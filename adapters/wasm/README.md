# comfort-adapter-wasm

Capability-sandboxed WebAssembly plugin runtime for **Comfort Framework**, powered by `wasmi` 2.0.

Part of [Comfort Framework](https://github.com/YanIanZ/Comfort), an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

## Security invariants

- **Deny-by-default imports, zero WASI**: guests cannot import `wasi_snapshot_preview1`, filesystem, socket, clock, or random syscalls. Only explicitly granted `"comfort"` host functions matching `ScriptSandboxConfig::capabilities` are linked; undeclared imports fail validation with `ErrorKind::Forbidden`.
- **Deterministic fuel termination**: `wasmi::Config::consume_fuel(true)` bounds every guest call to `sandbox.max_instructions`.
- **Hard memory & instance limits**: at most 1 memory, 1 table (≤256 elements), 1 instance, `sandbox.max_memory_bytes` with `trap_on_grow_failure(true)`.
- **Bounded budgets**: caps `.wasm` input bytes (`max_module_bytes`) and host-side allocations (`max_host_output_bytes`).
- **Excluded from `minimal`**: the `comfort` minimal profile stays free of WASM runtime weight.

## Usage

Enable via the `comfort` facade:

```toml
[dependencies]
comfort = { version = "1.1.1", features = ["wasm"] }
```

Or directly:

```toml
[dependencies]
comfort-adapter-wasm = "1.1.1"
```

## Part of Comfort Framework

Depends on `comfort-adapter-lua` (shared sandbox config types). Exposed as `comfort::adapters::wasm` behind the `wasm` feature (in `extended`). See [ADR 0006](https://github.com/YanIanZ/Comfort/tree/main/docs/adr).

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
