#![forbid(unsafe_code)]
//! # `comfort-adapter-postgres`
//!
//! Optional async PostgreSQL adapter implementing [`KeyValueStore`] and [`EconomyLedger`]
//! with bounded query concurrency, statement deadlines, parameterized queries, and deterministic
//! account lock ordering (`ordered_lock_pair`) to eliminate AB/BA row-lock deadlocks.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use comfort_core::{AccountId, ComfortError, ComfortResult, IdempotencyKey, VersionToken};
use comfort_storage::{
    BoxFuture, EconomyLedger, KeyValueStore, LedgerReceipt, StorageActor, StorageAuditEntry,
};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, Semaphore};
use tokio_postgres::config::{Host, SslMode, SslNegotiation};
use tokio_postgres::{Client, Config, NoTls};
use tokio_postgres_rustls::MakeRustlsConnect;

/// Idempotent PostgreSQL DDL schema for Comfort Framework.
pub const POSTGRES_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS comfort_kv (
    namespace VARCHAR(64) NOT NULL,
    k VARCHAR(256) NOT NULL,
    v BYTEA NOT NULL,
    version BIGINT NOT NULL,
    PRIMARY KEY (namespace, k)
);

CREATE TABLE IF NOT EXISTS comfort_kv_floor (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    retired BIGINT NOT NULL CHECK (retired >= 0)
);
INSERT INTO comfort_kv_floor VALUES (1,0) ON CONFLICT (singleton) DO NOTHING;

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

fn postgres_account_id(account: AccountId) -> ComfortResult<i64> {
    i64::try_from(account.get())
        .map_err(|_| ComfortError::validation("account ID exceeds postgres BIGINT range"))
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
#[derive(Clone)]
pub struct PostgresConfig {
    /// Connection string (loaded from environment/secret file, never logged).
    pub connection_url: String,
    /// Maximum concurrent queries/transactions in flight.
    pub max_concurrency: usize,
    /// Per-operation timeout in milliseconds.
    pub query_timeout_ms: u64,
}

impl std::fmt::Debug for PostgresConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PostgresConfig")
            .field("connection_url", &"[redacted]")
            .field("max_concurrency", &self.max_concurrency)
            .field("query_timeout_ms", &self.query_timeout_ms)
            .finish()
    }
}

fn is_local_postgres(config: &Config) -> bool {
    let hosts = config.get_hosts();
    let addresses = config.get_hostaddrs();
    (!hosts.is_empty() || !addresses.is_empty())
        && addresses.iter().all(IpAddr::is_loopback)
        && hosts.iter().all(|host| match host {
            Host::Tcp(name) => name.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()),
            #[cfg(unix)]
            Host::Unix(_) => true,
        })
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
    /// Connects and migrates the schema. Remote TCP connections require verified TLS
    /// using Mozilla trust roots. Numeric loopback and Unix sockets support local plaintext.
    pub async fn connect_and_migrate(cfg: PostgresConfig) -> ComfortResult<Self> {
        Self::connect(cfg, None).await
    }

    /// Connects with mandatory TLS and optionally trusts an additional PEM-encoded CA.
    ///
    /// The server certificate must match the DSN hostname. For a private CA on loopback,
    /// use a DSN such as `postgres://user@localhost/db` and pass its CA certificate as PEM.
    pub async fn connect_and_migrate_tls(
        cfg: PostgresConfig,
        extra_root_pem: Option<&[u8]>,
    ) -> ComfortResult<Self> {
        Self::connect(cfg, Some(extra_root_pem)).await
    }

    async fn connect(cfg: PostgresConfig, tls: Option<Option<&[u8]>>) -> ComfortResult<Self> {
        cfg.validate()?;
        let mut config = cfg
            .connection_url
            .parse::<Config>()
            .map_err(|_| ComfortError::config("invalid postgres connection URL (redacted DSN)"))?;
        let timeout = Duration::from_millis(cfg.query_timeout_ms);
        let require_tls = tls.is_some()
            || config.get_ssl_mode() == SslMode::Require
            || !is_local_postgres(&config);
        let client = tokio::time::timeout(timeout, async {
            if require_tls {
                if config.get_hosts().is_empty()
                    || config
                        .get_hosts()
                        .iter()
                        .any(|host| !matches!(host, Host::Tcp(_)))
                {
                    return Err(ComfortError::config("postgres TLS requires a TCP hostname"));
                }
                if config.get_ssl_mode() == SslMode::Disable {
                    return Err(ComfortError::config(
                        "postgres TLS is required for this connection",
                    ));
                }
                config.ssl_mode(SslMode::Require);
                let mut tls_config =
                    comfort_security::tls::build_secure_client_config(tls.flatten())?
                        .as_ref()
                        .clone();
                tls_config.alpn_protocols.clear();
                if config.get_ssl_negotiation() == SslNegotiation::Direct {
                    tls_config.alpn_protocols.push(b"postgresql".to_vec());
                }
                let (client, connection) = config
                    .connect(MakeRustlsConnect::new(tls_config))
                    .await
                    .map_err(|_| {
                        ComfortError::storage("postgres TLS connect failed (redacted DSN)")
                    })?;
                tokio::spawn(async move {
                    let _ = connection.await;
                });
                Ok(client)
            } else {
                let (client, connection) = config
                    .connect(NoTls)
                    .await
                    .map_err(|_| ComfortError::storage("postgres connect failed (redacted DSN)"))?;
                tokio::spawn(async move {
                    let _ = connection.await;
                });
                Ok(client)
            }
        })
        .await
        .map_err(|_| ComfortError::storage("postgres connect timed out"))??;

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

    async fn lock_client(&self) -> ComfortResult<tokio::sync::MutexGuard<'_, Client>> {
        tokio::time::timeout(self.timeout, self.client.lock())
            .await
            .map_err(|_| ComfortError::overloaded("postgres client wait timed out"))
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
        comfort_storage::validate_reason(reason)?;
        if amount == 0 || amount > i64::MAX as u64 {
            return Err(ComfortError::validation("invalid economy amount"));
        }
        let from_id = from.map(postgres_account_id).transpose()?;
        let to_id = to.map(postgres_account_id).transpose()?;
        let _permit = self
            .permits
            .try_acquire()
            .map_err(|_| ComfortError::overloaded("postgres admission capacity exhausted"))?;
        let mut client = self.lock_client().await?;

        tokio::time::timeout(self.timeout, async {
            let tx = client
                .transaction()
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))?;

            // Serialize use of each receipt key across adapter instances.
            tx.query_one(
                "SELECT pg_advisory_xact_lock(hashtextextended($1, 749287363))",
                &[&idem.as_str()],
            )
            .await
            .map_err(|e| ComfortError::storage(e.to_string()))?;

            if let Some(row) = tx
                .query_opt(
                    "SELECT receipt_json::text, tx_seq FROM comfort_receipts WHERE idempotency_key = $1",
                    &[&idem.as_str()],
                )
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))?
            {
                let json: String = row.try_get(0).map_err(|_| ComfortError::storage("invalid receipt data"))?;
                let receipt: LedgerReceipt = serde_json::from_str(&json)
                    .map_err(|e| ComfortError::storage(e.to_string()))?;
                let seq: i64 = row.try_get(1).map_err(|_| ComfortError::storage("invalid receipt sequence"))?;
                if seq <= 0 || u64::try_from(seq).ok() != Some(receipt.tx_seq) || receipt.idempotency_key != idem || receipt.replayed {
                    return Err(ComfortError::storage("postgres receipt identity mismatch"));
                }
                return receipt.into_replay(kind, from, to, amount);
            }

            let mut accounts = [from_id, to_id];
            accounts.sort_unstable();
            // Materialize and lock accounts in the same order even on their first credit.
            for id in accounts.into_iter().flatten() {
                tx.execute(
                    "INSERT INTO comfort_balances (account_id, balance) VALUES ($1, 0)
                     ON CONFLICT (account_id) DO NOTHING",
                    &[&id],
                )
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))?;
                tx.query_one(
                    "SELECT balance FROM comfort_balances WHERE account_id = $1 FOR UPDATE",
                    &[&id],
                )
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))?;
            }

            let mut from_after = None;
            if let Some(id) = from_id {
                let cur = tx
                    .query_one(
                        "SELECT balance FROM comfort_balances WHERE account_id = $1 FOR UPDATE",
                        &[&id],
                    )
                    .await
                    .map_err(|e| ComfortError::storage(e.to_string()))?
                    .try_get::<_, i64>(0).map_err(|_| ComfortError::storage("invalid postgres balance"))?;
                let cur = u64::try_from(cur).map_err(|_| ComfortError::storage("negative postgres balance"))?;
                let next = cur
                    .checked_sub(amount)
                    .ok_or_else(|| ComfortError::conflict("insufficient funds"))?;
                let next_i64 = i64::try_from(next).map_err(|_| ComfortError::storage("balance out of range"))?;
                if tx.execute(
                    "UPDATE comfort_balances SET balance = $2 WHERE account_id = $1",
                    &[&id, &next_i64],
                )
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))? != 1 {
                    return Err(ComfortError::storage("postgres transaction affected unexpected row count"));
                }
                from_after = Some(next);
            }

            let mut to_after = None;
            if let Some(id) = to_id {
                let cur = tx
                    .query_one(
                        "SELECT balance FROM comfort_balances WHERE account_id = $1 FOR UPDATE",
                        &[&id],
                    )
                    .await
                    .map_err(|e| ComfortError::storage(e.to_string()))?
                    .try_get::<_, i64>(0).map_err(|_| ComfortError::storage("invalid postgres balance"))?;
                let cur = u64::try_from(cur).map_err(|_| ComfortError::storage("negative postgres balance"))?;
                let next = cur
                    .checked_add(amount)
                    .filter(|&v| v <= i64::MAX as u64)
                    .ok_or_else(|| ComfortError::limit_exceeded("balance overflow"))?;
                let next_i64 = i64::try_from(next).map_err(|_| ComfortError::storage("balance out of range"))?;
                if tx.execute(
                    "UPDATE comfort_balances SET balance = $2 WHERE account_id = $1",
                    &[&id, &next_i64],
                )
                .await
                .map_err(|e| ComfortError::storage(e.to_string()))? != 1 {
                    return Err(ComfortError::storage("postgres transaction affected unexpected row count"));
                }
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
            let seq: i64 = seq_row.try_get(0).map_err(|_| ComfortError::storage("invalid receipt sequence"))?;
            receipt.tx_seq = u64::try_from(seq).ok().filter(|n| *n > 0).ok_or_else(|| ComfortError::storage("invalid transaction sequence"))?;
            let final_json = serde_json::to_string(&receipt)
                .map_err(|e| ComfortError::storage(e.to_string()))?;
            if tx.execute(
                "UPDATE comfort_receipts SET receipt_json = $2::text::jsonb WHERE idempotency_key = $1",
                &[&idem.as_str(), &final_json],
            )
            .await
            .map_err(|e| ComfortError::storage(e.to_string()))? != 1 {
                return Err(ComfortError::storage("postgres transaction affected unexpected row count"));
            }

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
            if tx.execute(
                "INSERT INTO comfort_audits (entry_json) VALUES ($1::text::jsonb)",
                &[&audit_json],
            )
            .await
            .map_err(|e| ComfortError::storage(e.to_string()))? != 1 {
                return Err(ComfortError::storage("postgres transaction affected unexpected row count"));
            }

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
            comfort_storage::validate_namespace_key(namespace, key)?;
            let _permit = self
                .permits
                .try_acquire()
                .map_err(|_| ComfortError::overloaded("postgres admission capacity exhausted"))?;
            let client = self.lock_client().await?;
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

            row.map(|r| {
                let raw: Vec<u8> = r
                    .try_get(0)
                    .map_err(|_| ComfortError::storage("invalid KV data"))?;
                let ver: i64 = r
                    .try_get(1)
                    .map_err(|_| ComfortError::storage("invalid KV version"))?;
                let version = u64::try_from(ver)
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| ComfortError::storage("invalid KV revision"))?;
                Ok((Bytes::from(raw), VersionToken(version)))
            })
            .transpose()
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
            comfort_storage::validate_namespace_key(namespace, key)?;
            if value.len() > 4 * 1024 * 1024 {
                return Err(ComfortError::limit_exceeded("KV value exceeds 4 MiB limit"));
            }
            let _permit = self
                .permits
                .try_acquire()
                .map_err(|_| ComfortError::overloaded("postgres admission capacity exhausted"))?;
            let mut client = self.lock_client().await?;
            tokio::time::timeout(self.timeout, async {
                let tx = client
                    .transaction()
                    .await
                    .map_err(|e| ComfortError::storage(e.to_string()))?;
                // Acquire the floor before the key. Concurrent puts share this lock.
                // Retirement takes the exclusive lock in the same order.
                let floor:i64=tx.query_one("SELECT retired FROM comfort_kv_floor WHERE singleton=1 FOR SHARE",&[])
                    .await.map_err(|_|ComfortError::storage("postgres KV floor unavailable"))?.get(0);
                let next=floor.checked_add(1).ok_or_else(||ComfortError::storage("postgres KV version exhausted"))?;
                let slice: &[u8] = value.as_ref();
                let row = match expected_version {
                    Some(VersionToken::INITIAL) => tx.query_opt(
                        "INSERT INTO comfort_kv (namespace, k, v, version) VALUES ($1, $2, $3, $4)
                         ON CONFLICT (namespace, k) DO NOTHING RETURNING version",
                        &[&namespace, &key, &slice, &next],
                    ).await,
                    Some(expected) => {
                        let expected = i64::try_from(expected.0)
                            .map_err(|_| ComfortError::conflict("postgres CAS version mismatch"))?;
                        tx.query_opt(
                            "UPDATE comfort_kv SET v = $3, version = GREATEST(version + 1, $5::bigint)
                             WHERE namespace = $1 AND k = $2 AND version = $4 RETURNING version",
                            &[&namespace, &key, &slice, &expected, &next],
                        ).await
                    }
                    None => tx.query_opt(
                        "INSERT INTO comfort_kv (namespace, k, v, version) VALUES ($1, $2, $3, $4)
                         ON CONFLICT (namespace, k) DO UPDATE
                         SET v = EXCLUDED.v, version = GREATEST(comfort_kv.version + 1, EXCLUDED.version) RETURNING version",
                        &[&namespace, &key, &slice, &next],
                    ).await,
                }
                .map_err(|e| ComfortError::storage(e.to_string()))?
                .ok_or_else(|| ComfortError::conflict("postgres CAS version mismatch"))?;
                let next_ver = VersionToken(
                    u64::try_from(row.get::<_, i64>(0))
                        .map_err(|_| ComfortError::storage("invalid postgres KV version"))?,
                );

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
            comfort_storage::validate_namespace_key(namespace, key)?;
            let _permit = self
                .permits
                .try_acquire()
                .map_err(|_| ComfortError::overloaded("postgres admission capacity exhausted"))?;
            let mut client = self.lock_client().await?;
            tokio::time::timeout(self.timeout,async {
                let tx=client.transaction().await.map_err(|_|ComfortError::storage("postgres delete begin failed"))?;
                tx.query_one("SELECT retired FROM comfort_kv_floor WHERE singleton=1 FOR UPDATE",&[]).await
                    .map_err(|_|ComfortError::storage("postgres KV floor unavailable"))?;
                let deleted=tx.query_opt("DELETE FROM comfort_kv WHERE namespace=$1 AND k=$2 RETURNING version",&[&namespace,&key]).await
                    .map_err(|_|ComfortError::storage("postgres delete failed"))?;
                if let Some(row)=&deleted {
                    let retired:i64=row.get(0);
                    if retired<=0 {return Err(ComfortError::storage("invalid postgres KV version"));}
                    tx.execute("UPDATE comfort_kv_floor SET retired=GREATEST(retired,$1::bigint) WHERE singleton=1",&[&retired]).await
                        .map_err(|_|ComfortError::storage("postgres KV retirement failed"))?;
                    let audit=StorageAuditEntry{timestamp_ms:now_ms(),actor,action:"kv.delete".into(),resource:format!("{namespace}:{key}"),idempotency_key:None,digest_hex:"deleted".into()};
                    let entry=serde_json::to_string(&audit).map_err(|_|ComfortError::storage("delete audit encode failed"))?;
                    tx.execute("INSERT INTO comfort_audits (entry_json) VALUES ($1::text::jsonb)",&[&entry]).await
                        .map_err(|_|ComfortError::storage("postgres delete audit failed"))?;
                }
                tx.commit().await.map_err(|_|ComfortError::storage("postgres delete commit failed"))?;
                Ok(deleted.is_some())
            }).await.map_err(|_|ComfortError::storage("postgres delete timed out"))?
        })
    }

    fn list_keys<'a>(
        &'a self,
        namespace: &'a str,
        prefix: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, ComfortResult<Vec<String>>> {
        Box::pin(async move {
            if namespace.is_empty() || namespace.len() > 64 || prefix.len() > 256 {
                return Err(ComfortError::validation("invalid key prefix or namespace"));
            }
            let _permit = self
                .permits
                .try_acquire()
                .map_err(|_| ComfortError::overloaded("postgres admission capacity exhausted"))?;
            let client = self.lock_client().await?;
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
                .try_acquire()
                .map_err(|_| ComfortError::overloaded("postgres admission capacity exhausted"))?;
            let client = self.lock_client().await?;
            let id = postgres_account_id(account)?;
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
            let Some(row) = row else {
                return Ok(0);
            };
            let balance: i64 = row
                .try_get(0)
                .map_err(|_| ComfortError::storage("invalid postgres balance"))?;
            u64::try_from(balance).map_err(|_| ComfortError::storage("negative postgres balance"))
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
                .try_acquire()
                .map_err(|_| ComfortError::overloaded("postgres admission capacity exhausted"))?;
            let client = self.lock_client().await?;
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
        let config = PostgresConfig {
            connection_url: url,
            max_concurrency: 16,
            query_timeout_ms: 5_000,
        };
        let ca = std::env::var_os("COMFORT_TEST_POSTGRES_CA")
            .map(|path| std::fs::read(path).expect("test CA PEM"));
        let connect = || async {
            if let Some(ca) = &ca {
                PostgresStorage::connect_and_migrate_tls(config.clone(), Some(ca)).await
            } else {
                PostgresStorage::connect_and_migrate(config.clone()).await
            }
            .expect("connect and migrate live postgres")
        };
        let store = connect().await;
        let second = connect().await;
        if ca.is_some() {
            let ssl: bool = store
                .client
                .lock()
                .await
                .query_one(
                    "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()",
                    &[],
                )
                .await
                .expect("inspect client TLS")
                .get(0);
            assert!(ssl);
            assert!(
                PostgresStorage::connect_and_migrate_tls(config.clone(), None)
                    .await
                    .is_err()
            );
            if let Ok(wrong_host) = std::env::var("COMFORT_TEST_POSTGRES_WRONG_HOST_URL") {
                let mut wrong = config.clone();
                wrong.connection_url = wrong_host;
                assert!(
                    PostgresStorage::connect_and_migrate_tls(wrong, ca.as_deref())
                        .await
                        .is_err()
                );
            }
        }

        let run_nonce = now_ms();
        let race_key = format!("RACE_{run_nonce}");
        let (first, other) = tokio::join!(
            store.put_cas(
                StorageActor::System,
                "ci_worlds",
                &race_key,
                Bytes::from_static(b"first"),
                Some(VersionToken::INITIAL)
            ),
            second.put_cas(
                StorageActor::System,
                "ci_worlds",
                &race_key,
                Bytes::from_static(b"second"),
                Some(VersionToken::INITIAL)
            ),
        );
        assert_ne!(first.is_ok(), other.is_ok());
        assert_eq!(
            first.err().or(other.err()).expect("CAS conflict").kind(),
            comfort_core::ErrorKind::Conflict
        );

        let actor = StorageActor::System;
        let stale = store.get("ci_worlds", &race_key).await.unwrap().unwrap().1;
        assert!(second
            .delete(actor.clone(), "ci_worlds", &race_key)
            .await
            .unwrap());
        let fresh = second
            .put_cas(
                actor.clone(),
                "ci_worlds",
                &race_key,
                Bytes::new(),
                Some(VersionToken::INITIAL),
            )
            .await
            .unwrap();
        assert_ne!(fresh, stale);
        assert_eq!(
            store
                .put_cas(actor, "ci_worlds", &race_key, Bytes::new(), Some(stale))
                .await
                .unwrap_err()
                .code(),
            "conflict"
        );
        let updated = store
            .put_cas(
                StorageActor::System,
                "ci_worlds",
                &race_key,
                Bytes::new(),
                Some(fresh),
            )
            .await
            .unwrap();
        assert!(updated.0 > fresh.0);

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

        let fresh = AccountId::new(run_nonce).expect("fresh");
        let first_key = IdempotencyKey::parse(format!("first-credit-{run_nonce}")).expect("key");
        let other_key = IdempotencyKey::parse(format!("other-credit-{run_nonce}")).expect("key");
        let (first, other) = tokio::join!(
            store.credit(StorageActor::System, fresh, 30, first_key.clone(), "first"),
            second.credit(StorageActor::System, fresh, 40, other_key, "second"),
        );
        assert!(first.is_ok() && other.is_ok());
        assert_eq!(
            store.balance(fresh).await.expect("both credits visible"),
            70
        );

        let pid: i32 = store
            .client
            .lock()
            .await
            .query_one("SELECT pg_backend_pid()", &[])
            .await
            .expect("backend identity")
            .get(0);
        let terminated: bool = second
            .client
            .lock()
            .await
            .query_one("SELECT pg_terminate_backend($1, 5000)", &[&pid])
            .await
            .expect("terminate first backend")
            .get(0);
        assert!(terminated);
        assert!(store.balance(fresh).await.is_err());

        let reopened = connect().await;
        assert!(
            reopened
                .credit(StorageActor::System, fresh, 30, first_key, "retry")
                .await
                .expect("replay committed receipt")
                .replayed
        );
        assert_eq!(
            reopened
                .balance(fresh)
                .await
                .expect("balance across reconnect"),
            70
        );
    }
}
