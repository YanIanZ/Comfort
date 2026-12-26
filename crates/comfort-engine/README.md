# comfort-engine

The authoritative tick runtime of **Comfort Framework**: chunked world state, spatial interest grid, AABB collision, inventory, typed commands, dialog DSL, events, and quests.

Part of [Comfort Framework](https://github.com/YanIanZ/Comfort), an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

## What's inside

- **Authoritative tick loop** (`runtime.rs`): `ComfortEngine::new(config)` / `ComfortEngine::from_deployment(deployment)`, `register_module`, `set_frame_handler`, `step_worlds_parallel`. Fixed-step simulation with a bounded `TickReport` per frame.
- **World state** (`world.rs`): `WorldInstance` with chunked spatial partitioning; `ensure_world` / `try_ensure_world` for bounded world creation; `spawn_player` / `move_player` with AABB collision rejection.
- **Gameplay systems** (`gameplay.rs`): typed command dispatch, dialog DSL with validation, event bus, quest state machines.
- **Inventory** (`inventory.rs`): bounded slot-grid inventory with stack rules.

## Usage

```rust
use comfort::prelude::*; // or comfort_engine directly

let mut engine = ComfortEngine::new(ComfortConfig::default())?;
engine.register_module(TickCounter(0))?;
engine.state_mut().ensure_world(WorldId::parse("w0")?);
// drive ticks from your transport layer
```

See the runnable example: `cargo run -p comfort-example-sandbox-game`.

## Part of Comfort Framework

Used by the `comfort` facade (`comfort::engine`). Depends on `comfort-core`, `comfort-net`, `comfort-storage`, and `comfort-security`.

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
