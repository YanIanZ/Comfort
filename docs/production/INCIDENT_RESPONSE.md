# Comfort Incident Response

Status: PREPARATION. On-call: owner or designate. This runbook covers the
single-host v1.2 deployment.

## Severity levels

| Severity | Definition | Response |
|---|---|---|
| S1 | Data loss, economy corruption, unauthorized access, total outage | Page immediately; 24/7 |
| S2 | Degraded service (tick p99 > 100 ms, session drops > 10%) | Page; 1 h |
| S3 | Warning-level degradation (tick p99 > 40 ms, TLS < 30 d) | Ticket; next business day |
| S4 | Cosmetic, documentation, non-urgent | Backlog |

## Common incidents

### S1: Suspected data corruption / economy anomaly

1. Stop new writes: `systemctl stop comfort`.
2. Snapshot the WAL and state files (read-only) for forensics.
3. Do NOT delete or compact the WAL.
4. Assess: compare account balances and ledger receipts against the last
   verified backup.
5. If corruption confirmed: restore per BACKUP_AND_RECOVERY.md.
6. Preserve logs; notify owner; open a NEON review if security-related.

### S1: Unauthorized access / security breach

1. Isolate: apply firewall blocklist to offending IPs (comfort-security
   firewall fallback or nftables).
2. Rotate: session signing keys, TLS certificates, credentials.
3. Preserve logs and WAL for audit.
4. Notify owner; engage NEON for independent review.
5. Do not delete evidence.

### S2: Tick latency degradation

1. Check `comfort_process_cpu_percent` and `comfort_process_rss_bytes`.
2. Check `comfort_queue_drops` and `comfort_admission_rejections`.
3. Check host load (other processes, backup jobs, compaction).
4. If compaction is running: wait for completion; schedule future compactions
   in low-traffic windows.
5. If CPU saturated: enable Shield overload shedding (hysteresis) to protect
   the tick; notify players.
6. If RSS > 384 MiB: investigate memory growth; restart if leaking.

### S2: Session drop spike

1. Check `comfort_shield_rejections` (possible attack).
2. Check `comfort_admission_rejections` (connection quotas).
3. Check host network (listen overflows, drops via `ss -lntp` and
   `netstat -s`).
4. Check WAL writability (disk full).
5. If disk full: free space or expand volume; restart.

### S3: TLS expiry warning

1. Renew via ACME (comfort-security::tls) or external provisioning.
2. Atomic reload via `reload_from_pem_files`; verify
   `comfort_tls_expiry_seconds` resets.
3. If critical (< 7 d): treat as S2.

## Escalation

Owner (YanIanZ) is the final escalation. NEON is engaged for any
security-related S1. No public communication without owner approval.

## Post-incident

Within 5 business days: write a post-mortem (timeline, root cause, impact,
remediation) in docs/incidents/. Update this runbook if the procedure was
wrong or incomplete.
