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

The optional WebAssembly engine remains under evaluation in
[ADR 0006](../adr/0006-wasm-runtime-evaluation.md).
