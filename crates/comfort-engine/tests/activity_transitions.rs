//! A1 regression: activity phase transitions stay deterministic and allocation-free per tick.

use comfort_core::{ComfortConfig, TickNumber, WorldId};
use comfort_engine::gameplay::{ActivityPhase, GameEvent, ScheduledActivity};
use comfort_engine::ComfortEngine;

#[test]
fn activity_transitions_publish_static_phase_names_without_reordering() {
    let mut engine = ComfortEngine::new(ComfortConfig::default()).expect("engine");
    engine.start().expect("start");

    let world = WorldId::parse("W").expect("world");
    engine.state_mut().ensure_world(world);

    let activity = ScheduledActivity {
        id: comfort_core::ActivityId::parse("act-1").expect("id"),
        phase: ActivityPhase::Warmup,
        start_tick: TickNumber(2),
        end_tick: TickNumber(4),
    };
    engine.state_mut().activities.push(activity);

    // Tick 0-1: warmup, no transition. Tick 2: active. Tick 4: completed.
    let mut observed: Vec<(u64, &'static str)> = Vec::new();
    for t in 0..6u64 {
        engine.step_tick(t * 50).expect("tick");
        let drained = engine.state_mut().events.drain();
        for event in drained {
            if let GameEvent::ActivityPhaseChanged { phase, .. } = event {
                observed.push((t, phase));
            }
        }
    }

    assert_eq!(
        observed,
        vec![(2u64, "active"), (4u64, "completed")],
        "phase transitions must fire exactly once, in tick order, with static names"
    );
}
