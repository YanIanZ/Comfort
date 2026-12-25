# Modules, Lifecycle & Typed Registry

Comfort eliminates global mutable singletons (`lazy_static!` / `OnceLock` service locators) in favor of an instance-owned `TypedRegistry` and topological `ModuleManager`.

## Writing a Custom Module

```rust
use comfort::prelude::*;

#[derive(Debug, Default)]
struct MatchTimer {
    ticks_elapsed: u64,
}

struct MatchmakingModule;

impl Module for MatchmakingModule {
    fn name(&self) -> &'static str {
        "matchmaking"
    }

    // Guaranteed to initialize and start AFTER listed dependencies, and stop BEFORE them:
    fn dependencies(&self) -> &'static [&'static str] {
        &[]
    }

    fn on_init(&mut self, registry: &mut TypedRegistry) -> ComfortResult<()> {
        registry.insert(MatchTimer::default());
        Ok(())
    }

    fn on_tick(&mut self, _tick: TickNumber, registry: &mut TypedRegistry) -> ComfortResult<()> {
        if let Some(timer) = registry.get_mut::<MatchTimer>() {
            timer.ticks_elapsed += 1;
        }
        Ok(())
    }

    fn on_stop(&mut self, _registry: &mut TypedRegistry) -> ComfortResult<()> {
        Ok(())
    }
}
```

## Lifecycle Guarantees

- **Cycle & Missing-Dependency Detection**: `ModuleManager::resolve_order()` runs depth-first cycle detection during startup and fails fast with `ErrorKind::Config` if a dependency is missing or cyclic.
- **Deterministic Tick Execution**: `ComfortEngine::step_tick(now_ms)` runs synchronously in deterministic simulation tests or inside `ComfortEngine::run_until_shutdown().await` at `engine.tick_rate_hz`.
- **Reverse-Order Graceful Shutdown**: `ComfortEngine::shutdown()` marks `/readyz` as `false`, triggers `ShutdownController` across all listeners, and invokes `on_stop` in reverse topological order.

## HyperCore scheduling

A1 reuses activity-transition scratch storage. A2 sorts parallel world tasks by WorldId before assignment, with bounded worker count and dispatch thresholds. Insertion-order equivalence has regression coverage; multi-core scaling and region-level execution require separate qualification.
