//! Synthetic Nemo issuer and Kelp consumer using only public facade imports.
use comfort::core::{AccountId, ComfortResult, SessionId, WorldId};
use comfort::engine::ComfortEngine;
use comfort::security::auth::{AuthGuardVault, Permission, Role, SecretValue};

fn token(value: &SecretValue) -> &str {
    std::str::from_utf8(value.expose_bytes()).unwrap()
}

#[test]
fn synthetic_issuer_to_world_revocation_and_shutdown() -> ComfortResult<()> {
    let vault = AuthGuardVault::new(8);
    let account = AccountId::new(7).unwrap();
    let login = vault.issue_session(account, vec![Role::Player], 60000, 0)?;
    let ticket = vault.issue_game_ticket(token(&login), "realm-a", 5000, 1)?;
    let grant = vault.consume_game_ticket(token(&ticket), "realm-a", 2)?;
    assert!(vault
        .consume_game_ticket(token(&ticket), "realm-a", 3)
        .is_err());
    assert!(vault
        .verify_game_grant(&grant, Permission::AdminMetricsRead, 4)
        .is_err());

    let mut engine = ComfortEngine::new(Default::default())?;
    engine.transport().with_table(|table| {
        table.set_inbound_byte_limit(4096)?;
        table.set_outbound_byte_limit(4096)
    })?;
    engine
        .state_mut()
        .integrity
        .register_rule(|ctx| u16::from(ctx.intent.sequence == 0))?;
    engine.start()?;
    let session = SessionId::new(1).unwrap();
    let player = engine
        .state_mut()
        .spawn_player(session, WorldId::parse("TEST")?, 4., 4.)?;
    let principal = vault.game_principal(&grant, 5)?;
    assert!(engine
        .state_mut()
        .bind_account(player, SessionId::new(2).unwrap(), &principal)
        .is_err());
    engine
        .state_mut()
        .bind_account(player, session, &principal)?;
    vault.revoke_all_for_account(account, 6);
    assert!(vault.game_principal(&grant, 7).is_err());
    engine.state_mut().despawn_player(player);
    engine.shutdown()?;
    assert!(!engine.metrics().is_ready());
    Ok(())
}
