# comfort-adapter-sqlite

Bundled WAL-mode SQLite persistence and atomic economy adapter for **Comfort Framework**. No external daemons; the database file is the only artifact.

Part of [Comfort Framework](https://github.com/YanIanZ/Comfort), an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

## What's inside

- **Worker-isolated**: all SQLite access runs on a dedicated bounded worker thread; the async surface (`KeyValueStore`, `EconomyLedger`) is lock-free across await points via a bounded mpsc mailbox.
- **WAL mode + `BEGIN IMMEDIATE`**: readers never block the writer; transactions are atomic.
- **Full commit synchronization** (`PRAGMA synchronous=FULL`): commits survive process crash.
- **Crash & disk-full recovery**: mid-record ENOSPC torn writes roll back atomically; balance conservation and idempotency receipts verified by `tests/sqlite_diskfull.rs` (deterministic `PRAGMA max_page_count` emulation). Restored snapshots validate.
- **Idempotent ledger**: double-entry credit/debit with `IdempotencyKey` replay; receipts reject cross-transaction reuse.
- **`SqliteStorage::from_connection`**: for qualification harnesses that need connection-scoped PRAGMAs before the worker owns the connection.

## Usage

Enable via the `comfort` facade:

```toml
[dependencies]
comfort = { version = "1.1.1", features = ["sqlite"] }
```

Or directly:

```toml
[dependencies]
comfort-adapter-sqlite = "1.1.1"
```

## Part of Comfort Framework

Implements `comfort-storage` contracts. Exposed as `comfort::adapters::sqlite` behind the `sqlite` feature.

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
