//! In-process identity handoff. Real service boundaries must use authenticated TLS.
//! Run with cargo run --locked -p comfort-engine --example fortress.
use comfort_core::{AccountId, ComfortResult, IdempotencyKey, SessionId, WorldId};
use comfort_engine::{integrity::Intent, ComfortEngine};
use comfort_security::auth::{AuthGuardVault, Permission, Role, SecretValue};
use comfort_storage::{EconomyLedger, StorageActor, WalStorage};

fn credential(value: &SecretValue) -> &str {
    std::str::from_utf8(value.expose_bytes()).expect("vault emits ASCII")
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ComfortResult<()> {
    let vault = AuthGuardVault::new(64);
    let ledger = WalStorage::in_memory();
    let mut server = ComfortEngine::new(Default::default())?;
    // Fixtures stand in for an authenticated account and server-selected target.
    let user = AccountId::new(1).unwrap();
    let target = AccountId::new(2).unwrap();
    let login = vault.issue_session(user, vec![Role::Player], 60000, 0)?;
    let ticket = vault.issue_game_ticket(credential(&login), "realm-a", 5000, 1)?;
    let grant = vault.consume_game_ticket(credential(&ticket), "realm-a", 2)?;
    let session = SessionId::new(1).unwrap();
    let principal = vault.game_principal(&grant, 3)?;
    let player = server
        .state_mut()
        .spawn_player(session, WorldId::parse("REALM")?, 4., 4.)?;
    server
        .state_mut()
        .bind_account(player, session, &principal)?;
    ledger
        .credit(
            StorageActor::System,
            user,
            10,
            IdempotencyKey::parse("seed-1")?,
            "fixture",
        )
        .await?;

    // The trusted service supplies action ID, cost, target, price, clock and operation key.
    let account = vault.verify_game_grant(&grant, Permission::GameplayTrade, 4)?;
    server.shield().check_action(account, 2, 1, 4)?;
    let intent = Intent {
        session,
        player,
        sequence: 1,
    };
    let key = IdempotencyKey::parse("order-1")?;
    let payment = server.state_mut().prepare_payment(
        intent,
        &vault.game_principal(&grant, 4)?,
        4,
        target,
        3,
        key,
    )?;
    let receipt = payment.execute(&ledger).await?;
    assert_eq!(receipt.from_balance_after, Some(7));
    assert_eq!(ledger.balance(target).await?, 3);
    vault.revoke_all_for_account(user, 5);
    assert!(vault.game_principal(&grant, 6).is_err());
    server.state_mut().despawn_player(player);
    Ok(())
}
