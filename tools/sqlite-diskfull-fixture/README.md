# SQLite disk-exhaustion qualification fixture

Qualifies the open H7 gate: `SqliteStorage` behavior when the underlying volume
cannot satisfy a write (disk full / ENOSPC). Uses SQLite `PRAGMA max_page_count`
to emulate a full volume at the pager layer without filling the real disk.

## Verified behavior

1. A write that exceeds emulated capacity fails with a storage error.
2. The failed transaction rolls back atomically: no partial balance or receipt.
3. Committed prior state (balances, receipts) stays intact.
4. The failed idempotency key does NOT resolve as a replay (no phantom receipt).
5. Raising the limit recovers: the same transfer succeeds exactly once and a
   retry replays the identical receipt.

## Run

    cargo test -p comfort-adapter-sqlite --test sqlite_diskfull --locked

Deterministic; uses a temporary directory; never fills the real disk.
