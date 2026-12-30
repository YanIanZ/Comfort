#![forbid(unsafe_code)]
//! # `comfort-adapter-sqlite`
//!
//! Embedded SQLite (`WAL` mode, `BEGIN IMMEDIATE` transactions) adapter implementing
//! [`KeyValueStore`] and [`EconomyLedger`] on a dedicated bounded worker thread.

use std::path::Path;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use comfort_core::{AccountId, ComfortError, ComfortResult, IdempotencyKey, VersionToken};
use comfort_storage::{
    BoxFuture, EconomyLedger, KeyValueStore, LedgerReceipt, StorageActor, StorageAuditEntry,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot};

fn unsigned(row: &rusqlite::Row<'_>, column: usize) -> rusqlite::Result<u64> {
    let value: i64 = row.get(column)?;
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(column, value))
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

enum SqliteCmd {
    KvGet {
        namespace: String,
        key: String,
        reply: oneshot::Sender<ComfortResult<Option<(Bytes, VersionToken)>>>,
    },
    KvPutCas {
        actor: StorageActor,
        namespace: String,
        key: String,
        value: Bytes,
        expected: Option<VersionToken>,
        reply: oneshot::Sender<ComfortResult<VersionToken>>,
    },
    KvDelete {
        actor: StorageActor,
        namespace: String,
        key: String,
        reply: oneshot::Sender<ComfortResult<bool>>,
    },
    KvList {
        namespace: String,
        prefix: String,
        limit: usize,
        reply: oneshot::Sender<ComfortResult<Vec<String>>>,
    },
    Balance {
        account_id: i64,
        reply: oneshot::Sender<ComfortResult<u64>>,
    },
    EconomyMutate {
        actor: StorageActor,
        kind: &'static str,
        from: Option<AccountId>,
        to: Option<AccountId>,
        amount: u64,
        idem: IdempotencyKey,
        reason: String,
        reply: oneshot::Sender<ComfortResult<LedgerReceipt>>,
    },
    RecentAudits {
        limit: usize,
        reply: oneshot::Sender<ComfortResult<Vec<StorageAuditEntry>>>,
    },
}

/// Bounded worker-backed SQLite storage engine.
#[derive(Clone, Debug)]
pub struct SqliteStorage {
    tx: mpsc::Sender<SqliteCmd>,
}

impl SqliteStorage {
    /// Opens an on-disk SQLite database in WAL mode with full commit synchronization
    /// and bounded request queue capacity.
    pub fn open(path: impl AsRef<Path>, queue_capacity: usize) -> ComfortResult<Self> {
        let mut conn = Connection::open(path.as_ref())
            .map_err(|e| ComfortError::storage(format!("sqlite open failed: {e}")))?;
        Self::init_connection(&mut conn)?;
        Self::spawn_worker(conn, queue_capacity)
    }

    /// Opens an ephemeral in-memory SQLite database.
    pub fn open_in_memory(queue_capacity: usize) -> ComfortResult<Self> {
        let mut conn = Connection::open_in_memory()
            .map_err(|e| ComfortError::storage(format!("sqlite memory open failed: {e}")))?;
        Self::init_connection(&mut conn)?;
        Self::spawn_worker(conn, queue_capacity)
    }

    /// Wraps an existing connection with the bounded storage worker.
    ///
    /// Test and qualification harnesses use this to apply connection-scoped
    /// PRAGMAs (for example a `max_page_count` disk-exhaustion emulation)
    /// before the worker takes ownership.
    pub fn from_connection(conn: Connection, queue_capacity: usize) -> ComfortResult<Self> {
        Self::spawn_worker(conn, queue_capacity)
    }

    fn init_connection(conn: &mut Connection) -> ComfortResult<()> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;

             CREATE TABLE IF NOT EXISTS comfort_kv (
                 namespace TEXT NOT NULL,
                 k TEXT NOT NULL,
                 v BLOB NOT NULL,
                 version INTEGER NOT NULL,
                 PRIMARY KEY (namespace, k)
             );

             CREATE TABLE IF NOT EXISTS comfort_balances (
                 account_id INTEGER PRIMARY KEY,
                 balance INTEGER NOT NULL CHECK (balance >= 0)
             );

             CREATE TABLE IF NOT EXISTS comfort_receipts (
                 idempotency_key TEXT PRIMARY KEY,
                 tx_seq INTEGER NOT NULL,
                 receipt_json TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS comfort_audits (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 entry_json TEXT NOT NULL
             );",
        )
        .map_err(|e| ComfortError::storage(format!("sqlite schema init failed: {e}")))?;
        Ok(())
    }

    fn spawn_worker(mut conn: Connection, queue_capacity: usize) -> ComfortResult<Self> {
        if queue_capacity > 65536 {
            return Err(ComfortError::config("SQLite queue exceeds 65536 commands"));
        }
        let (tx, mut rx) = mpsc::channel::<SqliteCmd>(queue_capacity.max(16));
        thread::Builder::new()
            .name("comfort-sqlite-worker".into())
            .spawn(move || {
                while let Some(cmd) = rx.blocking_recv() {
                    Self::handle_cmd(&mut conn, cmd);
                }
            })
            .map_err(|_| ComfortError::storage("SQLite worker unavailable"))?;
        Ok(Self { tx })
    }

    fn handle_cmd(conn: &mut Connection, cmd: SqliteCmd) {
        match cmd {
            SqliteCmd::KvGet {
                namespace,
                key,
                reply,
            } => {
                let res = conn
                    .query_row(
                        "SELECT v, version FROM comfort_kv WHERE namespace = ?1 AND k = ?2",
                        params![namespace, key],
                        |row| {
                            let bytes: Vec<u8> = row.get(0)?;
                            let ver = unsigned(row, 1)?;
                            if ver == 0 {
                                return Err(rusqlite::Error::IntegralValueOutOfRange(1, 0));
                            }
                            Ok((Bytes::from(bytes), VersionToken(ver)))
                        },
                    )
                    .optional()
                    .map_err(|e| ComfortError::storage(format!("sqlite get failed: {e}")));
                let _ = reply.send(res);
            }
            SqliteCmd::KvPutCas {
                actor,
                namespace,
                key,
                value,
                expected,
                reply,
            } => {
                let res = (|| {
                    let tx = conn
                        .transaction_with_behavior(TransactionBehavior::Immediate)
                        .map_err(|e| ComfortError::storage(e.to_string()))?;
                    let cur: Option<u64> = tx
                        .query_row(
                            "SELECT version FROM comfort_kv WHERE namespace = ?1 AND k = ?2",
                            params![namespace, key],
                            |r| unsigned(r, 0),
                        )
                        .optional()
                        .map_err(|e| ComfortError::storage(e.to_string()))?;
                    if cur == Some(0) {
                        return Err(ComfortError::storage("invalid stored KV revision"));
                    }
                    let cur_ver = VersionToken(cur.unwrap_or(0));
                    if let Some(exp) = expected {
                        if cur_ver != exp {
                            return Err(ComfortError::conflict("SQLite CAS version mismatch"));
                        }
                    }
                    let next_ver = cur_ver.increment();
                    tx.execute(
                        "INSERT INTO comfort_kv (namespace, k, v, version) VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(namespace, k) DO UPDATE SET v = excluded.v, version = excluded.version",
                        params![
                            namespace,
                            key,
                            value.as_ref(),
                            i64::try_from(next_ver.0).map_err(|_|ComfortError::storage("SQLite revision exhausted"))?
                        ],
                    )
                    .map_err(|e| ComfortError::storage(e.to_string()))?;

                    let audit = StorageAuditEntry {
                        timestamp_ms: now_ms(),
                        actor,
                        action: "kv.put".into(),
                        resource: format!("{namespace}:{key}"),
                        idempotency_key: None,
                        digest_hex: short_hash(&namespace),
                    };
                    let audit_json = serde_json::to_string(&audit)
                        .map_err(|e| ComfortError::storage(e.to_string()))?;
                    tx.execute(
                        "INSERT INTO comfort_audits (entry_json) VALUES (?1)",
                        params![audit_json],
                    )
                    .map_err(|e| ComfortError::storage(e.to_string()))?;
                    tx.commit()
                        .map_err(|e| ComfortError::storage(e.to_string()))?;
                    Ok(next_ver)
                })();
                let _ = reply.send(res);
            }
            SqliteCmd::KvDelete {
                actor,
                namespace,
                key,
                reply,
            } => {
                let res = (|| {
                    let tx = conn
                        .transaction_with_behavior(TransactionBehavior::Immediate)
                        .map_err(|e| ComfortError::storage(e.to_string()))?;
                    let affected = tx
                        .execute(
                            "DELETE FROM comfort_kv WHERE namespace = ?1 AND k = ?2",
                            params![namespace, key],
                        )
                        .map_err(|e| ComfortError::storage(e.to_string()))?;
                    if affected > 0 {
                        let audit = StorageAuditEntry {
                            timestamp_ms: now_ms(),
                            actor,
                            action: "kv.delete".into(),
                            resource: format!("{namespace}:{key}"),
                            idempotency_key: None,
                            digest_hex: "deleted".into(),
                        };
                        let audit_json = serde_json::to_string(&audit)
                            .map_err(|e| ComfortError::storage(e.to_string()))?;
                        tx.execute(
                            "INSERT INTO comfort_audits (entry_json) VALUES (?1)",
                            params![audit_json],
                        )
                        .map_err(|e| ComfortError::storage(e.to_string()))?;
                    }
                    tx.commit()
                        .map_err(|e| ComfortError::storage(e.to_string()))?;
                    Ok(affected > 0)
                })();
                let _ = reply.send(res);
            }
            SqliteCmd::KvList {
                namespace,
                prefix,
                limit,
                reply,
            } => {
                let res = (|| {
                    let mut stmt = conn
                        .prepare(
                            "SELECT k FROM comfort_kv WHERE namespace = ?1 AND k >= ?2 ORDER BY k ASC LIMIT ?3",
                        )
                        .map_err(|e| ComfortError::storage(e.to_string()))?;
                    let rows = stmt
                        .query_map(
                            params![
                                namespace,
                                prefix,
                                i64::try_from(limit.clamp(1, 10_000)).unwrap_or(1000)
                            ],
                            |r| r.get::<_, String>(0),
                        )
                        .map_err(|e| ComfortError::storage(e.to_string()))?;
                    let mut out = Vec::new();
                    for r in rows {
                        let k = r.map_err(|e| ComfortError::storage(e.to_string()))?;
                        if k.starts_with(&prefix) {
                            out.push(k);
                        } else {
                            break;
                        }
                    }
                    Ok(out)
                })();
                let _ = reply.send(res);
            }
            SqliteCmd::Balance { account_id, reply } => {
                let res = conn
                    .query_row(
                        "SELECT balance FROM comfort_balances WHERE account_id = ?1",
                        params![account_id],
                        |r| unsigned(r, 0),
                    )
                    .optional()
                    .map(|opt| opt.unwrap_or(0))
                    .map_err(|e| ComfortError::storage(e.to_string()));
                let _ = reply.send(res);
            }
            SqliteCmd::EconomyMutate {
                actor,
                kind,
                from,
                to,
                amount,
                idem,
                reason,
                reply,
            } => {
                let res = Self::exec_economy_tx(conn, actor, kind, from, to, amount, idem, &reason);
                let _ = reply.send(res);
            }
            SqliteCmd::RecentAudits { limit, reply } => {
                let res = (|| {
                    let mut stmt = conn
                        .prepare("SELECT entry_json FROM comfort_audits ORDER BY id DESC LIMIT ?1")
                        .map_err(|e| ComfortError::storage(e.to_string()))?;
                    let rows = stmt
                        .query_map(
                            params![i64::try_from(limit.min(1000)).unwrap_or(100)],
                            |r| r.get::<_, String>(0),
                        )
                        .map_err(|e| ComfortError::storage(e.to_string()))?;
                    let mut out = Vec::new();
                    for r in rows {
                        let s = r.map_err(|e| ComfortError::storage(e.to_string()))?;
                        let entry: StorageAuditEntry = serde_json::from_str(&s)
                            .map_err(|e| ComfortError::storage(e.to_string()))?;
                        out.push(entry);
                    }
                    Ok(out)
                })();
                let _ = reply.send(res);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_economy_tx(
        conn: &mut Connection,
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
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| ComfortError::storage(e.to_string()))?;

        if let Some((existing_json, seq)) = tx
            .query_row(
                "SELECT receipt_json, tx_seq FROM comfort_receipts WHERE idempotency_key = ?1",
                params![idem.as_str()],
                |r| Ok((r.get::<_, String>(0)?, unsigned(r, 1)?)),
            )
            .optional()
            .map_err(|e| ComfortError::storage(e.to_string()))?
        {
            let receipt: LedgerReceipt = serde_json::from_str(&existing_json)
                .map_err(|e| ComfortError::storage(e.to_string()))?;
            if seq == 0
                || receipt.tx_seq != seq
                || receipt.idempotency_key != idem
                || receipt.replayed
            {
                return Err(ComfortError::storage("SQLite receipt identity mismatch"));
            }
            return receipt.into_replay(kind, from, to, amount);
        }

        let mut from_after = None;
        if let Some(src) = from {
            let src_id = i64::try_from(src.get())
                .map_err(|_| ComfortError::validation("account ID exceeds SQLite i64"))?;
            let cur: u64 = tx
                .query_row(
                    "SELECT balance FROM comfort_balances WHERE account_id = ?1",
                    params![src_id],
                    |r| unsigned(r, 0),
                )
                .optional()
                .map_err(|e| ComfortError::storage(e.to_string()))?
                .unwrap_or(0);
            let next = cur
                .checked_sub(amount)
                .ok_or_else(|| ComfortError::conflict("insufficient funds"))?;
            tx.execute(
                "INSERT INTO comfort_balances (account_id, balance) VALUES (?1, ?2)
                 ON CONFLICT(account_id) DO UPDATE SET balance = excluded.balance",
                params![
                    src_id,
                    i64::try_from(next)
                        .map_err(|_| ComfortError::storage("balance out of range"))?
                ],
            )
            .map_err(|e| ComfortError::storage(e.to_string()))?;
            from_after = Some(next);
        }

        let mut to_after = None;
        if let Some(dst) = to {
            let dst_id = i64::try_from(dst.get())
                .map_err(|_| ComfortError::validation("account ID exceeds SQLite i64"))?;
            let cur: u64 = tx
                .query_row(
                    "SELECT balance FROM comfort_balances WHERE account_id = ?1",
                    params![dst_id],
                    |r| unsigned(r, 0),
                )
                .optional()
                .map_err(|e| ComfortError::storage(e.to_string()))?
                .unwrap_or(0);
            let next = cur
                .checked_add(amount)
                .filter(|&v| v <= i64::MAX as u64)
                .ok_or_else(|| ComfortError::limit_exceeded("balance overflow"))?;
            tx.execute(
                "INSERT INTO comfort_balances (account_id, balance) VALUES (?1, ?2)
                 ON CONFLICT(account_id) DO UPDATE SET balance = excluded.balance",
                params![
                    dst_id,
                    i64::try_from(next)
                        .map_err(|_| ComfortError::storage("balance out of range"))?
                ],
            )
            .map_err(|e| ComfortError::storage(e.to_string()))?;
            to_after = Some(next);
        }

        let seq: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(tx_seq), 0) + 1 FROM comfort_receipts",
                [],
                |r| r.get(0),
            )
            .map_err(|e| ComfortError::storage(e.to_string()))?;
        let ts = now_ms();
        let receipt = LedgerReceipt {
            tx_seq: u64::try_from(seq)
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| ComfortError::storage("invalid SQLite transaction sequence"))?,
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
        let receipt_json =
            serde_json::to_string(&receipt).map_err(|e| ComfortError::storage(e.to_string()))?;
        tx.execute(
            "INSERT INTO comfort_receipts (idempotency_key, tx_seq, receipt_json) VALUES (?1, ?2, ?3)",
            params![idem.as_str(), seq, receipt_json],
        )
        .map_err(|e| ComfortError::storage(e.to_string()))?;

        let audit = StorageAuditEntry {
            timestamp_ms: ts,
            actor,
            action: format!("economy.{kind}"),
            resource: format!("from={from:?},to={to:?}"),
            idempotency_key: Some(idem.to_string()),
            digest_hex: short_hash(reason),
        };
        let audit_json =
            serde_json::to_string(&audit).map_err(|e| ComfortError::storage(e.to_string()))?;
        tx.execute(
            "INSERT INTO comfort_audits (entry_json) VALUES (?1)",
            params![audit_json],
        )
        .map_err(|e| ComfortError::storage(e.to_string()))?;
        tx.commit()
            .map_err(|e| ComfortError::storage(e.to_string()))?;
        Ok(receipt)
    }

    async fn dispatch<R>(
        &self,
        make: impl FnOnce(oneshot::Sender<ComfortResult<R>>) -> SqliteCmd,
    ) -> ComfortResult<R> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx.try_send(make(reply_tx)).map_err(|err| match err {
            mpsc::error::TrySendError::Full(_) => ComfortError::overloaded("SQLite queue full"),
            mpsc::error::TrySendError::Closed(_) => ComfortError::shutdown("SQLite worker stopped"),
        })?;
        reply_rx
            .await
            .map_err(|_| ComfortError::shutdown("SQLite worker dropped response"))?
    }
}

impl KeyValueStore for SqliteStorage {
    fn get<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, ComfortResult<Option<(Bytes, VersionToken)>>> {
        Box::pin(async move {
            comfort_storage::validate_namespace_key(namespace, key)?;
            let ns = namespace.to_owned();
            let k = key.to_owned();
            self.dispatch(|reply| SqliteCmd::KvGet {
                namespace: ns,
                key: k,
                reply,
            })
            .await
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
            let ns = namespace.to_owned();
            let k = key.to_owned();
            self.dispatch(|reply| SqliteCmd::KvPutCas {
                actor,
                namespace: ns,
                key: k,
                value,
                expected: expected_version,
                reply,
            })
            .await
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
            let ns = namespace.to_owned();
            let k = key.to_owned();
            self.dispatch(|reply| SqliteCmd::KvDelete {
                actor,
                namespace: ns,
                key: k,
                reply,
            })
            .await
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
            let ns = namespace.to_owned();
            let p = prefix.to_owned();
            self.dispatch(|reply| SqliteCmd::KvList {
                namespace: ns,
                prefix: p,
                limit,
                reply,
            })
            .await
        })
    }
}

impl EconomyLedger for SqliteStorage {
    fn balance(&self, account: AccountId) -> BoxFuture<'_, ComfortResult<u64>> {
        Box::pin(async move {
            let account_id = i64::try_from(account.get())
                .map_err(|_| ComfortError::validation("account ID exceeds SQLite i64"))?;
            self.dispatch(|reply| SqliteCmd::Balance { account_id, reply })
                .await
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
            comfort_storage::validate_reason(reason)?;
            let r = reason.to_owned();
            self.dispatch(|reply| SqliteCmd::EconomyMutate {
                actor,
                kind: "credit",
                from: None,
                to: Some(to_account),
                amount,
                idem: idempotency_key,
                reason: r,
                reply,
            })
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
            comfort_storage::validate_reason(reason)?;
            let r = reason.to_owned();
            self.dispatch(|reply| SqliteCmd::EconomyMutate {
                actor,
                kind: "debit",
                from: Some(from_account),
                to: None,
                amount,
                idem: idempotency_key,
                reason: r,
                reply,
            })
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
            comfort_storage::validate_reason(reason)?;
            let r = reason.to_owned();
            self.dispatch(|reply| SqliteCmd::EconomyMutate {
                actor,
                kind: "transfer",
                from: Some(from_account),
                to: Some(to_account),
                amount,
                idem: idempotency_key,
                reason: r,
                reply,
            })
            .await
        })
    }

    fn recent_audits(&self, limit: usize) -> BoxFuture<'_, ComfortResult<Vec<StorageAuditEntry>>> {
        Box::pin(async move {
            self.dispatch(|reply| SqliteCmd::RecentAudits { limit, reply })
                .await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sqlite_recovers_committed_transfer_and_discards_killed_transaction() {
        const CHILD_DB: &str = "COMFORT_SQLITE_KILL_TEST_PATH";
        let sender = AccountId::new(101).expect("sender");
        let recipient = AccountId::new(102).expect("recipient");
        let transfer_key = || IdempotencyKey::parse("kill-test-transfer").expect("key");

        if let Some(path) = std::env::var_os(CHILD_DB) {
            let path = std::path::PathBuf::from(path);
            let store = SqliteStorage::open(&path, 8).expect("open writer");
            store
                .credit(
                    StorageActor::System,
                    sender,
                    100,
                    IdempotencyKey::parse("kill-test-credit").expect("key"),
                    "seed",
                )
                .await
                .expect("commit seed");
            store
                .transfer(
                    StorageActor::System,
                    sender,
                    recipient,
                    25,
                    transfer_key(),
                    "transfer",
                )
                .await
                .expect("commit transfer");

            let mut conn = Connection::open(&path).expect("open independent writer");
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .expect("open transaction");
            tx.execute(
                "UPDATE comfort_balances SET balance = 0 WHERE account_id = 101",
                [],
            )
            .expect("stage uncommitted update");
            std::fs::write(path.with_extension("ready"), []).expect("signal transaction is open");
            loop {
                std::thread::park();
            }
        }

        let dir = std::env::temp_dir().join(format!("comfort_sqlite_kill_{}", std::process::id()));
        std::fs::create_dir(&dir).expect("new temporary directory");
        let path = dir.join("state.db");
        let mut child =
            std::process::Command::new(std::env::current_exe().expect("test executable"))
                .args([
                    "--exact",
                    "tests::sqlite_recovers_committed_transfer_and_discards_killed_transaction",
                ])
                .env(CHILD_DB, &path)
                .stdout(std::process::Stdio::null())
                .spawn()
                .expect("run SQLite writer");
        let ready = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !path.with_extension("ready").exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        let terminated = child.kill();
        let status = child.wait().expect("reap writer");
        ready.expect("write reached the test deadline");
        terminated.expect("force writer termination");
        assert!(!status.success());

        let store = SqliteStorage::open(&path, 8).expect("recover SQLite WAL");
        let receipt = store
            .transfer(
                StorageActor::System,
                sender,
                recipient,
                25,
                transfer_key(),
                "retry",
            )
            .await
            .expect("replay committed transfer");
        assert!(receipt.replayed);
        assert_eq!(store.balance(sender).await.expect("sender balance"), 75);
        assert_eq!(
            store.balance(recipient).await.expect("recipient balance"),
            25
        );
        assert_eq!(
            store
                .recent_audits(10)
                .await
                .expect("commit audit trail")
                .len(),
            2
        );
        let backup_path = dir.join("restored.db");
        {
            let conn = Connection::open(&path).expect("open backup source");
            conn.execute(
                "VACUUM INTO ?1",
                [backup_path.to_str().expect("backup path")],
            )
            .expect("create consistent database backup");
        }
        let restored = SqliteStorage::open(&backup_path, 8).expect("reopen SQLite backup");
        let recovered_receipt = restored
            .transfer(
                StorageActor::System,
                sender,
                recipient,
                25,
                transfer_key(),
                "retry backup",
            )
            .await
            .expect("replay from backup");
        assert!(recovered_receipt.replayed);
        assert_eq!(
            restored
                .balance(sender)
                .await
                .expect("restored sender balance"),
            75
        );
        assert_eq!(
            restored
                .balance(recipient)
                .await
                .expect("restored recipient balance"),
            25
        );
        drop(restored);
        drop(store);

        for attempt in 0..20 {
            let result = std::fs::remove_dir_all(&dir);
            if result.is_ok() {
                break;
            }
            if attempt == 19 {
                result.expect("clean up SQLite fixture");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn corrupt_revision_balance_or_receipt_fails_closed() {
        let mut conn = Connection::open_in_memory().unwrap();
        SqliteStorage::init_connection(&mut conn).unwrap();
        let account = AccountId::new(1).unwrap();
        let key = IdempotencyKey::parse("seed").unwrap();
        SqliteStorage::exec_economy_tx(
            &mut conn,
            StorageActor::System,
            "credit",
            None,
            Some(account),
            10,
            key.clone(),
            "seed",
        )
        .unwrap();
        conn.execute_batch(
            "UPDATE comfort_receipts SET tx_seq=99;
          INSERT INTO comfort_kv VALUES ('state','a',X'01',-1);
          PRAGMA ignore_check_constraints=ON;
          INSERT INTO comfort_balances VALUES (2,-1);
          PRAGMA ignore_check_constraints=OFF;",
        )
        .unwrap();
        let db = SqliteStorage::from_connection(conn, 16).unwrap();
        assert!(db
            .credit(StorageActor::System, account, 10, key, "retry")
            .await
            .is_err());
        assert_eq!(db.balance(account).await.unwrap(), 10);
        let other = AccountId::new(2).unwrap();
        assert!(db.balance(other).await.is_err());
        assert!(db
            .transfer(
                StorageActor::System,
                account,
                other,
                1,
                IdempotencyKey::parse("transfer").unwrap(),
                "transfer"
            )
            .await
            .is_err());
        assert_eq!(db.balance(account).await.unwrap(), 10);
        assert!(db.get("state", "a").await.is_err());
        assert!(db
            .put_cas(
                StorageActor::System,
                "state",
                "a",
                Bytes::new(),
                Some(VersionToken::INITIAL)
            )
            .await
            .is_err());
    }

    #[tokio::test]
    async fn sqlite_cas_and_atomic_transfer_preserve_invariants() {
        let db = SqliteStorage::open_in_memory(64).expect("open sqlite");
        let v1 = db
            .put_cas(
                StorageActor::System,
                "players",
                "acct:1",
                Bytes::from_static(b"{\"hp\":100}"),
                Some(VersionToken::INITIAL),
            )
            .await
            .expect("insert");
        assert_eq!(v1, VersionToken(1));

        let a1 = AccountId::new(10).expect("a1");
        let a2 = AccountId::new(20).expect("a2");
        db.credit(
            StorageActor::System,
            a1,
            1500,
            IdempotencyKey::parse("sql-seed-1").expect("k"),
            "bootstrap",
        )
        .await
        .expect("credit");

        let tx1 = db
            .transfer(
                StorageActor::Player { account_id: a1 },
                a1,
                a2,
                500,
                IdempotencyKey::parse("sql-tx-1").expect("k"),
                "trade",
            )
            .await
            .expect("transfer");
        assert!(!tx1.replayed);

        let tx1_retry = db
            .transfer(
                StorageActor::Player { account_id: a1 },
                a1,
                a2,
                500,
                IdempotencyKey::parse("sql-tx-1").expect("k"),
                "trade",
            )
            .await
            .expect("retry");
        assert!(tx1_retry.replayed);
        let mismatch = db
            .transfer(
                StorageActor::Player { account_id: a1 },
                a1,
                a2,
                501,
                IdempotencyKey::parse("sql-tx-1").expect("key"),
                "trade",
            )
            .await
            .expect_err("changed amount with an existing key");
        assert_eq!(mismatch.kind(), comfort_core::ErrorKind::Conflict);
        let out_of_range = AccountId::new(u64::MAX).expect("nonzero ID");
        assert_eq!(
            db.balance(out_of_range)
                .await
                .expect_err("SQLite account domain")
                .kind(),
            comfort_core::ErrorKind::Validation,
        );
        assert_eq!(db.balance(a1).await.expect("b1"), 1000);
        assert_eq!(db.balance(a2).await.expect("b2"), 500);
    }
}
