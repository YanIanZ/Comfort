//! B9 optimization prototype (kept as evidence): sorted-bucket incremental
//! merge vs collect+sort, plus correctness cross-check against unsorted
//! collect+sort. Deterministic seed.
#![forbid(unsafe_code)]
use comfort::core::PlayerId;
use comfort::engine::SpatialInterestGrid;
use std::collections::HashMap;
use std::time::Instant;

fn pct(sorted: &[u128], p: f64) -> f64 {
    let i = (((sorted.len() - 1) as f64) * p).round() as usize;
    sorted[i.min(sorted.len() - 1)] as f64 / 1000.0
}

fn show(name: &str, v: &mut [u128]) {
    v.sort_unstable();
    println!(
        "{:<30} p50={:9.2} p95={:9.2} p99={:9.2} n={}",
        name,
        pct(v, 0.5),
        pct(v, 0.95),
        pct(v, 0.99),
        v.len()
    );
}

fn main() {
    let mut cells: HashMap<(i32, i32), Vec<PlayerId>> = HashMap::new();
    let mut ids = Vec::new();
    let mut grid = SpatialInterestGrid::new(16, 2);
    for i in 0..2000u64 {
        let x = 2.0 + ((i * 7) % 40) as f32;
        let y = 2.0 + ((i * 3) % 20) as f32;
        let cx = (x / 16.0).floor() as i32;
        let cy = (y / 16.0).floor() as i32;
        let pid = PlayerId::new(i + 1).unwrap();
        cells.entry((cx, cy)).or_default().push(pid);
        grid.upsert_player(pid, x, y);
        ids.push(pid);
    }
    // Invariant: buckets maintained sorted on mutation.
    for b in cells.values_mut() {
        b.sort_unstable();
    }

    let r = 2i32;
    let mut cur_ns = Vec::new();
    let mut pw_ns = Vec::new();
    let mut out = Vec::with_capacity(2048);
    let mut merged = Vec::with_capacity(2048);
    let mut mismatch = 0usize;
    for &pid in &ids {
        let idx = (pid.get() - 1) as usize;
        let x = 2.0 + ((idx * 7) % 40) as f32;
        let y = 2.0 + ((idx * 3) % 20) as f32;
        let cx = (x / 16.0).floor() as i32;
        let cy = (y / 16.0).floor() as i32;

        let t0 = Instant::now();
        out.clear();
        for dy in -r..=r {
            for dx in -r..=r {
                if let Some(b) = cells.get(&(cx + dx, cy + dy)) {
                    out.extend(b.iter().copied());
                }
            }
        }
        out.sort_unstable();
        cur_ns.push(t0.elapsed().as_nanos());

        let t1 = Instant::now();
        grid.query_observers_into(x, y, &mut merged);
        pw_ns.push(t1.elapsed().as_nanos());
        if merged != out {
            mismatch += 1;
        }
    }
    show("collect + full sort", &mut cur_ns);
    show("pairwise sorted merge", &mut pw_ns);
    println!("output mismatches: {mismatch} / {}", ids.len());
    assert_eq!(mismatch, 0, "observer query diverged from reference");
}
