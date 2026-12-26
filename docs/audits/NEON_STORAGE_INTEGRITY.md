# NEON Storage Integrity Review — Comfort Framework 1.2.0 "HyperCore"

- **Auditor:** NEON
- **Reviewed revision:** `cf04754` (source parity with `3f91e79`)
- **Scope:** embedded WAL (`comfort-storage`), SQLite and Postgres adapters, economy ledger, idempotency, KV store, audit trail.
- **Headline:** one confirmed P2 economy-integrity defect (N-01), reproduced and documented below. Everything else reviewed clean.

## 1. N-01 — WAL idempotency-cache eviction double-credit (P2, HIGH confidence, reproduced)

### Mechanism

`crates/comfort-storage/src/lib.rs`:

- Line 289: `const MAX_CACHED_RECEIPTS: usize = 32_768;`
- Lines 300–312 (`record_receipt`): when the cache is full, the oldest idempotency key is evicted from both `receipt_order` (deque) and `receipts` (map).
- Lines 911, 971, 1037 (credit / debit / transfer): the idempotency check is `guard.receipts.get(&idempotency_key)` — a pure in-memory cache lookup. A miss means the transaction **re-executes**.

The WAL *file* retains every historical `EconomyTx` record (append-only, checksummed), but replay-on-retry consults only the bounded cache. Once 32,768 newer transactions have been recorded, a retried older key is indistinguishable from a fresh key.

### Reproduction (executed on this revision)

Standalone release driver at `/tmp/repro_idem` (source: `/tmp/repro_idem/src/main.rs`):

1. Credit account `A` by 100 with idempotency key `K`.
2. Issue 32,768 additional distinct credits to fill and rotate the cache, evicting `K`.
3. Re-submit the original credit with key `K`.

Observed output:

```
after eviction replay: replayed=false balance_before=32868 balance_after=32968
RESULT: DOUBLE-CREDIT confirmed
```

`replayed=false` proves the operation re-executed rather than replaying; the balance increased a second time.

### Expected vs actual

- **Expected:** duplicate idempotency key → replay of the original receipt (`replayed=true`), balances unchanged by the retry.
- **Actual:** evicted key → full re-execution → double credit (symmetrically, double debit / double transfer).

### Impact

Idempotency is the ledger's contract with at-least-once callers: HTTP gateway retries, client reconnect re-delivery, message-queue redelivery. Any retry that arrives after the window rotates loses exactly-once semantics for money movement. The window is bounded (32,768 transactions), so exposure is real but not unbounded; severity is P2 rather than P1 on that basis plus the requirement that the retry be stale relative to the window.

### Remediation (owner: storage maintainers)

1. **Preferred:** persist receipts durably and consult the durable record on cache miss (a receipts table, mirroring the SQLite adapter's table-based approach), making the WAL cache a read-through cache rather than the sole authority.
2. **Alternative:** on cache miss, consult WAL history for the key and return a distinct deterministic error ("idempotency key expired") instead of re-executing, and document the window.
3. **If accepted as-is:** document the 32,768-transaction replay window as a known limitation and require callers to mint fresh keys per logical operation.

### Regression test

Port the repro to `crates/comfort-storage/tests/idempotency_eviction.rs`:

- fill the cache past `MAX_CACHED_RECEIPTS`,
- replay the evicted key,
- assert either `replayed=true` or a deterministic "key expired" error — never a second balance mutation.

### Adapters (clean)

- **SQLite adapter:** receipts/state in tables; idempotency consults durable storage. Reviewed clean; 3/0 tests pass.
- **Postgres adapter:** `ordered_lock_pair` enforces consistent lock ordering (no deadlock inversion); advisory lock taken per idempotency key; TLS enforced for remote connections; i64 bounds checked. 3/0 tests pass (no live DB in this environment; coverage is the adapter's in-process test surface).

## 2. Embedded WAL — other properties reviewed

| Property | Verdict |
|---|---|
| Write-ahead logging | Append-only, per-record SHA-256 digest; torn-tail truncation on reopen (test at lib.rs:1441 confirms committed state and idempotency survive a simulated torn write). |
| Checkpointing | `checkpoint` atomically compacts live KV, balances, and cached receipts into the WAL. |
| KV store | Bounded; validated on write. |
| Audit trail | Bounded at 8,192 entries (`MAX_CACHED_AUDITS`), FIFO eviction. Visibility-only window (not money), noted, not a finding. |
| Conservation | Debit/transfer enforce `checked_sub`/`checked_add` with conservation assertions; tests pass. |
| Authorization | `StorageActor` authorize guards on every economy operation; unauthorized actors rejected. |

Storage suite: 6/0 pass. Economy idempotency/conservation/authorization test (`economy_enforces_idempotency_conservation_and_authorization`, lib.rs:1111) passes — it does not exercise the eviction window, which is exactly why N-01 survived; the proposed regression test closes that gap.

## 3. Verdict

Storage integrity is otherwise strong: checksummed WAL, torn-write recovery, bounded structures, conservation and authorization enforced, adapters clean. N-01 is a real, reproduced defect in the exactly-once contract of the embedded ledger and is the sole driver of the CHANGES REQUIRED release disposition (see NEON_RELEASE_VERDICT.md).
