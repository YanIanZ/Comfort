#![forbid(unsafe_code)]

use std::collections::HashMap;

use comfort::adapters::lua::{ComfortScriptVm, ScriptCapability, ScriptSandboxConfig};
use comfort::prelude::*;

fn main() -> ComfortResult<()> {
    let deployment = DeploymentConfig::load_from_path("comfort.toml")?;
    let mut engine = ComfortEngine::from_deployment(deployment)?;

    let spawn_world = WorldId::parse("SPAWN_HUB")?;
    let player = engine.state_mut().spawn_player(
        SessionId::new(1).expect("nonzero session"),
        spawn_world,
        4.0,
        4.0,
    )?;
    engine.state_mut().move_player(player, 1.5, 0.5)?;

    let mut script_cfg = ScriptSandboxConfig::default();
    script_cfg
        .capabilities
        .insert(ScriptCapability::EmitEvents);
    let vm = ComfortScriptVm::new(script_cfg);
    let outcome = vm.execute(
        "set welcome_coins 50\nemit player_joined ready",
        &HashMap::new(),
    )?;

    engine.start()?;
    let report = engine.step_tick(50)?;
    engine.shutdown()?;

    println!(
        "Sandbox server stepped tick {} (script vars: {:?}).",
        report.tick.0, outcome.vars
    );
    Ok(())
}
