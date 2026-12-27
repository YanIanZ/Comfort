//! Native in-process qualification. Staged as a comfort-engine example by compare.py.
#![forbid(unsafe_code)]

use std::io::{self, Write};
use std::time::{Duration, Instant};

use bytes::Bytes;
use comfort_core::{ComfortResult, DeploymentConfig, WorldId};
use comfort_engine::ComfortEngine;
use comfort_net::WireFrame;
use comfort_testkit::ManualClock;

const WARMUP: usize = 100;
const TICKS: usize = 2000;
const GROUPS: usize = 5;

// The driver samples process CPU and resident memory at both boundaries.
fn wait_for_driver() {
    println!("sample");
    io::stdout().flush().unwrap();
    let mut line = String::new();
    assert!(io::stdin().read_line(&mut line).unwrap() > 0);
}

fn main() -> ComfortResult<()> {
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    assert!([5000, 10000, 20000].contains(&n));
    let mut cfg = DeploymentConfig::default();
    cfg.config.transport.max_connections = n;
    cfg.config.transport.max_frame_bytes = 512;
    cfg.config.transport.session_queue_capacity = 8;
    cfg.config.shield.max_connections_per_ip = n as u32;
    let mut engine = ComfortEngine::from_deployment(cfg)?;
    let hub = engine.transport().clone();
    let mut sessions = Vec::with_capacity(n);
    for i in 0..n {
        let peer = ([127, 0, 0, 1], (i + 1) as u16).into();
        let session = hub.with_table(|table| table.admit(peer, 0))?;
        let world = WorldId::parse(format!("ZONE_{}", i / 1000))?;
        let player = engine.state_mut().spawn_player(session, world, 5.0, 5.0)?;
        hub.with_table(|table| table.mark_authenticated(session, Some(player)))?;
        sessions.push(session);
        engine.state_mut().events.clear();
    }

    let outbound = hub.clone();
    engine.set_frame_handler(move |state, env| {
        let session = env.session_id;
        let player = outbound.with_table(|table| table.get(session).unwrap().player_id.unwrap());
        let sequence = u64::from_le_bytes(env.frame.payload[..].try_into().unwrap());
        let dx = if sequence % 2 == 1 { 0.25 } else { -0.25 };
        state.move_player(player, dx, 0.0)?;
        outbound.send_to(session, env.frame)
    });

    let clock = ManualClock::new(0);
    let mut samples = Vec::with_capacity(TICKS);
    let mut rejected = 0;
    for tick in 0..WARMUP + TICKS {
        if tick == WARMUP {
            wait_for_driver();
        }
        let now = clock.advance(Duration::from_millis(50));
        let sequence = (tick / GROUPS + 1) as u64;
        let frame = WireFrame::new(1, Bytes::copy_from_slice(&sequence.to_le_bytes()))?;
        let active = || sessions.iter().skip(tick % GROUPS).step_by(GROUPS).copied();
        hub.with_table(|table| {
            active().try_for_each(|s| table.push_inbound(s, frame.clone(), now))
        })?;
        let start = Instant::now();
        let report = engine.step_tick(now)?;
        engine.state_mut().events.clear();
        if tick >= WARMUP {
            samples.push(start.elapsed().as_nanos());
        }
        assert_eq!(report.frames_processed, n / GROUPS);
        hub.with_table(|table| {
            for session in active() {
                if table.drain_outbound(session, 1).is_empty() {
                    rejected += 1;
                }
            }
        });
    }
    wait_for_driver();
    assert_eq!(hub.metrics().authenticated_sessions, n);
    assert_eq!(rejected, 0);
    assert!(engine.state().players.values().all(|p| p.body.x == 5.0));
    samples.sort_unstable();
    let us = |pct| samples[TICKS * pct / 100 - 1] as f64 / 1000.0;
    println!(
        "{} {} {} {} {}",
        n * TICKS / GROUPS,
        rejected,
        us(50),
        us(95),
        us(99)
    );
    Ok(())
}
