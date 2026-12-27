#![forbid(unsafe_code)]
//! Bounded, process-wide TCP loopback qualification with a separate admission ramp.

mod measurements;

use std::collections::{HashMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use bytes::Bytes;
use comfort::adapters::sqlite::SqliteStorage;
use comfort::net::transport::spawn_tcp_listener_on;
use comfort::prelude::*;
use comfort::storage::{KeyValueStore, StorageActor};
use measurements::{Histogram, Resources};
use tokio::task::JoinSet;
use tokio::time::{self, Instant};

const TIERS: [usize; 12] = [
    100, 250, 500, 1_000, 2_500, 5_000, 7_500, 10_000, 12_500, 15_000, 17_500, 20_000,
];
const TICK_INTERVAL: Duration = Duration::from_millis(50);
const CLIENT_INTERVAL: Duration = Duration::from_millis(200);
const IO_DEADLINE: Duration = Duration::from_millis(750);
const MAX_P99_US: u64 = 40_000;
const MAX_RSS_KIB: u64 = 384 * 1024;
const FRAME_BYTES: usize = 512;
const USAGE: &str = "comfort-loadlab <max-clients> <hold-seconds: 5..86400> [--single-tier] [--loopback-sources (Linux)]";

struct Options {
    clients: usize,
    seconds: u64,
    single: bool,
    multiple: bool,
}

impl Options {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, &'static str> {
        let clients = args.next().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
        let seconds = args.next().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
        if !TIERS.contains(&clients) || !(5..=86_400).contains(&seconds) {
            return Err(USAGE);
        }
        let (mut single, mut multiple) = (false, false);
        for flag in args {
            match flag.as_str() {
                "--single-tier" if !single => single = true,
                "--loopback-sources" if !multiple && cfg!(target_os = "linux") => multiple = true,
                _ => return Err(USAGE),
            }
        }
        Ok(Self {
            clients,
            seconds,
            single,
            multiple,
        })
    }
}

fn main() -> ExitCode {
    if let Err(error) = run() {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let opts = Options::parse(std::env::args().skip(1))?;
    // Independent reactors bound Tokio scheduler contention. Both ends of
    // every connection still use real TCP and count toward process RSS/CPU.
    let workers = opts.clients.div_ceil(2_000).min(6);
    let drivers = (0..workers)
        .map(|_| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("loadlab-io")
                .enable_all()
                .build()
        })
        .collect::<std::io::Result<Vec<_>>>()?;
    let handles = drivers
        .iter()
        .map(|rt| rt.handle().clone())
        .collect::<Vec<_>>();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    println!("shared_io_workers={workers}");
    for clients in TIERS.into_iter().take_while(|&n| n <= opts.clients) {
        if !opts.single || clients == opts.clients {
            runtime.block_on(qualify(
                clients,
                Duration::from_secs(opts.seconds),
                opts.multiple,
                &drivers,
                &handles,
            ))?;
        }
    }
    Ok(())
}

fn server(clients: usize, multiple: bool) -> ComfortResult<ComfortEngine> {
    let mut deployment = DeploymentConfig::default();
    let config = &mut deployment.config;
    config.transport.tcp_bind = ([127, 0, 0, 1], 0).into();
    // Operating headroom below the unchanged adaptive admission watermarks.
    config.transport.max_connections = clients * 3 / 2;
    config.transport.max_frame_bytes = FRAME_BYTES;
    config.transport.session_queue_capacity = 8;
    if !multiple {
        // Single-source local development only. Distributed loopback preserves the default quota.
        config.shield.max_connections_per_ip = clients.max(16) as u32;
    }
    config.shield.limiter_table_capacity = config.shield.limiter_table_capacity.max(clients * 2);
    deployment.resource_budget.max_players_per_world = clients;
    // At 20K, 5 frames/s at 20 Hz requires 5,000 commands per tick on average.
    config.engine.max_commands_per_tick = config.engine.max_commands_per_tick.max(clients * 3 / 8);
    let mut engine = ComfortEngine::from_deployment(deployment)?;
    let hub = engine.transport().clone();
    let shield = Arc::clone(engine.shield());
    let world = WorldId::parse("LOADLAB")?;
    let mut players = HashMap::with_capacity(clients);
    engine.set_frame_handler(move |state, envelope| {
        let session = envelope.session_id;
        let payload: &[u8; 24] = envelope
            .frame
            .payload
            .as_ref()
            .try_into()
            .map_err(|_| ComfortError::validation("invalid loadlab packet"))?;
        let seq = u64::from_le_bytes(payload[..8].try_into().expect("fixed packet"));
        // This is a fixed cohort. No replacement participant can inherit a slot.
        let full = players.len() >= clients;
        let player = match players.entry(session) {
            std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                if full || seq != 0 || envelope.frame.channel != 2 {
                    return Err(ComfortError::forbidden("unexpected loadlab join"));
                }
                let player = state.spawn_player(session, world.clone(), 5.0, 5.0)?;
                hub.with_table(|table| table.mark_authenticated(session, Some(player)))?;
                *entry.insert(player)
            }
        };
        shield.check_authenticated_session(
            session,
            envelope.peer_addr.ip(),
            1,
            state.current_tick.0.saturating_mul(50),
        )?;
        if envelope.frame.channel == 1 {
            let dx = if seq.is_multiple_of(2) { 0.25 } else { -0.25 };
            state.move_intent(session, player, seq, dx, 0.0)?;
        }
        hub.send_to(session, envelope.frame)
    });
    Ok(engine)
}

// Keep only the last 1.6 seconds at nominal cadence. Print after failure,
// never on the hot path. The generator and coordinator share a time origin.
const TRACE_TICKS: usize = 32;

struct TickSample {
    start: Duration,
    wake_late: Duration,
    work: Duration,
    sqlite: Duration,
    probe: Duration,
}

impl TickSample {
    fn new(origin: Instant, scheduled: Instant, now: Instant, work: Duration) -> Self {
        Self {
            start: now.duration_since(origin),
            wake_late: now.saturating_duration_since(scheduled),
            work,
            sqlite: Duration::ZERO,
            probe: Duration::ZERO,
        }
    }
}

fn record_tick(trace: &mut VecDeque<TickSample>, sample: TickSample) {
    if trace.len() == TRACE_TICKS {
        trace.pop_front();
    }
    trace.push_back(sample);
}

struct Cohort {
    origin: Instant,
    ready: AtomicUsize,
    release: tokio::sync::watch::Sender<bool>,
    window: OnceLock<(Instant, Instant)>,
}

fn source_ip(index: usize) -> Ipv4Addr {
    // Eight sockets per IP. Interleave /24s rather than concentrating the ramp on one subnet.
    let group = index / 8;
    Ipv4Addr::new(127, 99, (group % 254) as u8, (group / 254 + 1) as u8)
}

// Both scheduling and exchange time count toward the same deadline.
fn check_activity(
    origin: Instant,
    last: Instant,
    scheduled: Instant,
    sent: Instant,
    received: Instant,
) -> ComfortResult<()> {
    let gap = received.duration_since(last);
    if gap > IO_DEADLINE {
        return Err(ComfortError::overloaded(format!(
            "client activity gap gap_us={} before_send_us={} wake_late_us={} exchange_us={} received_at_us={}",
            gap.as_micros(),
            sent.duration_since(last).as_micros(),
            sent.saturating_duration_since(scheduled).as_micros(),
            received.duration_since(sent).as_micros(),
            received.duration_since(origin).as_micros()
        )));
    }
    Ok(())
}

async fn simulate(
    addr: SocketAddr,
    source: Option<Ipv4Addr>,
    index: usize,
    start: Instant,
    cohort: Arc<Cohort>,
) -> ComfortResult<u64> {
    time::sleep_until(start).await;
    let mut client = time::timeout(IO_DEADLINE, async {
        if let Some(source) = source {
            let socket = tokio::net::TcpSocket::new_v4()?;
            socket.bind(SocketAddr::from((source, 0)))?;
            let stream = socket.connect(addr).await?;
            Ok(FramedTcpClient::from_stream(stream, FRAME_BYTES))
        } else {
            FramedTcpClient::connect(addr, FRAME_BYTES).await
        }
    })
    .await
    .map_err(|_| ComfortError::overloaded("TCP connect deadline"))??;
    let mut cadence = time::interval_at(start, CLIENT_INTERVAL);
    cadence.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut ordinal = 0_u64;
    let mut measured = 0_u64;
    let mut last = Instant::now();
    loop {
        let scheduled = cadence.tick().await;
        let sent = Instant::now();
        let window = cohort.window.get().copied();
        if window.is_some_and(|(_, end)| sent >= end) {
            let mut end = cohort.release.subscribe();
            end.wait_for(|released| *released)
                .await
                .map_err(|_| ComfortError::shutdown("missing final sample"))?;
            return Ok(measured);
        }
        let channel = if ordinal.is_multiple_of(5) { 2 } else { 1 };
        let mut payload = [0_u8; 24];
        payload[..8].copy_from_slice(&ordinal.to_le_bytes());
        payload[8..16].copy_from_slice(&(index as u64).to_le_bytes());
        let frame = WireFrame::new(channel, Bytes::copy_from_slice(&payload))?;
        time::timeout(IO_DEADLINE, client.send(&frame))
            .await
            .map_err(|_| ComfortError::overloaded("TCP send deadline"))??;
        let response = client.recv_timeout(IO_DEADLINE).await?;
        if response.channel != channel || response.payload != frame.payload {
            return Err(ComfortError::validation("unexpected frame response"));
        }
        let received = Instant::now();
        check_activity(cohort.origin, last, scheduled, sent, received)?;
        last = received;
        if ordinal == 0 {
            cohort.ready.fetch_add(1, Ordering::Release);
        }
        if window.is_some_and(|(begin, _)| sent >= begin) {
            measured += 1;
        }
        ordinal += 1;
    }
}

async fn qualify(
    clients: usize,
    duration: Duration,
    multiple: bool,
    drivers: &[tokio::runtime::Runtime],
    handles: &[tokio::runtime::Handle],
) -> ComfortResult<()> {
    let mut resources = Resources::default();
    resources.sample()?;
    let mut engine = server(clients, multiple)?;
    let shutdown = engine.shutdown_controller();
    let address = spawn_tcp_listener_on(
        ([127, 0, 0, 1], 0).into(),
        engine.transport().clone(),
        shutdown.clone(),
        handles,
    )
    .await?;
    let db = SqliteStorage::open_in_memory(32)?;
    let mut tasks = JoinSet::new();
    let started = Instant::now();
    let cohort = Arc::new(Cohort {
        origin: started,
        ready: AtomicUsize::new(0),
        window: OnceLock::new(),
        release: tokio::sync::watch::channel(false).0,
    });
    let spacing = Duration::from_millis(if multiple { 5 } else { 50 });
    let ramp_limit = started + spacing * clients as u32 + Duration::from_secs(15);
    for index in 0..clients {
        tasks.spawn_on(
            simulate(
                address,
                multiple.then(|| source_ip(index)),
                index,
                started + spacing * index as u32,
                cohort.clone(),
            ),
            drivers[index % drivers.len()].handle(),
        );
    }
    let mut interval = time::interval(TICK_INTERVAL);
    interval.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut trace = VecDeque::with_capacity(TRACE_TICKS);
    let mut ticks = Histogram::default();
    let mut ramp_ticks = Histogram::default();
    let mut storage = Histogram::default();
    let mut min_sessions = clients;
    let mut peak_sessions = 0;
    let mut responses = 0;
    let mut completed = 0;
    let mut least = u64::MAX;
    let mut iterations = 0_u64;
    let mut held = Duration::ZERO;
    let mut error = None;
    let mut samples_at = started;
    let mut next_report = started + Duration::from_secs(30);
    let mut over_cpu = 0;
    while !tasks.is_empty() {
        tokio::select! {
            result = tasks.join_next() => {
                match result {
                    Some(Ok(Ok(count))) => {
                        least=least.min(count);
                        responses+=count;
                        completed+=1;
                    }
                    Some(Ok(Err(e))) => {error=Some(e.to_string());break;}
                    Some(Err(e)) => {error=Some(e.to_string());break;}
                    None => break,
                }
            }
            scheduled = interval.tick() => {
                let now=Instant::now();
                if now > ramp_limit + duration + Duration::from_secs(5)
                    || (now > ramp_limit && cohort.window.get().is_none()) {
                    error=Some("cohort deadline".into());break;
                }
                let measuring=cohort.window.get().is_some_and(|&(begin,end)| (begin..end).contains(&now));
                engine.step_tick(started.elapsed().as_millis() as u64)?;
                engine.state_mut().events.clear();
                let tick=now.elapsed();
                let m=engine.transport().metrics();
                peak_sessions=peak_sessions.max(m.active_sessions);
                if cohort.window.get().is_none(){ramp_ticks.record(tick);}
                if measuring {
                    min_sessions=min_sessions.min(m.active_sessions.min(m.authenticated_sessions));
                    ticks.record(tick);
                    if min_sessions != clients {
                        error=Some("lost active session during hold".into());break;
                    }
                }
                if m.inbound_backpressure_drops + m.outbound_backpressure_drops + m.rejected_quota_total
                    + engine.state().events.dropped_total() > 0 {
                    error=Some("quota, queue or event loss".into());break;
                }
                let mut sample = TickSample::new(started, scheduled, now, tick);
                if samples_at<=now {
                    let before=Instant::now();
                    time::timeout(IO_DEADLINE,db.put_cas(StorageActor::System,"loadlab","checkpoint",
                        Bytes::copy_from_slice(&iterations.to_le_bytes()),None)).await
                        .map_err(|_|ComfortError::storage("SQLite checkpoint deadline"))??;
                    sample.sqlite = before.elapsed();
                    if measuring {storage.record(sample.sqlite);}
                    let probe = Instant::now();
                    resources.sample()?;
                    sample.probe = probe.elapsed();
                    samples_at+=Duration::from_secs(1);
                    let cpu_limit=if clients>5000 {700.0} else {400.0};
                    over_cpu=if resources.cpu>=cpu_limit {over_cpu+1} else {0};
                    if resources.peak_rss>MAX_RSS_KIB || over_cpu>=3 {
                        error=Some("process resource budget".into());break;
                    }
                }
                record_tick(&mut trace, sample);
                iterations+=1;
                if cohort.window.get().is_none() && cohort.ready.load(Ordering::Acquire)==clients
                    && m.authenticated_sessions==clients && m.active_sessions==clients {
                    let begin=Instant::now()+TICK_INTERVAL;
                    cohort.window.set((begin,begin+duration)).expect("single coordinator");
                    println!("ready={clients} ramp_ms={} hold_s={}",started.elapsed().as_millis(),duration.as_secs());
                }
                if let Some(&(begin,end))=cohort.window.get() {
                    held=now.saturating_duration_since(begin).min(duration);
                    if now>=end && !*cohort.release.borrow() {
                        if m.active_sessions!=clients || m.authenticated_sessions!=clients {
                            error=Some("incomplete final session sample".into());break;
                        }
                        cohort.release.send_replace(true);
                    }
                    if now>end+Duration::from_secs(3) {
                        error=Some("client drain deadline".into());break;
                    }
                }
                if now>=next_report {
                    println!("elapsed_s={} held_s={} active={} authenticated={} tick_p99_us={} peak_rss_kib={} cpu_pct={:.1}",
                        started.elapsed().as_secs(),held.as_secs(),m.active_sessions,m.authenticated_sessions,ticks.percentile(990),resources.peak_rss,resources.cpu);
                    next_report+=Duration::from_secs(30);
                }
            }
        }
    }
    if let Some(&(begin, _)) = cohort.window.get() {
        held = begin.elapsed().min(duration);
    }
    let failure_at = error.as_ref().map(|_| started.elapsed());
    let m = engine.transport().metrics();
    shutdown.trigger();
    tasks.shutdown().await;
    engine.shutdown()?;
    resources.sample()?;
    if let Some(at) = failure_at {
        eprintln!("coordinator_failure_at_us={}", at.as_micros());
        for sample in trace {
            eprintln!(
                "tick_at_us={} tick_wake_late_us={} work_us={} sqlite_us={} probe_us={}",
                sample.start.as_micros(),
                sample.wake_late.as_micros(),
                sample.work.as_micros(),
                sample.sqlite.as_micros(),
                sample.probe.as_micros()
            );
        }
    }
    let drop_count = engine.state().events.dropped_total();
    if completed == 0 {
        least = 0;
    }
    let min_active = if ticks.count == 0 { 0 } else { min_sessions };
    println!("ramp_tick_p99_us={}", ramp_ticks.percentile(990));
    println!("clients={clients} completed={completed} peak_sessions={peak_sessions} min_active={min_active} held_ms={} responses={responses} min_responses={least} ticks={} tick_p50_us={} tick_p95_us={} tick_p99_us={} tick_p999_us={} sqlite_p99_us={} peak_rss_kib={} peak_cpu_pct={:.1} inbound_drops={} outbound_drops={} event_drops={drop_count} admission_rejections={} errors={} first_error={}",
        held.as_millis(),ticks.count,ticks.percentile(500),ticks.percentile(950),ticks.percentile(990),ticks.percentile(999),storage.percentile(990),
        resources.peak_rss,resources.peak_cpu,m.inbound_backpressure_drops,m.outbound_backpressure_drops,m.rejected_quota_total,
        usize::from(error.is_some()),error.as_deref().unwrap_or("none"));
    if error.is_some()
        || completed != clients
        || min_active != clients
        || held < duration
        || least < duration.as_secs() * 5 - 1
        || ticks.count < duration.as_secs() * 20 * 99 / 100
        || ticks.percentile(990) > MAX_P99_US
        || storage.count == 0
        || storage.percentile(990) > MAX_P99_US
        || resources.peak_rss > MAX_RSS_KIB
        || m.accepted_total != clients as u64
        || m.rejected_quota_total
            + m.inbound_backpressure_drops
            + m.outbound_backpressure_drops
            + drop_count
            > 0
    {
        return Err(ComfortError::overloaded(format!(
            "qualification failed at {clients} clients"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_trace_separates_late_wake_from_work_and_evicts_oldest() {
        let start = Instant::now();
        let mut trace = VecDeque::with_capacity(TRACE_TICKS);
        for n in 0..TRACE_TICKS {
            let due = start + TICK_INTERVAL * n as u32;
            record_tick(&mut trace, TickSample::new(start, due, due, Duration::ZERO));
        }
        let due = start + TICK_INTERVAL * TRACE_TICKS as u32;
        let work = Duration::from_micros(12);
        record_tick(
            &mut trace,
            TickSample::new(start, due, due + IO_DEADLINE, work),
        );
        assert_eq!(trace.len(), TRACE_TICKS);
        assert_eq!(trace[0].start, TICK_INTERVAL);
        let last = trace.back().unwrap();
        assert_eq!(last.wake_late, IO_DEADLINE);
        assert_eq!(last.work, work);
        assert_eq!(last.start, due + IO_DEADLINE - start);
    }

    #[test]
    fn activity_deadline_covers_late_wakes_and_slow_exchanges() {
        let origin = Instant::now();
        let last = origin + Duration::from_secs(1);
        let due = last + CLIENT_INTERVAL;
        let limit = last + IO_DEADLINE;
        check_activity(origin, last, due, due, limit).unwrap();
        let late = limit + Duration::from_micros(1);
        let wake = check_activity(origin, last, due, limit, late).unwrap_err();
        assert_eq!(wake.message(), "client activity gap gap_us=750001 before_send_us=750000 wake_late_us=550000 exchange_us=1 received_at_us=1750001");
        let exchange = check_activity(origin, last, due, due, late).unwrap_err();
        assert_eq!(exchange.message(), "client activity gap gap_us=750001 before_send_us=200000 wake_late_us=0 exchange_us=550001 received_at_us=1750001");
    }

    #[test]
    fn supported_tiers_and_windows_are_bounded() {
        for tier in [12_500, 15_000, 17_500, 20_000] {
            let args = [tier.to_string(), "600".into(), "--single-tier".into()];
            let opts = Options::parse(args.into_iter()).unwrap();
            assert_eq!(opts.clients, tier);
            assert!(opts.single);
        }
        for args in [["20001", "600"], ["20000", "86401"], ["100", "4"]] {
            assert!(Options::parse(args.into_iter().map(String::from)).is_err());
        }
        assert!(Options::parse(["20000", "86400"].into_iter().map(String::from)).is_ok());
    }

    #[test]
    fn distributed_sources_fit_default_ip_quota() {
        let mut groups = HashMap::new();
        for i in 0..20_000 {
            let ip = source_ip(i);
            assert!(ip.is_loopback());
            *groups.entry(ip).or_insert(0) += 1;
        }
        assert_eq!(groups.len(), 2_500);
        assert!(groups.values().all(|&n| n == 8));
    }
}
