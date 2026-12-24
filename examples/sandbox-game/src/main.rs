#![forbid(unsafe_code)]
//! Independent 2D Sandbox Multiplayer Game built exclusively using the public `comfort` SDK (C5).
//!
//! Demonstrates:
//! - Item catalog, chunked world generation, AABB tile collision, and spatial interest queries
//! - Quest completion + capability-sandboxed `ComfortScriptVm` bonus script
//! - Declarative `DialogSpec` shop validation + atomic SQLite double-entry economy trade
//! - RBAC slash commands

use std::collections::HashMap;

use comfort::adapters::lua::{ComfortScriptVm, ScriptCapability, ScriptSandboxConfig};
use comfort::adapters::sqlite::SqliteStorage;
use comfort::prelude::*;

#[tokio::main]
async fn main() -> ComfortResult<()> {
    let cfg = ComfortConfig {
        server_name: "sky-meadow-sandbox".into(),
        ..ComfortConfig::default()
    };

    let mut engine = ComfortEngine::new(cfg)?;
    let db = SqliteStorage::open_in_memory(64)?;

    // 1. Register generic sandbox items:
    let bedrock_id = ItemId::new(1).expect("id");
    let soil_id = ItemId::new(2).expect("id");
    let berry_id = ItemId::new(3).expect("id");

    for (id, slug, name, max_stack, tradeable, solid) in [
        (bedrock_id, "bedrock", "Bedrock", 99, false, true),
        (soil_id, "soil_block", "Soil Block", 200, true, true),
        (berry_id, "sun_berry", "Sun Berry", 100, true, false),
    ] {
        engine.state_mut().items.register(ItemDef {
            id,
            slug: SlugId::parse(slug)?,
            display_name: name.into(),
            max_stack,
            tradeable,
            placeable_solid: solid,
        })?;
    }

    // 2. Register a harvest quest:
    let quest_id = QuestId::parse("berry_gatherer")?;
    engine.state_mut().quests.register_quest(QuestDefinition {
        id: quest_id.clone(),
        title: "Harvest 3 Sun Berries".into(),
        target_progress: 3,
        reward_coins: 150,
        reward_item: Some((soil_id, 10)),
    })?;

    // 3. Register typed slash commands:
    engine.state_mut().commands.register(
        "whereami",
        "Displays current world",
        Some(Permission::GameplayConnect),
        |ctx, _| {
            Ok(format!(
                "player={} world={} tick={}",
                ctx.player_id, ctx.world_id, ctx.tick
            ))
        },
    )?;

    // 4. Spawn two players into world MEADOW_01 and move them with swept AABB collision:
    let meadow = WorldId::parse("MEADOW_01")?;
    let p1_acct = AccountId::new(101).expect("acct1");
    let p2_acct = AccountId::new(102).expect("acct2");
    let p1 = engine.state_mut().spawn_player(
        SessionId::new(1).expect("s1"),
        meadow.clone(),
        4.0,
        5.0,
    )?;
    let p2 = engine.state_mut().spawn_player(
        SessionId::new(2).expect("s2"),
        meadow.clone(),
        6.0,
        5.0,
    )?;

    let (pos_after, collided) = engine.state_mut().move_player(p1, 1.5, 0.0)?;
    assert!(!collided);

    let nearby = engine
        .state()
        .worlds
        .get(&meadow)
        .expect("world")
        .interest()
        .query_observers(pos_after.x, pos_after.y);
    assert_eq!(nearby, vec![p1, p2]);

    // 5. Complete quest and run sandboxed bonus script:
    engine
        .state_mut()
        .quests
        .record_progress(p1_acct, &quest_id, 3)?;
    let reward = engine.state_mut().quests.claim_reward(p1_acct, &quest_id)?;

    let mut script_cfg = ScriptSandboxConfig::default();
    script_cfg.capabilities.insert(ScriptCapability::EmitEvents);
    let vm = ComfortScriptVm::new(script_cfg);
    let mut vars = HashMap::new();
    vars.insert("base_coins".into(), reward.reward_coins as i64);
    vars.insert("streak".into(), 2);
    let script_out = vm.execute(
        "
        set total base_coins
        repeat streak {
            add total 25
        }
        emit quest_bonus_applied sun_berry_festival
        ",
        &vars,
    )?;
    let final_coins = u64::try_from(*script_out.vars.get("total").unwrap_or(&150)).unwrap_or(150);

    db.credit(
        StorageActor::System,
        p1_acct,
        final_coins,
        IdempotencyKey::parse("quest:berry_gatherer:acct101")?,
        "quest_completion",
    )
    .await?;

    // Give Player 2 Sun Berries and execute a validated dialog market purchase:
    {
        let st = engine.state_mut();
        let items_clone = st.items.clone();
        st.players
            .get_mut(&p2)
            .expect("p2")
            .inventory
            .try_add(&items_clone, berry_id, 10)?;
    }

    let shop_dialog = DialogSpec::builder("player_stall", "Sun Berry Stall")?
        .label("Buy fresh Sun Berries for 50 coins")
        .text_input("qty", "Bundle Qty", 2, true)?
        .button("buy_bundle", "Buy Now")?
        .build()?;

    let mut form_input = HashMap::new();
    form_input.insert("qty".into(), "5".into());
    shop_dialog.validate_submission("buy_bundle", &form_input)?;

    // Atomic currency transfer + atomic item transfer:
    db.transfer(
        StorageActor::Player {
            account_id: p1_acct,
        },
        p1_acct,
        p2_acct,
        50,
        IdempotencyKey::parse("stall:tx:101_to_102:1")?,
        "berry_purchase",
    )
    .await?;

    {
        let st = engine.state_mut();
        let items_clone = st.items.clone();
        let mut p2_inv = st.players.get(&p2).expect("p2").inventory.clone();
        let mut p1_inv = st.players.get(&p1).expect("p1").inventory.clone();
        p2_inv.try_transfer_to(&mut p1_inv, &items_clone, berry_id, 5)?;
        st.players.get_mut(&p2).expect("p2").inventory = p2_inv;
        st.players.get_mut(&p1).expect("p1").inventory = p1_inv;
    }

    let tick_report = engine.step_tick(100)?;
    println!(
        "Sandbox game verified at {}: P1 coins={}, P2 coins={}, P1 berries={}",
        tick_report.tick,
        db.balance(p1_acct).await?,
        db.balance(p2_acct).await?,
        engine.state().players[&p1].inventory.count_of(berry_id)
    );
    engine.shutdown()
}
