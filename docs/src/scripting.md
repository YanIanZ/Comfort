# Commands, Dialogs, Events, Quests & Scripting

## Typed Slash Commands (`CommandRouter`)

`CommandRouter` enforces a 256-byte line limit, 16-argument cap, automatic `/help` generation filtered by caller permissions, and RBAC `Permission` checks:

```rust
engine.state_mut().commands.register(
    "kick",
    "/kick <player>",
    Some(Permission::ModModerate),
    |_ctx, args| Ok(format!("Kicked {}", args.first().copied().unwrap_or("unknown"))),
)?;
```

## Validated Declarative Dialog DSL (`DialogSpec`)

Game servers often suffer from form-injection bugs when trusting arbitrary client dialog responses. `DialogSpec` declares allowed inputs and button actions up front, and `validate_submission` rejects forged buttons, undeclared fields, empty required fields, and oversized strings:

```rust
let dialog = DialogSpec::builder("market_buy", "Buy Seeds")?
    .label("Enter bundle quantity (1-99)")
    .text_input("qty", "Quantity", 2, true)?
    .button("confirm_buy", "Purchase")?
    .build()?;

dialog.validate_submission("confirm_buy", &client_inputs)?;
```

## Quests, Activities & Bounded Event Bus

- `EventBus::new(capacity)` queues `GameEvent` items with a hard ceiling so recursive triggers cannot stall ticks.
- `QuestTracker` tracks objective progress and blocks duplicate reward claims (`ErrorKind::Conflict`).
- `ScheduledActivity` transitions deterministically across `Warmup -> Active -> Completed` based on `TickNumber`.

## Capability-Sandboxed Scripting (`comfort-adapter-lua`)

Comfort provides two sandboxed execution backends sharing `ScriptSandboxConfig` (`max_instructions`, `max_memory_bytes`, `max_depth`, and deny-by-default `ScriptCapability` allowlists):

1. **`ComfortScriptVm`** (*enabled in `standard`*): Pure-Rust deterministic DSL requiring zero C compiler. Infinite loops terminate cleanly with `ErrorKind::Script` once `max_instructions` fuel is exhausted.
2. **`luau_vm::LuauSandbox`** (*enabled via `--features luau` / `extended`*): Embeds Roblox Luau (`mlua`) with `lua.sandbox(true)`, hard allocator memory limits, VM instruction interrupts, and zero filesystem, network, or OS execution globals.

## Plugin trust and resource accounting

Native Rust modules run in the host process as trusted code and follow the
[engine lifecycle](engine.md). ComfortScript and Luau run through their guest
adapters. Luau bounds inputs before populating the VM and limits the host's
collected event output as well as guest allocations. Its compiler has a bounded
temporary allowance, and the retained guest memory and emitted event data are
checked against the configured execution budget when the invocation returns.

### Plugin registry (adapters/lua/src/plugin.rs)

Optional plugins register with a bounded, deny-by-default registry before they
can execute:

- A PluginManifest declares the plugin name, requested capabilities, per-hook
  sandbox limits, and a hook budget. Registration fails unless the operator
  granted every requested capability.
- The registry caps the number of plugins, the total installed hooks, and the
  combined event-output bytes per dispatch. Every limit is enforced before the
  corresponding action succeeds; failed actions leave the registry unchanged.
- Hooks are enabled or disabled as a unit via PluginStatus, and unregistering
  reclaims the hook budget.

### Sandboxed WebAssembly (`comfort-adapter-wasm`) & Out-of-Process Isolation

Per [ADR 0006](../adr/0006-wasm-runtime-evaluation.md), `comfort-adapter-wasm` (`--features wasm`, included in `extended`) provides a `wasmi 2.0` WebAssembly sandbox (`WasmSandbox`) sharing `ScriptCapability`, `ScriptSandboxConfig`, and `PluginRegistry`:

- **Zero-WASI deny-by-default imports**: Modules importing `wasi_snapshot_preview1` or any ungranted `comfort::*` capability fail validation with `ErrorKind::Forbidden` before instantiation.
- **Fuel & linear memory ceilings**: `wasmi::Config::consume_fuel(true)` enforces `max_instructions` per call, while `StoreLimitsBuilder` restricts each guest store to 1 memory (`<= max_memory_bytes`, `trap_on_grow_failure(true)`), 1 table, and 1 instance, alongside `max_host_output_bytes` accounting.
- **Out-of-process crash/hang isolation (`SubprocessPluginSandbox`)**: For untrusted external workers, `comfort_adapter_lua::subprocess::SubprocessPluginSandbox` runs guests in an environment-cleared child OS process with bounded `stdin`/`stdout`/`stderr` pipes, wall-clock `kill()` deadlines, and host-side capability re-verification so child crashes or hangs never affect `ComfortEngine`.
