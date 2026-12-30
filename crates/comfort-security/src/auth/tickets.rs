//! Process-local one-use credentials for encrypted gameplay connections.
use super::*;

#[derive(Clone)]
pub(super) struct Pending {
    digest: [u8; 32],
    audience: Box<str>,
    expires: u64,
}

/// Server-side connection binding. Keep this private to the authenticated connection.
/// A grant carries no admin roles. Recheck it before sensitive operations.
pub struct GameGrant {
    parent: [u8; 32],
    account: AccountId,
}

impl fmt::Debug for GameGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GameGrant").finish_non_exhaustive()
    }
}

impl GameGrant {
    /// Account established by the issuing vault.
    pub fn account_id(&self) -> AccountId {
        self.account
    }
}

fn denied() -> ComfortError {
    ComfortError::unauthorized("invalid or expired game ticket")
}

impl AuthGuardVault {
    /// Issues a single-use ticket for one trusted service ID over a secure channel.
    /// Reissuing replaces this session's prior ticket. Maximum lifetime is 30 seconds.
    ///
    /// ```
    /// use comfort_security::auth::{AuthGuardVault, Role};
    /// let vault = AuthGuardVault::new(64);
    /// let account = comfort_core::AccountId::new(1).unwrap();
    /// let login = vault.issue_session(account, vec![Role::Player], 60000, 0)?;
    /// let ticket = vault.issue_game_ticket(std::str::from_utf8(login.expose_bytes()).unwrap(), "world-1", 5000, 1)?;
    /// let grant = vault.consume_game_ticket(std::str::from_utf8(ticket.expose_bytes()).unwrap(), "world-1", 2)?;
    /// assert_eq!(grant.account_id(), account);
    /// # Ok::<(),comfort_core::ComfortError>(())
    /// ```
    pub fn issue_game_ticket(
        &self,
        session: &str,
        audience: &str,
        ttl_ms: u64,
        now_ms: u64,
    ) -> ComfortResult<SecretValue> {
        if !(1..=30000).contains(&ttl_ms)
            || !(1..=64).contains(&audience.len())
            || !audience
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
        {
            return Err(ComfortError::validation("invalid game ticket policy"));
        }
        let (nonce, tag) = parse_wire_token(session)?;
        let parent: [u8; 32] = Sha256::digest(nonce).into();
        let secret = Zeroizing::new(new_session_nonce()?);
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let stored = g
            .sessions
            .get_mut(&parent)
            .filter(|s| s.expires_at_ms > now_ms && bool::from(s.mac_tag.ct_eq(&tag)))
            .ok_or_else(denied)?;
        if !stored
            .roles
            .iter()
            .any(|r| r.grants(Permission::GameplayConnect))
        {
            return Err(ComfortError::forbidden("gameplay permission required"));
        }
        stored.ticket = Some(Pending {
            digest: Sha256::digest(secret.as_slice()).into(),
            audience: audience.into(),
            expires: now_ms.saturating_add(ttl_ms).min(stored.expires_at_ms),
        });
        push_audit(
            &mut g.audits,
            now_ms,
            "ticket.issue",
            "account".into(),
            "issued game ticket".into(),
        );
        drop(g);
        let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let mut wire = String::with_capacity(92);
        wire.push_str("cgt1.");
        b64.encode_string(parent, &mut wire);
        wire.push('.');
        b64.encode_string(secret.as_slice(), &mut wire);
        Ok(SecretValue::new(wire.into_bytes()))
    }

    /// Atomically redeems once at the configured audience. See [Self::issue_game_ticket].
    pub fn consume_game_ticket(
        &self,
        ticket: &str,
        audience: &str,
        now_ms: u64,
    ) -> ComfortResult<GameGrant> {
        if ticket.len() != 92 {
            return Err(denied());
        }
        let (locator, proof) = ticket
            .strip_prefix("cgt1.")
            .and_then(|s| s.split_once('.'))
            .ok_or_else(denied)?;
        if locator.len() != 43 || proof.len() != 43 {
            return Err(denied());
        }
        let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let mut parent = [0; 32];
        let mut secret = Zeroizing::new([0; 32]);
        b64.decode_slice(locator, &mut parent)
            .map_err(|_| denied())?;
        b64.decode_slice(proof, secret.as_mut_slice())
            .map_err(|_| denied())?;
        let digest: [u8; 32] = Sha256::digest(secret.as_slice()).into();
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let s = g.sessions.get_mut(&parent).ok_or_else(denied)?;
        let pending = s.ticket.as_ref().ok_or_else(denied)?;
        if pending.expires <= now_ms
            || pending.audience.as_ref() != audience
            || !bool::from(pending.digest.ct_eq(&digest))
        {
            return Err(denied());
        }
        let account = s.account_id;
        s.ticket = None;
        push_audit(
            &mut g.audits,
            now_ms,
            "ticket.consume",
            "account".into(),
            "consumed game ticket".into(),
        );
        Ok(GameGrant { parent, account })
    }

    /// Returns a fresh gameplay-only principal for engine binding and payment.
    /// Never cache across requests. Requires both connect and trade rights.
    pub fn game_principal(
        &self,
        grant: &GameGrant,
        now_ms: u64,
    ) -> ComfortResult<AuthenticatedPrincipal> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let session = g
            .sessions
            .get(&grant.parent)
            .filter(|s| {
                s.account_id == grant.account
                    && s.expires_at_ms > now_ms
                    && [Permission::GameplayConnect, Permission::GameplayTrade]
                        .into_iter()
                        .all(|p| s.roles.iter().any(|r| r.grants(p)))
            })
            .ok_or_else(denied)?;
        Ok(AuthenticatedPrincipal {
            account_id: session.account_id,
            roles: vec![Role::Player],
            expires_at_ms: session.expires_at_ms,
        })
    }

    /// Checks parent revocation, expiry and gameplay permission under the vault lock.
    pub fn verify_game_grant(
        &self,
        grant: &GameGrant,
        permission: Permission,
        now_ms: u64,
    ) -> ComfortResult<AccountId> {
        if !matches!(
            permission,
            Permission::GameplayConnect | Permission::GameplayTrade
        ) {
            return Err(ComfortError::forbidden("game grant is gameplay only"));
        }
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.sessions
            .get(&grant.parent)
            .filter(|s| {
                s.account_id == grant.account
                    && s.expires_at_ms > now_ms
                    && s.roles.iter().any(|r| r.grants(permission))
            })
            .map(|s| s.account_id)
            .ok_or_else(denied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn raw(v: &SecretValue) -> &str {
        std::str::from_utf8(v.expose_bytes()).unwrap()
    }
    #[test]
    fn scoped_atomic_and_revocable() {
        let v = AuthGuardVault::new(64);
        let a = AccountId::new(4).unwrap();
        let login = v
            .issue_session(a, vec![Role::Player, Role::SecurityAdmin], 60000, 0)
            .unwrap();
        let issue = || v.issue_game_ticket(raw(&login), "world", 100, 1).unwrap();
        let old = issue();
        let t = issue();
        assert!(v.consume_game_ticket(raw(&old), "world", 2).is_err());
        assert!(v.consume_game_ticket(raw(&t), "other", 2).is_err());
        assert!(v.authenticate(raw(&t), 2).is_err());
        let grant = std::thread::scope(|scope| {
            let redeem = || v.consume_game_ticket(raw(&t), "world", 2);
            let first = scope.spawn(redeem);
            let other = redeem();
            let first = first.join().unwrap();
            assert_ne!(first.is_ok(), other.is_ok());
            first.or(other).unwrap()
        });
        assert_eq!(
            v.verify_game_grant(&grant, Permission::GameplayTrade, 3)
                .unwrap(),
            a
        );
        assert!(v
            .verify_game_grant(&grant, Permission::AdminMetricsRead, 3)
            .is_err());
        assert_eq!(
            v.game_principal(&grant, 3).unwrap().roles,
            vec![Role::Player]
        );
        let pending = issue();
        assert_eq!(v.revoke_all_for_account(a, 4), 1);
        assert!(v.consume_game_ticket(raw(&pending), "world", 5).is_err());
        assert!(v
            .verify_game_grant(&grant, Permission::GameplayConnect, 5)
            .is_err());
    }
    #[test]
    fn expiry_roles_and_rotation() {
        let v = AuthGuardVault::new(64);
        let a = AccountId::new(3).unwrap();
        let login = |role| v.issue_session(a, vec![role], 1000, 0).unwrap();
        let issue = |l: &SecretValue, now| v.issue_game_ticket(raw(l), "game", 10, now);
        assert!(issue(&login(Role::SecurityAdmin), 0).is_err());
        let l = login(Role::Player);
        for (start, end) in [(0, 10), (999, 1000)] {
            let t = issue(&l, start).unwrap();
            assert!(v.consume_game_ticket(raw(&t), "game", end).is_err());
        }
        let l = login(Role::Player);
        let t = issue(&l, 1).unwrap();
        v.rotate_session(raw(&l), 1000, 2).unwrap();
        assert!(v.consume_game_ticket(raw(&t), "game", 3).is_err());
    }
}
