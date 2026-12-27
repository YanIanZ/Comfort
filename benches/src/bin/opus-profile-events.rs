//! Profiling target for the event drain path: publish 250 PlayerMoved then drain.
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
    engine.state_mut().events.clear();
    let mut scratch = Vec::new();
    let t0 = std::time::Instant::now();
    let mut rounds = 0usize;
    while t0.elapsed().as_secs() < 10 {
        rounds += 1;
        for &pid in ids.iter() {
            let _ = engine.state_mut().move_player(pid, 0.25, 0.0);
        }
        engine.state_mut().events.drain_into(&mut scratch);
    }
    println!("rounds={rounds} elapsed={:?}", t0.elapsed());
    Ok(())
}
