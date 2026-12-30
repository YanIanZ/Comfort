//! S5 Comfort Auth/Guard/Vault: Argon2id password hashing, CSPRNG + HMAC-SHA256 session tokens
//! with rotation/revocation, deny-by-default RBAC separating gameplay & admin privileges,
//! secret-redacting [`SecretValue`] loader, and PII-redacting security audit log.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use zeroize::{Zeroize, Zeroizing};

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher as _, PasswordVerifier as _, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use comfort_core::{AccountId, ComfortError, ComfortResult};
use hmac::{Hmac, KeyInit, Mac};
use rand::RngCore;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

mod tickets;
pub use tickets::GameGrant;

type HmacSha256 = Hmac<Sha256>;

/// Wrapper for secret material whose `Debug` and `Display` implementations never leak plaintext.
#[derive(Clone)]
pub struct SecretValue(Vec<u8>);

impl SecretValue {
    /// Wraps raw secret bytes.
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self(bytes.into())
    }

    /// Loads a secret from `ENV_VAR` or a mounted secret file pointed to by `{ENV_VAR}_FILE`.
    pub fn from_env_or_file(env_var: &str) -> ComfortResult<Self> {
        let file_var = format!("{env_var}_FILE");
        if let Ok(path_str) = std::env::var(&file_var) {
            return Self::from_file(Path::new(path_str.trim()));
        }
        if let Ok(val) = std::env::var(env_var) {
            let val = Zeroizing::new(val);
            let trimmed = val.trim_end_matches(&['\r', '\n'][..]);
            if trimmed.is_empty() {
                return Err(ComfortError::config(format!(
                    "secret environment variable {env_var} is empty"
                )));
            }
            return Ok(Self(trimmed.as_bytes().to_vec()));
        }
        Err(ComfortError::config(format!(
            "missing required secret: set {env_var} or {file_var}"
        )))
    }

    /// Loads secret bytes from a mounted credential file, stripping trailing newline characters.
    pub fn from_file(path: &Path) -> ComfortResult<Self> {
        const MAX_BYTES: usize = 65536;
        let mut raw = Self(Vec::new());
        std::fs::File::open(path)
            .and_then(|file| file.take(MAX_BYTES as u64 + 1).read_to_end(&mut raw.0))
            .map_err(|_| ComfortError::config("failed reading mounted secret file"))?;
        if raw.0.len() > MAX_BYTES {
            return Err(ComfortError::config("mounted secret exceeds 64 KiB"));
        }
        let mut end = raw.0.len();
        while end > 0 && matches!(raw.0[end - 1], b'\n' | b'\r') {
            end -= 1;
        }
        if end == 0 {
            return Err(ComfortError::config("mounted secret file is empty"));
        }
        raw.0.truncate(end);
        Ok(raw)
    }

    /// Exposes the underlying secret bytes to cryptographic primitives.
    pub fn expose_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for SecretValue {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue([REDACTED])")
    }
}

impl fmt::Display for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

const MAX_ARGON2_M_COST_KIB: u32 = 131_072;
const MAX_ARGON2_T_COST: u32 = 16;
const MAX_ARGON2_P_COST: u32 = 8;
const MAX_PASSWORD_BYTES: usize = 256;
const MAX_PHC_HASH_BYTES: usize = 512;

struct PasswordOpGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for PasswordOpGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Audited Argon2id password hashing helper with bounded cost parameters and concurrency admission.
#[derive(Debug, Clone)]
pub struct PasswordVault {
    m_cost_kib: u32,
    t_cost: u32,
    p_cost: u32,
    max_concurrent_ops: usize,
    in_flight: Arc<AtomicUsize>,
}

impl Default for PasswordVault {
    fn default() -> Self {
        // OWASP recommended interactive baseline: 19 MiB RAM, 2 iterations, 1 lane, bounded to 8 concurrent ops.
        Self {
            m_cost_kib: 19_456,
            t_cost: 2,
            p_cost: 1,
            max_concurrent_ops: 8,
            in_flight: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl PasswordVault {
    /// Creates an Argon2id hasher with explicit cost parameters (`4096..=131_072` KiB).
    pub fn new(m_cost_kib: u32, t_cost: u32, p_cost: u32) -> ComfortResult<Self> {
        Self::with_concurrency_limit(m_cost_kib, t_cost, p_cost, 8)
    }

    /// Creates an Argon2id hasher with explicit cost parameters and hard concurrency budget.
    pub fn with_concurrency_limit(
        m_cost_kib: u32,
        t_cost: u32,
        p_cost: u32,
        max_concurrent_ops: usize,
    ) -> ComfortResult<Self> {
        if !(4096..=MAX_ARGON2_M_COST_KIB).contains(&m_cost_kib)
            || !(1..=MAX_ARGON2_T_COST).contains(&t_cost)
            || !(1..=MAX_ARGON2_P_COST).contains(&p_cost)
        {
            return Err(ComfortError::config(
                "Argon2id cost parameters outside safe bounds (m: 4096..=131072 KiB, t: 1..=16, p: 1..=8)",
            ));
        }
        if max_concurrent_ops == 0 || max_concurrent_ops > 256 {
            return Err(ComfortError::config(
                "PasswordVault max_concurrent_ops must be 1..=256",
            ));
        }
        Ok(Self {
            m_cost_kib,
            t_cost,
            p_cost,
            max_concurrent_ops,
            in_flight: Arc::new(AtomicUsize::new(0)),
        })
    }

    fn acquire_op_guard(&self) -> ComfortResult<PasswordOpGuard> {
        loop {
            let cur = self.in_flight.load(Ordering::Acquire);
            if cur >= self.max_concurrent_ops {
                return Err(ComfortError::overloaded(
                    "password hashing concurrency budget exhausted",
                ));
            }
            if self
                .in_flight
                .compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return Ok(PasswordOpGuard {
                    counter: Arc::clone(&self.in_flight),
                });
            }
        }
    }

    fn instance(&self) -> ComfortResult<Argon2<'static>> {
        let params = Params::new(self.m_cost_kib, self.t_cost, self.p_cost, None)
            .map_err(|e| ComfortError::internal(format!("Argon2 params error: {e}")))?;
        Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
    }

    /// Hashes a plaintext password using Argon2id and a fresh 128-bit OS CSPRNG salt.
    pub fn hash_password(&self, password: &SecretValue) -> ComfortResult<String> {
        let pw = password.expose_bytes();
        if pw.len() < 8 || pw.len() > MAX_PASSWORD_BYTES {
            return Err(ComfortError::validation(
                "password length must be between 8 and 256 bytes",
            ));
        }
        let _guard = self.acquire_op_guard()?;
        let salt = SaltString::generate(&mut OsRng);
        let argon = self.instance()?;
        argon
            .hash_password(pw, &salt)
            .map(|h| h.to_string())
            .map_err(|_| ComfortError::internal("Argon2id password hashing failed"))
    }

    /// Verifies a plaintext password against a stored PHC Argon2id hash string after enforcing
    /// password length, PHC algorithm/cost bounds, and concurrent Argon2id admission limits.
    pub fn verify_password(&self, password: &SecretValue, phc_hash: &str) -> ComfortResult<()> {
        let pw = password.expose_bytes();
        if pw.is_empty() || pw.len() > MAX_PASSWORD_BYTES {
            return Err(ComfortError::unauthorized("invalid credentials"));
        }
        if phc_hash.len() > MAX_PHC_HASH_BYTES {
            return Err(ComfortError::unauthorized("invalid stored password hash"));
        }
        let parsed = PasswordHash::new(phc_hash)
            .map_err(|_| ComfortError::unauthorized("invalid stored password hash"))?;
        if parsed.algorithm.as_str() != "argon2id" {
            return Err(ComfortError::unauthorized(
                "unsupported password hash algorithm",
            ));
        }
        let params = Params::try_from(&parsed)
            .map_err(|_| ComfortError::unauthorized("invalid Argon2id PHC parameters"))?;
        if !(4096..=MAX_ARGON2_M_COST_KIB).contains(&params.m_cost())
            || !(1..=MAX_ARGON2_T_COST).contains(&params.t_cost())
            || !(1..=MAX_ARGON2_P_COST).contains(&params.p_cost())
        {
            return Err(ComfortError::unauthorized(
                "stored Argon2id parameters exceed deployment safety bounds",
            ));
        }
        let _guard = self.acquire_op_guard()?;
        let argon = self.instance()?;
        argon
            .verify_password(pw, &parsed)
            .map_err(|_| ComfortError::unauthorized("invalid credentials"))
    }
}

/// Fine-grained permissions separating gameplay operations from management/admin APIs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Permission {
    /// Connect to gameplay transports and enter worlds.
    GameplayConnect,
    /// Execute player-to-player or shop economy trades.
    GameplayTrade,
    /// Kick or mute disruptive players.
    ModModerate,
    /// Read `/metrics` and `/health/detailed` on the admin plane.
    AdminMetricsRead,
    /// Trigger atomic TLS certificate reload.
    AdminCertReload,
    /// Generate firewall plans or adjust temporary blocklists.
    AdminFirewallManage,
    /// Override Shield hysteresis mode during incidents.
    AdminShieldOverride,
}

/// Built-in RBAC roles with deny-by-default privilege separation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// Standard authenticated player (zero admin plane permissions).
    Player,
    /// Community moderator (gameplay + moderation only, zero infrastructure admin access).
    Moderator,
    /// Read-only SRE / observability operator (metrics read only).
    MetricsReader,
    /// Full security/infrastructure administrator (admin plane only unless also granted `Player`).
    SecurityAdmin,
}

impl Role {
    /// Checks whether this role grants `perm` (deny-by-default).
    pub const fn grants(self, perm: Permission) -> bool {
        match self {
            Self::Player => matches!(
                perm,
                Permission::GameplayConnect | Permission::GameplayTrade
            ),
            Self::Moderator => matches!(
                perm,
                Permission::GameplayConnect | Permission::GameplayTrade | Permission::ModModerate
            ),
            Self::MetricsReader => matches!(perm, Permission::AdminMetricsRead),
            Self::SecurityAdmin => matches!(
                perm,
                Permission::AdminMetricsRead
                    | Permission::AdminCertReload
                    | Permission::AdminFirewallManage
                    | Permission::AdminShieldOverride
            ),
        }
    }
}

/// Verified principal returned after session token validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthenticatedPrincipal {
    /// Account identifier.
    pub account_id: AccountId,
    /// Assigned roles.
    pub roles: Vec<Role>,
    /// Token expiration UNIX timestamp (ms).
    pub expires_at_ms: u64,
}

impl AuthenticatedPrincipal {
    /// Enforces `perm`, returning `Err(ComfortError::forbidden)` if no assigned role grants it.
    pub fn require(&self, perm: Permission) -> ComfortResult<()> {
        if self.roles.iter().any(|r| r.grants(perm)) {
            Ok(())
        } else {
            Err(ComfortError::forbidden(format!(
                "missing required permission {perm:?}"
            )))
        }
    }
}

#[derive(Clone)]
struct StoredToken {
    ticket: Option<tickets::Pending>,
    mac_tag: [u8; 32],
    account_id: AccountId,
    roles: Vec<Role>,
    expires_at_ms: u64,
}

/// Redacted security audit entry (never stores raw tokens, passwords, or full personal identifiers).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecurityAuditRecord {
    /// Timestamp (ms).
    pub timestamp_ms: u64,
    /// Event category (`auth.issue`, `auth.rotate`, `auth.revoke`, `auth.denied`, `rbac.denied`).
    pub event: &'static str,
    /// Coarse subject class (`account` or `anon`).
    pub subject: String,
    /// Redacted summary detail.
    pub detail: String,
}

struct VaultInner {
    signing_key: Zeroizing<[u8; 32]>,
    earliest_expiry: u64,
    max_sessions: usize,
    sessions: HashMap<[u8; 32], StoredToken>,
    audits: VecDeque<SecurityAuditRecord>,
}

/// Session token issuer, rotator, revoker, and deny-by-default RBAC authorizer.
pub struct AuthGuardVault {
    inner: Mutex<VaultInner>,
}

impl fmt::Debug for AuthGuardVault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthGuardVault").finish_non_exhaustive()
    }
}

impl AuthGuardVault {
    /// Creates a new session & RBAC vault with a CSPRNG 256-bit HMAC key and bounded session table.
    pub fn new(max_sessions: usize) -> Self {
        let mut key = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut key);
        Self::with_signing_key(key, max_sessions)
    }

    /// Creates a vault with an explicit signing secret.
    pub fn with_signing_key(signing_key: [u8; 32], max_sessions: usize) -> Self {
        Self {
            inner: Mutex::new(VaultInner {
                signing_key: Zeroizing::new(signing_key),
                earliest_expiry: u64::MAX,
                max_sessions: max_sessions.max(64),
                sessions: HashMap::new(),
                audits: VecDeque::with_capacity(1024),
            }),
        }
    }

    /// Issues a high-entropy CSPRNG + HMAC-SHA256 bearer token (`cf1.<nonce_b64url>.<tag_b64url>`).
    pub fn issue_session(
        &self,
        account_id: AccountId,
        roles: Vec<Role>,
        ttl_ms: u64,
        now_ms: u64,
    ) -> ComfortResult<SecretValue> {
        if roles.is_empty() {
            return Err(ComfortError::validation("at least one role is required"));
        }
        let mut unique = Vec::with_capacity(4);
        for role in roles {
            if !unique.contains(&role) {
                unique.push(role);
            }
        }
        let roles = unique;
        let nonce = new_session_nonce()?;
        let mut inner = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        // At capacity, repeated requests before the first possible expiry
        // must take constant time. Revocation may leave an earlier safe bound.
        if inner.sessions.len() >= inner.max_sessions && now_ms >= inner.earliest_expiry {
            let mut earliest = u64::MAX;
            inner.sessions.retain(|_, session| {
                if session.expires_at_ms <= now_ms {
                    return false;
                }
                earliest = earliest.min(session.expires_at_ms);
                true
            });
            inner.earliest_expiry = earliest;
        }
        if inner.sessions.len() >= inner.max_sessions {
            return Err(ComfortError::overloaded("session vault capacity reached"));
        }
        let id = inner.unused_session_id(nonce)?;
        let token = inner.insert_session(id, nonce, account_id, roles, ttl_ms, now_ms);
        push_audit(
            &mut inner.audits,
            now_ms,
            "auth.issue",
            "account".into(),
            "issued session token".into(),
        );
        Ok(token)
    }

    /// Validates the session token, using a constant-time comparison for its authentication tag.
    pub fn authenticate(
        &self,
        raw_token: &str,
        now_ms: u64,
    ) -> ComfortResult<AuthenticatedPrincipal> {
        let (raw_nonce, wire_tag) = parse_wire_token(raw_token)?;
        let id_hash: [u8; 32] = Sha256::digest(raw_nonce).into();

        let mut g = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let Some(stored) = g.sessions.get(&id_hash) else {
            push_audit(
                &mut g.audits,
                now_ms,
                "auth.denied",
                "anon".into(),
                "unknown or revoked token".into(),
            );
            return Err(ComfortError::unauthorized(
                "invalid or revoked session token",
            ));
        };
        if stored.mac_tag.ct_eq(&wire_tag).unwrap_u8() != 1 {
            push_audit(
                &mut g.audits,
                now_ms,
                "auth.denied",
                "account".into(),
                "token MAC mismatch".into(),
            );
            return Err(ComfortError::unauthorized("invalid token signature"));
        }
        if now_ms >= stored.expires_at_ms {
            g.sessions.remove(&id_hash);
            push_audit(
                &mut g.audits,
                now_ms,
                "auth.denied",
                "account".into(),
                "expired session token".into(),
            );
            return Err(ComfortError::unauthorized("expired session token"));
        }
        Ok(AuthenticatedPrincipal {
            account_id: stored.account_id,
            roles: stored.roles.clone(),
            expires_at_ms: stored.expires_at_ms,
        })
    }

    /// Authenticates `raw_token` AND enforces `required_permission` (logging RBAC denials).
    pub fn authorize(
        &self,
        raw_token: &str,
        required_permission: Permission,
        now_ms: u64,
    ) -> ComfortResult<AuthenticatedPrincipal> {
        let principal = self.authenticate(raw_token, now_ms)?;
        if let Err(err) = principal.require(required_permission) {
            let mut g = match self.inner.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            push_audit(
                &mut g.audits,
                now_ms,
                "rbac.denied",
                "account".into(),
                format!("missing permission {required_permission:?}"),
            );
            return Err(err);
        }
        Ok(principal)
    }

    /// Atomically rotates an active session token (revoking the old token immediately).
    pub fn rotate_session(
        &self,
        current_token: &str,
        ttl_ms: u64,
        now_ms: u64,
    ) -> ComfortResult<SecretValue> {
        let (current_nonce, current_tag) = parse_wire_token(current_token)?;
        let current_id: [u8; 32] = Sha256::digest(current_nonce).into();
        let nonce = new_session_nonce()?;
        let mut inner = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        let stored = inner.sessions.get(&current_id).filter(|stored| {
            stored.expires_at_ms > now_ms && stored.mac_tag.ct_eq(&current_tag).unwrap_u8() == 1
        });
        let Some(stored) = stored.cloned() else {
            return Err(ComfortError::unauthorized(
                "invalid or expired session token",
            ));
        };

        let id = inner.unused_session_id(nonce)?;
        inner.sessions.remove(&current_id);
        let fresh =
            inner.insert_session(id, nonce, stored.account_id, stored.roles, ttl_ms, now_ms);
        push_audit(
            &mut inner.audits,
            now_ms,
            "auth.rotate",
            "account".into(),
            "rotated session token".into(),
        );
        Ok(fresh)
    }

    /// Revokes a single bearer token immediately if its authentication tag matches.
    pub fn revoke_token(&self, raw_token: &str, now_ms: u64) -> ComfortResult<bool> {
        let (raw_nonce, wire_tag) = parse_wire_token(raw_token)?;
        let id_hash: [u8; 32] = Sha256::digest(raw_nonce).into();
        let mut inner = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        let Some(stored) = inner.sessions.get(&id_hash) else {
            return Ok(false);
        };
        if stored.mac_tag.ct_eq(&wire_tag).unwrap_u8() != 1 {
            return Ok(false);
        }
        inner.sessions.remove(&id_hash);
        push_audit(
            &mut inner.audits,
            now_ms,
            "auth.revoke",
            "account".into(),
            "revoked session token".into(),
        );
        Ok(true)
    }

    /// Revokes all active sessions belonging to `account_id` (emergency credential compromise response).
    pub fn revoke_all_for_account(&self, account_id: AccountId, now_ms: u64) -> usize {
        let mut g = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let before = g.sessions.len();
        g.sessions
            .retain(|_, session| session.account_id != account_id);
        let count = before - g.sessions.len();
        if count == 0 {
            return 0;
        }
        push_audit(
            &mut g.audits,
            now_ms,
            "auth.revoke_account",
            "account".into(),
            format!("revoked {count} sessions"),
        );
        count
    }

    /// Returns recent redacted security audit records.
    pub fn recent_audits(&self, limit: usize) -> Vec<SecurityAuditRecord> {
        let g = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        g.audits
            .iter()
            .rev()
            .take(limit.min(500))
            .cloned()
            .collect()
    }
}

impl VaultInner {
    fn unused_session_id(&self, nonce: [u8; 32]) -> ComfortResult<[u8; 32]> {
        let id = Sha256::digest(nonce).into();
        if self.sessions.contains_key(&id) {
            return Err(ComfortError::overloaded("session identifier collision"));
        }
        Ok(id)
    }

    fn insert_session(
        &mut self,
        id: [u8; 32],
        nonce: [u8; 32],
        account_id: AccountId,
        roles: Vec<Role>,
        ttl_ms: u64,
        now_ms: u64,
    ) -> SecretValue {
        let expires_at_ms = now_ms.saturating_add(ttl_ms.clamp(1_000, 86_400_000 * 7));
        self.earliest_expiry = self.earliest_expiry.min(expires_at_ms);
        let tag = compute_token_mac(&self.signing_key, &nonce, account_id, expires_at_ms);
        self.sessions.insert(
            id,
            StoredToken {
                ticket: None,
                mac_tag: tag,
                account_id,
                roles,
                expires_at_ms,
            },
        );

        let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let wire = format!("cf1.{}.{}", b64.encode(nonce), b64.encode(tag));
        SecretValue::new(wire.into_bytes())
    }
}

fn new_session_nonce() -> ComfortResult<[u8; 32]> {
    let mut nonce = [0; 32];
    rand::rngs::OsRng
        .try_fill_bytes(&mut nonce)
        .map_err(|_| ComfortError::unauthorized("session entropy unavailable"))?;
    Ok(nonce)
}

fn push_audit(
    q: &mut VecDeque<SecurityAuditRecord>,
    timestamp_ms: u64,
    event: &'static str,
    subject: String,
    detail: String,
) {
    if q.len() >= 2048 {
        q.pop_front();
    }
    q.push_back(SecurityAuditRecord {
        timestamp_ms,
        event,
        subject,
        detail,
    });
}

fn compute_token_mac(
    key: &[u8; 32],
    nonce: &[u8; 32],
    account_id: AccountId,
    expires_at_ms: u64,
) -> [u8; 32] {
    let mut mac = HmacSha256::new_from_slice(key).expect("32-byte key valid");
    mac.update(nonce);
    mac.update(&account_id.get().to_be_bytes());
    mac.update(&expires_at_ms.to_be_bytes());
    mac.finalize().into_bytes().into()
}

fn parse_wire_token(raw: &str) -> ComfortResult<([u8; 32], [u8; 32])> {
    if raw.len() > 128 {
        return Err(ComfortError::unauthorized("invalid token length"));
    }
    let mut parts = raw.trim().split('.');
    let prefix = parts
        .next()
        .ok_or_else(|| ComfortError::unauthorized("malformed token"))?;
    let nonce_b64 = parts
        .next()
        .ok_or_else(|| ComfortError::unauthorized("malformed token"))?;
    let tag_b64 = parts
        .next()
        .ok_or_else(|| ComfortError::unauthorized("malformed token"))?;
    if prefix != "cf1" || parts.next().is_some() {
        return Err(ComfortError::unauthorized("unsupported token prefix"));
    }
    if nonce_b64.len() != 43 || tag_b64.len() != 43 {
        return Err(ComfortError::unauthorized("invalid token length"));
    }
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let mut n = [0u8; 32];
    let mut t = [0u8; 32];
    b64.decode_slice(nonce_b64, &mut n)
        .map_err(|_| ComfortError::unauthorized("invalid token encoding"))?;
    b64.decode_slice(tag_b64, &mut t)
        .map_err(|_| ComfortError::unauthorized("invalid token encoding"))?;
    Ok((n, t))
}
