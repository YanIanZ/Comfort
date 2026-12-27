# Failure Injection Testing

Last verified against revision `3f91e79` on `engineering/v1.2-active-qualification`
(2026-12-27).

## Scope

DEEPSEEK owns failure-injection test infrastructure for storage and configuration
recovery contracts. Storage adapter internals (SQLite WAL behavior, Postgres)
remain SOL-owned; these tests assert the documented contracts at the
`comfort-storage` trait boundary.

## Verified contracts

### 1. WAL byte budget fails closed

`WalStorage::open_wal_with_max_bytes(path, max_wal_bytes)` enforces a hard ceiling.
An append that would exceed the budget returns `limit_exceeded` **before**
mutating in-memory state or writing partial bytes.

Test: `crates/comfort-storage/tests/failure_injection.rs::
max_wal_bytes_fails_closed_without_state_mutation`

### 2. Insufficient funds fail without balance change

A debit exceeding the balance returns `conflict` and leaves both balances
untouched.

Test: `insufficient_funds_debit_fails_without_balance_change`

### 3. Idempotent replay returns the original receipt

Repeating a credit with the same `IdempotencyKey` returns a receipt marked
`replayed: true` and does not double-apply the amount.

Test: `idempotency_replay_returns_same_receipt`

### 4. Torn WAL tail is truncated on reopen

A final record lacking a complete JSON line and trailing newline is discarded
(`discarded_corrupt_tail() == 1`) while previously committed records are
recovered intact.

Test: `torn_tail_is_truncated_on_reopen`

### 5. Corrupt checksums fail recovery

A record whose SHA-256 digest does not match its payload causes `open_wal` to
return an error rather than silently dropping data. The test tolerates a
corruption that happens not to alter the digest (payload byte flips that keep
the line valid JSON).

Test: `corrupt_checksum_fails_recovery`

### 6. Compaction preserves live state

`WalStorage::compaction` rewrites the WAL as a snapshot of live KV entries,
balances, and receipts. The compacted file must not balloon (allowance of one
checkpoint record) and all live state must survive.

Test: `compact_reduces_wal_size_and_preserves_state`

## How to run

```sh
cargo test -p comfort-storage --test failure_injection
```

## Adding a new failure contract

1. Identify the documented behavior (doc comment on the public API).
2. Write a test that fails if the contract is violated, asserting the error
   code (`ComfortError::code()` strings are lowercase snake_case, e.g.
   `limit_exceeded`, `conflict`) and the absence of state mutation.
3. Prefer the public API over private state access. If the contract can only be
   exercised through a private injection hook (like `inject_partial_write_bytes`,
   `#[cfg(test)]`-gated), keep the test inside the crate's `#[cfg(test)]` module
   or request an owner-approved test seam.
4. Record the contract in this file.

## Environment limitations

- Postgres adapter failure modes (connection loss, partial commit) require a live
  database and are not covered here. Record them as unavailable in the quality
  report when running in an environment without Postgres.
- Disk-full simulation for SQLite uses `tools/sqlite-diskfull-fixture` and is
  owned by the SOL scope; see that fixture's README.
