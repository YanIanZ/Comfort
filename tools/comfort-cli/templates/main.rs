#![forbid(unsafe_code)]

use comfort::prelude::*;

struct HeartbeatModule {
    ticks: u64,
}

impl Module for HeartbeatModule {
    fn name(&self) -> &'static str {
        "heartbeat"
    }

    fn on_tick(&mut self, _tick: TickNumber, _registry: &mut TypedRegistry) -> ComfortResult<()> {
        self.ticks += 1;
        Ok(())
    }
}

fn main() -> ComfortResult<()> {
    let deployment = DeploymentConfig::load_from_path("comfort.toml")?;
    let mut engine = ComfortEngine::from_deployment(deployment)?;
    engine.register_module(HeartbeatModule { ticks: 0 })?;
    engine.start()?;
    engine.step_tick(0)?;
    engine.shutdown()?;
    println!("Completed one Comfort Engine tick.");
    Ok(())
}
