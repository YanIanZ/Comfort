# comfort-testkit

Deterministic simulation and fault-injection harnesses for **Comfort Framework**: manual clocks, seeded PRNGs, simulated packet networks, and fault injectors. Makes tests reproducible without wall-clock flakiness.

Part of [Comfort Framework](https://github.com/YanIanZ/Comfort), an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

## What's inside

- **ManualClock**: thread-safe deterministic clock with `advance` — no sleeping in tests.
- **DeterministicRng**: seeded, reproducible randomness.
- **SimulatedNetwork**: in-memory packet network with controllable latency, loss, reorder, and partition.
- **FaultInjector**: scripted failure injection (dropped frames, slow writes, backend termination).

## Usage

```rust
use comfort_testkit::{ManualClock, DeterministicRng};

let clock = ManualClock::new(1_700_000_000_000);
clock.advance_ms(16);
```

## Part of Comfort Framework

Opt-in via the `testkit` feature of the `comfort` facade. Dev-dependency of the workspace test suite.

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
