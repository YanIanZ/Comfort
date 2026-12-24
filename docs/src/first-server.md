# Your First Comfort Server

Below is a complete, runnable TCP multiplayer server built with `comfort::prelude::*` (matching `examples/minimal-server/src/main.rs`):

```rust
use bytes::Bytes;
use comfort::net::spawn_tcp_listener;
use comfort::prelude::*;

struct HeartbeatModule;

impl Module for HeartbeatModule {
    fn name(&self) -> &'static str {
        "heartbeat"
    }

    fn on_tick(&mut self, _tick: TickNumber, _registry: &mut TypedRegistry) -> ComfortResult<()> {
        Ok(())
    }
}

#[tokio::main]
async fn main() -> ComfortResult<()> {
    let cfg = ComfortConfig {
        server_name: "my-first-server".into(),
        ..ComfortConfig::default()
    };

    let mut engine = ComfortEngine::new(cfg.clone())?;
    engine.register_module(HeartbeatModule)?;

    let hub = engine.transport().clone();
    engine.set_frame_handler(move |_state, env| {
        let reply = format!("pong:{}", String::from_utf8_lossy(&env.frame.payload));
        hub.send_to(env.session_id, WireFrame::new(env.frame.channel, Bytes::from(reply))?)
    });

    let bound = spawn_tcp_listener(
        cfg.transport.tcp_bind,
        engine.transport().clone(),
        engine.shutdown_controller(),
    )
    .await?;

    println!("Listening on tcp://{bound}");
    engine.run_until_shutdown().await
}
```

## Running the Built-In Examples

```bash
# 1. Minimal TCP server end-to-end client roundtrip
cargo run -p comfort-example-minimal-server -- --smoke-test

# 2. Complete 2D tile sandbox multiplayer session (worlds, collision, quests, scripting, dialog, SQLite trade)
cargo run -p comfort-example-sandbox-game

# 3. Hardened TLS 1.3 HTTPS login gateway + loopback admin /readyz verification
cargo run -p comfort-example-https-gateway -- --smoke-test
```
