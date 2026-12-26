//! Local paired CPU and tick benchmark. Run one tier per process in release mode.
use bytes::Bytes;
use comfort::prelude::*;
use std::time::Instant;

// The paired driver reads process CPU and RSS at both boundaries.
fn sample() -> std::io::Result<()> {
    use std::io::Write;
    println!("sample");
    std::io::stdout().flush()?;
    let mut signal = [0];
    std::io::Read::read_exact(&mut std::io::stdin(), &mut signal)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let clients: usize = std::env::args()
        .nth(1)
        .ok_or("expected client count")?
        .parse()?;
    if !matches!(clients, 5000 | 10000 | 20000) {
        return Err("choose 5000, 10000 or 20000".into());
    }
    let mut deployment = DeploymentConfig::default();
    deployment.config.transport.max_connections = clients * 2;
    deployment.config.transport.max_frame_bytes = 512;
    deployment.config.transport.session_queue_capacity = 8;
    deployment.config.engine.max_commands_per_tick = clients;
    let mut engine = ComfortEngine::from_deployment(deployment)?;
    let hub = engine.transport().clone();
    let mut sessions = Vec::with_capacity(clients);
    hub.with_table(|table| -> ComfortResult<()> {
        for index in 0..clients {
            let peer = ([10, (index >> 8) as u8, index as u8, 1], 4000).into();
            let id = table.admit(peer, 0)?;
            table.mark_authenticated(id, None)?;
            sessions.push(id);
        }
        Ok(())
    })?;
    engine.set_frame_handler(|_, envelope| {
        std::hint::black_box(envelope);
        Ok(())
    });
    let frame = WireFrame::new(1, Bytes::from_static(&[1; 32]))?;
    const WARMUP: usize = 100;
    const SAMPLES: usize = 5000;
    let mut timings = Vec::with_capacity(SAMPLES);
    let mut engine_timings = Vec::with_capacity(SAMPLES);
    let paired = std::env::args().nth(2).as_deref() == Some("--paired");
    for tick in 0..WARMUP + SAMPLES {
        if paired && tick == WARMUP {
            sample()?;
        }
        let now = tick as u64 * 50;
        let start = Instant::now();
        hub.with_table(|table| -> ComfortResult<()> {
            for &id in sessions.iter().skip(tick % 4).step_by(4) {
                table.push_inbound(id, frame.clone(), now)?;
            }
            Ok(())
        })?;
        let engine_start = Instant::now();
        let report = engine.step_tick(now)?;
        let engine_duration = engine_start.elapsed();
        assert_eq!(report.frames_processed, clients / 4);
        if tick >= WARMUP {
            engine_timings.push(engine_duration.as_nanos());
            timings.push(start.elapsed().as_nanos());
        }
    }
    if paired {
        sample()?;
    }
    timings.sort_unstable();
    engine_timings.sort_unstable();
    let median = SAMPLES / 2 - 1;
    let p99 = SAMPLES * 99 / 100 - 1;
    println!(
        "clients={clients} median_ns={} p99_ns={} engine_median_ns={} engine_p99_ns={}",
        timings[median], timings[p99], engine_timings[median], engine_timings[p99]
    );
    Ok(())
}
