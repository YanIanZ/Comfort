//! One transport, one authoritative tick owner, bounded per-session resources.
use super::*;
use crate::measurements::{Histogram, Resources};
use bytes::Bytes;
use serde_json::json;
use std::fs::OpenOptions;
use std::io::{BufWriter, Write};
use std::sync::{
    atomic::{AtomicU64, Ordering::Relaxed},
    Arc,
};
use tokio::time::{self, Instant};

fn provision(run: &Run) -> ResultBox<AuthGuardVault> {
    let vault = AuthGuardVault::new(run.total * 2);
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = BufWriter::new(options.open(&run.tickets)?);
    let now = clock();
    for i in 1..=run.total {
        let account = AccountId::new(i as u64).unwrap();
        for _ in 0..2 {
            let token = vault.issue_session(
                account,
                vec![Role::Player],
                (run.seconds + run.timeout + 30) * 1000,
                now,
            )?;
            file.write_all(token.expose_bytes())?;
            file.write_all(b"\n")?;
        }
    }
    file.flush()?;
    Ok(vault)
}

#[derive(Default)]
struct Counters {
    start: AtomicU64,
    moves: AtomicU64,
    rejected: AtomicU64,
    auth_errors: AtomicU64,
    check_ns: AtomicU64,
    samples: AtomicU64,
}

fn configure(
    run: &Run,
    vault: AuthGuardVault,
    counters: Arc<Counters>,
) -> ComfortResult<ComfortEngine> {
    let mut d = DeploymentConfig::default();
    let n = run.total;
    d.config.transport.max_connections = (n * 3 / 2).max(16);
    d.config.transport.max_frame_bytes = FRAME;
    d.config.transport.session_queue_capacity = 8;
    d.config.engine.max_commands_per_tick = 4096.max(n * 3 / 8);
    d.config.shield.limiter_table_capacity = d.config.shield.limiter_table_capacity.max(2 * n);
    d.resource_budget.max_players_per_world = n;
    let mut engine = ComfortEngine::from_deployment(d)?;
    let hub = engine.transport().clone();
    hub.with_table(|t| t.track_departures());
    let shield = Arc::clone(engine.shield());
    let world = WorldId::parse("LAB")?;
    engine.set_frame_handler(move |state, env| {
        let id = env.session_id;
        let now = clock();
        let frame = env.frame;
        let player = hub
            .with_table(|t| t.get(id).map(|e| e.player_id))
            .ok_or_else(|| ComfortError::shutdown("departed peer"))?;
        let Some(player) = player else {
            let join = || -> ComfortResult<_> {
                if frame.channel != JOIN {
                    return Err(ComfortError::forbidden("ticket required"));
                }
                let token = std::str::from_utf8(&frame.payload)
                    .map_err(|_| ComfortError::forbidden("bad ticket"))?;
                let principal = vault.authenticate(token, now)?;
                principal.require(Permission::GameplayConnect)?;
                if !vault.revoke_token(token, now)? {
                    return Err(ComfortError::forbidden("spent ticket"));
                }
                Ok(principal)
            };
            let principal = match join() {
                Ok(p) => p,
                Err(e) => {
                    counters.auth_errors.fetch_add(1, Relaxed);
                    hub.with_table(|t| t.disconnect(id));
                    return Err(e);
                }
            };
            let p = state.spawn_player(id, world.clone(), 5., 5.)?;
            if let Err(e) = state
                .bind_account(p, id, &principal)
                .and_then(|_| hub.with_table(|t| t.mark_authenticated(id, Some(p))))
            {
                state.despawn_player(p);
                return Err(e);
            }
            return hub.send_to(id, WireFrame::new(JOIN, Bytes::from_static(b"ok"))?);
        };
        shield.check_authenticated_session(id, env.peer_addr.ip(), 1, now)?;
        match frame.channel {
            SYNC if frame.payload.len() == 1 => hub.send_to(
                id,
                WireFrame::new(
                    SYNC,
                    Bytes::copy_from_slice(&counters.start.load(Relaxed).to_le_bytes()),
                )?,
            ),
            MOVE if frame.payload.len() >= 16 => {
                let seq = u64::from_le_bytes(frame.payload[..8].try_into().unwrap());
                let dx = f32::from_le_bytes(frame.payload[8..12].try_into().unwrap());
                let dy = f32::from_le_bytes(frame.payload[12..16].try_into().unwrap());
                let sample = (seq.wrapping_add(id.get()) & 127 == 0).then(Instant::now);
                let result = state.move_intent(id, player, seq, dx, dy);
                if let Some(t) = sample {
                    counters
                        .check_ns
                        .fetch_add(t.elapsed().as_nanos() as u64, Relaxed);
                    counters.samples.fetch_add(1, Relaxed);
                }
                if result.is_err() {
                    counters.rejected.fetch_add(1, Relaxed);
                    return hub.send_to(id, WireFrame::new(REJECT, frame.payload.slice(..8))?);
                }
                counters.moves.fetch_add(1, Relaxed);
                hub.send_to(id, frame)
            }
            _ => Err(ComfortError::validation("unexpected lab frame")),
        }
    });
    Ok(engine)
}

pub(super) async fn serve(run: Run, workers: &[tokio::runtime::Handle]) -> ResultBox<()> {
    let c = Arc::new(Counters::default());
    let mut engine = configure(&run, provision(&run)?, c.clone())?;
    let hub = engine
        .transport()
        .clone()
        .with_auth_timeout(Duration::from_secs(5))?;
    let shutdown = engine.shutdown_controller();
    let address = comfort::net::transport::spawn_tcp_listener_on(
        run.address,
        hub.clone(),
        shutdown.clone(),
        workers,
    )
    .await?;
    println!(
        "{}",
        json!({
        "ready":address.to_string(),
        "target":run.total})
    );
    let mut timer = time::interval(Duration::from_millis(50));
    timer.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut resources = Resources::default();
    let mut hist = Histogram::default();
    let mut ramp = Histogram::default();
    let mut left = Vec::new();
    let started = Instant::now();
    let mut peak = 0;
    let mut low = usize::MAX;
    let mut high_bytes = 0;
    let mut next = started;
    let mut ready_ms = 0;
    let mut recovery = 0;
    let mut samples = 0;
    let mut full = false;
    let mut prior = 0;
    let mut evidence = 0;
    loop {
        timer.tick().await;
        let now = clock();
        let begin = Instant::now();
        hub.with_table(|t| t.drain_departures(&mut left));
        for (session, p) in left.drain(..) {
            if engine
                .state()
                .players
                .get(&p)
                .is_some_and(|actor| actor.session_id == session)
            {
                engine.state_mut().despawn_player(p);
            }
        }
        engine.step_tick(now)?;
        engine.state_mut().events.clear();
        evidence += engine.state_mut().integrity.drain().count();
        let tick = begin.elapsed();
        let m = hub.metrics();
        let active = m.authenticated_sessions;
        peak = peak.max(active);
        high_bytes = high_bytes.max(hub.queued_frame_bytes());
        let start = c.start.load(Relaxed);
        let end = start + run.seconds * 1000;
        if start == 0 {
            ramp.record(tick);
            if active == run.total {
                ready_ms = started.elapsed().as_millis();
                c.start.store(now + 2000, Relaxed);
            } else if started.elapsed().as_secs() >= run.timeout {
                break;
            }
        } else if now >= start && now < end {
            low = low.min(active);
            hist.record(tick);
        } else if now >= end {
            full = true;
            if m.active_sessions == 0 && engine.state().players.is_empty() {
                recovery = now - end;
                break;
            }
            if now > end + 5000 {
                break;
            }
        }
        if begin >= next {
            resources.sample()?;
            samples += 1;
            let done = c.moves.load(Relaxed);
            if samples % 10 == 0 {
                eprintln!(
                    "{}",
                    json!({
        "elapsed_s":started.elapsed().as_secs(),
        "sessions":active,
        "moves_since_sample":done-prior,
        "queue_bytes":hub.queued_frame_bytes(),
        "rss_kib":resources.peak_rss,
        "cpu_pct":resources.cpu})
                );
            }
            prior = done;
            next = begin + Duration::from_secs(1);
        }
        if started.elapsed().as_secs() > run.timeout + run.seconds + 12 {
            break;
        }
    }
    resources.sample()?;
    let m = hub.metrics();
    let (sec, session_metrics) = engine.shield().snapshot_with_session_metrics();
    let drops = m.inbound_backpressure_drops
        + m.outbound_backpressure_drops
        + engine.state().events.dropped_total();
    let valid = full
        && hist.count > 0
        && m.active_sessions == 0
        && engine.state().players.is_empty()
        && peak == run.total
        && hist.percentile(990) < 40_000
        && drops == 0
        && m.rejected_quota_total == 0
        && c.auth_errors.load(Relaxed) == 0;
    let report = json!({
        "role":"server",
        "pass":valid,
        "sessions":run.total,
        "peak":peak,
        "min_active":if low==usize::MAX{0}else{low},
        "connected":m.accepted_total,
        "departed":m.accepted_total-m.active_sessions as u64,
        "left":m.active_sessions,
        "players_left":engine.state().players.len(),
        "ready_ms":ready_ms,
        "recovery_ms":recovery,
        "seconds":run.seconds,
        "ticks":hist.count,
        "ramp_p99_us":ramp.percentile(990),
        "p50_us":hist.percentile(500),
        "p95_us":hist.percentile(950),
        "p99_us":hist.percentile(990),
        "p999_us":hist.percentile(999),
        "peak_rss_kib":resources.peak_rss,
        "peak_cpu_pct":resources.peak_cpu,
        "queue_bytes_sampled":high_bytes,
        "drops":drops,
        "admission_rejections":m.rejected_quota_total,
        "auth_errors":c.auth_errors.load(Relaxed),
        "shield_shed":sec.dropped_pre_auth_shed,
        "shield_ip":sec.dropped_ip_rate,
        "shield_subnet":sec.dropped_subnet_rate,
        "shield_session":session_metrics.dropped_session_rate,
        "moves":c.moves.load(Relaxed),
        "invalid":c.rejected.load(Relaxed),
        "evidence":evidence,
        "movement_sample_mean_ns":c.check_ns.load(Relaxed).checked_div(c.samples.load(Relaxed))});
    println!("{report}");
    shutdown.trigger();
    engine.shutdown()?;
    if !valid {
        return Err("server gates failed".into());
    }
    Ok(())
}
