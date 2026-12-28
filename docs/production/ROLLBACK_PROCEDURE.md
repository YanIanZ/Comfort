# Comfort Rollback Procedure

Status: PREPARATION. Scope: single-host v1.2 deployment.

## When to roll back

- A release candidate causes data corruption or economy anomalies (S1).
- A release candidate causes sustained tick p99 > 100 ms that cannot be
  mitigated by configuration.
- A security vulnerability is confirmed in the deployed revision.
- A failed migration or incompatible WAL format change.

## Preconditions (prepare before deployment)

1. Keep the previous release binary and its configuration (do not overwrite).
2. Take a full backup immediately before upgrade (BACKUP_AND_RECOVERY.md).
3. Record the current revision, WAL byte offset, and state file SHA-256.
4. Verify the previous binary starts and passes a 30-second LoadLab screen.

## Rollback steps

### Binary/config rollback (no data format change)

1. `systemctl stop comfort`.
2. Restore the previous binary and configuration.
3. `systemctl start comfort`.
4. Verify health checks and metrics.
5. Run a 30-second LoadLab screen.
6. Notify owner; document the incident.

### Data format rollback (WAL format change)

Comfort WAL has a versioned record format. If the new revision introduced a
record type the old binary cannot read (e.g. BalanceCheckpoint in the N-01
fix), a binary-only rollback is not safe.

1. Stop the server.
2. Restore the full backup taken before the upgrade (state + WAL segments).
3. Start the previous binary. It recovers the WAL from the pre-upgrade state.
4. Verify balances and receipts.
5. Do NOT replay post-upgrade WAL segments into the old binary.
6. Notify owner; open a NEON review of the format change.

### TLS/certificate rollback

1. Restore the previous PEM files.
2. Atomic reload via `reload_from_pem_files`.
3. Verify `comfort_tls_expiry_seconds`.

## Post-rollback verification

- Process liveness, TCP listener, HTTPS health.
- Metrics scrape with expected series.
- Account balances and economy ledger receipts match the pre-incident
  snapshot.
- WAL recovered record count is non-zero and plausible.
- 30-second LoadLab screen passes.

## Limitations

- Single host: rollback is a maintenance window.
- No automatic rollback; each step is manual and verified.
- WAL format compatibility must be checked before any binary rollback; when
  in doubt, restore the backup.
- Rolling restart across multiple hosts is out of scope for v1.2.
