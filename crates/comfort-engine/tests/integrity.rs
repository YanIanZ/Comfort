//! Deterministic qualification of gameplay ingress, authoritative state and settlement.
use comfort_core::{AccountId, IdempotencyKey, ItemId, SessionId, SlugId, TickNumber, WorldId};
use comfort_engine::integrity::*;
use comfort_engine::{Aabb2D, ComfortEngine, Inventory, ItemDef, TileCell};
use comfort_net::WireFrame;
use comfort_security::auth::{AuthenticatedPrincipal, Role};
use comfort_storage::{EconomyLedger, StorageActor, WalStorage};
use comfort_testkit::{DeterministicRng, ManualClock};
use std::time::Duration;

fn fixture(config: IntegrityConfig) -> (ComfortEngine, Intent, WorldId) {
    let mut engine = ComfortEngine::new(Default::default()).unwrap();
    let state = engine.state_mut();
    state.integrity = Integrity::new(config).unwrap();
    let session = SessionId::new(1).unwrap();
    let world = WorldId::parse("ARENA").unwrap();
    let player = state.spawn_player(session, world.clone(), 4., 4.).unwrap();
    (
        engine,
        Intent {
            session,
            player,
            sequence: 1,
        },
        world,
    )
}

#[test]
fn legitimate_12000_inputs_with_jitter_and_server_lag_repeat_exactly() {
    fn run() -> Vec<Aabb2D> {
        let (mut engine, i, _) = fixture(IntegrityConfig::default());
        let mut rng = DeterministicRng::from_seed(12000);
        let clock = ManualClock::new(0);
        let mut trace = Vec::with_capacity(12_000);
        for tick in 0..6000 {
            // Every three ticks deliver 3, 2, 1 packets. Server stalls do not
            // grant unbounded distance. Contact with a boundary is a correction.
            for _ in 0..(3 - tick % 3) {
                let dx = rng.next_below(5) as f32 * 0.25 - 0.5;
                let dy = rng.next_below(5) as f32 * 0.25 - 0.5;
                let (body, _) = engine
                    .state_mut()
                    .move_intent(i.session, i.player, trace.len() as u64, dx, dy)
                    .unwrap();
                trace.push(body);
            }
            let delay = if tick % 50 == 0 { 350 } else { 50 };
            engine
                .step_tick(clock.advance(Duration::from_millis(delay)))
                .unwrap();
            engine.state_mut().events.clear();
        }
        assert_eq!(trace.len(), 12000);
        assert_eq!(engine.state_mut().integrity.drain().count(), 0);
        trace
    }
    assert_eq!(run(), run());
}

#[test]
fn mandatory_controls_survive_disabled_detection_and_teleport() {
    let (mut engine, i, world) = fixture(IntegrityConfig {
        mode: Mode::Disabled,
        ..Default::default()
    });
    let s = engine.state_mut();
    s.integrity
        .register_rule(|_| panic!("disabled rule ran"))
        .unwrap();
    let p = i.player;
    let owner = i.session;
    let other = SessionId::new(2).unwrap();
    assert!(s.move_intent(other, p, 100, 1., 0.).is_err());
    assert_eq!(s.action_state(p).unwrap().violations(), 0);
    s.worlds
        .get_mut(&world)
        .unwrap()
        .set_tile(5, 4, TileCell::solid(ItemId::new(1).unwrap()))
        .unwrap();
    let (body, hit) = s.move_intent(owner, p, 2, 2., 0.).unwrap();
    assert!(hit && body.x + body.width <= 5.);
    for (seq, dx, dy) in [
        (1, 0., 0.),
        (2, 0., 0.),
        (3, 2., 2.),
        (4, f32::NAN, 0.),
        (5, 0., f32::INFINITY),
        (6, 15., 0.),
    ] {
        assert!(s.move_intent(owner, p, seq, dx, dy).is_err());
    }
    for x in [f32::NAN, -1., 5., 128.] {
        assert!(s.teleport_player(p, x, 4.).is_err());
    }
    assert_eq!(s.players[&p].body, body);
    s.teleport_player(p, 80., 10.).unwrap();
    assert!(s.move_intent(owner, p, 6, 1., 0.).is_err());
    assert_eq!(s.move_player(p, 4., 0.).unwrap().0.x, 84.);
    assert_eq!(s.action_state(p).unwrap().score(), 0);
    assert!(!s.worlds[&world]
        .interest()
        .query_observers(4., 4.)
        .contains(&p));
    s.despawn_player(p).unwrap();
    assert!(s.action_state(p).is_none());
    assert!(s.worlds[&world]
        .interest()
        .query_observers(84., 10.)
        .is_empty());
    assert!(s.move_intent(owner, p, 7, 1., 0.).is_err());
    let replacement = s.spawn_player(other, world, 2., 2.).unwrap();
    assert_ne!(p, replacement);
    assert_eq!(s.action_state(replacement).unwrap().violations(), 0);
    s.move_intent(other, replacement, 0, 1., 0.).unwrap();
}

#[test]
fn tick_credit_is_bounded_after_idle_and_frequency_caps_small_inputs() {
    let (mut engine, i, _) = fixture(IntegrityConfig {
        mode: Mode::Disabled,
        actions_per_tick: 4,
        ..Default::default()
    });
    let s = engine.state_mut();
    s.move_intent(i.session, i.player, 0, 2., 0.).unwrap();
    s.current_tick = TickNumber(1000);
    for n in 1..=3 {
        s.move_intent(i.session, i.player, n, 2., 0.).unwrap();
    }
    assert!(s.move_intent(i.session, i.player, 4, 0.01, 0.).is_err());
    assert!(s.move_intent(i.session, i.player, 5, 0., 0.).is_err());
    s.current_tick = TickNumber(1001);
    s.move_intent(i.session, i.player, 6, 2., 0.).unwrap();
    assert!(s.move_intent(i.session, i.player, 7, 0.1, 0.).is_err());
    assert_eq!(
        s.integrity.drain().map(|e| e.reason).collect::<Vec<_>>(),
        [
            Violation::Movement,
            Violation::Frequency,
            Violation::Movement
        ]
    );
}

#[test]
fn rule_advice_is_opt_in_throttle_expires_and_decay_is_lazy() {
    for mode in [Mode::Observe, Mode::Enforce] {
        let (mut engine, i, _) = fixture(IntegrityConfig {
            mode,
            threshold: 6,
            decay: 2,
            throttle_ticks: 3,
            recommendation: Some(Recommendation::Quarantine),
            ..Default::default()
        });
        let s = engine.state_mut();
        s.integrity
            .register_rule(|ctx| if ctx.intent.sequence == 1 { 6 } else { 0 })
            .unwrap();
        s.move_intent(i.session, i.player, 1, 0.5, 0.).unwrap();
        let decision = s.integrity.drain_decisions().next().unwrap();
        assert_eq!(
            (decision.rule_id(), decision.severity, decision.mode),
            (256, 6, mode)
        );
        let event = decision.event;
        assert_eq!(event.reason, Violation::Rule(0));
        assert!(!event.rejected);
        assert_eq!(
            event.recommendation,
            (mode == Mode::Enforce).then_some(Recommendation::Quarantine)
        );
        s.current_tick = TickNumber(1);
        assert_eq!(
            s.move_intent(i.session, i.player, 2, 0.5, 0.).is_err(),
            mode == Mode::Enforce
        );
        assert_eq!(s.action_state(i.player).unwrap().score(), 4);
        s.current_tick = TickNumber(3);
        s.move_intent(i.session, i.player, 3, 0.5, 0.).unwrap();
        assert_eq!(s.action_state(i.player).unwrap().score(), 0);
    }
}

#[test]
fn telemetry_rule_count_and_scores_are_bounded() {
    for speed in [0., 17., f32::NAN, f32::INFINITY] {
        assert!(Integrity::new(IntegrityConfig {
            speed,
            ..Default::default()
        })
        .is_err());
    }
    let (mut engine, i, _) = fixture(IntegrityConfig::observe_only());
    let s = engine.state_mut();
    for _ in 0..8 {
        s.integrity.register_rule(|_| 0).unwrap();
    }
    assert!(s.integrity.register_rule(|_| 0).is_err());
    for seq in 0..66000 {
        assert!(s.move_intent(i.session, i.player, seq, 100., 0.).is_err());
    }
    let stats = s.action_state(i.player).unwrap();
    assert_eq!((stats.score(), stats.violations()), (u16::MAX, u16::MAX));
    assert_eq!(s.integrity.dropped(), 66000 - 256);
    let events: Vec<_> = s.integrity.drain().collect();
    assert_eq!(events.len(), 256);
    assert_eq!(events[0].context.intent.sequence, 66000 - 256);
    assert!(events
        .iter()
        .all(|e| e.rejected && e.recommendation.is_none()));
}

#[test]
fn inventory_uses_live_positions_and_conserves_items_on_retry_and_failure() {
    let (mut engine, mut i, world) = fixture(IntegrityConfig::hardened());
    let s = engine.state_mut();
    let target = s
        .spawn_player(SessionId::new(2).unwrap(), world, 5., 4.)
        .unwrap();
    let item = ItemId::new(1).unwrap();
    s.items
        .register(ItemDef {
            id: item,
            slug: SlugId::parse("apple").unwrap(),
            display_name: "Apple".into(),
            max_stack: 10,
            tradeable: true,
            placeable_solid: false,
        })
        .unwrap();
    let mut inv = Inventory::new(256).unwrap();
    inv.try_add(&s.items, item, 2560).unwrap();
    assert_eq!(inv.slots().len(), 256);
    s.players
        .get_mut(&i.player)
        .unwrap()
        .inventory
        .try_add(&s.items, item, 8)
        .unwrap();
    s.players.get_mut(&target).unwrap().inventory = Inventory::new(1).unwrap();
    s.give_item(i, target, item, 6).unwrap();
    assert!(s.give_item(i, target, item, 1).is_err());
    i.sequence += 1;
    assert!(s.give_item(i, target, item, 1).is_err());
    s.current_tick = TickNumber(5);
    s.teleport_player(target, 20., 4.).unwrap();
    i.sequence += 1;
    assert!(s.give_item(i, target, item, 1).is_err());
    s.teleport_player(target, 5., 4.).unwrap();
    s.players
        .get_mut(&target)
        .unwrap()
        .inventory
        .try_add(&s.items, item, 4)
        .unwrap();
    for qty in [1, 0, 3] {
        s.current_tick.0 += 5;
        i.sequence += 1;
        assert!(s.give_item(i, target, item, qty).is_err());
    }
    assert_eq!(s.players[&target].inventory.count_of(item), 10);
    assert_eq!(s.players[&i.player].inventory.count_of(item), 2);
}

#[tokio::test]
async fn payment_cannot_debit_foreign_accounts_or_double_spend_concurrently() {
    let (mut engine, mut i, _) = fixture(IntegrityConfig::default());
    let s = engine.state_mut();
    let db = std::sync::Arc::new(WalStorage::in_memory());
    let a = AccountId::new(1).unwrap();
    let b = AccountId::new(2).unwrap();
    let key = |name| IdempotencyKey::parse(name).unwrap();
    db.credit(StorageActor::System, a, 10, key("seed"), "seed")
        .await
        .unwrap();
    let principal = AuthenticatedPrincipal {
        account_id: a,
        roles: vec![Role::Player],
        expires_at_ms: 100,
    };
    s.bind_account(i.player, i.session, &principal).unwrap();
    let foreign = AuthenticatedPrincipal {
        account_id: b,
        ..principal.clone()
    };
    assert!(s.bind_account(i.player, i.session, &foreign).is_err());
    assert!(s.prepare_payment(i, &foreign, 0, a, 1, key("bad")).is_err());
    i.sequence += 1;
    s.current_tick.0 += 2;
    assert!(s
        .prepare_payment(i, &principal, 100, b, 1, key("expired"))
        .is_err());
    let mut authorize = |name, amount| {
        i.sequence += 1;
        s.current_tick.0 += 2;
        s.prepare_payment(i, &principal, 1, b, amount, key(name))
            .unwrap()
    };
    let first = authorize("txn", 7);
    let retry = authorize("txn", 7);
    let db1 = db.clone();
    let db2 = db.clone();
    let h1 = tokio::runtime::Handle::current();
    let h2 = h1.clone();
    let t1 = std::thread::spawn(move || h1.block_on(first.execute(db1.as_ref())));
    let t2 = std::thread::spawn(move || h2.block_on(retry.execute(db2.as_ref())));
    assert_eq!(
        t1.join().unwrap().unwrap().tx_seq,
        t2.join().unwrap().unwrap().tx_seq
    );
    assert!(authorize("txn", 1).execute(db.as_ref()).await.is_err());
    assert!(authorize("next", 7).execute(db.as_ref()).await.is_err());
    assert_eq!(db.balance(a).await.unwrap(), 3);
    assert_eq!(db.balance(b).await.unwrap(), 7);
}

#[test]
fn native_dispatch_uses_transport_identity_and_rejects_duplicate_frames() {
    let (mut engine, i, _) = fixture(IntegrityConfig::default());
    let hub = engine.transport().clone();
    hub.with_table(|table| {
        let owner = table.admit(([127, 0, 0, 1], 1000).into(), 0).unwrap();
        assert_eq!(owner, i.session);
        table.mark_authenticated(owner, Some(i.player)).unwrap();
        let other = table.admit(([127, 0, 0, 1], 1001).into(), 0).unwrap();
        for session in [other, owner, owner] {
            table
                .push_inbound(session, WireFrame::new(1, vec![1]).unwrap(), 0)
                .unwrap();
        }
    });
    engine.set_frame_handler(move |s, env| {
        s.move_intent(
            env.session_id,
            i.player,
            u64::from(env.frame.payload[0]),
            1.,
            0.,
        )?;
        Ok(())
    });
    assert_eq!(engine.step_tick(50).unwrap().frames_processed, 3);
    assert_eq!(engine.state().players[&i.player].body.x, 5.);
    assert_eq!(engine.state_mut().integrity.drain().count(), 2);
}

#[test]
fn player_entity_remains_constructible_with_legacy_public_fields() {
    let (engine, i, world_id) = fixture(IntegrityConfig::default());
    let p = &engine.state().players[&i.player];
    let legacy = comfort_engine::PlayerEntity {
        id: i.player,
        session_id: i.session,
        world_id,
        body: p.body,
        inventory: p.inventory.clone(),
    };
    assert_eq!(legacy.id, p.id);
}

#[test]
fn fixed_cadence_charges_short_moves_and_drops_excess_without_mutation() {
    let (mut engine, i, _) = fixture(IntegrityConfig {
        speed: 0.71,
        fixed_step: true,
        ..IntegrityConfig::default()
    });
    let s = engine.state_mut();
    for seq in 0..3 {
        s.move_intent(i.session, i.player, seq, 0.5, 0.).unwrap();
    }
    assert!(s.move_intent(i.session, i.player, 3, 0.01, 0.).is_err());
    assert_eq!(s.players[&i.player].body.x, 5.5);
    s.current_tick = TickNumber(1);
    s.move_intent(i.session, i.player, 4, 0.5, 0.5).unwrap();
}

#[test]
fn colliding_slots_never_share_replay_scores_or_cleanup() {
    let mut config = comfort_core::ComfortConfig::default();
    config.transport.max_connections = 2;
    let mut engine = ComfortEngine::new(config).unwrap();
    let state = engine.state_mut();
    let world = WorldId::parse("LOBBY").unwrap();
    let first = SessionId::new(1).unwrap();
    let second = SessionId::new(2).unwrap();
    let p1 = state.spawn_player(first, world.clone(), 4., 4.).unwrap();
    state.move_intent(first, p1, 12, 0.25, 0.).unwrap();
    let transient = state.spawn_player(second, world.clone(), 3., 3.).unwrap();
    state.despawn_player(transient).unwrap();
    let p3 = state.spawn_player(second, world.clone(), 3., 3.).unwrap();
    // IDs 1 and 3 map to the same slot, and are both live.
    state.move_intent(second, p3, 1, 0.25, 0.).unwrap();
    assert!(state.move_intent(first, p1, 11, 0.25, 0.).is_err());
    assert_eq!(state.action_state(p1).unwrap().violations(), 1);
    assert_eq!(state.action_state(p3).unwrap().violations(), 0);
    state.despawn_player(p1).unwrap();
    assert!(state.move_intent(second, p3, 1, 0.25, 0.).is_err());
    let p4 = state.spawn_player(first, world.clone(), 4., 4.).unwrap();
    state.despawn_player(p4).unwrap();
    let p5 = state.spawn_player(first, world.clone(), 4., 4.).unwrap();
    state.move_intent(first, p5, 1, 0.25, 0.).unwrap();
    state.players.remove(&p3);
    state.spawn_player(second, world, 3., 3.).unwrap();
    assert!(state.action_state(p3).is_none());
    assert!(state.action_state(p5).is_some());
}

#[test]
fn history_rules_can_distinguish_bursts_without_a_packet_log() {
    let (mut engine, intent, _) = fixture(IntegrityConfig::observe_only());
    let s = engine.state_mut();
    s.integrity
        .register_history_rule(|ctx, state| {
            if matches!(ctx.action, Action::Move(..))
                && state.actions_this_tick() >= 3
                && state.movement_credit() == 0.
                && state.violations() > 0
            {
                7
            } else {
                0
            }
        })
        .unwrap();
    assert!(s
        .move_intent(intent.session, intent.player, 0, 8., 0.)
        .is_err());
    s.current_tick = TickNumber(1);
    for seq in 1..=3 {
        s.move_intent(intent.session, intent.player, seq, 2., 0.)
            .unwrap();
    }
    let stats = s.action_state(intent.player).unwrap();
    assert_eq!((stats.violations(), stats.score()), (2, 10));
    assert_eq!(
        s.integrity.drain().last().unwrap().reason,
        Violation::Rule(0)
    );
    s.current_tick = TickNumber(500);
    s.move_intent(intent.session, intent.player, 4, 2., 0.)
        .unwrap();
    let stats = s.action_state(intent.player).unwrap();
    assert_eq!(
        (
            stats.actions_this_tick(),
            stats.movement_credit(),
            stats.score()
        ),
        (1, 4., 0)
    );
}

#[test]
fn compact_replay_agrees_with_shield_and_never_wraps() {
    use comfort_security::shield::{OrderedReplay, ReplayWindow};
    let mut order = OrderedReplay::default();
    let mut window = ReplayWindow::new();
    for (seq, expected) in [
        (0, true),
        (0, false),
        (5, true),
        (4, false),
        (69, true),
        (1, false),
        (u64::MAX, true),
        (0, false),
        (u64::MAX, false),
    ] {
        assert_eq!(order.accept(seq), expected);
        assert_eq!(window.accept_ordered(seq), expected);
    }
    assert_eq!(order.highest(), Some(u64::MAX));
    // Ordered checks must preserve the independent unordered packet window.
    assert!(window.accept(u64::MAX - 63));
    assert!(!window.accept(u64::MAX - 63));
    assert!(!window.accept(u64::MAX - 64));
    assert!(window.accept(u64::MAX - 1));
}

#[test]
fn no_history_retains_mandatory_checks_throttle_and_long_cooldowns() {
    let (_, intent, _) = fixture(Default::default());
    let mut state = ActionState::default();
    let mut guard = Integrity::with_history(
        IntegrityConfig {
            cooldown: u16::MAX,
            threshold: 1,
            throttle_ticks: 200,
            ..Default::default()
        },
        0,
    )
    .unwrap();
    let input = |tick, sequence| Context {
        intent: Intent { sequence, ..intent },
        tick: TickNumber(tick),
        action: Action::Chat,
        position: (1., 1.),
    };
    let mut check = |tick, seq| guard.inspect(&mut state, intent.session, input(tick, seq));
    assert_eq!(check(0, 0), Ok(()));
    assert_eq!(check(1, 1), Err(Violation::Cooldown));
    assert_eq!(check(200, 2), Err(Violation::Throttled));
    assert_eq!(check(201, 3), Err(Violation::Cooldown));
    assert_eq!(check(65534, 4), Err(Violation::Cooldown));
    assert_eq!(check(65734, 5), Ok(()));
    assert_eq!(check(u64::MAX, 6), Ok(()));
    assert_eq!(check(u64::MAX, 7), Err(Violation::Cooldown));
    assert_eq!(check(u64::MAX, 8), Err(Violation::Throttled));
    assert_eq!(guard.drain().count(), 0);
    assert_eq!(guard.dropped(), 6);
    assert_eq!(state.violations(), 4);
    assert!(Integrity::with_history(Default::default(), 257).is_err());
}

#[test]
fn typed_rejections_and_small_event_fifo_preserve_order() {
    let (_, intent, _) = fixture(Default::default());
    let mut state = ActionState::default();
    let mut guard = Integrity::with_history(IntegrityConfig::observe_only(), 2).unwrap();
    for seq in 0..4 {
        let ctx = Context {
            intent: Intent {
                sequence: seq,
                ..intent
            },
            tick: TickNumber(0),
            position: (4., 4.),
            action: Action::Move(f32::NAN, 1.),
        };
        assert_eq!(
            guard.inspect(&mut state, intent.session, ctx),
            Err(Violation::Movement)
        );
    }
    assert_eq!(guard.dropped(), 2);
    assert_eq!(
        guard
            .drain()
            .map(|e| e.context.intent.sequence)
            .collect::<Vec<_>>(),
        [2, 3]
    );
}

#[test]
fn first_input_and_empty_credit_never_alias_a_replay_reset() {
    let (_, intent, _) = fixture(Default::default());
    for fixed_step in [true, false] {
        let mut guard = Integrity::new(IntegrityConfig {
            mode: Mode::Disabled,
            jitter_ticks: 0,
            fixed_step,
            ..Default::default()
        })
        .unwrap();
        let mut state = ActionState::default();
        assert_eq!(state.movement_credit(), 0.);
        let ctx = |sequence, tick, x, y| Context {
            intent: Intent { sequence, ..intent },
            tick: TickNumber(tick),
            action: Action::Move(x, y),
            position: (1., 1.),
        };
        let owner = intent.session;
        assert_eq!(
            guard.inspect(
                &mut state,
                SessionId::from_raw_unchecked(0),
                ctx(u64::MAX, 0, 2., 0.)
            ),
            Err(Violation::Ownership)
        );
        assert_eq!(guard.inspect(&mut state, owner, ctx(0, 0, 2., 0.)), Ok(()));
        assert_eq!(state.movement_credit(), 0.);
        for tick in [0, 1, 2] {
            assert_eq!(
                guard.inspect(&mut state, owner, ctx(0, tick, 0., 0.)),
                Err(Violation::Stale)
            );
        }
        for (i, invalid) in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -2.1]
            .into_iter()
            .enumerate()
        {
            let seq = 2 * i as u64 + 1;
            assert_eq!(
                guard.inspect(&mut state, owner, ctx(seq, 2, invalid, 0.)),
                Err(Violation::Movement)
            );
            assert_eq!(
                guard.inspect(&mut state, owner, ctx(seq + 1, 2, 0., invalid)),
                Err(Violation::Movement)
            );
        }
        assert_eq!(
            guard.inspect(&mut state, owner, ctx(u64::MAX, 1, 0., 1.)),
            Err(Violation::Stale)
        );
        assert_eq!(
            guard.inspect(&mut state, owner, ctx(u64::MAX, 3, 0., 2.)),
            Ok(())
        );
        assert_eq!(
            guard.inspect(&mut state, owner, ctx(0, u64::MAX, 1., 0.)),
            Err(Violation::Stale)
        );
    }
}

#[test]
fn single_step_sweep_still_checks_both_axes_and_world_edges() {
    let (mut engine, _, id) = fixture(Default::default());
    let world = engine.state_mut().worlds.get_mut(&id).unwrap();
    let wall = TileCell::solid(ItemId::new(1).unwrap());
    world.set_tile(5, 4, wall).unwrap();
    let start = Aabb2D::new(4., 4., 0.8, 0.8).unwrap();
    let (slide, hit) = world.move_and_collide(start, 0.25, 0.25).unwrap();
    assert!(hit);
    assert_eq!((slide.x, slide.y), (4., 4.25));
    world.set_tile(4, 5, wall).unwrap();
    assert_eq!(
        world.move_and_collide(start, 0.25, 0.25).unwrap(),
        (start, true)
    );
    let edge = Aabb2D::new(0., 0., 0.8, 0.8).unwrap();
    assert_eq!(
        world.move_and_collide(edge, -0.125, -0.25).unwrap(),
        (edge, true)
    );
    for dx in [0.250_001, 1.0, 16.0] {
        let (end, hit) = world.move_and_collide(start, dx, 0.).unwrap();
        assert!(hit && end.x + end.width <= 5.);
    }
    assert!(world.move_and_collide(start, 16.1, 0.).is_err());
    assert!(world.move_and_collide(start, f32::NAN, 0.).is_err());
}

#[test]
fn guardian_signals_are_bounded_and_never_authorize_or_punish() {
    let (mut engine, i, _) = fixture(Default::default());
    let state = engine.state_mut();
    state.integrity = Integrity::with_history(
        IntegrityConfig {
            threshold: 1,
            ..Default::default()
        },
        1,
    )
    .unwrap();
    state
        .integrity
        .register_signal(32, 2, |_, _| {
            Some(Signal {
                severity: 255,
                confidence: 255,
            })
        })
        .unwrap();
    assert!(state.integrity.register_signal(32, 3, |_, _| None).is_err());
    for seq in 1..=3 {
        state.current_tick = TickNumber(seq);
        state
            .move_intent(i.session, i.player, seq, 0.1, 0.)
            .unwrap();
    }
    assert_eq!(state.action_state(i.player).unwrap().score(), 0);
    assert_eq!(state.integrity.dropped(), 2);
    let review = state.integrity.drain_reviews().next().unwrap();
    use comfort_engine::integrity::{Review, ReviewOutcome, ReviewTally};
    let mut tally = ReviewTally::new(32, 2).unwrap();
    assert!(tally
        .record(
            &Review {
                version: 3,
                ..review
            },
            ReviewOutcome::Confirmed
        )
        .is_err());
    tally.record(&review, ReviewOutcome::FalsePositive).unwrap();
    assert_eq!(tally.counts(), (0, 1, 0));
    assert_eq!(
        (
            review.rule_id,
            review.version,
            review.tick.0,
            review.signal.confidence
        ),
        (32, 2, 3, 100)
    );
    assert!(!motion_allowed([0.; 3], [1., 0., 1.], 0.1, 2., 2.));
    assert!(!motion_allowed([0.; 2], [f32::NAN, 0.], 1., 2., 2.));
    assert!(motion_allowed([0.; 2], [3., 4.], 1., 5., 5.));
}

#[test]
fn ticket_to_world_binding_and_trade_revocation() {
    use comfort_security::auth::AuthGuardVault;
    let (mut engine, i, _) = fixture(Default::default());
    let vault = AuthGuardVault::new(64);
    let account = AccountId::new(11).unwrap();
    let login = vault
        .issue_session(account, vec![Role::Player], 60000, 0)
        .unwrap();
    let ticket = vault
        .issue_game_ticket(
            std::str::from_utf8(login.expose_bytes()).unwrap(),
            "realm",
            1000,
            1,
        )
        .unwrap();
    let grant = vault
        .consume_game_ticket(
            std::str::from_utf8(ticket.expose_bytes()).unwrap(),
            "realm",
            2,
        )
        .unwrap();
    let s = engine.state_mut();
    s.bind_account(
        i.player,
        i.session,
        &vault.game_principal(&grant, 3).unwrap(),
    )
    .unwrap();
    let principal = vault.game_principal(&grant, 4).unwrap();
    assert!(s
        .prepare_payment(
            i,
            &principal,
            4,
            AccountId::new(12).unwrap(),
            1,
            IdempotencyKey::parse("trade-1").unwrap()
        )
        .is_ok());
    vault.revoke_all_for_account(account, 5);
    assert!(vault.game_principal(&grant, 6).is_err());
}

#[test]
fn host_pressure_is_retained_until_replaced() {
    use comfort_security::shield::DefenseState;
    let mut engine = ComfortEngine::new(Default::default()).unwrap();
    engine.set_host_pressure(100, false);
    engine.step_tick(0).unwrap();
    engine.step_tick(100).unwrap();
    assert_eq!(engine.shield().defense_metrics().0, DefenseState::Emergency);
    assert!(engine.shield().snapshot().mode_shedding);
}

#[test]
fn strict_transfer_preserves_replay_and_updates_both_spatial_grids() {
    let (mut engine, i, source) = fixture(IntegrityConfig::strict());
    let s = engine.state_mut();
    let target = WorldId::parse("NEXT").unwrap();
    s.move_intent(i.session, i.player, 1, 0.25, 0.).unwrap();
    assert!(s.transfer_world(i.player, target.clone(), 4., 4.).is_err());
    s.try_ensure_world(target.clone()).unwrap();
    assert!(s
        .transfer_world(i.player, target.clone(), f32::NAN, 4.)
        .is_err());
    assert_eq!(
        s.worlds[&source].interest().query_observers(4., 4.),
        [i.player]
    );
    assert!(s.worlds[&target]
        .interest()
        .query_observers(4., 4.)
        .is_empty());
    s.transfer_world(i.player, target.clone(), 4., 4.).unwrap();
    assert!(s.worlds[&source]
        .interest()
        .query_observers(4., 4.)
        .is_empty());
    assert_eq!(
        s.worlds[&target].interest().query_observers(4., 4.),
        [i.player]
    );
    assert!(s.move_intent(i.session, i.player, 2, 0.25, 0.).is_err());
    s.current_tick = TickNumber(1);
    assert!(s.move_intent(i.session, i.player, 1, 0.25, 0.).is_err());
    s.move_intent(i.session, i.player, 3, 0.25, 0.).unwrap();
    assert_eq!(
        s.integrity.drain().map(|e| e.reason).collect::<Vec<_>>(),
        [Violation::Frequency, Violation::Stale]
    );
}
