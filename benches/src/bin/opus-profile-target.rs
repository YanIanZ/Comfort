//! Profiling target for O0 bottleneck attribution. Build in release with
//! debug symbols and sample with `sample`/`perf`:
//!   cargo build --release -p comfort-benches --bin opus-profile-target
//!   sample opus-profile-target 10
#![forbid(unsafe_code)]

use comfort::engine::ComfortEngine;
use comfort::prelude::*;

fn main() -> ComfortResult<()> {
    let mut engine = ComfortEngine::new(ComfortConfig::default())?;
    let wid = WorldId::parse("PROFILE")?;
    let mut ids = Vec::new();
    for i in 0..1000u64 {
        let x = 2.0 + ((i * 7) % 40) as f32;
        let y = 2.0 + ((i * 3) % 20) as f32;
        ids.push(engine.state_mut().spawn_player(
            SessionId::from_raw_unchecked(i + 1),
            wid.clone(),
            x,
            y,
        )?);
    }
    let mut out = Vec::new();
    let mut sink = 0usize;
    let t0 = std::time::Instant::now();
    while t0.elapsed().as_secs() < 10 {
        for &pid in ids.iter() {
            let (x, y) = {
                let s = engine.state();
                let p = &s.players[&pid];
                (p.body.x, p.body.y)
            };
            let state = engine.state_mut();
            let world = &state.worlds[&wid];
            world.interest().query_observers_into(x, y, &mut out);
            sink = out.len();
        }
    }
    println!("sink={sink} elapsed={:?}", t0.elapsed());
    Ok(())
}
