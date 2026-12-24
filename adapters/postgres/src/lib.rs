#![forbid(unsafe_code)]
//! # `comfort-adapter-postgres`
//!
//! Optional async PostgreSQL adapter implementing [`KeyValueStore`] and [`EconomyLedger`]
//! with bounded query concurrency, statement deadlines, parameterized queries, and deterministic
//! account lock ordering (`ordered_lock_pair`) to eliminate AB/BA row-lock deadlocks.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use comfort_core::{AccountId, ComfortError, ComfortResult, IdempotencyKey, VersionToken};
use comfort_storage::{
    BoxFuture, EconomyLedger, KeyValueStore, LedgerReceipt, StorageActor, StorageAuditEntry,
};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, Semaphore};
use tokio_postgres::{Client, NoTls};

/// Idempotent PostgreSQL DDL schema for Comfort Framework.
pub const POSTGRES_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS comfort_kv (
    namespace VARCHAR(64) NOT NULL,
    k VARCHAR(256) NOT NULL,
    v BYTEA NOT NULL,
    version BIGINT NOT NULL,
    PRIMARY KEY (namespace, k)
);

CREATE TABLE IF NOT EXISTS comfort_balances (
    account_id BIGINT PRIMARY KEY,
    balance BIGINT NOT NULL CHECK (balance >= 0)
);

CREATE TABLE IF NOT EXISTS comfort_receipts (
    idempotency_key VARCHAR(128) PRIMARY KEY,
    tx_seq BIGSERIAL NOT NULL,
    receipt_json JSONB NOT NULL
);

CREATE TABLE IF NOT EXISTS comfort_audits (
    id BIGSERIAL PRIMARY KEY,
    entry_json JSONB NOT NULL
);
"#;

/// Deterministically orders two account IDs before acquiring PostgreSQL `SELECT ... FOR UPDATE`
/// row locks, preventing AB/BA deadlocks under concurrent bidirectional transfers.
pub const fn ordered_lock_pair(a: AccountId, b: AccountId) -> (AccountId, AccountId) {
    if a.get() <= b.get() {
        (a, b)
    } else {
        (b, a)
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn short_hash(s: &str) -> String {
    let digest = Sha256::digest(s.as_bytes());
    let mut out = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Configuration for [`PostgresStorage`].
#[derive(Clone, Debug)]
pub struct PostgresConfig {
    /// Connection string (loaded from environment/secret file, never logged).
    pub connection_url: String,
    /// Maximum concurrent queries/transactions in flight.
    pub max_concurrency: usize,
    /// Per-operation timeout in milliseconds.
    pub query_timeout_ms: u64,
}

impl PostgresConfig {
    /// Validates PostgreSQL adapter settings without logging connection credentials.
    pub fn validate(&self) -> ComfortResult<()> {
        if self.connection_url.trim().is_empty() {
            return Err(ComfortError::config(
                "postgres connection_url must not be empty",
            ));
        }
        if self.max_concurrency == 0 || self.max_concurrency > 512 {
            return Err(ComfortError::config(
                "postgres max_concurrency must be 1..=512",
            ));
        }
        if self.query_timeout_ms < 50 || self.query_timeout_ms > 60_000 {
            return Err(ComfortError::config(
                "postgres query_timeout_ms must be 50..=60000",
            ));
        }
        Ok(())
    }
}

/// Async PostgreSQL storage adapter with bounded semaphore admission and query deadlines.
pub struct PostgresStorage {
    client: Arc<Mutex<Client>>,
    permits: Arc<Semaphore>,
    timeout: Duration,
}

impl std::fmt::Debug for PostgresStorage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PostgresStorage")
            .field("available_permits", &self.permits.available_permits())
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl PostgresStorage {
    /// Connects to PostgreSQL, spawns the wire connection driver, and runs `POSTGRES_SCHEMA_SQL`.
    pub async fn connect_and_migrate(cfg: PostgresConfig) -> ComfortResult<Self> {
        cfg.validate()?;
        let timeout = Duration::from_millis(cfg.query_timeout_ms);
        let (client, connection) =
            tokio::time::timeout(timeout, tokio_postgres::connect(&cfg.connection_url, NoTls))
                .await
                .map_err(|_| ComfortError::storage("postgres connect timed out"))?
                .map_err(|_| ComfortError::storage("postgres connect failed (redacted DSN)"))?;

        tokio::spawn(async move {
            let _ = connection.await;
        });

        tokio::time::timeout(timeout, client.batch_execute(POSTGRES_SCHEMA_SQL))
            .await
            .map_err(|_| ComfortError::storage("postgres migration timed out"))?
            .map_err(|e| ComfortError::storage(format!("postgres migration error: {e}")))?;

        Ok(Self {
            client: Arc::new(Mutex::new(client)),
            permits: Arc::new(Semaphore::new(cfg.max_concurrency)),
            timeout,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn mutate_ledger(
        &self,
        actor: StorageActor,
        kind: &'static str,
        from: Option<AccountId>,
        to: Option<AccountId>,
        amount: u64,
        idem: IdempotencyKey,
        reason: &str,
    ) -> ComfortResult<LedgerReceipt> {
        if amount == 0 || amount > i64::MAX as u64 {
            return Err(ComfortError::validation("invalid economy amount"));
        }
        let _permit = self
            .permits
            .acquire()
            .await
            .map_err(|_| ComfortError::shutdown("postgres semaphore closed"))?;
        let mut client = self.client.lock().await;

        tokio::time::timeout(self.timeout, async {
            let tx = client
                .transaction()
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))?;

            if let Some(row) = tx
                .query_opt(
                    "SELECT receipt_json::text FROM comfort_receipts WHERE idempotency_key = $1",
                    &[&idem.as_str()],
                )
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))?
            {
                let json: String = row.get(0);
                let mut r: LedgerReceipt = serde_json::from_str(&json)
                    .map_err(|e| ComfortError::storage(e.to_string()))?;
                r.replayed = true;
                return Ok(r);
            }

            if let (Some(a), Some(b)) = (from, to) {
                let (first, second) = ordered_lock_pair(a, b);
                for acct in [first, second] {
                    let id = i64::try_from(acct.get()).unwrap_or(i64::MAX);
                    let _ = tx
                        .query_opt(
                            "SELECT balance FROM comfort_balances WHERE account_id = $1 FOR UPDATE",
                            &[&id],
                        )
                        .await
                        .map_err(|e| ComfortError::storage(e.to_string()))?;
                }
            }

            let mut from_after = None;
            if let Some(src) = from {
                let id = i64::try_from(src.get()).unwrap_or(i64::MAX);
                let cur = tx
                    .query_opt(
                        "SELECT balance FROM comfort_balances WHERE account_id = $1 FOR UPDATE",
                        &[&id],
                    )
                    .await
                    .map_err(|e| ComfortError::storage(e.to_string()))?
                    .and_then(|r| u64::try_from(r.get::<_, i64>(0)).ok())
                    .unwrap_or(0);
                let next = cur
                    .checked_sub(amount)
                    .ok_or_else(|| ComfortError::conflict("insufficient funds"))?;
                let next_i64 = i64::try_from(next).unwrap_or(0);
                tx.execute(
                    "INSERT INTO comfort_balances (account_id, balance) VALUES ($1, $2)
                     ON CONFLICT (account_id) DO UPDATE SET balance = EXCLUDED.balance",
                    &[&id, &next_i64],
                )
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))?;
                from_after = Some(next);
            }

            let mut to_after = None;
            if let Some(dst) = to {
                let id = i64::try_from(dst.get()).unwrap_or(i64::MAX);
                let cur = tx
                    .query_opt(
                        "SELECT balance FROM comfort_balances WHERE account_id = $1 FOR UPDATE",
                        &[&id],
                    )
                    .await
                    .map_err(|e| ComfortError::storage(e.to_string()))?
                    .and_then(|r| u64::try_from(r.get::<_, i64>(0)).ok())
                    .unwrap_or(0);
                let next = cur
                    .checked_add(amount)
                    .filter(|&v| v <= i64::MAX as u64)
                    .ok_or_else(|| ComfortError::limit_exceeded("balance overflow"))?;
                let next_i64 = i64::try_from(next).unwrap_or(0);
                tx.execute(
                    "INSERT INTO comfort_balances (account_id, balance) VALUES ($1, $2)
                     ON CONFLICT (account_id) DO UPDATE SET balance = EXCLUDED.balance",
                    &[&id, &next_i64],
                )
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))?;
                to_after = Some(next);
            }

            let ts = now_ms();
            let mut receipt = LedgerReceipt {
                tx_seq: 1,
                idempotency_key: idem.clone(),
                kind: kind.to_owned(),
                from_account: from,
                to_account: to,
                amount,
                from_balance_after: from_after,
                to_balance_after: to_after,
                timestamp_ms: ts,
                replayed: false,
            };
            let placeholder_json = serde_json::to_string(&receipt)
                .map_err(|e| ComfortError::storage(e.to_string()))?;
            let seq_row = tx
                .query_one(
                    "INSERT INTO comfort_receipts (idempotency_key, receipt_json)
                     VALUES ($1, $2::text::jsonb) RETURNING tx_seq",
                    &[&idem.as_str(), &placeholder_json],
                )
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))?;
            receipt.tx_seq = u64::try_from(seq_row.get::<_, i64>(0)).unwrap_or(1);
            let final_json = serde_json::to_string(&receipt)
                .map_err(|e| ComfortError::storage(e.to_string()))?;
            tx.execute(
                "UPDATE comfort_receipts SET receipt_json = $2::text::jsonb WHERE idempotency_key = $1",
                &[&idem.as_str(), &final_json],
            )
            .await
            .map_err(|e| ComfortError::storage(e.to_string()))?;

            let audit = StorageAuditEntry {
                timestamp_ms: ts,
                actor,
                action: format!("economy.{kind}"),
                resource: format!("from={from:?},to={to:?}"),
                idempotency_key: Some(idem.to_string()),
                digest_hex: short_hash(reason),
            };
            let audit_json = serde_json::to_string(&audit)
                .map_err(|e| ComfortError::storage(e.to_string()))?;
            tx.execute(
                "INSERT INTO comfort_audits (entry_json) VALUES ($1::text::jsonb)",
                &[&audit_json],
            )
            .await
            .map_err(|e| ComfortError::storage(e.to_string()))?;

            tx.commit()
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))?;
            Ok(receipt)
        })
        .await
        .map_err(|_| ComfortError::storage("postgres ledger transaction timed out"))?
    }
}

impl KeyValueStore for PostgresStorage {
    fn get<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, ComfortResult<Option<(Bytes, VersionToken)>>> {
        Box::pin(async move {
            let _permit = self
                .permits
                .acquire()
                .await
                .map_err(|_| ComfortError::shutdown("postgres semaphore closed"))?;
            let client = self.client.lock().await;
            let row = tokio::time::timeout(
                self.timeout,
                client.query_opt(
                    "SELECT v, version FROM comfort_kv WHERE namespace = $1 AND k = $2",
                    &[&namespace, &key],
                ),
            )
            .await
            .map_err(|_| ComfortError::storage("postgres get timed out"))?
            .map_err(|e| ComfortError::storage(e.to_string()))?;

            Ok(row.map(|r| {
                let raw: Vec<u8> = r.get(0);
                let ver: i64 = r.get(1);
                (
                    Bytes::from(raw),
                    VersionToken(u64::try_from(ver).unwrap_or(0)),
                )
            }))
        })
    }

    fn put_cas<'a>(
        &'a self,
        actor: StorageActor,
        namespace: &'a str,
        key: &'a str,
        value: Bytes,
        expected_version: Option<VersionToken>,
    ) -> BoxFuture<'a, ComfortResult<VersionToken>> {
        Box::pin(async move {
            let _permit = self
                .permits
                .acquire()
                .await
                .map_err(|_| ComfortError::shutdown("postgres semaphore closed"))?;
            let mut client = self.client.lock().await;
            tokio::time::timeout(self.timeout, async {
                let tx = client
                    .transaction()
                    .await
                    .map_err(|e| ComfortError::storage(e.to_string()))?;
                let row = tx
                    .query_opt(
                        "SELECT version FROM comfort_kv WHERE namespace = $1 AND k = $2 FOR UPDATE",
                        &[&namespace, &key],
                    )
                    .await
                    .map_err(|e| ComfortError::storage(e.to_string()))?;
                let cur_ver = row
                    .map(|r| VersionToken(u64::try_from(r.get::<_, i64>(0)).unwrap_or(0)))
                    .unwrap_or(VersionToken::INITIAL);
                if let Some(exp) = expected_version {
                    if cur_ver != exp {
                        return Err(ComfortError::conflict("postgres CAS version mismatch"));
                    }
                }
                let next_ver = cur_ver.increment();
                let next_i64 = i64::try_from(next_ver.0).unwrap_or(i64::MAX);
                let slice: &[u8] = value.as_ref();
                tx.execute(
                    "INSERT INTO comfort_kv (namespace, k, v, version) VALUES ($1, $2, $3, $4)
                     ON CONFLICT (namespace, k) DO UPDATE SET v = EXCLUDED.v, version = EXCLUDED.version",
                    &[&namespace, &key, &slice, &next_i64],
                )
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))?;

                let audit = StorageAuditEntry {
                    timestamp_ms: now_ms(),
                    actor,
                    action: "kv.put".into(),
                    resource: format!("{namespace}:{key}"),
                    idempotency_key: None,
                    digest_hex: short_hash(namespace),
                };
                let audit_json = serde_json::to_string(&audit)
                    .map_err(|e| ComfortError::storage(e.to_string()))?;
                tx.execute(
                    "INSERT INTO comfort_audits (entry_json) VALUES ($1::text::jsonb)",
                    &[&audit_json],
                )
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))?;
                tx.commit()
                    .await
                    .map_err(|e| ComfortError::storage(e.to_string()))?;
                Ok(next_ver)
            })
            .await
            .map_err(|_| ComfortError::storage("postgres put_cas timed out"))?
        })
    }

    fn delete<'a>(
        &'a self,
        actor: StorageActor,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, ComfortResult<bool>> {
        Box::pin(async move {
            let _permit = self
                .permits
                .acquire()
                .await
                .map_err(|_| ComfortError::shutdown("postgres semaphore closed"))?;
            let client = self.client.lock().await;
            let count = tokio::time::timeout(
                self.timeout,
                client.execute(
                    "DELETE FROM comfort_kv WHERE namespace = $1 AND k = $2",
                    &[&namespace, &key],
                ),
            )
            .await
            .map_err(|_| ComfortError::storage("postgres delete timed out"))?
            .map_err(|e| ComfortError::storage(e.to_string()))?;
            let _ = actor;
            Ok(count > 0)
        })
    }

    fn list_keys<'a>(
        &'a self,
        namespace: &'a str,
        prefix: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, ComfortResult<Vec<String>>> {
        Box::pin(async move {
            let _permit = self
                .permits
                .acquire()
                .await
                .map_err(|_| ComfortError::shutdown("postgres semaphore closed"))?;
            let client = self.client.lock().await;
            let pattern = format!("{prefix}%");
            let lim = i64::try_from(limit.clamp(1, 10_000)).unwrap_or(1000);
            let rows = tokio::time::timeout(
                self.timeout,
                client.query(
                    "SELECT k FROM comfort_kv WHERE namespace = $1 AND k LIKE $2 ORDER BY k ASC LIMIT $3",
                    &[&namespace, &pattern, &lim],
                ),
            )
            .await
            .map_err(|_| ComfortError::storage("postgres list_keys timed out"))?
            .map_err(|e| ComfortError::storage(e.to_string()))?;
            Ok(rows.into_iter().map(|r| r.get(0)).collect())
        })
    }
}

impl EconomyLedger for PostgresStorage {
    fn balance(&self, account: AccountId) -> BoxFuture<'_, ComfortResult<u64>> {
        Box::pin(async move {
            let _permit = self
                .permits
                .acquire()
                .await
                .map_err(|_| ComfortError::shutdown("postgres semaphore closed"))?;
            let client = self.client.lock().await;
            let id = i64::try_from(account.get()).unwrap_or(i64::MAX);
            let row = tokio::time::timeout(
                self.timeout,
                client.query_opt(
                    "SELECT balance FROM comfort_balances WHERE account_id = $1",
                    &[&id],
                ),
            )
            .await
            .map_err(|_| ComfortError::storage("postgres balance timed out"))?
            .map_err(|e| ComfortError::storage(e.to_string()))?;
            Ok(row
                .and_then(|r| u64::try_from(r.get::<_, i64>(0)).ok())
                .unwrap_or(0))
        })
    }

    fn credit<'a>(
        &'a self,
        actor: StorageActor,
        to_account: AccountId,
        amount: u64,
        idempotency_key: IdempotencyKey,
        reason: &'a str,
    ) -> BoxFuture<'a, ComfortResult<LedgerReceipt>> {
        Box::pin(async move {
            actor.authorize_credit()?;
            self.mutate_ledger(
                actor,
                "credit",
                None,
                Some(to_account),
                amount,
                idempotency_key,
                reason,
            )
            .await
        })
    }

    fn debit<'a>(
        &'a self,
        actor: StorageActor,
        from_account: AccountId,
        amount: u64,
        idempotency_key: IdempotencyKey,
        reason: &'a str,
    ) -> BoxFuture<'a, ComfortResult<LedgerReceipt>> {
        Box::pin(async move {
            actor.authorize_debit(from_account)?;
            self.mutate_ledger(
                actor,
                "debit",
                Some(from_account),
                None,
                amount,
                idempotency_key,
                reason,
            )
            .await
        })
    }

    fn transfer<'a>(
        &'a self,
        actor: StorageActor,
        from_account: AccountId,
        to_account: AccountId,
        amount: u64,
        idempotency_key: IdempotencyKey,
        reason: &'a str,
    ) -> BoxFuture<'a, ComfortResult<LedgerReceipt>> {
        Box::pin(async move {
            actor.authorize_debit(from_account)?;
            if from_account == to_account {
                return Err(ComfortError::validation("self-transfer not allowed"));
            }
            self.mutate_ledger(
                actor,
                "transfer",
                Some(from_account),
                Some(to_account),
                amount,
                idempotency_key,
                reason,
            )
            .await
        })
    }

    fn recent_audits(&self, limit: usize) -> BoxFuture<'_, ComfortResult<Vec<StorageAuditEntry>>> {
        Box::pin(async move {
            let _permit = self
                .permits
                .acquire()
                .await
                .map_err(|_| ComfortError::shutdown("postgres semaphore closed"))?;
            let client = self.client.lock().await;
            let lim = i64::try_from(limit.min(1000)).unwrap_or(100);
            let rows = tokio::time::timeout(
                self.timeout,
                client.query(
                    "SELECT entry_json::text FROM comfort_audits ORDER BY id DESC LIMIT $1",
                    &[&lim],
                ),
            )
            .await
            .map_err(|_| ComfortError::storage("postgres audits timed out"))?
            .map_err(|e| ComfortError::storage(e.to_string()))?;
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let s: String = row.get(0);
                let entry: StorageAuditEntry =
                    serde_json::from_str(&s).map_err(|e| ComfortError::storage(e.to_string()))?;
                out.push(entry);
            }
            Ok(out)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_lock_pair_prevents_abba_deadlock_order() {
        let low = AccountId::new(10).expect("low");
        let high = AccountId::new(99).expect("high");
        assert_eq!(ordered_lock_pair(low, high), (low, high));
        assert_eq!(ordered_lock_pair(high, low), (low, high));
    }

    #[test]
    fn postgres_config_validates_bounds_and_schema_contains_constraints() {
        let bad = PostgresConfig {
            connection_url: "".into(),
            max_concurrency: 16,
            query_timeout_ms: 1000,
        };
        assert!(bad.validate().is_err());

        let ok = PostgresConfig {
            connection_url: "postgres://localhost/comfort_test".into(),
            max_concurrency: 32,
            query_timeout_ms: 2500,
        };
        assert!(ok.validate().is_ok());
        assert!(POSTGRES_SCHEMA_SQL.contains("CHECK (balance >= 0)"));
    }

    #[tokio::test]
    async fn postgres_live_roundtrip_when_env_configured() {
        let Ok(url) = std::env::var("COMFORT_TEST_POSTGRES_URL") else {
            return;
        };
        let store = PostgresStorage::connect_and_migrate(PostgresConfig {
            connection_url: url,
            max_concurrency: 16,
            query_timeout_ms: 5_000,
        })
        .await
        .expect("connect and migrate live postgres");

        let v1 = store
            .put_cas(
                StorageActor::System,
                "ci_worlds",
                "HUB_01",
                Bytes::from_static(b"chunk-v1"),
                None,
            )
            .await
            .expect("put_cas");
        let (loaded, ver) = store
            .get("ci_worlds", "HUB_01")
            .await
            .expect("get")
            .expect("present");
        assert_eq!(&loaded[..], b"chunk-v1");
        assert_eq!(ver, v1);

        let a = AccountId::new(7001).expect("a");
        let b = AccountId::new(7002).expect("b");
        let run_nonce = now_ms();
        store
            .credit(
                StorageActor::System,
                a,
                500,
                IdempotencyKey::parse(format!("pg-credit-{run_nonce}")).expect("k"),
                "ci_seed",
            )
            .await
            .expect("credit");

        let tx_key = IdempotencyKey::parse(format!("pg-transfer-{run_nonce}")).expect("k");
        let r1 = store
            .transfer(
                StorageActor::Player { account_id: a },
                a,
                b,
                200,
                tx_key.clone(),
                "ci_trade",
            )
            .await
            .expect("transfer");
        assert!(!r1.replayed);

        let r2 = store
            .transfer(
                StorageActor::Player { account_id: a },
                a,
                b,
                200,
                tx_key,
                "ci_trade",
            )
            .await
            .expect("idempotent replay");
        assert!(r2.replayed);
        assert!(store.balance(b).await.expect("bal b") >= 200);
    }
}
