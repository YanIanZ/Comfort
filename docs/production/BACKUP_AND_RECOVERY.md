# Comfort Backup and Recovery

Status: PREPARATION. Storage layer: comfort-storage WAL with SHA-256
checksummed records, crash recovery, compaction, and a durable idempotency
index (N-01 remediated).

## Recovery objectives

| Objective | Target | Basis |
|---|---|---|
| RPO (recovery point) | <= 15 min of writes | WAL shipping interval (estimate) |
| RTO (recovery time) | <= 30 min | Restore drill target |
| Durability | WAL fsync per batch | Storage implementation |

## Backup procedure

### Full backup (daily)

1. Trigger a checkpoint/compaction (low-traffic window).
2. Copy the compacted state file and the WAL to backup storage (off-host
   preferred; separate volume acceptable).
3. Record: SHA-256 of each file, timestamp, revision, WAL byte offset.
4. Verify the copy by re-hashing at the destination.

### WAL shipping (every 15 min)

1. Copy the WAL segment since the last ship point to backup storage.
2. Record the byte offset and SHA-256.
3. Apply the same retention as full backups.

### Retention

- Daily fulls: 7 days.
- Weekly fulls: 4 weeks.
- Monthly fulls: 6 months (or per policy).
- WAL segments: enough to reach the previous full (minimum 24 h).

## Restore procedure

1. Stop the server (graceful shutdown; WAL recovery handles any remaining
   writes).
2. Restore the latest full backup to the WAL volume.
3. Apply WAL segments in order, verifying each SHA-256.
4. Start the server. It recovers the WAL, discards a corrupt tail (if any),
   and rebuilds the idempotency index from compaction markers.
5. Verify: recovered record count, account balances, economy ledger receipts,
   idempotency index size.
6. Run a 30-second LoadLab screen before reopening.

## Failure injection drills (qualification)

| Drill | Method | Expected |
|---|---|---|
| Disk full | Fill the WAL volume during writes | Server returns a bounded error, does not corrupt state, recovers when space is freed |
| WAL torn tail | Truncate the WAL mid-record at an offset | Recovery discards the corrupt tail; prior state intact |
| WAL corruption | Flip bytes in a WAL record | Checksum failure; recovery stops at the corrupt record; prior state intact |
| Restore from backup | Full restore from the latest backup | Server starts, balances and receipts verified |
| Idempotency index loss | Delete the WAL, keep the compacted file | Index rebuilds from compaction markers; no double-credit |
| Kill -9 during writes | SIGKILL under load | WAL recovery on restart; no partial economy transaction |

Each drill records: method, before/after state hashes, recovered record count,
discarded tail size, and pass/fail.

## Backup infrastructure

- Storage: off-host object storage (S3-compatible) or a separate backup server.
- Encryption: encrypt backups at rest (age or provider-side).
- Access: backup credentials separate from server credentials.
- Verification: automated weekly restore drill to a scratch volume.

## Limitations

- No point-in-time recovery beyond WAL segment granularity (15 min).
- No cross-region replication in v1.2.
- Backup restore requires a server restart (no hot restore).
- The compacted state file and WAL are the only authoritative sources; verify
  both are captured.
