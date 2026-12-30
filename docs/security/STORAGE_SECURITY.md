# Storage security contract v1

Use a private directory with one owner. New Unix WALs and staging files
request 0600. Existing files keep their permissions until replacement.
Checksums detect accidental changes. An attacker able to replace an entire
file can also replace its checksums. Protect the volume, backup manifest and
key custody outside the process. Test restoration from an offline copy.

Recovery stops on non-contiguous envelope sequence numbers, duplicate spent
keys, invalid typed identifiers, frames above 8 MiB or an exceeded configured
file budget. Preserve originals and inspect older deployments before upgrade.
An incomplete JSON tail within budget can still be truncated at startup.
Compaction streams to an exclusively created file with a 64 KiB buffer.
Sorting keys and accounts still needs memory proportional to retained state.
Run disk work off simulation threads. See the
[retention budget](../production/RESOURCE_BUDGET.md#wal-key-capacity).
Alert on remaining_idempotency_keys well before exhaustion.

Across WAL and SQL, keep KV names to 64 bytes, keys to 256, values to 4 MiB,
and ledger reasons to 4096 bytes. Use CAS for edits. Deleting and recreating
a key can restart revision numbering. Retain a tombstone for fencing.
SQLite limits queue capacity to 65,536 commands. SQLite and PostgreSQL
return overload when admission is exhausted. Back off with a bounded retry
budget and reuse the original operation key on uncertain outcomes. A timeout
does not prove rollback. Match the receipt before notifying clients.
Only the server may construct StorageActor. The ledger checks debit ownership.
Namespace permissions and cross-server ownership remain application controls.

Snapshot migration requires a nonzero rectangular grid of at most 65,536
chunks, edge size 1–128, at most 1,048,576 tiles, row-major coordinates,
complete tile arrays and positive chunk revisions. The snapshot reader
accepts up to 64 MiB and radius 64. Use from_snapshot_bytes for untrusted
restore inputs and authenticate backup provenance independently. Enforce
these bounds before creating a world with the low-level constructor.

SQL adapters reject negative balances and invalid stored revisions. On
replay the receipt must carry the requested key and the positive sequence
stored alongside it, and must be an original receipt. This consistency check
cannot detect coordinated edits to both records. Quarantine inconsistent
data for reconciliation. Never retry a failed settlement under a fresh key.
PostgreSQL bounds client lock acquisition and operation execution separately.
Allow for both waits when setting caller deadlines.
