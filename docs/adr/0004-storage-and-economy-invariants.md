# ADR 0004: Storage Abstraction, Economy Idempotency, and Crash Recovery

- **Status**: Accepted
- **Date**: 2026-12-24

## Context
Virtual economies and player inventories are frequent targets of duplication exploits caused by race conditions, lock-across-I/O deadlocks, partial writes during crashes, or retried network requests.

## Decision
1. **No Locks Across I/O**: Domain state prepares immutable snapshots or atomic command intents in memory, releases all in-memory borrows/locks, and submits asynchronous persistence operations with optimistic version tokens (`VersionToken`).
2. **Idempotent Economy Ledger**: Every balance mutation (`credit`, `debit`, `transfer`) requires a caller-supplied `IdempotencyKey`, non-negative integer amounts (checked arithmetic, no floating-point currency), and invariant checks (`balance >= 0`). Replaying an executed `IdempotencyKey` returns the original `LedgerReceipt` without double-applying.
3. **Crash Recovery WAL**: Built-in file storage uses SHA-256 checksummed write-ahead log records (`Prepare` -> `Commit`) replayed deterministically on startup; `comfort-adapter-sqlite` uses SQLite `WAL` journal mode with `BEGIN IMMEDIATE` atomic transactions; `comfort-adapter-postgres` uses `SERIALIZABLE` / row-locked `SELECT ... FOR UPDATE` SQL transactions.

## Consequences
- Currency duplication and negative-balance underflows are prevented by construction and verified by property and fault-injection tests.
- Single-node servers run cleanly on embedded SQLite or WAL storage without requiring an external database server, while larger clusters can opt into PostgreSQL.
