# Storage, Economy Ledger & WAL Recovery (C4)

## Storage Contracts (`KeyValueStore`, `EconomyLedger`)

All persistence traits in `comfort-storage` return boxed `Send` futures (`BoxFuture`) for use from async application code:

- **`KeyValueStore`**: Namespaced binary records with Compare-And-Swap optimistic concurrency (`put_cas(..., expected_version: Option<VersionToken>)`), rejecting stale concurrent writes with `ErrorKind::Conflict`.
- **`EconomyLedger`**:
  - `u64` integer balances only (zero floating-point rounding bugs, `balance >= 0` invariant).
  - Mandatory `IdempotencyKey` on `credit`, `debit`, and `transfer`: retries with the same operation, accounts, and amount return the original `LedgerReceipt` with `replayed = true`. Reusing a key for different transaction parameters returns `Conflict`.
  - Mandatory `StorageActor` authorization: `StorageActor::Player { account_id }` cannot call `credit` (minting forbidden) and cannot debit any account other than their own.
  - Immutable `StorageAuditEntry` trail on every mutation.

## Persistence Backends

1. **`WalStorage` (`comfort-storage`)**:
   - `WalStorage::in_memory()` for ephemeral/test nodes.
   - `WalStorage::open_wal(path)` and `WalStorage::open_wal_with_max_bytes(path, max_wal_bytes)` write SHA-256 checksummed JSONL frames under an exclusive advisory file lock (`try_lock`) with `sync_data()`. Appends exceeding `max_wal_bytes` fail closed before mutating memory or writing partial bytes, `WalStorage::compact()` atomically checkpoints live KV/balances/receipts via a locked temporary file rename, and `open_wal` repairs incomplete crash/ENOSPC tails while refusing complete corrupt records.
   - The newest 32,768 ledger receipts support exact replay. Older keys remain in the durable index across restart and compaction. Retrying an evicted key returns an `IDEMPOTENCY_KEY_EXPIRED` conflict. Reconcile the original transaction. Never resubmit it under a different key.
2. **`SqliteStorage` (`comfort-adapter-sqlite`)**:
   - Bundled `rusqlite` running in `PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;` on a dedicated bounded worker thread (`mpsc::channel`) using `BEGIN IMMEDIATE` atomic SQL transactions.
3. **`PostgresStorage` (`comfort-adapter-postgres`)**:
   - Optional `tokio-postgres` async backend with bounded `Semaphore` concurrency, per-query deadlines, parameterized SQL, and `ordered_lock_pair(a, b)` ascending row lock acquisition (`SELECT ... FOR UPDATE`) to eliminate AB/BA deadlocks under concurrent bidirectional transfers.

### WAL upgrade and capacity

The default WAL and in-memory stores allow 1,048,576 distinct ledger keys over
the store's lifetime. At capacity new keys return `LimitExceeded` before append.
Cached receipts still replay and spent keys remain spent. Compaction does not
reclaim this budget. To recover a larger WAL or expand capacity, open it with
`WalStorage::open_wal_with_limits(path, max_wal_bytes, max_idempotency_keys)`.
Use `None` for no byte ceiling or `Some(bytes)` for a ceiling of at least 512 bytes.
Recovery with an insufficient key budget fails without truncating the WAL.

Back up the WAL before upgrading. Compaction keeps historical receipt balances
and writes a separate `BalanceCheckpoint` for each nonzero account without a
cached receipt. Older binaries cannot read this new record. Previously compacted
receipts whose balances were overwritten cannot be reconstructed from that WAL.

### PostgreSQL TLS and reconnect

The adapter uses TLS with hostname and CA verification for remote TCP connections. Numeric
loopback addresses and Unix-domain sockets support plaintext for local fixtures. Use
`PostgresStorage::connect_and_migrate_tls(config, Some(ca_pem))` to require TLS and add a
private CA. Use the certificate's DNS name or IP SAN in the connection URL. The connection
URL may contain credentials and is redacted from the configuration's debug output.

After a backend disconnect, build a fresh adapter with the same settings. Retry an
ambiguous ledger operation with its original idempotency key and original parameters.
Check the stored version before retrying a compare-and-swap operation after a timeout.

### Backup and durability

SQLite uses FULL synchronization in WAL mode for durable commits. Use SQLite's
[online backup mechanisms](https://www.sqlite.org/backup.html) to take a consistent
snapshot of an active database, and stage restores in a separate file. A database file
copied by itself can omit writes still present in the WAL.

For PostgreSQL, create a logical backup with `pg_dump --format=custom` and restore
with `pg_restore --exit-on-error` into a fresh database before validating the result.
In either backend, verify expected record versions, ledger totals and receipt replay
before switching an application to the restored database.

### WAL compaction files

Use a private directory and leave filename space for the suffix
`.compact.15`. Compaction skips existing siblings named `<wal>.compact.0`
through `<wal>.compact.15`. If all slots are occupied, compaction returns
a storage error. The original WAL remains open and its byte budget still
applies. After stopping writers, verify the WAL and identify stale snapshots
before moving them aside. Never assume an occupied path belongs to Comfort.
