#![forbid(unsafe_code)]
//! # `comfort-storage`
//!
//! Persistence contracts, optimistic concurrency control, idempotent double-entry economy ledger,
//! actor authorization, audit logging, and SHA-256 checksummed Write-Ahead Log (WAL) crash recovery.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::future::Future;
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use bytes::Bytes;
use comfort_core::{AccountId, ComfortError, ComfortResult, IdempotencyKey, VersionToken};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Boxed `Send` future type enabling dynamic dispatch (`Arc<dyn KeyValueStore>`) without proc-macros.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Authenticated principal executing a storage or economy operation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StorageActor {
    /// Trusted internal engine authority (quest rewards, system settlement).
    System,
    /// Authenticated operator/administrator with explicit audit subject.
    Admin {
        /// Redacted/pseudonymous operator ID.
        subject: String,
    },
    /// Authenticated player acting on their own resources.
    Player {
        /// Player's persistent account ID.
        account_id: AccountId,
    },
}

impl StorageActor {
    /// Verifies permission to mint (`credit`) currency into an account.
    pub fn authorize_credit(&self) -> ComfortResult<()> {
        match self {
            Self::System | Self::Admin { .. } => Ok(()),
            Self::Player { .. } => Err(ComfortError::forbidden(
                "player actors are forbidden from minting currency",
            )),
        }
    }

    /// Verifies permission to debit or transfer out of `source_account`.
    pub fn authorize_debit(&self, source_account: AccountId) -> ComfortResult<()> {
        match self {
            Self::System | Self::Admin { .. } => Ok(()),
            Self::Player { account_id } if *account_id == source_account => Ok(()),
            Self::Player { .. } => Err(ComfortError::forbidden(
                "player actor cannot debit another player's account",
            )),
        }
    }
}

/// Immutable receipt returned by an executed (or idempotently replayed) economy mutation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerReceipt {
    /// Monotonic ledger sequence ID.
    pub tx_seq: u64,
    /// Caller's idempotency key.
    pub idempotency_key: IdempotencyKey,
    /// Operation type (`credit`, `debit`, `transfer`).
    pub kind: String,
    /// Optional debited source account.
    pub from_account: Option<AccountId>,
    /// Optional credited destination account.
    pub to_account: Option<AccountId>,
    /// Positive integer amount transferred/mutated.
    pub amount: u64,
    /// Post-transaction balance of `from_account`, if applicable.
    pub from_balance_after: Option<u64>,
    /// Post-transaction balance of `to_account`, if applicable.
    pub to_balance_after: Option<u64>,
    /// UNIX timestamp in milliseconds.
    pub timestamp_ms: u64,
    /// True when returned from idempotency cache on a duplicate request.
    pub replayed: bool,
}

/// Error returned when an idempotency key is known to have been used but its receipt
/// has aged out of the bounded replay window (`ErrorKind::Conflict`, non-retryable as-is).
pub const IDEMPOTENCY_KEY_EXPIRED: &str =
    "idempotency key already committed; reconcile expired receipt before any new operation";

impl LedgerReceipt {
    /// Marks a receipt as replayed if the retry matches the committed operation.
    ///
    /// Storage adapters should authorize the caller before loading the receipt. Validate a retry
    /// before returning a cached response to prevent a reused key from referring to another transfer.
    ///
    /// ```
    /// # use comfort_core::{AccountId, ComfortResult};
    /// # use comfort_storage::LedgerReceipt;
    /// # fn retry(receipt: LedgerReceipt, recipient: AccountId) -> ComfortResult<LedgerReceipt> {
    /// receipt.into_replay("credit", None, Some(recipient), 25)
    /// # }
    /// ```
    pub fn into_replay(
        mut self,
        kind: &str,
        from: Option<AccountId>,
        to: Option<AccountId>,
        amount: u64,
    ) -> ComfortResult<Self> {
        if self.kind != kind
            || self.from_account != from
            || self.to_account != to
            || self.amount != amount
        {
            return Err(ComfortError::conflict(
                "idempotency key already used for another operation",
            ));
        }
        self.replayed = true;
        Ok(self)
    }
}

/// Immutable audit record emitted for sensitive storage and economy mutations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageAuditEntry {
    /// Timestamp (ms).
    pub timestamp_ms: u64,
    /// Executing actor.
    pub actor: StorageActor,
    /// Operation slug (`economy.credit`, `economy.debit`, `economy.transfer`, `kv.put`, `kv.delete`).
    pub action: String,
    /// Resource identifier (`acct:42`, `world:SPAWN`, etc.).
    pub resource: String,
    /// Associated idempotency key if applicable.
    pub idempotency_key: Option<String>,
    /// Integrity digest (SHA-256 hex prefix) over receipt/payload.
    pub digest_hex: String,
}

/// Object-safe async key-value store with optimistic concurrency (`VersionToken`).
pub trait KeyValueStore: Send + Sync {
    /// Fetches `(payload, version)` for `(namespace, key)`.
    fn get<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, ComfortResult<Option<(Bytes, VersionToken)>>>;

    /// Inserts or updates `(namespace, key)` using Compare-And-Swap (`expected_version`).
    /// Treat tokens as opaque and key-scoped. WAL revisions can skip numbers after
    /// deletion. Refresh all cached versions when migrating a legacy store.
    fn put_cas<'a>(
        &'a self,
        actor: StorageActor,
        namespace: &'a str,
        key: &'a str,
        value: Bytes,
        expected_version: Option<VersionToken>,
    ) -> BoxFuture<'a, ComfortResult<VersionToken>>;

    /// Deletes `(namespace, key)`, returning `true` if a record existed.
    fn delete<'a>(
        &'a self,
        actor: StorageActor,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, ComfortResult<bool>>;

    /// Lists up to `limit` keys in `namespace` matching `prefix` in lexicographical order.
    fn list_keys<'a>(
        &'a self,
        namespace: &'a str,
        prefix: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, ComfortResult<Vec<String>>>;
}

/// Object-safe async double-entry/atomic economy ledger with idempotency and authorization guards.
pub trait EconomyLedger: Send + Sync {
    /// Queries the current integer balance of `account`.
    fn balance(&self, account: AccountId) -> BoxFuture<'_, ComfortResult<u64>>;

    /// Credits (mints) `amount` (`> 0`) into `to_account`. Requires `System` or `Admin` actor.
    fn credit<'a>(
        &'a self,
        actor: StorageActor,
        to_account: AccountId,
        amount: u64,
        idempotency_key: IdempotencyKey,
        reason: &'a str,
    ) -> BoxFuture<'a, ComfortResult<LedgerReceipt>>;

    /// Debits (burns/spends) `amount` (`> 0`) from `from_account`, failing on insufficient funds.
    fn debit<'a>(
        &'a self,
        actor: StorageActor,
        from_account: AccountId,
        amount: u64,
        idempotency_key: IdempotencyKey,
        reason: &'a str,
    ) -> BoxFuture<'a, ComfortResult<LedgerReceipt>>;

    /// Atomically transfers `amount` (`> 0`) from `from_account` to `to_account`.
    fn transfer<'a>(
        &'a self,
        actor: StorageActor,
        from_account: AccountId,
        to_account: AccountId,
        amount: u64,
        idempotency_key: IdempotencyKey,
        reason: &'a str,
    ) -> BoxFuture<'a, ComfortResult<LedgerReceipt>>;

    /// Returns recent storage/economy audit entries (up to `limit`).
    fn recent_audits(&self, limit: usize) -> BoxFuture<'_, ComfortResult<Vec<StorageAuditEntry>>>;
}

/// Shared key bounds applied before copying into a storage worker.
pub fn validate_namespace_key(namespace: &str, key: &str) -> ComfortResult<()> {
    if namespace.is_empty() || namespace.len() > 64 {
        return Err(ComfortError::validation("namespace length must be 1..=64"));
    }
    if key.is_empty() || key.len() > 256 {
        return Err(ComfortError::validation("key length must be 1..=256"));
    }
    Ok(())
}

/// Validates the reason byte budget before queueing a ledger command.
pub fn validate_reason(reason: &str) -> ComfortResult<()> {
    if reason.len() > 4096 {
        return Err(ComfortError::limit_exceeded(
            "ledger reason exceeds 4096 bytes",
        ));
    }
    Ok(())
}

// Directory durability is distinct from syncing the WAL's data blocks.
fn sync_wal_parent(path: &Path) -> ComfortResult<()> {
    #[cfg(unix)]
    {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        File::open(parent)
            .and_then(|dir| dir.sync_all())
            .map_err(|e| ComfortError::storage(format!("WAL parent sync failed: {e}")))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn private_file() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.read(true).write(true);
    options
}

const MAX_LINE: usize = 8 * 1024 * 1024;

fn short_sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum WalRecordPayload {
    // 1.6 checkpoint extension. Older readers must reject this generation.
    KvVersionFloor {
        retired: u64,
    },
    KvPut {
        actor: StorageActor,
        namespace: String,
        key: String,
        value_b64: String,
        version: VersionToken,
    },
    KvDelete {
        actor: StorageActor,
        namespace: String,
        key: String,
    },
    EconomyTx {
        actor: StorageActor,
        receipt: LedgerReceipt,
        reason: String,
    },
    /// A live balance with no retained receipt. Never occupies a caller's key.
    BalanceCheckpoint {
        account: AccountId,
        balance: u64,
    },
    /// Durable idempotency index entry for keys whose receipt aged out of the replay cache.
    /// Replayed verbatim so the key remains rejected after restart or compaction (N-01).
    IdempotencyMarker {
        idempotency_key: IdempotencyKey,
        tx_seq: u64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct WalEnvelope {
    seq: u64,
    sha256: String,
    payload_json: String,
}

#[derive(Debug, Default)]
struct CoreState {
    kv: BTreeMap<(String, String), (Bytes, VersionToken)>,
    balances: HashMap<AccountId, u64>,
    /// Durable, append-only idempotency index: every committed key with its WAL sequence.
    /// Survives receipt-cache eviction so stale retries can never re-execute (N-01).
    idempotency_seq: HashMap<IdempotencyKey, u64>,
    max_idempotency_keys: usize,
    receipts: HashMap<IdempotencyKey, LedgerReceipt>,
    receipt_order: VecDeque<IdempotencyKey>,
    audits: VecDeque<StorageAuditEntry>,
    next_tx_seq: u64,
    next_wal_seq: u64,
    retired_version: u64,
    wal_file: Option<File>,
    wal_bytes: u64,
    max_wal_bytes: Option<u64>,
    wal_write_failed: bool,
    #[cfg(test)]
    inject_partial_write_bytes: Option<usize>,
}

const MAX_CACHED_RECEIPTS: usize = 32_768;
const MAX_CACHED_AUDITS: usize = 8_192;
const DEFAULT_MAX_IDEMPOTENCY_KEYS: usize = 1_048_576;

impl CoreState {
    fn record_audit(&mut self, entry: StorageAuditEntry) {
        if self.audits.len() >= MAX_CACHED_AUDITS {
            self.audits.pop_front();
        }
        self.audits.push_back(entry);
    }

    fn record_receipt(&mut self, receipt: LedgerReceipt) {
        self.idempotency_seq
            .insert(receipt.idempotency_key.clone(), receipt.tx_seq);
        if self.receipts.len() >= MAX_CACHED_RECEIPTS {
            if let Some(oldest) = self.receipt_order.pop_front() {
                self.receipts.remove(&oldest);
            }
        }
        self.receipt_order
            .push_back(receipt.idempotency_key.clone());
        self.receipts
            .insert(receipt.idempotency_key.clone(), receipt);
    }

    // Never discard a spent key to make room for a fresh transaction.
    fn check_key_capacity(&self, key: &IdempotencyKey) -> ComfortResult<()> {
        if self.idempotency_seq.len() >= self.max_idempotency_keys
            && !self.idempotency_seq.contains_key(key)
        {
            return Err(ComfortError::limit_exceeded(
                "idempotency index full; increase max_idempotency_keys before retrying",
            ));
        }
        Ok(())
    }

    fn require_fresh_key(&self, key: &IdempotencyKey) -> ComfortResult<()> {
        if self.idempotency_seq.contains_key(key) {
            return Err(ComfortError::conflict(IDEMPOTENCY_KEY_EXPIRED));
        }
        self.check_key_capacity(key)
    }

    fn encode_wal_line(seq: u64, payload: &WalRecordPayload) -> ComfortResult<Vec<u8>> {
        let payload_json = serde_json::to_string(payload)
            .map_err(|e| ComfortError::storage(format!("WAL serialize failed: {e}")))?;
        let digest = Sha256::digest(payload_json.as_bytes());
        let mut sha_hex = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write as _;
            let _ = write!(sha_hex, "{b:02x}");
        }
        let env = WalEnvelope {
            seq,
            sha256: sha_hex,
            payload_json,
        };
        let mut line = serde_json::to_vec(&env)
            .map_err(|e| ComfortError::storage(format!("WAL envelope encode failed: {e}")))?;
        line.push(b'\n');
        if line.len() > MAX_LINE {
            return Err(ComfortError::limit_exceeded("WAL frame exceeds 8 MiB"));
        }
        Ok(line)
    }

    fn append_wal(&mut self, payload: &WalRecordPayload) -> ComfortResult<()> {
        if self.wal_write_failed {
            return Err(ComfortError::storage(
                "WAL write failed previously; reopen storage",
            ));
        }
        if self.wal_file.is_none() {
            return Ok(());
        }
        let seq = self
            .next_wal_seq
            .checked_add(1)
            .ok_or_else(|| ComfortError::storage("WAL sequence exhausted"))?;
        let line = Self::encode_wal_line(seq, payload)?;
        let line_len = u64::try_from(line.len()).unwrap_or(u64::MAX);
        if let Some(limit) = self.max_wal_bytes {
            let projected = self.wal_bytes.saturating_add(line_len);
            if projected > limit {
                return Err(ComfortError::limit_exceeded(format!(
                    "WAL byte budget exceeded ({projected} > {limit} bytes); compact or expand storage"
                )));
            }
        }
        let Some(file) = self.wal_file.as_mut() else {
            return Ok(());
        };
        #[cfg(test)]
        if let Some(partial_len) = self.inject_partial_write_bytes.take() {
            let clamped = partial_len.min(line.len().saturating_sub(1));
            let _ = file.write_all(&line[..clamped]);
            let _ = file.sync_data();
            self.wal_bytes = self
                .wal_bytes
                .saturating_add(u64::try_from(clamped).unwrap_or(0));
            self.wal_write_failed = true;
            return Err(ComfortError::storage(
                "WAL commit failed: No space left on device (simulated partial write)",
            ));
        }
        if let Err(err) = file.write_all(&line).and_then(|()| file.sync_data()) {
            self.wal_write_failed = true;
            return Err(ComfortError::storage(format!("WAL commit failed: {err}")));
        }
        self.wal_bytes = self.wal_bytes.saturating_add(line_len);
        self.next_wal_seq = seq;
        Ok(())
    }

    fn apply_replayed_payload(&mut self, payload: WalRecordPayload) -> ComfortResult<()> {
        match payload {
            WalRecordPayload::KvVersionFloor { retired } => {
                self.retired_version = self.retired_version.max(retired);
            }
            WalRecordPayload::KvPut {
                actor,
                namespace,
                key,
                value_b64,
                version,
            } => {
                let raw = base64::engine::general_purpose::STANDARD
                    .decode(value_b64)
                    .map_err(|e| ComfortError::storage(format!("corrupt WAL base64: {e}")))?;
                let digest = short_sha256_hex(&raw);
                self.kv.insert(
                    (namespace.clone(), key.clone()),
                    (Bytes::from(raw), version),
                );
                self.record_audit(StorageAuditEntry {
                    timestamp_ms: 0,
                    actor,
                    action: "kv.put".into(),
                    resource: format!("{namespace}:{key}"),
                    idempotency_key: None,
                    digest_hex: digest,
                });
            }
            WalRecordPayload::KvDelete {
                actor,
                namespace,
                key,
            } => {
                if let Some((_, version)) = self.kv.remove(&(namespace.clone(), key.clone())) {
                    self.retired_version = self.retired_version.max(version.0);
                }
                self.record_audit(StorageAuditEntry {
                    timestamp_ms: 0,
                    actor,
                    action: "kv.delete".into(),
                    resource: format!("{namespace}:{key}"),
                    idempotency_key: None,
                    digest_hex: "deleted".into(),
                });
            }
            WalRecordPayload::EconomyTx {
                actor,
                receipt,
                reason,
            } => {
                self.require_fresh_key(&receipt.idempotency_key)?;
                if let (Some(from), Some(bal)) = (receipt.from_account, receipt.from_balance_after)
                {
                    self.balances.insert(from, bal);
                }
                if let (Some(to), Some(bal)) = (receipt.to_account, receipt.to_balance_after) {
                    self.balances.insert(to, bal);
                }
                self.next_tx_seq = self.next_tx_seq.max(receipt.tx_seq);
                let digest = short_sha256_hex(reason.as_bytes());
                self.record_audit(StorageAuditEntry {
                    timestamp_ms: receipt.timestamp_ms,
                    actor,
                    action: format!("economy.{}", receipt.kind),
                    resource: format!(
                        "from={:?},to={:?}",
                        receipt.from_account, receipt.to_account
                    ),
                    idempotency_key: Some(receipt.idempotency_key.to_string()),
                    digest_hex: digest,
                });
                self.record_receipt(receipt);
            }
            WalRecordPayload::BalanceCheckpoint { account, balance } => {
                self.balances.insert(account, balance);
            }
            WalRecordPayload::IdempotencyMarker {
                idempotency_key,
                tx_seq,
            } => {
                self.require_fresh_key(&idempotency_key)?;
                self.next_tx_seq = self.next_tx_seq.max(tx_seq);
                self.idempotency_seq
                    .entry(idempotency_key)
                    .and_modify(|existing| *existing = (*existing).min(tx_seq))
                    .or_insert(tx_seq);
            }
        }
        Ok(())
    }
}

/// Built-in durable SHA-256 Write-Ahead Log (`WalStorage`) and zero-setup in-memory storage engine.
#[derive(Debug)]
pub struct WalStorage {
    path: Option<PathBuf>,
    recovered_records: usize,
    discarded_corrupt_tail: usize,
    maintenance: Arc<tokio::sync::Semaphore>,
    state: Mutex<CoreState>,
}

impl WalStorage {
    /// Creates an ephemeral in-memory store limited to 1,048,576 distinct ledger keys.
    pub fn in_memory() -> Self {
        Self {
            path: None,
            recovered_records: 0,
            discarded_corrupt_tail: 0,
            maintenance: Arc::new(tokio::sync::Semaphore::new(1)),
            state: Mutex::new(CoreState {
                max_idempotency_keys: DEFAULT_MAX_IDEMPOTENCY_KEYS,
                ..CoreState::default()
            }),
        }
    }

    /// Opens or creates a crash-recoverable SHA-256 checksummed WAL file on disk.
    ///
    /// Holds an exclusive file lock while the store is open. An incomplete final JSON
    /// record is removed before writes resume. A complete corrupt record fails recovery.
    pub fn open_wal(path: impl AsRef<Path>) -> ComfortResult<Self> {
        Self::open_wal_with_limits(path, None, DEFAULT_MAX_IDEMPOTENCY_KEYS)
    }

    /// Opens or creates a crash-recoverable WAL file enforcing a hard on-disk byte ceiling (`max_wal_bytes`).
    ///
    /// Appends that would push the WAL file past `max_wal_bytes` fail closed with
    /// [`ComfortError`] (`LimitExceeded`) before mutating in-memory state or writing partial bytes.
    pub fn open_wal_with_max_bytes(
        path: impl AsRef<Path>,
        max_wal_bytes: u64,
    ) -> ComfortResult<Self> {
        Self::open_wal_with_limits(path, Some(max_wal_bytes), DEFAULT_MAX_IDEMPOTENCY_KEYS)
    }

    /// Opens a WAL with an optional byte ceiling and an explicit lifetime ledger key budget.
    /// The other constructors allow 1,048,576 distinct keys. Compaction preserves spent
    /// keys. At capacity existing receipts can replay, but new mutations fail before append.
    /// Reopening with a smaller budget than the recorded key count fails without truncation.
    ///
    /// ```no_run
    /// use comfort_storage::WalStorage;
    /// let store = WalStorage::open_wal_with_limits("state.wal", Some(64 << 20), 100_000)?;
    /// # Ok::<(), comfort_core::ComfortError>(())
    /// ```
    pub fn open_wal_with_limits(
        path: impl AsRef<Path>,
        max_wal_bytes: Option<u64>,
        max_idempotency_keys: usize,
    ) -> ComfortResult<Self> {
        if max_wal_bytes.is_some_and(|limit| limit < 512) {
            return Err(ComfortError::config("max_wal_bytes must be >= 512"));
        }
        if max_idempotency_keys == 0 {
            return Err(ComfortError::config(
                "max_idempotency_keys must be positive",
            ));
        }
        let wal_path = path.as_ref().to_path_buf();
        if let Some(parent) = wal_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    ComfortError::storage(format!("failed creating WAL parent dir: {e}"))
                })?;
            }
        }

        let mut core = CoreState {
            max_wal_bytes,
            max_idempotency_keys,
            ..CoreState::default()
        };
        let mut recovered = 0usize;
        let mut discarded_tail = 0usize;

        let mut file = private_file()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&wal_path)
            .map_err(|err| ComfortError::storage(format!("failed opening WAL: {err}")))?;
        file.try_lock()
            .map_err(|err| ComfortError::storage(format!("failed locking WAL: {err}")))?;

        sync_wal_parent(&wal_path)?;
        let mut reader = BufReader::new(&file);
        let mut line = Vec::new();
        let mut offset = 0u64;
        let mut needs_separator = false;
        loop {
            line.clear();
            let read = reader
                .by_ref()
                .take(MAX_LINE as u64 + 1)
                .read_until(b'\n', &mut line)
                .map_err(|err| ComfortError::storage(format!("failed reading WAL: {err}")))?;
            if read > MAX_LINE
                || max_wal_bytes.is_some_and(|cap| offset.saturating_add(read as u64) > cap)
            {
                return Err(ComfortError::limit_exceeded("WAL exceeds recovery budget"));
            }
            if read == 0 {
                break;
            }
            needs_separator = !line.ends_with(b"\n");
            if !line.iter().all(u8::is_ascii_whitespace) {
                let env: WalEnvelope = match serde_json::from_slice(&line) {
                    Ok(env) => env,
                    Err(err) if needs_separator && err.is_eof() => {
                        discarded_tail = 1;
                        break;
                    }
                    Err(err) => {
                        return Err(ComfortError::storage(format!(
                            "invalid WAL record at byte {offset}: {err}"
                        )))
                    }
                };
                let digest = Sha256::digest(env.payload_json.as_bytes());
                let mut actual_hex = String::with_capacity(64);
                for b in digest {
                    use std::fmt::Write as _;
                    let _ = write!(actual_hex, "{b:02x}");
                }
                if actual_hex != env.sha256 {
                    return Err(ComfortError::storage(format!(
                        "WAL SHA-256 mismatch at seq {}",
                        env.seq
                    )));
                }
                let payload: WalRecordPayload = serde_json::from_str(&env.payload_json)
                    .map_err(|err| ComfortError::storage(format!("invalid WAL payload: {err}")))?;
                if core.next_wal_seq.checked_add(1) != Some(env.seq) {
                    return Err(ComfortError::storage("non-contiguous WAL sequence"));
                }
                core.next_wal_seq = env.seq;
                core.apply_replayed_payload(payload)?;
                recovered += 1;
            }
            offset += read as u64;
        }

        if needs_separator && discarded_tail == 0 && max_wal_bytes.is_some_and(|cap| offset >= cap)
        {
            return Err(ComfortError::limit_exceeded("no room for WAL separator"));
        }
        let mut final_bytes = offset;
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| {
                if discarded_tail != 0 {
                    file.set_len(offset)?;
                    file.sync_data()?;
                } else if needs_separator {
                    file.write_all(b"\n")?;
                    file.sync_data()?;
                    final_bytes = final_bytes.saturating_add(1);
                }
                Ok(())
            })
            .map_err(|err| ComfortError::storage(format!("failed repairing WAL end: {err}")))?;
        core.wal_bytes = final_bytes;
        core.wal_file = Some(file);

        Ok(Self {
            path: Some(wal_path),
            recovered_records: recovered,
            discarded_corrupt_tail: discarded_tail,
            maintenance: Arc::new(tokio::sync::Semaphore::new(1)),
            state: Mutex::new(core),
        })
    }

    /// Remaining distinct ledger operations before the retained key cap.
    /// Compaction preserves spent keys. Replays do not consume capacity.
    pub fn remaining_idempotency_keys(&self) -> usize {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .max_idempotency_keys
            .saturating_sub(guard.idempotency_seq.len())
    }

    /// Current durable WAL byte length on disk (`0` for in-memory instances).
    pub fn wal_bytes(&self) -> u64 {
        let guard = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.wal_bytes
    }

    /// Copies the locked WAL to a new private file and verifies replay against live state.
    /// Run on a maintenance worker with writers paused and space for a second state in RAM.
    /// Use a trusted directory. Only a successful return makes the file a usable backup.
    /// A crash may leave an incomplete file. Protect the returned SHA-256 separately.
    ///
    /// ```
    /// # let dir = tempfile::tempdir().unwrap();
    /// let store = comfort_storage::WalStorage::open_wal(dir.path().join("live"))?;
    /// let digest = store.backup_verified(dir.path().join("backup"))?;
    /// assert_eq!(digest.len(), 64);
    /// # Ok::<(),comfort_core::ComfortError>(())
    /// ```
    pub fn backup_verified(&self, destination: impl AsRef<Path>) -> ComfortResult<String> {
        self.backup_with_writer(destination.as_ref(), |file, bytes| file.write_all(bytes))
    }

    fn backup_with_writer(
        &self,
        path: &Path,
        mut write_chunk: impl FnMut(&mut File, &[u8]) -> std::io::Result<()>,
    ) -> ComfortResult<String> {
        let mut live = self
            .state
            .lock()
            .map_err(|_| ComfortError::storage("storage lock poisoned"))?;
        if live.wal_write_failed {
            return Err(ComfortError::storage("reopen failed WAL before backup"));
        }
        let io_error = |e: std::io::Error| ComfortError::storage(format!("WAL backup failed: {e}"));
        let input = live
            .wal_file
            .as_ref()
            .ok_or_else(|| ComfortError::config("backup requires WAL"))?;
        if input.metadata().map_err(io_error)?.len() != live.wal_bytes {
            return Err(ComfortError::storage("unexpected WAL length"));
        }
        let mut output = private_file()
            .create_new(true)
            .write(true)
            .open(path)
            .map_err(io_error)?;
        let result = (|| {
            let mut hash = Sha256::new();
            let mut buffer = [0; 16384];
            // Windows excludes reads through other handles while the WAL is locked.
            // Restore the append cursor even if the destination ran out of space.
            let end = live.wal_bytes;
            let input = live.wal_file.as_mut().expect("checked under lock");
            let copied = (|| -> std::io::Result<()> {
                input.rewind()?;
                let mut remaining = end;
                while remaining > 0 {
                    let n = remaining.min(buffer.len() as u64) as usize;
                    input.read_exact(&mut buffer[..n])?;
                    write_chunk(&mut output, &buffer[..n])?;
                    hash.update(&buffer[..n]);
                    remaining -= n as u64;
                }
                Ok(())
            })();
            if let Err(err) = input.seek(SeekFrom::Start(end)) {
                live.wal_write_failed = true;
                return Err(io_error(err));
            }
            copied.map_err(io_error)?;
            output.sync_all().map_err(io_error)?;
            drop(output);
            let restored =
                Self::open_wal_with_limits(path, live.max_wal_bytes, live.max_idempotency_keys)?;
            let mut copy = restored
                .state
                .lock()
                .map_err(|_| ComfortError::storage("backup lock poisoned"))?;
            if copy.wal_bytes != live.wal_bytes
                || copy.next_wal_seq != live.next_wal_seq
                || copy.next_tx_seq != live.next_tx_seq
                || copy.retired_version != live.retired_version
                || copy.kv != live.kv
                || copy
                    .balances
                    .iter()
                    .any(|(k, v)| *live.balances.get(k).unwrap_or(&0) != *v)
                || live
                    .balances
                    .iter()
                    .any(|(k, v)| *copy.balances.get(k).unwrap_or(&0) != *v)
                || copy.receipts != live.receipts
                || copy.receipt_order != live.receipt_order
                || copy.idempotency_seq != live.idempotency_seq
            {
                return Err(ComfortError::storage("WAL backup replay mismatch"));
            }
            let mut check = Sha256::new();
            let verify = copy.wal_file.as_mut().expect("replayed from disk");
            verify.rewind().map_err(io_error)?;
            let mut remaining = end;
            while remaining > 0 {
                let n = remaining.min(buffer.len() as u64) as usize;
                verify.read_exact(&mut buffer[..n]).map_err(io_error)?;
                check.update(&buffer[..n]);
                remaining -= n as u64;
            }
            if verify.metadata().map_err(io_error)?.len() != end {
                return Err(ComfortError::storage("unexpected backup length"));
            }
            // End the temporary replay lock before returning the backup to callers.
            verify.unlock().map_err(io_error)?;
            let digest = hash.finalize();
            if check.finalize() != digest {
                return Err(ComfortError::storage("WAL backup checksum mismatch"));
            }
            let mut hex = String::with_capacity(64);
            for byte in digest {
                use std::fmt::Write as _;
                let _ = write!(hex, "{byte:02x}");
            }
            Ok(hex)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(path);
        }
        result
    }

    /// Atomically checkpoints live KV, account balances, and cached idempotency receipts into a compacted WAL.
    ///
    /// After a KV deletion, the 1.6 checkpoint includes a retired version floor.
    /// Older readers cannot load that checkpoint. Preserve a verified backup before upgrade.
    /// Returns the new WAL byte size. A Unix directory sync failure after
    /// replacement leaves the new file locked and blocks writes until reopen.
    pub fn compact(&self) -> ComfortResult<u64> {
        self.compact_with_sync(sync_wal_parent)
    }

    /// Runs [Self::compact] on the current Tokio runtime's blocking pool.
    /// A store accepts one queued or running background compaction. Another request
    /// returns overload immediately. The writer lock is still held during compaction.
    /// Dropping the awaiting task does not cancel an already started disk operation.
    /// Drain the task at shutdown and reconcile errors before resuming writes.
    ///
    /// ```
    /// # #[tokio::main(flavor="current_thread")]
    /// # async fn main() -> comfort_core::ComfortResult<()> {
    /// let dir = tempfile::tempdir().unwrap();
    /// let store = std::sync::Arc::new(comfort_storage::WalStorage::open_wal(dir.path().join("ledger"))?);
    /// let bytes = store.compact_background().await?;
    /// assert_eq!(bytes, store.wal_bytes());
    /// # Ok(()) }
    /// ```
    pub async fn compact_background(self: &Arc<Self>) -> ComfortResult<u64> {
        let handle = tokio::runtime::Handle::try_current()
            .map_err(|_| ComfortError::config("background compaction requires Tokio"))?;
        let permit = Arc::clone(&self.maintenance)
            .try_acquire_owned()
            .map_err(|_| ComfortError::overloaded("background compaction already pending"))?;
        let store = Arc::clone(self);
        handle
            .spawn_blocking(move || {
                let _permit = permit;
                store.compact()
            })
            .await
            .map_err(|_| ComfortError::storage("background compaction worker failed"))?
    }

    fn compact_with_sync(
        &self,
        sync_parent: impl FnOnce(&Path) -> ComfortResult<()>,
    ) -> ComfortResult<u64> {
        let Some(wal_path) = self.path.as_ref() else {
            return Ok(0);
        };
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if guard.wal_write_failed {
            return Err(ComfortError::storage(
                "cannot compact poisoned WAL handle; reopen storage first",
            ));
        }

        let mut seq = 0u64;
        let mut new_bytes = 0u64;
        // Never truncate an existing sibling, even after a crashed compaction.
        let mut staging = None;
        for slot in 0..16 {
            let mut name = wal_path.as_os_str().to_owned();
            name.push(format!(".compact.{slot}"));
            let path = PathBuf::from(name);
            match private_file()
                .create_new(true)
                .read(true)
                .write(true)
                .open(&path)
            {
                Ok(file) => {
                    staging = Some((path, file));
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return Err(ComfortError::storage(format!(
                        "failed creating compact WAL: {err}"
                    )))
                }
            }
        }
        let (tmp_path, mut tmp_file) =
            staging.ok_or_else(|| ComfortError::storage("all 16 WAL compaction paths occupied"))?;
        // Keep the original locked handle until replacement succeeds. A missing
        // handle is interpreted as in-memory storage by append_wal.
        let mut replace = || -> ComfortResult<()> {
            tmp_file.try_lock().map_err(|e| {
                ComfortError::storage(format!("failed locking compact WAL temp: {e}"))
            })?;
            {
                let mut writer = BufWriter::with_capacity(64 * 1024, &mut tmp_file);
                let mut append = |seq, rec: &WalRecordPayload| -> ComfortResult<()> {
                    let line = CoreState::encode_wal_line(seq, rec)?;
                    new_bytes = new_bytes
                        .checked_add(line.len() as u64)
                        .ok_or_else(|| ComfortError::storage("snapshot size overflow"))?;
                    if guard.max_wal_bytes.is_some_and(|limit| new_bytes > limit) {
                        return Err(ComfortError::limit_exceeded(
                            "compacted WAL exceeds byte budget",
                        ));
                    }
                    writer
                        .write_all(&line)
                        .map_err(|e| ComfortError::storage(format!("snapshot write failed: {e}")))
                };
                if guard.retired_version > 0 {
                    seq += 1;
                    append(
                        seq,
                        &WalRecordPayload::KvVersionFloor {
                            retired: guard.retired_version,
                        },
                    )?;
                }
                for ((namespace, key), (value, version)) in &guard.kv {
                    seq += 1;
                    let rec = WalRecordPayload::KvPut {
                        actor: StorageActor::System,
                        namespace: namespace.clone(),
                        key: key.clone(),
                        value_b64: base64::engine::general_purpose::STANDARD.encode(value),
                        version: *version,
                    };
                    append(seq, &rec)?;
                }

                // Replay receipts in transaction order. Each account's last retained
                // receipt already carries its current balance. Older receipts are immutable.
                let mut receipt_accounts = std::collections::HashSet::new();
                let mut index_keys: Vec<(&IdempotencyKey, u64)> =
                    guard.idempotency_seq.iter().map(|(k, s)| (k, *s)).collect();
                index_keys.sort_by_key(|(_, s)| *s);
                for (key, tx_seq) in index_keys {
                    if let Some(receipt) = guard.receipts.get(key) {
                        receipt_accounts.extend(receipt.from_account);
                        receipt_accounts.extend(receipt.to_account);
                        seq += 1;
                        let rec = WalRecordPayload::EconomyTx {
                            actor: StorageActor::System,
                            receipt: receipt.clone(),
                            reason: "compacted_receipt".to_owned(),
                        };
                        append(seq, &rec)?;
                    } else {
                        seq += 1;
                        let rec = WalRecordPayload::IdempotencyMarker {
                            idempotency_key: key.clone(),
                            tx_seq,
                        };
                        append(seq, &rec)?;
                    }
                }

                let mut accounts: Vec<_> = guard.balances.iter().collect();
                accounts.sort_by_key(|(acct, _)| acct.get());
                for (account, balance) in accounts {
                    if *balance == 0 || receipt_accounts.contains(account) {
                        continue;
                    }
                    seq += 1;
                    let rec = WalRecordPayload::BalanceCheckpoint {
                        account: *account,
                        balance: *balance,
                    };
                    append(seq, &rec)?;
                }

                writer
                    .flush()
                    .map_err(|e| ComfortError::storage(format!("snapshot flush failed: {e}")))?;
            }
            tmp_file
                .sync_all()
                .map_err(|e| ComfortError::storage(format!("snapshot sync failed: {e}")))?;
            std::fs::rename(&tmp_path, wal_path)
                .map_err(|e| ComfortError::storage(format!("failed renaming compact WAL: {e}")))
        };
        if let Err(err) = replace() {
            drop(tmp_file);
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err);
        }
        // Rename already succeeded. Never append to the displaced inode,
        // even if the directory sync subsequently fails.
        guard.wal_file = Some(tmp_file);
        guard.wal_bytes = new_bytes;
        guard.next_wal_seq = seq;
        sync_parent(wal_path).inspect_err(|_| guard.wal_write_failed = true)?;
        Ok(new_bytes)
    }

    /// Number of committed WAL frames replayed on startup.
    pub fn recovered_records(&self) -> usize {
        self.recovered_records
    }

    /// Number of partial crash-tail fragments safely discarded at EOF on startup.
    pub fn discarded_corrupt_tail(&self) -> usize {
        self.discarded_corrupt_tail
    }

    /// Underlying WAL file path if backed by disk.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }
}

impl KeyValueStore for WalStorage {
    fn get<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, ComfortResult<Option<(Bytes, VersionToken)>>> {
        Box::pin(async move {
            validate_namespace_key(namespace, key)?;
            let guard = match self.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            Ok(guard
                .kv
                .get(&(namespace.to_owned(), key.to_owned()))
                .cloned())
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
            validate_namespace_key(namespace, key)?;
            if value.len() > 4 * 1024 * 1024 {
                return Err(ComfortError::limit_exceeded("KV value exceeds 4 MiB limit"));
            }
            let mut guard = match self.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let current_ver = guard
                .kv
                .get(&(namespace.to_owned(), key.to_owned()))
                .map(|(_, v)| *v)
                .unwrap_or(VersionToken::INITIAL);
            if let Some(expected) = expected_version {
                if current_ver != expected {
                    return Err(ComfortError::conflict(format!(
                        "CAS conflict on {namespace}:{key}: expected {:?}, found {:?}",
                        expected, current_ver
                    )));
                }
            }
            let new_ver = VersionToken(
                current_ver
                    .0
                    .max(guard.retired_version)
                    .checked_add(1)
                    .ok_or_else(|| ComfortError::storage("KV version exhausted"))?,
            );
            let wal_rec = WalRecordPayload::KvPut {
                actor: actor.clone(),
                namespace: namespace.to_owned(),
                key: key.to_owned(),
                value_b64: base64::engine::general_purpose::STANDARD.encode(&value),
                version: new_ver,
            };
            guard.append_wal(&wal_rec)?;
            let digest = short_sha256_hex(&value);
            guard
                .kv
                .insert((namespace.to_owned(), key.to_owned()), (value, new_ver));
            guard.record_audit(StorageAuditEntry {
                timestamp_ms: now_unix_ms(),
                actor,
                action: "kv.put".into(),
                resource: format!("{namespace}:{key}"),
                idempotency_key: None,
                digest_hex: digest,
            });
            Ok(new_ver)
        })
    }

    fn delete<'a>(
        &'a self,
        actor: StorageActor,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, ComfortResult<bool>> {
        Box::pin(async move {
            validate_namespace_key(namespace, key)?;
            let mut guard = match self.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let existed = guard
                .kv
                .contains_key(&(namespace.to_owned(), key.to_owned()));
            if existed {
                let wal_rec = WalRecordPayload::KvDelete {
                    actor: actor.clone(),
                    namespace: namespace.to_owned(),
                    key: key.to_owned(),
                };
                guard.append_wal(&wal_rec)?;
                let (_, version) = guard
                    .kv
                    .remove(&(namespace.to_owned(), key.to_owned()))
                    .expect("checked under storage lock");
                guard.retired_version = guard.retired_version.max(version.0);
                guard.record_audit(StorageAuditEntry {
                    timestamp_ms: now_unix_ms(),
                    actor,
                    action: "kv.delete".into(),
                    resource: format!("{namespace}:{key}"),
                    idempotency_key: None,
                    digest_hex: "deleted".into(),
                });
            }
            Ok(existed)
        })
    }

    fn list_keys<'a>(
        &'a self,
        namespace: &'a str,
        prefix: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, ComfortResult<Vec<String>>> {
        Box::pin(async move {
            if namespace.is_empty() {
                return Err(ComfortError::validation("namespace must not be empty"));
            }
            let guard = match self.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let ns = namespace.to_owned();
            let keys = guard
                .kv
                .range((ns.clone(), prefix.to_owned())..)
                .take_while(|((n, k), _)| n == &ns && k.starts_with(prefix))
                .take(limit.clamp(1, 10_000))
                .map(|((_, k), _)| k.clone())
                .collect();
            Ok(keys)
        })
    }
}

impl EconomyLedger for WalStorage {
    fn balance(&self, account: AccountId) -> BoxFuture<'_, ComfortResult<u64>> {
        Box::pin(async move {
            let guard = match self.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            Ok(guard.balances.get(&account).copied().unwrap_or(0))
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
            validate_reason(reason)?;
            if amount == 0 {
                return Err(ComfortError::validation("credit amount must be > 0"));
            }
            let mut guard = match self.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if let Some(existing) = guard.receipts.get(&idempotency_key) {
                return existing
                    .clone()
                    .into_replay("credit", None, Some(to_account), amount);
            }
            guard.require_fresh_key(&idempotency_key)?;
            let prev = guard.balances.get(&to_account).copied().unwrap_or(0);
            let next = prev
                .checked_add(amount)
                .ok_or_else(|| ComfortError::limit_exceeded("account balance overflow"))?;
            let tx_seq = guard
                .next_tx_seq
                .checked_add(1)
                .ok_or_else(|| ComfortError::storage("transaction sequence exhausted"))?;
            let ts = now_unix_ms();
            let receipt = LedgerReceipt {
                tx_seq,
                idempotency_key: idempotency_key.clone(),
                kind: "credit".into(),
                from_account: None,
                to_account: Some(to_account),
                amount,
                from_balance_after: None,
                to_balance_after: Some(next),
                timestamp_ms: ts,
                replayed: false,
            };
            guard.append_wal(&WalRecordPayload::EconomyTx {
                actor: actor.clone(),
                receipt: receipt.clone(),
                reason: reason.to_owned(),
            })?;
            guard.next_tx_seq = tx_seq;
            guard.balances.insert(to_account, next);
            guard.record_audit(StorageAuditEntry {
                timestamp_ms: ts,
                actor,
                action: "economy.credit".into(),
                resource: to_account.to_string(),
                idempotency_key: Some(idempotency_key.to_string()),
                digest_hex: short_sha256_hex(reason.as_bytes()),
            });
            guard.record_receipt(receipt.clone());
            Ok(receipt)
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
            validate_reason(reason)?;
            if amount == 0 {
                return Err(ComfortError::validation("debit amount must be > 0"));
            }
            let mut guard = match self.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if let Some(existing) = guard.receipts.get(&idempotency_key) {
                return existing
                    .clone()
                    .into_replay("debit", Some(from_account), None, amount);
            }
            guard.require_fresh_key(&idempotency_key)?;
            let prev = guard.balances.get(&from_account).copied().unwrap_or(0);
            let next = prev
                .checked_sub(amount)
                .ok_or_else(|| ComfortError::conflict("insufficient funds"))?;
            let tx_seq = guard
                .next_tx_seq
                .checked_add(1)
                .ok_or_else(|| ComfortError::storage("transaction sequence exhausted"))?;
            let ts = now_unix_ms();
            let receipt = LedgerReceipt {
                tx_seq,
                idempotency_key: idempotency_key.clone(),
                kind: "debit".into(),
                from_account: Some(from_account),
                to_account: None,
                amount,
                from_balance_after: Some(next),
                to_balance_after: None,
                timestamp_ms: ts,
                replayed: false,
            };
            guard.append_wal(&WalRecordPayload::EconomyTx {
                actor: actor.clone(),
                receipt: receipt.clone(),
                reason: reason.to_owned(),
            })?;
            guard.next_tx_seq = tx_seq;
            guard.balances.insert(from_account, next);
            guard.record_audit(StorageAuditEntry {
                timestamp_ms: ts,
                actor,
                action: "economy.debit".into(),
                resource: from_account.to_string(),
                idempotency_key: Some(idempotency_key.to_string()),
                digest_hex: short_sha256_hex(reason.as_bytes()),
            });
            guard.record_receipt(receipt.clone());
            Ok(receipt)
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
            validate_reason(reason)?;
            if amount == 0 {
                return Err(ComfortError::validation("transfer amount must be > 0"));
            }
            if from_account == to_account {
                return Err(ComfortError::validation(
                    "self-transfer between identical accounts is invalid",
                ));
            }
            let mut guard = match self.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if let Some(existing) = guard.receipts.get(&idempotency_key) {
                return existing.clone().into_replay(
                    "transfer",
                    Some(from_account),
                    Some(to_account),
                    amount,
                );
            }
            guard.require_fresh_key(&idempotency_key)?;
            let from_prev = guard.balances.get(&from_account).copied().unwrap_or(0);
            let to_prev = guard.balances.get(&to_account).copied().unwrap_or(0);
            let from_next = from_prev
                .checked_sub(amount)
                .ok_or_else(|| ComfortError::conflict("insufficient funds for transfer"))?;
            let to_next = to_prev
                .checked_add(amount)
                .ok_or_else(|| ComfortError::limit_exceeded("recipient balance overflow"))?;

            let tx_seq = guard
                .next_tx_seq
                .checked_add(1)
                .ok_or_else(|| ComfortError::storage("transaction sequence exhausted"))?;
            let ts = now_unix_ms();
            let receipt = LedgerReceipt {
                tx_seq,
                idempotency_key: idempotency_key.clone(),
                kind: "transfer".into(),
                from_account: Some(from_account),
                to_account: Some(to_account),
                amount,
                from_balance_after: Some(from_next),
                to_balance_after: Some(to_next),
                timestamp_ms: ts,
                replayed: false,
            };
            guard.append_wal(&WalRecordPayload::EconomyTx {
                actor: actor.clone(),
                receipt: receipt.clone(),
                reason: reason.to_owned(),
            })?;
            guard.next_tx_seq = tx_seq;
            guard.balances.insert(from_account, from_next);
            guard.balances.insert(to_account, to_next);
            guard.record_audit(StorageAuditEntry {
                timestamp_ms: ts,
                actor,
                action: "economy.transfer".into(),
                resource: format!("{from_account}->{to_account}"),
                idempotency_key: Some(idempotency_key.to_string()),
                digest_hex: short_sha256_hex(reason.as_bytes()),
            });
            guard.record_receipt(receipt.clone());
            Ok(receipt)
        })
    }

    fn recent_audits(&self, limit: usize) -> BoxFuture<'_, ComfortResult<Vec<StorageAuditEntry>>> {
        Box::pin(async move {
            let guard = match self.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            Ok(guard
                .audits
                .iter()
                .rev()
                .take(limit.min(1000))
                .cloned()
                .collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn economy_enforces_idempotency_conservation_and_authorization() {
        let store = WalStorage::in_memory();
        let alice = AccountId::new(1).expect("id");
        let bob = AccountId::new(2).expect("id");

        assert!(store
            .credit(
                StorageActor::Player { account_id: alice },
                alice,
                1000,
                IdempotencyKey::parse("mint-bad").expect("key"),
                "hack"
            )
            .await
            .is_err());

        let r1 = store
            .credit(
                StorageActor::System,
                alice,
                1000,
                IdempotencyKey::parse("mint-1").expect("key"),
                "quest_reward",
            )
            .await
            .expect("credit");
        assert!(!r1.replayed);

        let r1_dup = store
            .credit(
                StorageActor::System,
                alice,
                1000,
                IdempotencyKey::parse("mint-1").expect("key"),
                "quest_reward",
            )
            .await
            .expect("replay");
        assert!(r1_dup.replayed);
        assert_eq!(store.balance(alice).await.expect("bal"), 1000);

        store
            .transfer(
                StorageActor::Player { account_id: alice },
                alice,
                bob,
                350,
                IdempotencyKey::parse("trade-1").expect("key"),
                "market_purchase",
            )
            .await
            .expect("transfer");

        assert_eq!(store.balance(alice).await.expect("alice"), 650);
        assert_eq!(store.balance(bob).await.expect("bob"), 350);
    }

    #[tokio::test]
    async fn transfers_check_ownership_before_replay_and_rollback_overflow() {
        let store = WalStorage::in_memory();
        let a = AccountId::new(1).unwrap();
        let b = AccountId::new(2).unwrap();
        for (id, amount, key) in [(a, 10, "seed-a"), (b, u64::MAX - 1, "seed-b")] {
            store
                .credit(
                    StorageActor::System,
                    id,
                    amount,
                    IdempotencyKey::parse(key).unwrap(),
                    "seed",
                )
                .await
                .unwrap();
        }
        let transfer = |account_id, amount, key: &str| {
            store.transfer(
                StorageActor::Player { account_id },
                a,
                b,
                amount,
                IdempotencyKey::parse(key).unwrap(),
                "trade",
            )
        };
        let (first, retry) = tokio::join!(transfer(a, 1, "same"), transfer(a, 1, "same"));
        assert_ne!(first.unwrap().replayed, retry.unwrap().replayed);
        assert!(transfer(b, 1, "same").await.is_err());
        assert!(transfer(a, 2, "same").await.is_err());
        assert!(transfer(a, 1, "overflow").await.is_err());
        assert_eq!(store.balance(a).await.unwrap(), 9);
        assert_eq!(store.balance(b).await.unwrap(), u64::MAX);
    }

    #[tokio::test]
    async fn wal_recovers_after_writer_process_is_killed() {
        const CHILD_WAL: &str = "COMFORT_WAL_KILL_TEST_PATH";
        let account = AccountId::new(10).expect("account");
        if let Some(path) = std::env::var_os(CHILD_WAL) {
            let path = PathBuf::from(path);
            let store = WalStorage::open_wal(&path).expect("child opens WAL");
            store
                .credit(
                    StorageActor::System,
                    account,
                    75,
                    IdempotencyKey::parse("child-credit").expect("key"),
                    "child process commit",
                )
                .await
                .expect("child commits credit");
            std::fs::write(path.with_extension("ready"), []).expect("signal committed write");
            loop {
                std::thread::park();
            }
        }

        let dir = std::env::temp_dir().join(format!("comfort_wal_kill_{}", std::process::id()));
        std::fs::create_dir(&dir).expect("new temporary directory");
        let wal_file = dir.join("state.wal");
        let ready_file = wal_file.with_extension("ready");
        let mut child =
            std::process::Command::new(std::env::current_exe().expect("test executable"))
                .args([
                    "--exact",
                    "tests::wal_recovers_after_writer_process_is_killed",
                ])
                .env(CHILD_WAL, &wal_file)
                .stdout(std::process::Stdio::null())
                .spawn()
                .expect("run WAL writer child");
        let committed = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !ready_file.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        let termination = child.kill();
        let status = child.wait().expect("reap WAL writer");
        committed.expect("child committed before test deadline");
        termination.expect("force writer termination");
        assert!(!status.success());

        let store = WalStorage::open_wal(&wal_file).expect("recover child commit");
        assert_eq!(store.recovered_records(), 1);
        let receipt = store
            .credit(
                StorageActor::System,
                account,
                75,
                IdempotencyKey::parse("child-credit").expect("key"),
                "retry after recovery",
            )
            .await
            .expect("replay previously committed credit");
        assert!(receipt.replayed);
        assert_eq!(store.balance(account).await.expect("balance"), 75);
        drop(store);
        std::fs::remove_dir_all(&dir).expect("cleanup WAL fixture");
    }

    #[tokio::test]
    async fn wal_recovers_committed_state_and_discards_corrupt_crash_tail() {
        let dir = std::env::temp_dir().join(format!("comfort_wal_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let wal_file = dir.join("state.wal");

        let acct = AccountId::new(9).expect("acct");
        {
            let store = WalStorage::open_wal(&wal_file).expect("open wal");
            store
                .put_cas(
                    StorageActor::System,
                    "worlds",
                    "SPAWN",
                    Bytes::from_static(b"tile-data-v1"),
                    Some(VersionToken::INITIAL),
                )
                .await
                .expect("put");
            store
                .credit(
                    StorageActor::System,
                    acct,
                    500,
                    IdempotencyKey::parse("init-500").expect("key"),
                    "seed",
                )
                .await
                .expect("credit");
        }

        {
            let mut f = OpenOptions::new()
                .append(true)
                .open(&wal_file)
                .expect("append");
            f.write_all(b"{\"seq\":99,\"sha256\":\"deadbeef\",\"payload_json\":\"{trunc")
                .expect("corrupt tail");
        }

        let reopened = WalStorage::open_wal(&wal_file).expect("recover wal");
        assert_eq!(reopened.recovered_records(), 2);
        assert_eq!(reopened.discarded_corrupt_tail(), 1);
        assert_eq!(reopened.balance(acct).await.expect("bal"), 500);
        assert!(WalStorage::open_wal(&wal_file).is_err());
        reopened
            .credit(
                StorageActor::System,
                acct,
                200,
                IdempotencyKey::parse("after-recovery").expect("key"),
                "resume",
            )
            .await
            .expect("write after recovery");
        drop(reopened);

        let reopened = WalStorage::open_wal(&wal_file).expect("reopen after recovery write");
        assert_eq!(reopened.recovered_records(), 3);
        assert_eq!(reopened.discarded_corrupt_tail(), 0);
        assert_eq!(reopened.balance(acct).await.expect("bal"), 700);
        drop(reopened);

        let mut file = OpenOptions::new()
            .append(true)
            .open(&wal_file)
            .expect("append");
        file.write_all(b"{}\n").expect("complete corrupt record");
        drop(file);
        assert!(WalStorage::open_wal(&wal_file).is_err());
        assert!(std::fs::read(&wal_file)
            .expect("read corrupt WAL")
            .ends_with(b"{}\n"));
        std::fs::remove_dir_all(&dir).expect("cleanup WAL fixture");
    }

    #[tokio::test]
    async fn failed_snapshot_rename_keeps_original_wal_durable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.wal");
        let mut store = WalStorage::open_wal(&path).unwrap();
        // Force rename to fail after writing and syncing the staging file.
        let blocked = dir.path().join("blocked");
        std::fs::create_dir(&blocked).unwrap();
        store.path = Some(blocked);
        assert!(store
            .compact()
            .unwrap_err()
            .to_string()
            .contains("failed renaming"));
        assert!(!dir.path().join("blocked.compact.0").exists());
        assert!(WalStorage::open_wal(&path).is_err());
        let account = AccountId::new(101).unwrap();
        store
            .credit(
                StorageActor::System,
                account,
                11,
                IdempotencyKey::parse("post-rename").unwrap(),
                "seed",
            )
            .await
            .unwrap();
        drop(store);
        let reopened = WalStorage::open_wal(&path).unwrap();
        assert_eq!(reopened.balance(account).await.unwrap(), 11);
    }

    #[tokio::test]
    async fn backup_preserves_spent_keys_and_refuses_overwrite_or_corruption() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("live");
        let backup = tmp.path().join("copy");
        let store = WalStorage::open_wal_with_limits(&source, Some(8192), 1).unwrap();
        fn credit(s: &WalStorage) -> BoxFuture<'_, ComfortResult<LedgerReceipt>> {
            let account = AccountId::new(7).unwrap();
            let key = IdempotencyKey::parse("first").unwrap();
            s.credit(StorageActor::System, account, 10, key, "fixture")
        }
        assert!(!credit(&store).await.unwrap().replayed);
        store.compact().unwrap();
        let digest = store.backup_verified(&backup).unwrap();
        assert_eq!(
            digest,
            Sha256::digest(std::fs::read(&backup).unwrap())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<Vec<_>>()
                .join("")
        );
        assert!(store.backup_verified(&backup).is_err());
        let recovered = WalStorage::open_wal_with_limits(&backup, Some(8192), 1).unwrap();
        assert!(credit(&recovered).await.unwrap().replayed);
        assert_eq!(recovered.remaining_idempotency_keys(), 0);
        {
            let mut state = store.state.lock().unwrap();
            let wal = state.wal_file.as_mut().unwrap();
            assert_eq!(
                wal.stream_position().unwrap(),
                wal.metadata().unwrap().len()
            );
            wal.rewind().unwrap();
            wal.write_all(b"!").unwrap();
            wal.seek(SeekFrom::End(0)).unwrap();
        }
        let bad = tmp.path().join("bad");
        assert!(store.backup_verified(&bad).is_err());
        assert!(!bad.exists());
    }

    #[tokio::test]
    async fn background_compaction_is_single_flight_and_recovers_capacity() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("maintenance");
        let store = Arc::new(WalStorage::open_wal(&path).unwrap());
        let held = store.maintenance.clone().try_acquire_owned().unwrap();
        assert_eq!(
            store.compact_background().await.unwrap_err().kind(),
            comfort_core::ErrorKind::Overloaded
        );
        drop(held);
        let account = AccountId::new(9).unwrap();
        let key = IdempotencyKey::parse("maintenance-1").unwrap();
        store
            .credit(StorageActor::System, account, 4, key.clone(), "fixture")
            .await
            .unwrap();
        let bytes = store.compact_background().await.unwrap();
        assert!(bytes > 0);
        assert_eq!(bytes, store.wal_bytes());
        store.compact_background().await.unwrap();
        drop(store);
        let recovered = WalStorage::open_wal(path).unwrap();
        assert!(
            recovered
                .credit(StorageActor::System, account, 4, key, "fixture")
                .await
                .unwrap()
                .replayed
        );
        assert_eq!(recovered.balance(account).await.unwrap(), 4);
    }

    #[tokio::test]
    async fn interrupted_backup_preserves_prior_generation_and_live_append_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let first = dir.path().join("first");
        let next = dir.path().join("next");
        let store = WalStorage::open_wal(&live).unwrap();
        let value = Bytes::from(vec![7; 32 * 1024]);
        let put = |v| store.put_cas(StorageActor::System, "ns", "key", v, None);
        put(value.clone()).await.unwrap();
        store.backup_verified(&first).unwrap();
        let original = std::fs::read(&first).unwrap();
        assert!(store.backup_verified(&first).is_err());
        assert!(store.backup_verified(&live).is_err());

        // Fail mid-copy, while the live file cursor is short of the append point.
        let mut injected = false;
        let result = store.backup_with_writer(&next, |file, bytes| {
            assert!(bytes.len() < original.len());
            file.write_all(&bytes[..8])?;
            injected = true;
            Err(std::io::Error::other("injected backup interruption"))
        });
        assert!(injected && result.is_err());
        assert!(!next.exists());
        assert!(WalStorage::open_wal(&live).is_err());
        put(Bytes::from_static(b"updated")).await.unwrap();
        assert!(store.backup_verified(&first).is_err());
        assert_eq!(std::fs::read(&first).unwrap(), original);
        store.backup_verified(&next).unwrap();
        drop(store);

        let prior = WalStorage::open_wal(&first).unwrap();
        assert_eq!(prior.get("ns", "key").await.unwrap().unwrap().0, value);
        for path in [&live, &next] {
            let recovered = WalStorage::open_wal(path).unwrap();
            assert_eq!(recovered.recovered_records(), 2);
            assert_eq!(recovered.discarded_corrupt_tail(), 0);
            assert_eq!(
                recovered.get("ns", "key").await.unwrap().unwrap().0,
                Bytes::from_static(b"updated")
            );
        }
    }

    #[tokio::test]
    async fn failed_directory_sync_blocks_writes_and_retains_new_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state.wal");
        let store = WalStorage::open_wal(&path).unwrap();
        let account = AccountId::new(7).unwrap();
        fn credit<'a>(
            store: &'a WalStorage,
            key: &str,
        ) -> BoxFuture<'a, ComfortResult<LedgerReceipt>> {
            let account = AccountId::new(7).unwrap();
            let key = IdempotencyKey::parse(key).unwrap();
            store.credit(StorageActor::System, account, 10, key, "fixture")
        }
        credit(&store, "first").await.unwrap();
        assert!(store
            .compact_with_sync(|_| Err(ComfortError::storage("injected sync failure")))
            .is_err());
        assert!(WalStorage::open_wal(&path).is_err());
        assert!(credit(&store, "second").await.is_err());
        assert!(store.compact().is_err());
        drop(store);
        let reopened = WalStorage::open_wal(&path).unwrap();
        assert!(credit(&reopened, "first").await.unwrap().replayed);
        assert_eq!(reopened.balance(account).await.unwrap(), 10);
    }

    #[tokio::test]
    async fn wal_enforces_max_byte_budget_compaction_and_simulated_enospc_torn_write_recovery() {
        let dir = std::env::temp_dir().join(format!("comfort_wal_budget_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let wal_file = dir.join("bounded.wal");

        let alice = AccountId::new(101).expect("alice");
        let bob = AccountId::new(102).expect("bob");

        let store = WalStorage::open_wal_with_max_bytes(&wal_file, 1800).expect("open bounded wal");
        store
            .credit(
                StorageActor::System,
                alice,
                1000,
                IdempotencyKey::parse("seed-alice").expect("key"),
                "initial_mint",
            )
            .await
            .expect("seed alice");

        let mut expected = VersionToken::INITIAL;
        for rev in 0..4u32 {
            expected = store
                .put_cas(
                    StorageActor::System,
                    "players",
                    "alice_profile",
                    Bytes::from(format!("profile-revision-{rev}")),
                    Some(expected),
                )
                .await
                .expect("put profile revision");
        }
        let pre_compact_bytes = store.wal_bytes();
        assert!(pre_compact_bytes > 900);

        // Exceeding max_wal_bytes must fail closed WITHOUT mutating in-memory balances or KV.
        let over_budget = store
            .put_cas(
                StorageActor::System,
                "players",
                "oversized_blob",
                Bytes::from(vec![b'x'; 1200]),
                Some(VersionToken::INITIAL),
            )
            .await;
        assert!(over_budget.is_err(), "append over max_wal_bytes must fail");
        assert_eq!(store.wal_bytes(), pre_compact_bytes);
        assert!(store
            .get("players", "oversized_blob")
            .await
            .expect("get")
            .is_none());

        // Atomic compaction reclaims superseded KV revisions while keeping lock and state intact.
        let compacted_bytes = store.compact().expect("compact wal");
        assert!(
            compacted_bytes < pre_compact_bytes,
            "compaction should shrink superseded KV history ({compacted_bytes} < {pre_compact_bytes})"
        );
        assert!(WalStorage::open_wal(&wal_file).is_err(), "lock stays held");

        // Now inject a mid-record ENOSPC partial write during a double-entry transfer.
        {
            let mut guard = store.state.lock().expect("lock state");
            guard.inject_partial_write_bytes = Some(47);
        }
        let enospc_err = store
            .transfer(
                StorageActor::Player { account_id: alice },
                alice,
                bob,
                400,
                IdempotencyKey::parse("torn-transfer").expect("key"),
                "disk_full_mid_write",
            )
            .await;
        assert!(enospc_err.is_err(), "partial ENOSPC write must fail");
        // Atomicity check: neither Alice nor Bob changed in memory, and subsequent writes fail closed.
        assert_eq!(store.balance(alice).await.expect("alice"), 1000);
        assert_eq!(store.balance(bob).await.expect("bob"), 0);
        assert!(store
            .credit(
                StorageActor::System,
                bob,
                10,
                IdempotencyKey::parse("blocked-after-enospc").expect("key"),
                "must_fail_closed",
            )
            .await
            .is_err());
        drop(store);

        // Reopen with expanded capacity: torn tail is truncated, committed state & idempotency survive,
        // and the failed transfer can now execute cleanly with exact conservation of funds.
        let recovered =
            WalStorage::open_wal_with_max_bytes(&wal_file, 4096).expect("recover after ENOSPC");
        assert_eq!(recovered.discarded_corrupt_tail(), 1);
        assert_eq!(recovered.balance(alice).await.expect("alice"), 1000);
        assert_eq!(recovered.balance(bob).await.expect("bob"), 0);
        let (val, ver) = recovered
            .get("players", "alice_profile")
            .await
            .expect("get")
            .expect("profile exists");
        assert_eq!(val, Bytes::from_static(b"profile-revision-3"));
        assert_eq!(ver, expected);

        let replay_seed = recovered
            .credit(
                StorageActor::System,
                alice,
                1000,
                IdempotencyKey::parse("seed-alice").expect("key"),
                "initial_mint",
            )
            .await
            .expect("replay seed-alice after compaction");
        assert!(replay_seed.replayed);

        recovered
            .transfer(
                StorageActor::Player { account_id: alice },
                alice,
                bob,
                400,
                IdempotencyKey::parse("torn-transfer").expect("key"),
                "retry_after_space_restored",
            )
            .await
            .expect("retry transfer succeeds");
        assert_eq!(recovered.balance(alice).await.expect("alice"), 600);
        assert_eq!(recovered.balance(bob).await.expect("bob"), 400);
        drop(recovered);
        std::fs::remove_dir_all(&dir).expect("cleanup WAL budget fixture");
    }
}
