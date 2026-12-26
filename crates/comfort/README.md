# comfort

Public SDK facade for **Comfort Framework**, powered by **Comfort Engine** — an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

One `use comfort::prelude::*;` re-exports the whole stack. Pick a feature profile; unused adapters compile out entirely.

## Quickstart

```rust
use comfort::prelude::*;

struct TickCounter(u64);

impl Module for TickCounter {
    fn name(&self) -> &'static str { "tick-counter" }
    fn on_tick(&mut self, _tick: TickNumber, _reg: &mut TypedRegistry) -> ComfortResult<()> {
        self.0 += 1;
        Ok(())
    }
}

let mut engine = ComfortEngine::new(ComfortConfig::default())?;
engine.register_module(TickCounter(0))?;
```

Runnable end-to-end examples (zero external daemons):

```bash
cargo run -p comfort-example-minimal-server -- --smoke-test
cargo run -p comfort-example-https-gateway -- --smoke-test
cargo run -p comfort-example-sandbox-game
```

## Feature profiles

| Feature | Default | What you get |
|---|---|---|
| `minimal` | – | Core, engine, TCP/UDP, WAL storage, Shield. ~476 KiB stripped binary. |
| `standard` | ✔ | `enet` (reliable UDP + cookies), `http` (rustls HTTPS gateway + ACME + loopback admin), `sqlite` (bundled WAL persistence), `lua` (sandboxed scripting + subprocess isolation). |
| `extended` | – | `standard` + `postgres` (async TLS PostgreSQL) + `luau` (Roblox Luau sandbox) + `wasm` (wasmi plugin sandbox). |
| `experimental` | – | Alias for `extended`. |

Individual features: `enet`, `http`, `sqlite`, `postgres`, `lua`, `luau`, `wasm`, `testkit`.

## Modules

- `comfort::core`, `comfort::engine`, `comfort::net`, `comfort::security`, `comfort::storage`
- `comfort::adapters::{enet, http, lua, postgres, sqlite, wasm}` (feature-gated)
- `comfort::prelude` — curated re-exports for downstream games

## Security posture

- `#![forbid(unsafe_code)]` across the workspace.
- Bounded queues, maps, and buffers everywhere; no unbounded allocation on untrusted input.
- UDP handshake uses stateless HMAC cookies; pre-auth responses never exceed request size (anti-amplification).
- **Not "DDoS-proof"**: no software can stop volumetric L3/L4 floods that saturate the upstream link. Pair with upstream scrubbing. See [SECURITY.md](https://github.com/YanIanZ/Comfort/blob/main/SECURITY.md).

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
