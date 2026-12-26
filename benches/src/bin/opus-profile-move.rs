//! Profiling target for the movement hot path: 250 players x 200 steps.
#![forbid(unsafe_code)]
use comfort::engine::ComfortEngine;
use comfort::prelude::*;

fn main() -> ComfortResult<()> {
    let mut engine = ComfortEngine::new(ComfortConfig::default())?;
    let wid = WorldId::parse("PROFILE")?;
    let mut ids = Vec::new();
    for i in 0..250u64 {
        let x = 2.0 + ((i * 7) % 40) as f32;
        let y = 2.0 + ((i * 3) % 20) as f32;
        ids.push(engine.state_mut().spawn_player(
            SessionId::from_raw_unchecked(i + 1),
            wid.clone(),
            x,
            y,
        )?);
    }
    let t0 = std::time::Instant::now();
    let mut step = 0usize;
    while t0.elapsed().as_secs() < 10 {
        step += 1;
        for (k, &pid) in ids.iter().enumerate() {
            let dx = if (step + k).is_multiple_of(2) {
                0.25
            } else {
                -0.25
            };
            let _ = engine.state_mut().move_player(pid, dx, 0.0);
        }
    }
    println!("steps={step} elapsed={:?}", t0.elapsed());
    Ok(())
}
