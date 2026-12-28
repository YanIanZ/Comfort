//! A2 regression: parallel world stepping is deterministic regardless of HashMap order.

use comfort_core::{ComfortConfig, SessionId, WorldId};
use comfort_engine::ComfortEngine;

#[test]
fn parallel_stepping_is_identical_across_world_insertion_orders() {
    check_world_order(6);
}

#[test]
fn stepping_preserves_input_order_across_worker_chunks() {
    // The scheduler selects a second worker only above 32 worlds and
    // when the host has at least two CPUs. Serial fallback must agree.
    check_world_order(33);
}

fn check_world_order(world_count: usize) {
    // Two engines with the same worlds inserted in different orders must produce
    // identical movement results and events for the same batch.
    let mut a = ComfortEngine::new(ComfortConfig::default()).expect("engine a");
    let mut b = ComfortEngine::new(ComfortConfig::default()).expect("engine b");

    let ids: Vec<WorldId> = (0..world_count)
        .map(|i| WorldId::parse(format!("WORLD_{i}")).expect("wid"))
        .collect();
    // Insert in different orders to exercise HashMap ordering differences.
    for (i, wid) in ids.iter().enumerate() {
        a.state_mut().ensure_world(wid.clone());
        b.state_mut().ensure_world(ids[ids.len() - 1 - i].clone());
    }

    let mut pids_a = Vec::new();
    let mut pids_b = Vec::new();
    for i in 0..48u64 {
        let wid = ids[i as usize % world_count].clone();
        let x = 3.0 + ((i % 8) as f32) * 1.5;
        let y = 3.0 + ((i / 8) as f32) * 1.2;
        pids_a.push(
            a.state_mut()
                .spawn_player(SessionId::from_raw_unchecked(i + 1), wid.clone(), x, y)
                .expect("spawn a"),
        );
        pids_b.push(
            b.state_mut()
                .spawn_player(SessionId::from_raw_unchecked(i + 1), wid, x, y)
                .expect("spawn b"),
        );
    }
    a.state_mut().events.clear();
    b.state_mut().events.clear();

    let mut batch = Vec::with_capacity(96);
    for step in 0..96usize {
        let idx = step % 48;
        let dx = if step % 2 == 0 { 0.75 } else { -0.35 };
        let dy = if step % 3 == 0 { 0.5 } else { -0.25 };
        batch.push((pids_a[idx], dx, dy));
    }

    let res_a = a
        .state_mut()
        .step_worlds_parallel(&batch)
        .expect("parallel a");
    // Remap player IDs for engine b.
    let batch_b: Vec<_> = batch
        .iter()
        .map(|&(pid, dx, dy)| {
            let pos = pids_a.iter().position(|&p| p == pid).expect("pid");
            (pids_b[pos], dx, dy)
        })
        .collect();
    let res_b = b
        .state_mut()
        .step_worlds_parallel(&batch_b)
        .expect("parallel b");

    assert_eq!(res_a.len(), batch.len());
    assert_eq!(res_a.len(), res_b.len());
    for (result, command) in res_a.iter().zip(&batch) {
        assert_eq!(result.0, command.0, "caller order must survive chunking");
    }
    for ((pa, ba, ha), (pb, bb, hb)) in res_a.iter().zip(res_b.iter()) {
        let pos = pids_a.iter().position(|&p| p == *pa).expect("pid a");
        assert_eq!(pids_b[pos], *pb, "player identity must match");
        assert_eq!(
            ba, bb,
            "bodies must be bit-identical across insertion orders"
        );
        assert_eq!(ha, hb, "collision results must match");
    }
}
