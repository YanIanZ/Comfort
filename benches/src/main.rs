#![forbid(unsafe_code)]
//! Reproducible P0–P6 Benchmark Suite for Comfort Framework & Comfort Engine.
//!
//! Run in release mode:
//! ```bash
//! cargo run --release -p comfort-benches
//! ```

use std::net::IpAddr;
use std::process::Command;
use std::time::Instant;

use bytes::{Bytes, BytesMut};
use comfort::adapters::sqlite::SqliteStorage;
use comfort::engine::filter_entities_within_radius_soa;
use comfort::net::FrameCodec;
use comfort::prelude::*;
use comfort::testkit::DeterministicRng;

fn percentile_us(sorted_ns: &[u128], pct: f64) -> f64 {
    if sorted_ns.is_empty() {
        return 0.0;
    }
    let idx = (((sorted_ns.len() - 1) as f64) * pct).round() as usize;
    (sorted_ns[idx.min(sorted_ns.len() - 1)] as f64) / 1000.0
}

fn current_rss_kib() -> u64 {
    let pid = std::process::id().to_string();
    Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

#[tokio::main]
async fn main() -> ComfortResult<()> {
    let boot_t0 = Instant::now();
    let idle_rss_before = current_rss_kib();

    // 1. Engine Startup Measurement (P0):
    let pure_boot_t0 = Instant::now();
    let cfg = ComfortConfig::default();
    let mut engine = ComfortEngine::new(cfg.clone())?;
    engine.start()?;
    let pure_engine_boot_us = pure_boot_t0.elapsed().as_micros();
    let startup_us = boot_t0.elapsed().as_micros();
    let idle_rss_after = current_rss_kib();

    // 2. Authoritative Tick Latency (p50 / p95 / p99) with 250 active moving players:
    let world_id = WorldId::parse("BENCH_WORLD")?;
    let mut pids = Vec::with_capacity(250);
    for i in 1..=250u64 {
        let x = ((i % 40) as f32) + 2.0;
        let y = ((i / 40) as f32) + 2.0;
        let pid = engine.state_mut().spawn_player(
            SessionId::from_raw_unchecked(i),
            world_id.clone(),
            x,
            y,
        )?;
        pids.push(pid);
    }

    let mut rng = DeterministicRng::from_seed(0xBE4C_2026);
    let mut tick_samples_ns = Vec::with_capacity(500);
    for t in 0..500u64 {
        let t0 = Instant::now();
        // Move 64 players per tick + execute authoritative tick:
        for k in 0..64usize {
            let pid = pids[(t as usize + k) % pids.len()];
            let dx = if rng.chance_ppm(500_000) { 0.2 } else { -0.2 };
            let _ = engine.state_mut().move_player(pid, dx, 0.0);
        }
        engine.step_tick(t * 50)?;
        let _ = engine.state_mut().events.drain();
        tick_samples_ns.push(t0.elapsed().as_nanos());
    }
    tick_samples_ns.sort_unstable();

    // 3. FrameCodec Batched Encode + Decode Throughput (P1):
    let codec = FrameCodec::new(65_536);
    let sample_frames = vec![
        WireFrame::new(1, Bytes::from_static(b"mv:124.5,88.0"))?,
        WireFrame::new(1, Bytes::from_static(b"mv:125.0,88.0"))?,
        WireFrame::new(2, Bytes::from_static(b"act:swing"))?,
        WireFrame::new(3, Bytes::from_static(b"ping:99812"))?,
    ];
    let mut buf = BytesMut::with_capacity(512);
    let codec_iters = 50_000usize;
    let codec_t0 = Instant::now();
    for _ in 0..codec_iters {
        buf.clear();
        codec.encode_batch(&sample_frames, 1200, &mut buf)?;
        let decoded = codec.decode_datagram(buf.clone().freeze())?;
        assert_eq!(decoded.len(), 4);
    }
    let codec_secs = codec_t0.elapsed().as_secs_f64();
    let frames_per_sec = ((codec_iters * 4) as f64) / codec_secs;

    // 4. SoA 4-Wide Batch Spatial AOI Filter vs Naive Tuple Vec (P1/P2):
    let entity_count = 10_000usize;
    let mut xs = Vec::with_capacity(entity_count);
    let mut ys = Vec::with_capacity(entity_count);
    for _ in 0..entity_count {
        xs.push((rng.next_below(1000) as f32) * 0.25);
        ys.push((rng.next_below(1000) as f32) * 0.25);
    }
    let soa_t0 = Instant::now();
    let mut hit_sum = 0usize;
    for _ in 0..1_000 {
        hit_sum += filter_entities_within_radius_soa(&xs, &ys, 120.0, 120.0, 32.0).len();
    }
    let soa_us_per_query = (soa_t0.elapsed().as_micros() as f64) / 1000.0;

    // 5. Shield Anti-DDoS Admission Throughput under 50,000 rotating IPs (S3/P1):
    let shield = ShieldEngine::new(cfg.shield.clone(), 1000);
    let shield_iters = 50_000u32;
    let shield_t0 = Instant::now();
    for i in 0..shield_iters {
        let ip = IpAddr::from([198, 51, ((i >> 8) & 0xFF) as u8, (i & 0xFF) as u8]);
        let _ = shield.check_pre_auth(ip, 1, 1000 + u64::from(i / 100));
    }
    let shield_ops_sec = (f64::from(shield_iters)) / shield_t0.elapsed().as_secs_f64();

    // 6. SQLite WAL Atomic Economy Ledger Latency (C4/P0):
    let sqlite = SqliteStorage::open_in_memory(256)?;
    let a1 = AccountId::new(1).expect("a1");
    let a2 = AccountId::new(2).expect("a2");
    sqlite
        .credit(
            StorageActor::System,
            a1,
            1_000_000,
            IdempotencyKey::parse("bench-seed")?,
            "seed",
        )
        .await?;
    let mut sql_samples_ns = Vec::with_capacity(200);
    for i in 0..200u32 {
        let t0 = Instant::now();
        sqlite
            .transfer(
                StorageActor::Player { account_id: a1 },
                a1,
                a2,
                10,
                IdempotencyKey::parse(format!("bench-tx-{i}"))?,
                "bench_trade",
            )
            .await?;
        sql_samples_ns.push(t0.elapsed().as_nanos());
    }
    sql_samples_ns.sort_unstable();

    let peak_rss = current_rss_kib();
    engine.shutdown()?;

    println!("=== Comfort Engine P0-P6 Reproducible Benchmark Report ===");
    println!(
        "OS / Arch           : {} / {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("Startup Latency     : {} us", startup_us);
    println!("Pure Engine Boot    : {} us", pure_engine_boot_us);
    println!(
        "RSS (Before/Idle/Pk): {} KiB / {} KiB / {} KiB",
        idle_rss_before, idle_rss_after, peak_rss
    );
    println!(
        "Tick Latency (250p) : p50={:.2} us | p95={:.2} us | p99={:.2} us",
        percentile_us(&tick_samples_ns, 0.50),
        percentile_us(&tick_samples_ns, 0.95),
        percentile_us(&tick_samples_ns, 0.99)
    );
    println!("FrameCodec Batching : {:.0} frames/sec", frames_per_sec);
    println!(
        "SoA 10k Entity AOI  : {:.2} us/query (total hits={})",
        soa_us_per_query, hit_sum
    );
    println!(
        "Shield 50k-IP Churn : {:.0} checks/sec (bounded tracked_ips={})",
        shield_ops_sec,
        shield.snapshot().tracked_ips
    );
    println!(
        "SQLite Atomic Tx    : p50={:.2} us | p95={:.2} us | p99={:.2} us",
        percentile_us(&sql_samples_ns, 0.50),
        percentile_us(&sql_samples_ns, 0.95),
        percentile_us(&sql_samples_ns, 0.99)
    );

    Ok(())
}
