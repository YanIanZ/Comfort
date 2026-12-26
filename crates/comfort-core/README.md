# comfort-core

Foundational primitives for **Comfort Framework**: typed IDs, validated configuration, structured errors, bounded logging, and module lifecycle.

Part of [Comfort Framework](https://github.com/YanIanZ/Comfort), an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

## What's inside

- **Typed IDs** (`ids.rs`): `TickNumber`, `VersionToken`, `SlugId`, `WorldId`, `AccountId`, `IdempotencyKey` — newtype wrappers with validated parsing, no raw `String` leaking into hot paths.
- **Configuration** (`config.rs`): `ComfortConfig` (engine limits) and `DeploymentConfig` (deployment-wide resource budgets), loaded from TOML with env overrides and full validation including worst-case memory estimation.
- **Errors** (`error.rs`): `ComfortError` / `ComfortResult` — structured error taxonomy with `ErrorKind` used uniformly across every crate.
- **Bounded logging** (`logging.rs`): `BoundedLogger` with fixed-size ring semantics; no unbounded queues.
- **Module lifecycle** (`module.rs`): the `Module` trait (`name`, `on_tick`, ...) that `comfort-engine` dispatches, plus `ModuleManager` registration ordering.

## Usage

```rust
use comfort_core::{ComfortConfig, WorldId};

let mut cfg = ComfortConfig::from_toml_str(raw)?;
cfg.apply_env_overrides()?;
cfg.validate()?;

let world = WorldId::parse("overworld-0")?;
```

## Part of Comfort Framework

| Crate | Purpose |
|---|---|
| `comfort` | Public SDK facade (what most downstream games use) |
| `comfort-engine` | Authoritative tick runtime, worlds, AOI, collision |
| `comfort-net` | Bounded TCP/UDP transports and frame codecs |
| `comfort-security` | TLS, ACME, Shield anti-DDoS, RBAC, nftables planner |
| `comfort-storage` | Storage contracts, idempotent ledger, WAL recovery |
| `comfort-adapter-*` | ENet / HTTP / SQLite / PostgreSQL / Lua / WASM adapters |
| `comfort-testkit` | Deterministic clocks, seeded RNG, simulated networks |

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
