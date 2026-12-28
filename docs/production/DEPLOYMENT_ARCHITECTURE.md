# Comfort 5K Deployment Architecture

Status: PREPARATION. This document describes the target production
architecture and the runbook to reach it. No deployment is authorized without
owner approval.

## Topology

```
                        Internet
                           |
                  [upstream DDoS scrubbing]
                           |
                    [edge firewall]
                           |
              +------------+------------+
              |                         |
      [HTTPS gateway :443]      [game listener :PORT]
              |                         |
         [reverse proxy]          [comfort server]
              |                         |
              +------ comfort server ---+
                           |
                  [WAL volume / backups]
```

Single-host deployment. No mandatory external services. The server owns
authoritative state; the gateway and proxy are untrusted ingress.

## Components

| Component | Role | Configuration source |
|---|---|---|
| comfort-server | Authoritative engine, Shield, integrity, storage | comfort-core ComfortConfig + deployment TOML |
| HTTPS gateway | TLS termination, WebSocket for browser SDK | examples/https-gateway; comfort-security::tls |
| Reverse proxy (optional) | HTTP routing, ACME HTTP-01 | nginx/Caddy; trusted-proxy CIDR in comfort-security::proxy |
| nftables | Ingress filtering, rate limiting | comfort-security::firewall dry-run plan |
| WAL storage | Durable state, idempotency index, economy ledger | crates/comfort-storage |

## Ports

| Port | Purpose | Exposure |
|---|---|---|
| 443 | HTTPS gateway (browser SDK, ACME) | Public |
| Game port (configurable, e.g. 17104) | TCP game listener | Public |
| 22 | SSH | Administrative allowlist only |

## Installation procedure

1. Provision the host per HARDWARE_REQUIREMENTS.md (recommended or headroom).
2. Install Rust 1.89+ (MSRV) and a native C compiler for ENet.
3. Clone the repository at the release tag.
4. `cargo build --release --locked -p comfort` and the gateway example.
5. Run `tools/secret-scan.sh` and `cargo deny check` on the built tree.
6. Generate or provision TLS certificates (see TLS provisioning below).
7. Apply the nftables plan from `comfort-security::firewall` (dry-run, review,
   apply with rollback ready).
8. Start the server as a systemd service with the deployment TOML.
9. Verify health checks and metrics endpoints.
10. Run the smoke test: `cargo run -p minimal-server -- --smoke-test` (build
    check) then a 30-second LoadLab screen run against the live port.

## Configuration management

- All configuration in a single versioned TOML file, owned by the service user,
  mode 0600 for files containing secrets.
- Secrets (TLS keys, session signing keys) from the environment or a secrets
  manager, never in the TOML in git.
- Config changes require a restart (no hot reload in v1.2 except TLS PEM
  reload via comfort-security::tls).

## TLS provisioning

Preferred: ACME HTTP-01 via comfort-security::tls AcmeChallengeStore behind a
reverse proxy that forwards `/.well-known/acme-challenge/`.

Alternative: provision certificates externally and use
`TlsCertManager::from_pem_files` with atomic
`reload_from_pem_files` for zero-downtime renewal.

Monitor `earliest_expiry_remaining_secs`; alert at 30 days (warning) and
7 days (critical).

## Health checks

| Check | Method | Interval | Failure action |
|---|---|---|---|
| Process liveness | systemd Unit active | 10 s | restart |
| TCP listener | connect to game port | 30 s | alert + investigate |
| HTTPS gateway | HTTPS request to /health | 30 s | alert + investigate |
| Metrics freshness | Prometheus scrape | 15 s | alert |
| WAL writability | periodic write probe | 60 s | alert (degraded) |

## Metrics

Prometheus text exporter via comfort-security::metrics SentinelMetrics.
Scrape every 15 s. Key series:

- `comfort_sessions_active` (gauge)
- `comfort_tick_duration_ms` (histogram: p50/p95/p99/p99.9)
- `comfort_reply_latency_ms` (histogram)
- `comfort_queue_drops` (counter)
- `comfort_admission_rejections` (counter)
- `comfort_shield_rejections` (counter)
- `comfort_wal_bytes` (gauge)
- `comfort_economy_operations` (counter, by result)
- `comfort_tls_expiry_seconds` (gauge)

See MONITORING_AND_ALERTING.md for thresholds and alert routing.

## Structured logs

- Logs to journald (systemd) or stdout (container); JSON structured format.
- Log levels: ERROR (data loss, crash), WARN (degradation, retries),
  INFO (session lifecycle), DEBUG (per-tick detail, disabled in production).
- Retain 30 days (estimate); ship to a central store if available.
- Never log session tokens, passwords or player payloads.

## Graceful shutdown

`systemctl stop comfort` sends SIGTERM. The server:
1. Stops accepting new connections.
2. Drains bounded outbound queues (with a deadline).
3. Flushes the WAL and checkpoints.
4. Shuts down in reverse dependency order (comfort-engine runtime behavior).

Shutdown timeout: 30 s, then SIGKILL (WAL recovery handles the crash).

## Rolling restart

Single-host deployment: rolling restart is a maintenance window. Procedure:
1. Announce maintenance.
2. Graceful shutdown.
3. Apply updates (binary, config, TLS).
4. Start and verify health checks.
5. Run a 30-second LoadLab screen before reopening.

Multi-instance rolling restart is out of scope for v1.2 (no distributed
simulation).

## Operational limitations

- Single host; no horizontal scaling in v1.2.
- TLS hot reload only; other config requires restart.
- No mandatory external services; Postgres is optional.
- Loopback benchmark results do not establish WAN capacity.
- No DDoS-proof claim.

## Incident response

See INCIDENT_RESPONSE.md. Rollback: see ROLLBACK_PROCEDURE.md.
