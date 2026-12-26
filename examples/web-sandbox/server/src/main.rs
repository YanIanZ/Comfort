//! B1 Comfort Web: playable browser multiplayer sandbox example.
//!
//! Runs an HTTP/WS gateway serving the static browser client and an authoritative
//! 2D tile world over WebSocket using the versioned `comfort-protocol` binary framing.
//!
//! Run: cargo run -p comfort-example-web-sandbox -- --smoke-test
//! Open: http://127.0.0.1:8080/

use comfort::prelude::*;
use comfort_example_web_sandbox::spawn_sandbox;

fn main() -> ComfortResult<()> {
    let args: Vec<String> = std::env::args().collect();
    let smoke = args.iter().any(|a| a == "--smoke-test");

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async_main(smoke))
}

async fn async_main(smoke: bool) -> ComfortResult<()> {
    let shutdown = ShutdownController::new();
    let running = spawn_sandbox(if smoke { 0 } else { 8080 }, shutdown.clone()).await?;

    println!(
        "web-sandbox listening on http://{} (ws at /ws), admin on {}",
        running.public_addr, running.admin_addr
    );

    if smoke {
        println!("smoke-test: gateway bound, shutting down");
        shutdown.trigger();
        return Ok(());
    }

    tokio::signal::ctrl_c().await.ok();
    shutdown.trigger();
    Ok(())
}
