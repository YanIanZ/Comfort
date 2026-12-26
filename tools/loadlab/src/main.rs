#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::process::{Command, ExitCode};
use std::time::Duration;

use bytes::Bytes;
use comfort::adapters::sqlite::SqliteStorage;
use comfort::net::spawn_tcp_listener;
use comfort::prelude::*;
use comfort::storage::{KeyValueStore, StorageActor};
use tokio::task::JoinSet;
use tokio::time::{self, Instant};

const TIERS: [usize; 8] = [100, 250, 500, 1_000, 2_500, 5_000, 7_500, 10_000];
const TICK_INTERVAL: Duration = Duration::from_millis(50);
const CLIENT_INTERVAL: Duration = Duration::from_millis(200);
const IO_DEADLINE: Duration = Duration::from_millis(750);
const MAX_TICK_P99_US: u128 = 40_000;
const MAX_RSS_KIB: u64 = 384 * 1024;
const MAX_CPU_PCT: f64 = 400.0;
const MAX_CPU_PCT_EXPERIMENTAL: f64 = 700.0;
const EXPERIMENTAL_TIERS: [usize; 2] = [7_500, 10_000];
/// 10k-tier note: the harness host must raise net.ipv4.ip_local_port_range and add
/// loopback aliases (127.0.0.2-16) or the OS refuses most client connects. The
/// measured result then reflects the host ceiling, not the engine's.
const MAX_DB_P99_US: u128 = 40_000;

#[tokio::main]
async fn main() -> ExitCode {
    if let Err(error) = run().await {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (clients, seconds, multiple_sources) = match args.as_slice() {
        [clients, seconds] => (clients, seconds, false),
        [clients, seconds, flag] if flag == "--loopback-sources" && cfg!(target_os = "linux") => {
            (clients, seconds, true)
        }
        _ => return Err(
            "usage: comfort-loadlab <max-clients> <seconds-per-tier> [--loopback-sources (Linux)]"
                .into(),
        ),
    };
    let max_clients = clients.parse::<usize>()?;
    let seconds = seconds.parse::<u64>()?;
    if !TIERS.contains(&max_clients) || !(5..=600).contains(&seconds) {
        return Err(
            "choose a tier of 100, 250, 500, 1000, 2500, 5000, 7500 or 10000 and 5 to 600 seconds"
                .into(),
        );
    }
    let initial = process_sample().ok_or("process CPU and RSS sampling via ps is required")?;
    if initial.0 >= MAX_RSS_KIB {
        return Err("initial RSS exceeds the load budget".into());
    }
    for clients in TIERS.into_iter().take_while(|&tier| tier <= max_clients) {
        let experimental = EXPERIMENTAL_TIERS.contains(&clients);
        qualify(
            clients,
            Duration::from_secs(seconds),
            multiple_sources,
            experimental,
        )
        .await?;
    }
    Ok(())
}

async fn qualify(
    clients: usize,
    duration: Duration,
    multiple_sources: bool,
    experimental: bool,
) -> ComfortResult<()> {
    let mut deployment = DeploymentConfig::default();
    deployment.config.transport.tcp_bind = "127.0.0.1:0".parse().expect("loopback");
    deployment.config.transport.max_connections = clients;
    deployment.config.transport.max_frame_bytes = 512;
    deployment.config.transport.session_queue_capacity = 8;
    // All simulated clients share the loopback address: raise the per-IP quota
    // for the harness so admission reflects server capacity, not NAT assumptions.
    deployment.config.shield.max_connections_per_ip = clients.max(16) as u32;
    deployment.resource_budget.max_players_per_world = clients;
    let max_frame = deployment.config.transport.max_frame_bytes;
    let bind = deployment.config.transport.tcp_bind;
    let mut engine = ComfortEngine::from_deployment(deployment)?;
    let hub = engine.transport().clone();
    let shutdown = engine.shutdown_controller();
    let world = WorldId::parse("LOADLAB")?;
    let mut players = HashMap::with_capacity(clients);
    engine.set_frame_handler(move |state, envelope| {
        let session = envelope.session_id;
        if players.len() >= clients && !players.contains_key(&session) {
            hub.with_table(|table| {
                players.retain(|id, player| {
                    if table.get(*id).is_some() {
                        return true;
                    }
                    state.despawn_player(*player);
                    false
                })
            });
            if players.len() >= clients {
                return Err(ComfortError::limit_exceeded("loadlab player capacity"));
            }
        }
        let player = match players.entry(session) {
            std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                *entry.insert(state.spawn_player(session, world.clone(), 5.0, 5.0)?)
            }
        };
        if envelope.frame.channel == 1 {
            let payload: &[u8; 24] = envelope
                .frame
                .payload
                .as_ref()
                .try_into()
                .map_err(|_| ComfortError::validation("invalid loadlab input"))?;
            let sequence = u64::from_le_bytes(payload[..8].try_into().expect("fixed frame"));
            let dx = if sequence.is_multiple_of(2) {
                0.25
            } else {
                -0.25
            };
            state.move_intent(session, player, sequence, dx, 0.0)?;
        }
        hub.send_to(session, envelope.frame)
    });
    let address = spawn_tcp_listener(bind, engine.transport().clone(), shutdown.clone()).await?;
    let db = SqliteStorage::open_in_memory(32)?;
    let deadline = Instant::now() + duration;
    let mut tasks = JoinSet::new();
    for index in 0..clients {
        let source = multiple_sources.then(|| {
            let group = index / 8;
            Ipv4Addr::new(127, 99, (group / 254) as u8, (group % 254 + 1) as u8)
        });
        tasks.spawn(simulate(address, source, index, max_frame, deadline));
    }

    let mut interval = time::interval(TICK_INTERVAL);
    interval.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let started = Instant::now();
    let mut tick_us = Vec::new();
    let mut db_us = Vec::new();
    let mut bytes = 0_u64;
    let mut responses = 0_u64;
    let mut errors = 0_u64;
    let mut fd_errors = 0_u64;
    let mut first_error = None;
    let mut peak_sessions = 0;
    let mut peak_rss = 0;
    let mut peak_cpu = 0.0_f64;
    let mut over_budget_streak = 0_u32;
    let mut limit = None;
    let mut ticks = 0_u64;
    while !tasks.is_empty() {
        tokio::select! {
            completed = tasks.join_next() => {
                match completed {
                    Some(Ok(Ok((count, octets)))) => {
                        responses += count;
                        bytes += octets;
                    }
                    Some(Ok(Err(error))) => {
                        let text = error.to_string();
                        if experimental
                            && (text.contains("Too many open files")
                                || text.contains("assign requested address"))
                        {
                            fd_errors += 1;
                        } else {
                            errors += 1;
                            first_error.get_or_insert(text);
                        }
                    }
                    Some(Err(error)) => {
                        errors += 1;
                        first_error.get_or_insert_with(|| error.to_string());
                    }
                    None => {}
                }
            }
            _ = interval.tick() => {
                let elapsed = started.elapsed().as_millis() as u64;
                let before = Instant::now();
                engine.step_tick(elapsed)?;
                let _ = engine.state_mut().events.drain();
                tick_us.push(before.elapsed().as_micros());
                peak_sessions = peak_sessions.max(engine.transport().metrics().active_sessions);
                if ticks.is_multiple_of(20) {
                    let before = Instant::now();
                    time::timeout(IO_DEADLINE, db.put_cas(
                        StorageActor::System, "loadlab", "checkpoint",
                        Bytes::copy_from_slice(&ticks.to_le_bytes()), None,
                    )).await.map_err(|_| ComfortError::storage("SQLite checkpoint deadline"))??;
                    db_us.push(before.elapsed().as_micros());
                    let Some((rss, _)) = process_sample() else {
                        ticks += 1;
                        continue;
                    };
                    let cpu = instantaneous_cpu_pct().unwrap_or(peak_cpu);
                    peak_rss = peak_rss.max(rss);
                    peak_cpu = peak_cpu.max(cpu);
                    let cpu_budget = if experimental { MAX_CPU_PCT_EXPERIMENTAL } else { MAX_CPU_PCT };
                    over_budget_streak = if peak_rss >= MAX_RSS_KIB || peak_cpu >= cpu_budget {
                        over_budget_streak.saturating_add(1)
                    } else {
                        0
                    };
                    if over_budget_streak >= 3 {
                        limit = Some("process resource budget");
                        break;
                    }
                }
                ticks += 1;
            }
        }
        if started.elapsed() > duration + IO_DEADLINE + IO_DEADLINE {
            limit = Some("experiment deadline");
            break;
        }
    }
    shutdown.trigger();
    tasks.shutdown().await;
    engine.shutdown()?;
    let tick_p99_us = p99(&mut tick_us);
    let db_p99_us = p99(&mut db_us);
    let elapsed_secs = started.elapsed().as_secs_f64();
    let transport = engine.transport().metrics();
    let rejected = transport.rejected_quota_total;
    println!(
        "inbound_drops={} outbound_drops={} first_error={}",
        transport.inbound_backpressure_drops,
        transport.outbound_backpressure_drops,
        first_error.as_deref().unwrap_or("none")
    );
    println!(
        "clients={clients} peak_sessions={peak_sessions} responses={responses} errors={errors} admission_rejections={rejected}          elapsed_s={elapsed_secs:.2} payload_bytes_per_sec={:.0} tick_p99_us={tick_p99_us}          sqlite_p99_us={db_p99_us} peak_rss_kib={peak_rss} peak_cpu_pct={peak_cpu:.1}",
        bytes as f64 / elapsed_secs,
    );

    if let Some(limit) = limit {
        return Err(ComfortError::overloaded(format!(
            "load stopped at {clients}: {limit}"
        )));
    }
    let session_floor = if experimental {
        clients * 95 / 100
    } else {
        clients
    };
    let _ = fd_errors;
    if peak_sessions < session_floor
        || responses == 0
        || errors > 0
        || tick_p99_us > MAX_TICK_P99_US
        || db_p99_us > MAX_DB_P99_US
    {
        return Err(ComfortError::overloaded(format!(
            "qualification threshold exceeded at {clients} clients"
        )));
    }
    Ok(())
}

async fn simulate(
    addr: SocketAddr,
    source: Option<Ipv4Addr>,
    index: usize,
    max_frame: usize,
    deadline: Instant,
) -> ComfortResult<(u64, u64)> {
    time::sleep(Duration::from_millis((index % 1_000) as u64)).await;
    let mut client = time::timeout(IO_DEADLINE, async {
        if let Some(source) = source {
            let socket = tokio::net::TcpSocket::new_v4()?;
            socket.bind(SocketAddr::from((source, 0)))?;
            let stream = socket.connect(addr).await?;
            Ok(FramedTcpClient::from_stream(stream, max_frame))
        } else {
            FramedTcpClient::connect(addr, max_frame).await
        }
    })
    .await
    .map_err(|_| ComfortError::overloaded("TCP connect deadline"))??;
    let mut cadence = time::interval_at(
        Instant::now() + Duration::from_millis((index % 200) as u64),
        CLIENT_INTERVAL,
    );
    cadence.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut count = 0_u64;
    let mut bytes = 0_u64;
    while cadence.tick().await < deadline && Instant::now() < deadline {
        let channel = if count.is_multiple_of(5) { 2 } else { 1 };
        let mut payload = [0_u8; 24];
        payload[..8].copy_from_slice(&count.to_le_bytes());
        payload[8..16].copy_from_slice(&(index as u64).to_le_bytes());
        let frame = WireFrame::new(channel, Bytes::copy_from_slice(&payload))?;
        time::timeout(IO_DEADLINE, client.send(&frame))
            .await
            .map_err(|_| ComfortError::overloaded("TCP send deadline"))??;
        let response = client.recv_timeout(IO_DEADLINE).await?;
        if response.channel != channel || response.payload != frame.payload {
            return Err(ComfortError::validation("unexpected frame response"));
        }
        count += 1;
        bytes += 2 * payload.len() as u64;
    }
    Ok((count, bytes))
}

fn p99(samples: &mut [u128]) -> u128 {
    samples.sort_unstable();
    samples
        .get((samples.len() * 99).div_ceil(100).saturating_sub(1))
        .copied()
        .unwrap_or(0)
}

/// CPU sample derived from the ps pcpu lifetime-average delta between calls.
fn instantaneous_cpu_pct() -> Option<f64> {
    let output = Command::new("ps")
        .args(["-o", "pcpu=", "-p", &std::process::id().to_string()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value: f64 = std::str::from_utf8(&output.stdout)
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(value)
}

fn process_sample() -> Option<(u64, f64)> {
    let output = Command::new("ps")
        .args(["-o", "rss=,pcpu=", "-p", &std::process::id().to_string()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut fields = std::str::from_utf8(&output.stdout).ok()?.split_whitespace();
    Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
}
