# comfort-adapter-lua

Capability-sandboxed gameplay scripting for **Comfort Framework**.

Part of [Comfort Framework](https://github.com/YanIanZ/Comfort), an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

## What's inside

- **`ComfortScriptVm`** (zero C dependency): a deterministic rule/quest scripting language with integer/string variables, arithmetic, conditionals, bounded `repeat N { ... }` loops, and explicit capability-gated host actions (`emit_event`, `set_var`, `grant_score`). Enforces instruction fuel, memory byte quota, and nesting depth limits.
- **`PluginRegistry`**: bounded, deny-by-default plugin registry with capability-checked manifests, per-plugin hook budgets, registry-wide limits, lifecycle status, and dispatch output caps.
- **`SubprocessPluginSandbox`** (feature `subprocess_isolation`): out-of-process isolation for child crashes, hangs (wall-clock kill deadline), stdout floods, and capability spoofing.
- **Optional `luau` feature** (`LuauSandbox`): embeds Roblox Luau (`mlua`) in strict sandbox mode with `set_memory_limit`, VM interrupt fuel, and capability-filtered host bindings — zero filesystem, network, or OS process access.

## Usage

Enable via the `comfort` facade:

```toml
[dependencies]
comfort = { version = "1.1.1", features = ["lua"] }
```

Or directly:

```toml
[dependencies]
comfort-adapter-lua = "1.1.1"
```

## Part of Comfort Framework

Depends on `comfort-engine`. Exposed as `comfort::adapters::lua` behind the `lua` feature (default in `standard`); `luau` is in `extended`.

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
