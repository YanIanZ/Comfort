#![forbid(unsafe_code)]
//! Minimal runnable Comfort Server using the `minimal` feature profile.
//!
//! Run smoke verification:
//! ```bash
//! cargo run -p comfort-example-minimal-server -- --smoke-test
//! ```

use std::time::Duration;

use bytes::Bytes;
use comfort::net::spawn_tcp_listener;
use comfort::prelude::*;

struct HeartbeatModule;

impl Module for HeartbeatModule {
    fn name(&self) -> &'static str {
        "heartbeat"
    }

    fn on_tick(&mut self, tick: TickNumber, _registry: &mut TypedRegistry) -> ComfortResult<()> {
        let _ = tick;
        Ok(())
    }
}

#[tokio::main]
async fn main() -> ComfortResult<()> {
    let smoke_test = std::env::args().any(|a| a == "--smoke-test");

    let mut cfg = ComfortConfig {
        server_name: "comfort-minimal-example".into(),
        ..ComfortConfig::default()
    };
    if smoke_test {
        cfg.transport.tcp_bind = "127.0.0.1:0".parse().expect("loopback");
    }

    let mut engine = ComfortEngine::new(cfg.clone())?;
    engine.register_module(HeartbeatModule)?;

    let hub_clone = engine.transport().clone();
    engine.set_frame_handler(move |_state, env| {
        let reply_text = format!("pong:{}", String::from_utf8_lossy(&env.frame.payload));
        hub_clone.send_to(
            env.session_id,
            WireFrame::new(env.frame.channel, Bytes::from(reply_text))?,
        )
    });

    let bound_addr = spawn_tcp_listener(
        cfg.transport.tcp_bind,
        engine.transport().clone(),
        engine.shutdown_controller(),
    )
    .await?;

    println!("Comfort minimal-server listening on tcp://{bound_addr}");

    if smoke_test {
        let mut client =
            FramedTcpClient::connect(bound_addr, cfg.transport.max_frame_bytes).await?;
        client
            .send(&WireFrame::new(1, Bytes::from_static(b"hello-comfort"))?)
            .await?;
        tokio::time::sleep(Duration::from_millis(20)).await;
        let report = engine.step_tick(20)?;
        let reply = client.recv_timeout(Duration::from_secs(2)).await?;
        assert_eq!(&reply.payload[..], b"pong:hello-comfort");
        println!(
            "Smoke test PASSED (processed {} frame in {} us): {}",
            report.frames_processed,
            report.duration_us,
            String::from_utf8_lossy(&reply.payload)
        );
        engine.shutdown()?;
        return Ok(());
    }

    let shutdown = engine.shutdown_controller();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        shutdown.trigger();
    });
    engine.run_until_shutdown().await
}
