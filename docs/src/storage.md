# Storage, Economy Ledger & WAL Recovery (C4)

## Storage Contracts (`KeyValueStore`, `EconomyLedger`)

All persistence traits in `comfort-storage` return boxed `Send` futures (`BoxFuture`) with **zero locks held across `.await`**:

- **`KeyValueStore`**: Namespaced binary records with Compare-And-Swap optimistic concurrency (`put_cas(..., expected_version: Option<VersionToken>)`), rejecting stale concurrent writes with `ErrorKind::Conflict`.
- **`EconomyLedger`**:
  - `u64` integer balances only (zero floating-point rounding bugs, `balance >= 0` invariant).
  - Mandatory `IdempotencyKey` on `credit`, `debit`, and `transfer`: retrying a timed-out request returns the original `LedgerReceipt` with `replayed = true` and never double-spends or duplicates currency.
  - Mandatory `StorageActor` authorization: `StorageActor::Player { account_id }` cannot call `credit` (minting forbidden) and cannot debit any account other than their own.
  - Immutable `StorageAuditEntry` trail on every mutation.

## Persistence Backends

1. **`WalStorage` (`comfort-storage`)**:
   - `WalStorage::in_memory()` for ephemeral/test nodes.
   - `WalStorage::open_wal(path)` writes SHA-256 checksummed JSONL frames with `sync_data()`. On restart after an abrupt power loss, `open_wal` replays all valid committed frames and cleanly discards any partial uncommitted crash fragment at EOF (`discarded_corrupt_tail()`).
2. **`SqliteStorage` (`comfort-adapter-sqlite`)**:
   - Bundled `rusqlite` running in `PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;` on a dedicated bounded worker thread (`mpsc::channel`) using `BEGIN IMMEDIATE` atomic SQL transactions.
3. **`PostgresStorage` (`comfort-adapter-postgres`)**:
   - Optional `tokio-postgres` async backend with bounded `Semaphore` concurrency, per-query deadlines, parameterized SQL, and `ordered_lock_pair(a, b)` ascending row lock acquisition (`SELECT ... FOR UPDATE`) to eliminate AB/BA deadlocks under concurrent bidirectional transfers.
