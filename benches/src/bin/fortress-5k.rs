#![forbid(unsafe_code)]
//! Paired CPU smoke test using only interfaces present at 48ce9ad.
//! Simulated identities, no network and no wall-clock pacing.
use comfort::prelude::*;
use std::net::IpAddr;
use std::time::Instant;

const PLAYERS: usize = 5000;
const TICKS: usize = 1200;

fn main() -> ComfortResult<()> {
    let mut cfg = DeploymentConfig::default();
    cfg.resource_budget.max_players_per_world = PLAYERS;
    cfg.config.transport.max_connections = 7500;
    let mut engine = ComfortEngine::from_deployment(cfg)?;
    let vault = AuthGuardVault::new(PLAYERS);
    let mut players = Vec::with_capacity(PLAYERS);
    let world = WorldId::parse("LAB")?;
    let start = Instant::now();
    for i in 1..=PLAYERS as u64 {
        let account = AccountId::new(i).unwrap();
        let session = SessionId::new(i).unwrap();
        let token = vault.issue_session(account, vec![Role::Player], 120000, 0)?;
        let principal = vault.authorize(
            std::str::from_utf8(token.expose_bytes()).unwrap(),
            Permission::GameplayConnect,
            0,
        )?;
        let player = engine.state_mut().spawn_player(
            session,
            world.clone(),
            4. + (i % 100) as f32,
            4. + (i / 100) as f32,
        )?;
        engine
            .state_mut()
            .bind_account(player, session, &principal)?;
        players.push((session, player));
    }
    let setup_us = start.elapsed().as_micros();
    engine.state_mut().events.clear();
    let mut samples = Vec::with_capacity(TICKS);
    let mut completed = 0;
    let begin = Instant::now();
    for t in 0..TICKS {
        let tick = Instant::now();
        let now = t as u64 * 50;
        let dx = if t % 8 < 4 { 0.125 } else { -0.125 };
        for &(session, player) in players.iter().skip(t % 4).step_by(4) {
            engine.shield().check_authenticated_session(
                session,
                IpAddr::from([127, 0, 0, 1]),
                1,
                now,
            )?;
            engine
                .state_mut()
                .move_intent(session, player, t as u64 + 1, dx, 0.)?;
            completed += 1;
        }
        engine.step_tick(now)?;
        engine.state_mut().events.clear();
        samples.push(tick.elapsed().as_micros());
    }
    let total_us = begin.elapsed().as_micros();
    samples.sort_unstable();
    for (_, player) in players {
        assert!(engine.state_mut().despawn_player(player).is_some());
    }
    assert_eq!(completed, PLAYERS * TICKS / 4);
    println!("players={PLAYERS} ticks={TICKS} completed={completed} setup_us={setup_us} total_us={total_us} p50_us={} p95_us={} p99_us={} remaining={}",samples[TICKS/2-1],samples[TICKS*95/100-1],samples[TICKS*99/100-1],engine.state().players.len());
    Ok(())
}
