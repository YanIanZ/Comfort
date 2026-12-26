# comfort-storage

Lock-free-across-await storage contracts for **Comfort Framework**: optimistic concurrency control, idempotent double-entry economy ledger, actor authorization, audit logging, and SHA-256 checksummed Write-Ahead Log crash recovery.

Part of [Comfort Framework](https://github.com/YanIanZ/Comfort), an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

## What's inside

- **Contracts** (`lib.rs`): `KeyValueStore` (compare-and-swap with `VersionToken`), `EconomyLedger` (double-entry credit/debit with `IdempotencyKey` replay), `StorageActor` (System / Admin / Player authorization), `StorageAuditEntry`.
- **WAL** (`lib.rs`): `WalStorage` — SHA-256 checksummed records, bounded on-disk ceilings (`open_wal_with_max_bytes`), atomic compaction (`WalStorage::compact`), mid-record ENOSPC torn-write recovery, idempotency receipts that reject cross-transaction reuse.
- **Boxed futures** (`BoxFuture`): dynamic dispatch without proc-macros.

## Usage

```rust
use comfort_storage::{EconomyLedger, KeyValueStore, StorageActor, IdempotencyKey};

// implementations live in comfort-adapter-sqlite / comfort-adapter-postgres
let receipt = ledger.transfer(&actor, from, to, amount, &key).await?;
```

## Part of Comfort Framework

Implemented by `comfort-adapter-sqlite` (embedded WAL) and `comfort-adapter-postgres` (async TLS PostgreSQL). Exposed as `comfort::storage`.

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
