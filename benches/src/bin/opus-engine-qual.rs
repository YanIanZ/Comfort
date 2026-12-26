//! O0/O8 engine discovery and qualification workloads.
//!
//! Each bench measures the exact cost of one engine operation on the current
//! host with deterministic inputs. Runs in release mode:
//!
//! ```bash
//! cargo run --release -p comfort-benches --bin opus-engine-qual
//! ```

#![forbid(unsafe_code)]

use std::time::Instant;

use comfort::core::DeploymentConfig;
use comfort::engine::ComfortEngine;
use comfort::prelude::*;
use comfort::testkit::DeterministicRng;

/// Deployment limits raised for engine qualification only. The defaults cap a
/// world at 1024 players; the multicore workloads need larger single worlds.
fn qual_deployment() -> ComfortResult<DeploymentConfig> {
    let mut deployment = DeploymentConfig::from_toml_str(
        "[resource_budget]\nmax_players_per_world = 65536\nmax_worlds = 512\nmax_deployment_memory_mib = 8192",
    )?;
    deployment.config.transport.max_connections = 16_384;
    deployment.config.transport.session_queue_capacity = 32;
    deployment.validate()?;
    Ok(deployment)
}

fn percentile_us(sorted_ns: &[u128], pct: f64) -> f64 {
    if sorted_ns.is_empty() {
        return 0.0;
    }
    let idx = (((sorted_ns.len() - 1) as f64) * pct).round() as usize;
    sorted_ns[idx.min(sorted_ns.len() - 1)] as f64 / 1000.0
}

fn report(name: &str, samples_ns: &[u128]) {
    println!(
        "{:<44} p50={:7.2}us p95={:7.2}us p99={:7.2}us p99.9={:8.2}us n={}",
        name,
        percentile_us(samples_ns, 0.50),
        percentile_us(samples_ns, 0.95),
        percentile_us(samples_ns, 0.99),
        percentile_us(samples_ns, 0.999),
        samples_ns.len()
    );
}

fn bench<F: FnMut()>(name: &str, iters: usize, mut f: F) {
    // Warm up caches and branch predictors outside the measurement.
    for _ in 0..(iters / 10).clamp(16, 2000) {
        f();
    }
    let mut samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        f();
        samples.push(t0.elapsed().as_nanos());
    }
    samples.sort_unstable();
    report(name, &samples);
}

fn populate(
    engine: &mut ComfortEngine,
    worlds: usize,
    count: u64,
) -> Vec<(WorldId, Vec<PlayerId>)> {
    let mut out = Vec::with_capacity(worlds);
    for w in 0..worlds {
        let wid = WorldId::parse(format!("W_{w}")).expect("wid");
        let state = engine.state_mut();
        let w = w as u64;
        let ids: Vec<PlayerId> = (0..count)
            .map(|i| {
                let x = 2.0 + ((i * 7) % 40) as f32;
                let y = 2.0 + ((i * 3) % 20) as f32;
                state
                    .spawn_player(
                        SessionId::from_raw_unchecked(w * count + i + 1),
                        wid.clone(),
                        x,
                        y,
                    )
                    .expect("spawn")
            })
            .collect();
        out.push((wid, ids));
    }
    engine.state_mut().events.clear();
    out
}

/// Deterministic move batch across all players, cycling through worlds.
fn move_batch(population: &[(WorldId, Vec<PlayerId>)], step: usize) -> Vec<(PlayerId, f32, f32)> {
    let mut batch = Vec::new();
    for (w, ids) in population.iter() {
        let _ = w;
        for (k, &pid) in ids.iter().enumerate() {
            let dx = if (step + k).is_multiple_of(2) {
                0.25
            } else {
                -0.25
            };
            let dy = if (step + k).is_multiple_of(3) {
                0.25
            } else {
                -0.25
            };
            batch.push((pid, dx, dy));
        }
    }
    batch
}

fn main() -> ComfortResult<()> {
    println!(
        "=== OPUS engine qualification: {} / {} ===",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!(
        "workers available: {}",
        std::thread::available_parallelism()
            .map(|c| c.get())
            .unwrap_or(1)
    );

    // B1: single tick, zero players, zero worlds (pure overhead floor).
    let mut engine = ComfortEngine::from_deployment(qual_deployment()?)?;
    engine.start()?;
    bench("B1 tick empty", 20_000, || {
        let _ = engine.step_tick(0);
    });

    // B2: idle worlds (loaded, no players).
    for worlds in [1, 8, 32] {
        let mut engine = ComfortEngine::from_deployment(qual_deployment()?)?;
        for w in 0..worlds {
            engine
                .state_mut()
                .ensure_world(WorldId::parse(format!("W_{w}")).expect("wid"));
        }
        engine.start()?;
        bench(&format!("B2 tick {worlds} idle worlds"), 20_000, || {
            let _ = engine.step_tick(0);
        });
    }

    // B3: movement-heavy, single world, N players via move_player.
    for count in [250, 1000, 4000] {
        let mut engine = ComfortEngine::from_deployment(qual_deployment()?)?;
        engine.start()?;
        let population = populate(&mut engine, 1, count);
        let ids = &population[0].1;
        let mut step = 0usize;
        bench(&format!("B3 move 1 world {count} players"), 200, || {
            step += 1;
            for (k, &pid) in ids.iter().enumerate() {
                let dx = if (step + k).is_multiple_of(2) {
                    0.25
                } else {
                    -0.25
                };
                let _ = engine.state_mut().move_player(pid, dx, 0.0);
            }
        });
    }

    // B4: batched parallel stepping, multi-world.
    for (worlds, count) in [(2, 500), (8, 2000), (32, 4000), (64, 8000)] {
        let mut engine = ComfortEngine::from_deployment(qual_deployment()?)?;
        engine.start()?;
        let population = populate(&mut engine, worlds, count);
        let mut step = 0usize;
        let batch = move_batch(&population, 0);
        bench(
            &format!("B4 step_worlds_parallel {worlds}w {count}p"),
            100,
            || {
                step += 1;
                let b = move_batch(&population, step);
                let _ = engine.state_mut().step_worlds_parallel(&b).expect("move");
            },
        );
        let _ = batch;
    }

    // B5: full tick with moving players (frame handler path).
    let mut engine = ComfortEngine::from_deployment(qual_deployment()?)?;
    engine.start()?;
    let population = populate(&mut engine, 1, 250);
    let ids: Vec<PlayerId> = population[0].1.clone();
    let mut rng = DeterministicRng::from_seed(0xB5);
    let mut step = 0usize;
    bench("B5 tick 250p 64 moves (current bench shape)", 500, || {
        step += 1;
        for k in 0..64usize {
            let pid = ids[(step * 64 + k) % ids.len()];
            let dx = if rng.chance_ppm(500_000) { 0.2 } else { -0.2 };
            let _ = engine.state_mut().move_player(pid, dx, 0.0);
        }
        engine.step_tick(step as u64 * 50).expect("tick");
        engine.state_mut().events.drain();
    });

    // B6: event bus drain cost at full occupancy.
    let mut engine = ComfortEngine::from_deployment(qual_deployment()?)?;
    engine.start()?;
    let population = populate(&mut engine, 1, 2000);
    let ids: Vec<PlayerId> = population[0].1.clone();
    let mut scratch = Vec::new();
    bench("B6 drain 2000 PlayerMoved events", 2000, || {
        for &pid in &ids {
            let _ = engine.state_mut().move_player(pid, 0.25, 0.0);
        }
        engine.state_mut().events.drain_into(&mut scratch);
    });

    // B7: spawn/despawn churn.
    let mut engine = ComfortEngine::from_deployment(qual_deployment()?)?;
    engine.start()?;
    let wid = WorldId::parse("CHURN").expect("wid");
    let mut next_session = 1u64;
    bench("B7 spawn+despawn 1 player", 20_000, || {
        let state = engine.state_mut();
        let pid = state
            .spawn_player(
                SessionId::from_raw_unchecked(next_session),
                wid.clone(),
                3.0,
                3.0,
            )
            .expect("spawn");
        state.despawn_player(pid);
        next_session += 1;
    });

    // B8: multi-world transition latency (teleport across worlds).
    let mut engine = ComfortEngine::from_deployment(qual_deployment()?)?;
    engine.start()?;
    let population = populate(&mut engine, 8, 125);
    let ids: Vec<PlayerId> = population
        .iter()
        .flat_map(|(_, ids)| ids.iter().copied())
        .collect();
    let mut step = 0usize;
    bench("B8 teleport 250 players across 8 worlds", 500, || {
        step += 1;
        for (k, &pid) in ids.iter().enumerate() {
            let x = ((step + k) % 20) as f32 + 2.0;
            let y = ((step + k) % 10) as f32 + 2.0;
            let _ = engine.state_mut().teleport_player(pid, x, y);
        }
    });

    // B9: interest query under dense population.
    let mut engine = ComfortEngine::from_deployment(qual_deployment()?)?;
    engine.start()?;
    let population = populate(&mut engine, 1, 2000);
    let ids: Vec<PlayerId> = population[0].1.clone();
    let wid = population[0].0.clone();
    let mut out = Vec::new();
    bench("B9 query_observers 2000 players dense", 2000, || {
        for (k, &pid) in ids.iter().enumerate() {
            let (x, y) = {
                let state = engine.state();
                let p = &state.players[&pid];
                (p.body.x, p.body.y)
            };
            let state = engine.state_mut();
            let world = &state.worlds[&wid];
            world.interest().query_observers_into(x, y, &mut out);
            let _ = k;
        }
    });

    // B10: move_intent full guarded path (integrity + collision + event).
    let mut engine = ComfortEngine::from_deployment(qual_deployment()?)?;
    engine.start()?;
    let population = populate(&mut engine, 1, 1000);
    let ids: Vec<PlayerId> = population[0].1.clone();
    let mut seq = 0u64;
    bench("B10 move_intent 1000 guarded moves", 200, || {
        seq += 1;
        for (k, &pid) in ids.iter().enumerate() {
            let session = SessionId::from_raw_unchecked(1);
            let dx = if (k as u64).is_multiple_of(2) == seq.is_multiple_of(2) {
                0.25
            } else {
                -0.25
            };
            let _ = engine.state_mut().move_intent(session, pid, seq, dx, 0.0);
        }
    });

    println!("=== qualification workload complete ===");
    Ok(())
}
