use super::*;
use crate::measurements::{Histogram, Resources};
use bytes::Bytes;
use serde_json::json;
use std::io::{BufRead, BufReader, Read};
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use tokio::task::JoinSet;
use tokio::time::{self, Instant};

#[derive(Default)]
struct Stats {
    joins: Histogram,
    latency: Histogram,
    lag: Histogram,
    ready: usize,
    bytes: u64,
    rejected: u64,
    reconnects: u64,
}

async fn exchange(
    client: &mut FramedTcpClient,
    frame: &WireFrame,
    delay: Duration,
) -> ComfortResult<WireFrame> {
    time::timeout(DEADLINE, client.send(frame))
        .await
        .map_err(|_| ComfortError::overloaded("write deadline"))??;
    if !delay.is_zero() {
        time::sleep(delay).await;
    }
    client.recv_timeout(DEADLINE).await
}

async fn connect(run: &Run, index: usize, ticket: Bytes) -> ComfortResult<FramedTcpClient> {
    let socket = if run.address.is_ipv4() {
        tokio::net::TcpSocket::new_v4()?
    } else {
        tokio::net::TcpSocket::new_v6()?
    };
    if run.aliases {
        let g = index / 8;
        let ip = Ipv4Addr::new(127, 99, (g % 254) as u8, (g / 254 + 1) as u8);
        socket.bind((ip, 0).into())?;
    }
    let stream = time::timeout(DEADLINE, socket.connect(run.address))
        .await
        .map_err(|_| ComfortError::overloaded("connect deadline"))??;
    stream.set_nodelay(true)?;
    let mut client = FramedTcpClient::from_stream(stream, FRAME);
    let ack = exchange(&mut client, &WireFrame::new(JOIN, ticket)?, Duration::ZERO).await?;
    if ack.channel != JOIN || ack.payload.as_ref() != b"ok" {
        return Err(ComfortError::unauthorized("join refused"));
    }
    Ok(client)
}

async fn participant(
    run: Arc<Run>,
    i: usize,
    start: Instant,
    tickets: [Bytes; 2],
    stats: Arc<Mutex<Stats>>,
) -> ComfortResult<u64> {
    let [first, second] = tickets;
    let slot = (i / run.burst) * run.burst;
    time::sleep_until(start + Duration::from_micros(slot as u64 * run.spacing_us)).await;
    let connecting = Instant::now();
    let mut client = connect(&run, i, first).await?;
    {
        let mut s = stats.lock().unwrap();
        s.ready += 1;
        s.joins.record(connecting.elapsed());
    }
    let sync = WireFrame::new(SYNC, Bytes::from_static(&[0]))?;
    let begin = loop {
        let reply = exchange(&mut client, &sync, Duration::ZERO).await?;
        if reply.channel != SYNC || reply.payload.len() != 8 {
            return Err(ComfortError::validation("invalid cohort start"));
        }
        let epoch = u64::from_le_bytes(reply.payload[..8].try_into().unwrap());
        if epoch != 0 {
            let now = clock();
            if now > epoch || epoch - now > 4000 {
                return Err(ComfortError::validation("cohort clock skew"));
            }
            break Instant::now() + Duration::from_millis(epoch - now);
        }
        if start.elapsed().as_secs() >= run.timeout {
            return Err(ComfortError::overloaded("ramp deadline"));
        }
        time::sleep(Duration::from_millis(650 + (i % 200) as u64)).await;
    };
    let end = begin + Duration::from_secs(run.seconds);
    if run.rate == 0 {
        time::sleep_until(end + Duration::from_millis(150)).await;
        return Ok(0);
    }
    let period = Duration::from_nanos(1_000_000_000 / run.rate);
    let first = begin + period.mul_f64((i * 7919 % 10_007) as f64 / 10_007.);
    let mut cadence = time::interval_at(first, period);
    cadence.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut seq = 0_u64;
    let mut replacement =
        (run.reconnect_every != 0 && i.is_multiple_of(run.reconnect_every)).then_some(second);
    let slow = run.slow_every != 0 && i.is_multiple_of(run.slow_every);
    let mut data = [0_u8; FRAME];
    loop {
        let scheduled = cadence.tick().await;
        if scheduled >= end || Instant::now() >= end {
            break;
        }
        if scheduled >= begin + Duration::from_millis(run.seconds * 500) {
            if let Some(ticket) = replacement.take() {
                drop(client);
                time::sleep(Duration::from_millis(120)).await;
                client = connect(&run, i, ticket).await?;
                stats.lock().unwrap().reconnects += 1;
            }
        }
        seq += 1;
        let invalid = run.reject_every != 0 && (i as u64 + seq).is_multiple_of(run.reject_every);
        let dx: f32 = if invalid {
            32.
        } else if seq.is_multiple_of(2) {
            0.25
        } else {
            -0.25
        };
        data[..8].copy_from_slice(&seq.to_le_bytes());
        data[8..12].copy_from_slice(&dx.to_le_bytes());
        let size = run.sizes[(i + seq as usize) % run.sizes.len()];
        let frame = WireFrame::new(MOVE, Bytes::copy_from_slice(&data[..size]))?;
        let sent = Instant::now();
        let delay = if slow {
            Duration::from_millis(110)
        } else {
            Duration::ZERO
        };
        let reply = exchange(&mut client, &frame, delay).await?;
        let elapsed = sent.elapsed();
        let correct = if invalid {
            reply.channel == REJECT && reply.payload == frame.payload.slice(..8)
        } else {
            reply.channel == MOVE && reply.payload == frame.payload
        };
        if !correct {
            return Err(ComfortError::validation(
                "wrong response or unexpected rejection",
            ));
        }
        let mut s = stats.lock().unwrap();
        s.latency.record(elapsed);
        s.lag.record(sent.saturating_duration_since(scheduled));
        s.rejected += u64::from(invalid);
        s.bytes += (size + reply.payload.len() + 16) as u64;
    }
    time::sleep_until(end + Duration::from_millis(150)).await;
    Ok(seq)
}

pub(super) async fn generate(run: Run) -> ResultBox<()> {
    let run = Arc::new(run);
    let f = std::fs::File::open(&run.tickets)?;
    let mut lines = BufReader::new(f.take(16_000_000))
        .lines()
        .skip(2 * run.offset);
    let mut pairs = Vec::with_capacity(run.count);
    let mut read = || -> ResultBox<Bytes> {
        let s = lines.next().ok_or("ticket list too short")??;
        if !s.starts_with("cf1.") || s.len() > 128 {
            return Err("invalid lab ticket".into());
        }
        Ok(Bytes::from(s))
    };
    for _ in 0..run.count {
        pairs.push([read()?, read()?]);
    }
    let stats = Arc::new(Mutex::new(Stats::default()));
    let mut tasks = JoinSet::new();
    let start = Instant::now();
    for (n, tickets) in pairs.into_iter().enumerate() {
        tasks.spawn(participant(
            run.clone(),
            n + run.offset,
            start,
            tickets,
            stats.clone(),
        ));
    }
    let mut monitor = time::interval(Duration::from_secs(1));
    let mut res = Resources::default();
    let mut errors = 0;
    let mut completed = 0;
    let mut least = u64::MAX;
    while !tasks.is_empty() {
        tokio::select! {
            _=monitor.tick()=>res.sample()?,
            Some(result)=tasks.join_next()=>match result {
                Ok(Ok(count))=>{completed+=1;least=least.min(count);}
                Ok(Err(e))=>{if errors==0 {eprintln!("first failure {e}");} errors+=1;}
                Err(e)=>{if errors==0 {eprintln!("worker failed {e}");} errors+=1;}
            }
        }
    }
    res.sample()?;
    let s = stats.lock().unwrap();
    let target = run.rate * run.seconds * run.count as u64;
    let valid = completed == run.count
        && s.latency.count * 100 >= target * 95
        && (run.rate == 0 || least > 0);
    println!(
        "{}",
        json!({
        "role":"generator",
        "pass":valid,
        "offset":run.offset,
        "sessions":run.count,
        "ready":s.ready,
        "completed":completed,
        "errors":errors,
        "reconnections":s.reconnects,
        "offered":target,
        "responses":s.latency.count,
        "min_responses":if completed==0{0}else{least},
        "expected_rejections":s.rejected,
        "bytes":s.bytes,
        "responses_s":s.latency.count/run.seconds,
        "bytes_s":s.bytes/run.seconds,
        "p50_us":s.latency.percentile(500),
        "p95_us":s.latency.percentile(950),
        "p99_us":s.latency.percentile(990),
        "p999_us":s.latency.percentile(999),
        "schedule_lag_p99_us":s.lag.percentile(990),
        "join_p99_us":s.joins.percentile(990),
        "peak_cpu_pct":res.peak_cpu,
        "peak_rss_kib":res.peak_rss})
    );
    if !valid {
        return Err("generator gates failed".into());
    }
    Ok(())
}
