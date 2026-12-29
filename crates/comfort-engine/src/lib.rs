#![forbid(unsafe_code)]
//! # `comfort-engine`
//!
//! Authoritative multiplayer simulation runtime and gameplay SDK (**C2, C3, C5, P1**):
//! - [`runtime`]: Fixed-timestep [`ComfortEngine`] integrating modules, fair transport polling,
//!   Shield hysteresis, Sentinel metrics, and graceful reverse-order shutdown.
//! - [`world`]: Chunked 2D/grid [`WorldInstance`], [`SpatialInterestGrid`], swept [`Aabb2D`]
//!   solid tile collision, snapshot save/load, and SoA batch radial filtering.
//! - [`inventory`]: [`ItemRegistry`] and atomic conservation-safe [`Inventory`] operations.
//! - [`gameplay`]: Typed [`CommandRouter`] with RBAC, validated declarative [`DialogSpec`] DSL,
//!   bounded [`EventBus`], [`QuestTracker`], and tick-scheduled [`ScheduledActivity`].
//!
//! ## Examples
//!
//! ```
//! use comfort_core::{ComfortConfig, SessionId, WorldId};
//! use comfort_engine::ComfortEngine;
//!
//! let mut engine = ComfortEngine::new(ComfortConfig::default())?;
//! let world = WorldId::parse("ARENA_01")?;
//! let player = engine
//!     .state_mut()
//!     .spawn_player(SessionId::new(1).unwrap(), world, 4.0, 4.0)?;
//! let (bounds, collided) = engine.state_mut().move_player(player, 1.5, 0.5)?;
//! assert!(!collided);
//! assert!(bounds.x > 4.0);
//! let report = engine.step_tick(50)?;
//! assert_eq!(report.tick.0, 0);
//! # Ok::<(), comfort_core::ComfortError>(())
//! ```

pub mod gameplay;
pub mod integrity;
pub mod inventory;
pub mod replication;
pub mod runtime;
pub mod world;

pub use gameplay::{
    ActivityPhase, CommandContext, CommandRouter, DialogBuilder, DialogSpec, DialogWidget,
    EventBus, GameEvent, QuestDefinition, QuestTracker, ScheduledActivity,
};
pub use inventory::{Inventory, ItemDef, ItemRegistry, ItemStack};
pub use runtime::{
    ComfortEngine, EngineDiagnostics, EnginePhase, EngineState, PlayerEntity, TickReport,
};
pub use world::{
    filter_entities_within_radius_soa, filter_entities_within_radius_soa_into, Aabb2D, Chunk,
    SpatialInterestGrid, TileCell, TileFlags, WorldInstance,
};

#[cfg(test)]
mod tests {
    #[test]
    fn explicit_deployment_limits_bound_world_and_player_admission() {
        use comfort_core::DeploymentConfig;

        let config = DeploymentConfig::from_toml_str(
            "[resource_budget]\nmax_worlds = 1\nmax_players_per_world = 1",
        )
        .unwrap();
        let mut server = ComfortEngine::from_deployment(config).unwrap();
        let state = server.state_mut();
        let first = WorldId::parse("FIRST").unwrap();
        let second = WorldId::parse("SECOND").unwrap();
        let session = SessionId::new(1).unwrap();
        state
            .spawn_player(session, first.clone(), 2.0, 2.0)
            .unwrap();
        assert!(state.spawn_player(session, first, 2.0, 2.0).is_err());
        assert!(state.try_ensure_world(second).is_err());
    }

    use std::collections::HashMap;

    use comfort_core::{
        AccountId, ComfortConfig, ItemId, PlayerId, QuestId, SessionId, SlugId, TickNumber, WorldId,
    };
    use comfort_security::auth::{AuthenticatedPrincipal, Permission, Role};

    use super::*;

    #[test]
    fn observer_runs_merge_interleaved_ids_after_moves_and_removals() {
        let mut grid = SpatialInterestGrid::new(16, 1);
        let ids = [1, 2, 3, 4, 5, 6].map(|id| PlayerId::new(id).unwrap());
        for (i, x) in [(4, -1.), (1, -1.), (3, 0.), (0, 0.), (2, 16.), (5, 32.)] {
            grid.upsert_player(ids[i], x, 0.);
        }
        let mut out = Vec::with_capacity(ids.len());
        grid.query_observers_into(0., 0., &mut out);
        assert_eq!(out, ids[..5]);
        grid.upsert_player(ids[5], -1., 0.);
        grid.upsert_player(ids[0], 16., 0.);
        grid.remove_player(ids[3]);
        grid.query_observers_into(0., 0., &mut out);
        assert_eq!(out, [ids[0], ids[1], ids[2], ids[4], ids[5]]);
        grid.query_observers_into(100., 100., &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn observer_queries_sort_fragmented_neighborhoods() {
        let mut grid = SpatialInterestGrid::new(1, 2);
        let ids: Vec<_> = (1..=25).map(|id| PlayerId::new(id).unwrap()).collect();
        for (i, &id) in ids.iter().rev().enumerate() {
            grid.upsert_player(id, (i % 5) as f32, (i / 5) as f32);
        }
        assert_eq!(grid.query_observers(2., 2.), ids);
    }

    #[test]
    fn world_collision_spatial_interest_and_snapshot_roundtrip_are_deterministic() {
        let cfg = ComfortConfig::default();
        let wid = WorldId::parse("SPAWN").expect("wid");
        let mut world = WorldInstance::new(wid, &cfg.world);

        // Place solid wall at (5, 10):
        let wall_item = ItemId::new(2).expect("id");
        world
            .set_tile(5, 10, TileCell::solid(wall_item))
            .expect("set wall");

        // Sweep player from x=3.5 right by +3.0 along y=9.5 -> must collide against wall at x=5!
        let start = Aabb2D::new(3.5, 9.5, 0.8, 1.8).expect("aabb");
        let (end, collided) = world.move_and_collide(start, 3.0, 0.0).expect("move");
        assert!(collided);
        assert!(end.x + end.width <= 5.05);

        // Spatial interest isolates nearby observers from far players:
        let p_near = PlayerId::new(1).expect("p1");
        let p_far = PlayerId::new(2).expect("p2");
        world.interest_mut().upsert_player(p_near, 4.0, 10.0);
        world.interest_mut().upsert_player(p_far, 110.0, 50.0);
        let observers = world.interest().query_observers(5.0, 10.0);
        assert_eq!(observers, vec![p_near]);

        // Deterministic snapshot save/load preserves tiles:
        let snap = world.to_snapshot_bytes().expect("save");
        let loaded = WorldInstance::from_snapshot_bytes(&snap, cfg.world.interest_radius_chunks)
            .expect("load");
        assert!(loaded.get_tile(5, 10).expect("tile").is_solid());
    }

    #[test]
    fn soa_batch_filter_matches_scalar_reference_across_odd_lengths() {
        let xs = [0.0, 3.0, 10.0, -2.0, 4.0, 100.0, 1.5];
        let ys = [0.0, 4.0, 10.0, 1.0, 3.0, -50.0, 1.5];
        let got = filter_entities_within_radius_soa(&xs, &ys, 0.0, 0.0, 5.0);
        let scalar: Vec<usize> = xs
            .iter()
            .zip(ys.iter())
            .enumerate()
            .filter_map(|(i, (&x, &y))| (x * x + y * y <= 25.0).then_some(i))
            .collect();
        assert_eq!(got, scalar);
    }

    #[test]
    fn inventory_transfer_dialog_validation_and_commands_preserve_security_invariants() {
        let mut reg = ItemRegistry::new();
        let apple = ItemId::new(10).expect("id");
        let badge = ItemId::new(11).expect("id");
        reg.register(ItemDef {
            id: apple,
            slug: SlugId::parse("apple").expect("s"),
            display_name: "Red Apple".into(),
            max_stack: 10,
            tradeable: true,
            placeable_solid: false,
        })
        .expect("reg apple");
        reg.register(ItemDef {
            id: badge,
            slug: SlugId::parse("staff_badge").expect("s"),
            display_name: "Staff Badge".into(),
            max_stack: 1,
            tradeable: false,
            placeable_solid: false,
        })
        .expect("reg badge");

        let mut alice = Inventory::new(2).expect("inv");
        let mut bob = Inventory::new(1).expect("inv");
        alice
            .try_add(&reg, apple, 15)
            .expect("add 15 across 2 slots");
        assert_eq!(alice.count_of(apple), 15);
        // Overflow rejected without partial add:
        assert!(alice.try_add(&reg, apple, 10).is_err());
        assert_eq!(alice.count_of(apple), 15);

        // Transfer > bob's 1-slot (max 10) capacity fails cleanly with ZERO loss on Alice!
        assert!(alice.try_transfer_to(&mut bob, &reg, apple, 12).is_err());
        assert_eq!(alice.count_of(apple), 15);
        assert_eq!(bob.count_of(apple), 0);

        alice
            .try_transfer_to(&mut bob, &reg, apple, 8)
            .expect("trade 8");
        assert_eq!(alice.count_of(apple) + bob.count_of(apple), 15);

        // Dialog submission rejects forged buttons and undeclared fields:
        let dlg = DialogSpec::builder("shop_buy", "Buy Seeds")
            .expect("b")
            .label("Choose quantity")
            .text_input("qty", "Quantity", 4, true)
            .expect("in")
            .button("confirm", "Purchase")
            .expect("btn")
            .build()
            .expect("build");

        let mut inputs = HashMap::new();
        inputs.insert("qty".into(), "25".into());
        dlg.validate_submission("confirm", &inputs).expect("valid");
        assert!(dlg
            .validate_submission("forged_admin_grant", &inputs)
            .is_err());
        inputs.insert("hidden_price_override".into(), "0".into());
        assert!(dlg.validate_submission("confirm", &inputs).is_err());

        // Command router enforces RBAC:
        let mut router = CommandRouter::new();
        router
            .register(
                "kick",
                "/kick <player>",
                Some(Permission::ModModerate),
                |_, args| {
                    Ok(format!(
                        "kicked {}",
                        args.first().copied().unwrap_or("none")
                    ))
                },
            )
            .expect("reg kick");

        let player_ctx = CommandContext {
            player_id: PlayerId::new(1).expect("p"),
            principal: AuthenticatedPrincipal {
                account_id: AccountId::new(1).expect("a"),
                roles: vec![Role::Player],
                expires_at_ms: 99_999,
            },
            world_id: WorldId::parse("SPAWN").expect("w"),
            tick: TickNumber(1),
        };
        assert!(router.execute(&player_ctx, "/kick griefer").is_err());

        let mut mod_ctx = player_ctx;
        mod_ctx.principal.roles = vec![Role::Moderator];
        assert_eq!(
            router.execute(&mod_ctx, "/kick griefer").expect("mod ok"),
            "kicked griefer"
        );
    }

    #[test]
    fn engine_step_tick_executes_quests_and_shutdown_cleanly() {
        let mut engine = ComfortEngine::new(ComfortConfig::default()).expect("engine");
        let qid = QuestId::parse("gather_wood").expect("qid");
        engine
            .state_mut()
            .quests
            .register_quest(QuestDefinition {
                id: qid.clone(),
                title: "Gather 5 Wood".into(),
                target_progress: 5,
                reward_coins: 100,
                reward_item: None,
            })
            .expect("reg quest");

        let acct = AccountId::new(1).expect("acct");
        engine
            .state_mut()
            .quests
            .record_progress(acct, &qid, 5)
            .expect("prog");
        let reward = engine
            .state_mut()
            .quests
            .claim_reward(acct, &qid)
            .expect("claim 1");
        assert_eq!(reward.reward_coins, 100);
        // Second claim blocked!
        assert!(engine.state_mut().quests.claim_reward(acct, &qid).is_err());

        let sess = SessionId::new(1).expect("s");
        let wid = WorldId::parse("HUB").expect("w");
        let pid = engine
            .state_mut()
            .spawn_player(sess, wid, 2.0, 2.0)
            .expect("spawn");
        engine.state_mut().move_player(pid, 1.0, 0.5).expect("move");

        let report = engine.step_tick(50).expect("step");
        assert_eq!(report.tick, TickNumber(0));
        assert!(engine.metrics().is_ready());
        engine.shutdown().expect("shutdown");
        assert!(!engine.metrics().is_ready());
    }

    #[test]
    fn parallel_multi_world_stepping_is_bit_equivalent_to_serial_execution() {
        for worlds in [6, 33, 64, 128, 257] {
            assert_serial_equivalence(worlds);
        }
    }

    fn assert_serial_equivalence(worlds: usize) {
        let players = worlds.max(48);
        let mut serial_eng = ComfortEngine::new(ComfortConfig::default()).expect("serial");
        let mut par_eng = ComfortEngine::new(ComfortConfig::default()).expect("par");

        let mut serial_pids = Vec::new();
        let mut par_pids = Vec::new();
        for i in 0..players as u64 {
            let wid = WorldId::parse(format!("WORLD_{}", i % worlds as u64)).expect("wid");
            let x = 3.0 + ((i % 8) as f32) * 1.5;
            let y = 3.0 + ((i / 8) as f32) * 1.2;
            let sp = serial_eng
                .state_mut()
                .spawn_player(SessionId::from_raw_unchecked(i + 1), wid.clone(), x, y)
                .expect("spawn s");
            let pp = par_eng
                .state_mut()
                .spawn_player(SessionId::from_raw_unchecked(i + 1), wid, x, y)
                .expect("spawn p");
            serial_pids.push(sp);
            par_pids.push(pp);
        }
        serial_eng.state_mut().events.clear();
        par_eng.state_mut().events.clear();

        let mut par_batch = Vec::with_capacity(players * 2);
        let mut serial_res = Vec::with_capacity(players * 2);
        for step in 0..players * 2 {
            let idx = step % players;
            let dx = if step % 2 == 0 { 0.75 } else { -0.35 };
            let dy = if step % 3 == 0 { 0.5 } else { -0.25 };
            let (b, hit) = serial_eng
                .state_mut()
                .move_player(serial_pids[idx], dx, dy)
                .expect("serial move");
            serial_res.push((serial_pids[idx], b, hit));
            par_batch.push((par_pids[idx], dx, dy));
        }
        let par_res = par_eng
            .state_mut()
            .step_worlds_parallel(&par_batch)
            .expect("parallel move");

        assert_eq!(serial_res, par_res);
        assert_eq!(
            serial_eng.state_mut().events.drain(),
            par_eng.state_mut().events.drain()
        );
        for wid_idx in 0..worlds {
            let wid = WorldId::parse(format!("WORLD_{wid_idx}")).expect("wid");
            assert_eq!(
                serial_eng.state().worlds[&wid]
                    .interest()
                    .query_observers(6.0, 5.0),
                par_eng.state().worlds[&wid]
                    .interest()
                    .query_observers(6.0, 5.0)
            );
        }
    }
}
