# Operations, Incident Response & Rollback (S8)

## Health, Readiness & Prometheus Monitoring

Query loopback probes on `admin_bind` (`127.0.0.1:9100`):

```bash
# Liveness probe (200 OK)
curl -fsS http://127.0.0.1:9100/healthz

# Readiness probe (200 OK when modules started; 503 during startup/shutdown drain)
curl -fsS http://127.0.0.1:9100/readyz

# Authenticated Prometheus metrics scrape (requires MetricsReader or SecurityAdmin bearer token)
curl -fsS -H "Authorization: Bearer ${COMFORT_METRICS_TOKEN}" http://127.0.0.1:9100/metrics
```

Key alerts to configure:
- `comfort_tls_expiry_remaining_seconds < 604800` (< 7 days): Investigate ACME renewal immediately.
- `comfort_shield_shedding == 1` sustained > 5 minutes: Pre-auth flood active; inspect `comfort_shield_dropped_preauth_total`.
- `comfort_errors_total{kind="storage_error"} > 0`: Disk capacity or database connectivity issue.

## Zero-Downtime Certificate Renewal & Key Rotation

1. Renew PEM files on disk atomically (write temp file, `mv` over `fullchain.pem` and `privkey.pem`).
2. Trigger atomic hot-reload:
   ```bash
   curl -fsS -X POST \
     -H "Authorization: Bearer ${COMFORT_ADMIN_TOKEN}" \
     http://127.0.0.1:9100/admin/tls/reload
   ```
3. Verify `generation` incremented in the JSON response and `comfort_tls_expiry_remaining_seconds` increased.
4. For compromised user credentials, call `AuthGuardVault::revoke_all_for_account(account_id, now_ms)`. To rotate global session signing keys across a maintenance window, restart with a new secret file so all legacy tokens invalidate cleanly.

## Database Backup & Restore

- **SQLite (`WAL` mode)**: Use SQLite's online backup command `sqlite3 /var/lib/comfort/world.sqlite3 ".backup '/backups/world-$(date +%F-%H%M).sqlite3'"` so active WAL readers/writers are never corrupted by raw `cp` without `-wal`/`-shm` consistency. Restore by stopping the service, replacing `world.sqlite3` (removing stale `-wal`/`-shm` files), and starting the service.
- **`WalStorage`**. Quiesce writes and close the store before copying the WAL. Restore into a new path first. On open, Comfort verifies each record digest, rejects a complete corrupt record, and repairs an incomplete final record before resuming writes. Compare representative balances and record versions before redirecting traffic.
- **PostgreSQL**. Create a logical backup with `pg_dump --format=custom --file=comfort.dump`. Restore into a separate empty database using `pg_restore --exit-on-error --dbname=comfort_restore comfort.dump` with connection settings provided by the operator. Compare the KV, balance, receipt and audit rows before switching the application connection.

## Incident Response & Safe Firewall Rollback

1. **Pre-Auth Flood**: Confirm `comfort_shield_shedding == 1` is protecting active sessions, or force shedding early:
   ```bash
   curl -fsS -X POST -d "force_shed" \
     -H "Authorization: Bearer ${COMFORT_ADMIN_TOKEN}" \
     http://127.0.0.1:9100/admin/shield/override
   ```
2. **False-Positive Rate Limit / Hysteresis Latch**: Reset override to `force_normal` or `auto`, and call `AppFirewallFallback::clear_all()`.
3. **Host `nftables` Rollback (Linux)**: Because Comfort isolates optional firewall rules inside `table inet comfort_shield`, run:
   ```bash
   sudo nft delete table inet comfort_shield
   ```
   This removes Comfort's ruleset in one atomic kernel operation without disturbing SSH (`port 22`) or system firewall chains.
4. **Volumetric Bandwidth Saturation**: Escalate immediately to upstream ISP / Anycast L3/L4 DDoS scrubbing provider; host software cannot clear saturated upstream links.
