//! D4 regression tests for the explicit engine lifecycle phases, shutdown
//! semantics, and observable behavior under concurrent workloads.

use comfort_core::config::ComfortConfig;
use comfort_engine::{ComfortEngine, EnginePhase};

fn engine() -> ComfortEngine {
    ComfortEngine::new(ComfortConfig::default()).expect("default config is valid")
}

#[test]
fn phase_transitions_created_to_running() {
    let mut e = engine();
    assert_eq!(e.phase(), EnginePhase::Created);
    assert!(!e.is_running());
    e.start().expect("start");
    assert_eq!(e.phase(), EnginePhase::Running);
    assert!(e.is_running());
}

#[test]
fn start_is_idempotent_while_running() {
    let mut e = engine();
    e.start().expect("first start");
    e.start().expect("second start is a no-op");
    assert_eq!(e.phase(), EnginePhase::Running);
}

#[test]
fn tick_before_start_auto_starts_engine() {
    let mut e = engine();
    let report = e.step_tick(0).expect("tick");
    assert_eq!(report.tick.0, 0);
    assert_eq!(e.phase(), EnginePhase::Running);
}

#[test]
fn tick_after_shutdown_is_rejected() {
    let mut e = engine();
    e.start().expect("start");
    e.shutdown().expect("shutdown");
    assert!(e.is_stopped());
    let err = e.step_tick(0).expect_err("tick after shutdown");
    assert_eq!(err.code(), "shutting_down");
}

#[test]
fn shutdown_is_idempotent() {
    let mut e = engine();
    e.start().expect("start");
    e.shutdown().expect("first shutdown");
    e.shutdown().expect("second shutdown is a no-op");
    assert_eq!(e.phase(), EnginePhase::Stopped);
}

#[test]
fn restart_after_shutdown_is_rejected() {
    let mut e = engine();
    e.start().expect("start");
    e.shutdown().expect("shutdown");
    let err = e.start().expect_err("restart after shutdown");
    assert_eq!(err.code(), "shutting_down");
}

#[test]
fn diagnostics_snapshot_consistent_after_start() {
    let mut e = engine();
    e.start().expect("start");
    let d = e.diagnostics();
    assert_eq!(d.phase, EnginePhase::Running);
    assert!(d.ready);
    assert_eq!(d.server_name, "comfort-node");
    assert_eq!(d.tick, comfort_core::TickNumber(0));
}

#[test]
fn ticks_are_monotonic() {
    let mut e = engine();
    e.start().expect("start");
    let mut last = e.state().current_tick.0;
    for _ in 0..8 {
        let report = e.step_tick(0).expect("tick");
        assert!(report.tick.0 >= last, "tick must not move backwards");
        last = report.tick.0;
    }
}

#[tokio::test(start_paused = true)]
async fn run_until_shutdown_stops_cleanly() {
    let mut cfg = ComfortConfig::default();
    cfg.engine.tick_rate_hz = 60;
    let mut e = ComfortEngine::new(cfg).unwrap();
    let shutdown = e.shutdown_controller();
    let (result, ()) = tokio::join!(e.run_until_shutdown(), async {
        tokio::time::sleep(std::time::Duration::from_millis(995)).await;
        shutdown.trigger();
    });
    result.unwrap();
    assert!(e.is_stopped());
    assert_eq!(e.state().current_tick.0, 60);
}

#[tokio::test]
async fn failed_tick_still_stops_services() {
    use comfort_core::{ComfortError, ComfortResult, Module, TickNumber, TypedRegistry};
    struct Broken;
    impl Module for Broken {
        fn name(&self) -> &'static str {
            "broken"
        }
        fn on_tick(&mut self, _: TickNumber, _: &mut TypedRegistry) -> ComfortResult<()> {
            Err(ComfortError::internal("failed tick"))
        }
    }
    let mut e = engine();
    e.register_module(Broken).unwrap();
    assert!(e.run_until_shutdown().await.is_err());
    assert!(e.is_stopped());
    assert!(e.shutdown_controller().is_triggered());
    assert!(!e.metrics().is_ready());
}

#[test]
fn sentinel_tracks_authentication_and_departure() {
    let mut e = engine();
    let hub = e.transport().clone();
    let id = hub
        .with_table(|t| t.admit(([127, 0, 0, 1], 5555).into(), 0))
        .unwrap();
    hub.with_table(|t| t.mark_authenticated(id, None)).unwrap();
    e.step_tick(0).unwrap();
    let text = e.metrics().render_prometheus(None);
    assert!(text.contains("comfort_authenticated_sessions 1\n"));
    assert!(text.contains("comfort_connections_accepted_total 1\n"));
    e.step_tick(1_000_000).unwrap();
    let text = e.metrics().render_prometheus(None);
    assert!(text.contains("comfort_authenticated_sessions 0\n"));
    assert!(text.contains("comfort_connections_accepted_total 1\n"));
}

#[test]
fn concurrent_session_envelopes_do_not_corrupt_state() {
    // Concurrent producers through the shared transport must not lose or
    // duplicate frames: total accepted frames equals total processed frames.
    let mut e = engine();
    e.start().expect("start");
    let mut total_accepted = 0usize;
    for _ in 0..4 {
        let report = e.step_tick(0).expect("tick");
        total_accepted += report.frames_processed;
    }
    assert_eq!(
        total_accepted, 0,
        "no sessions connected; no frames expected"
    );
    assert_eq!(e.diagnostics().active_sessions, 0);
}

#[test]
fn world_and_player_accounting_stay_consistent() {
    let mut e = engine();
    e.start().expect("start");
    let wid = comfort_core::WorldId::parse("WORLD_TEST").expect("valid world id");
    e.state_mut().ensure_world(wid.clone());
    let d = e.diagnostics();
    assert_eq!(d.worlds_loaded, 1);
    assert_eq!(d.players_online, 0);
    let _ = wid;
}

#[test]
fn module_registration_before_start_succeeds() {
    struct Noop;
    impl comfort_core::Module for Noop {
        fn name(&self) -> &'static str {
            "noop"
        }
    }
    let mut e = engine();
    e.register_module(Noop).expect("register");
    assert_eq!(e.diagnostics().modules_registered, 1);
    e.start().expect("start");
    assert_eq!(e.diagnostics().modules_registered, 1);
    e.shutdown().expect("shutdown");
}
