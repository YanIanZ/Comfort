# Comfort Monitoring and Alerting

Status: PREPARATION. Metrics exporter: comfort-security::metrics
(SentinelMetrics, Prometheus text format). Scrape interval 15 s.

## Metrics inventory

| Metric | Type | Labels | Meaning |
|---|---|---|---|
| comfort_sessions_active | gauge | transport | Currently authenticated sessions |
| comfort_tick_duration_ms | histogram | world | Engine tick duration (p50/p95/p99/p99.9) |
| comfort_reply_latency_ms | histogram | transport | Client reply round-trip |
| comfort_queue_drops | counter | direction, queue | Bounded-queue drops |
| comfort_admission_rejections | counter | reason | Admission control rejections |
| comfort_shield_rejections | counter | rule | Shield rule hits |
| comfort_economy_operations | counter | result | Ledger operations by outcome |
| comfort_wal_bytes | gauge | - | Current WAL size |
| comfort_wal_recovered_records | counter | - | Records recovered on start |
| comfort_tls_expiry_seconds | gauge | domain | Seconds until certificate expiry |
| comfort_integrity_events | counter | rule | Integrity/anti-cheat events |
| comfort_process_cpu_percent | gauge | - | Process CPU |
| comfort_process_rss_bytes | gauge | - | Process RSS |

## Alert rules

| Alert | Condition | Severity | Action |
|---|---|---|---|
| TickLatencyHigh | tick p99 > 40 ms for 5 min | warning | investigate; check CPU and queue drops |
| TickLatencyCritical | tick p99 > 100 ms for 2 min | critical | page on-call; consider shedding |
| ReplyLatencyHigh | reply p99 > 200 ms for 5 min | warning | check network and server CPU |
| SessionDropSpike | sessions_active drops > 10% in 5 min | critical | page; check errors and WAL |
| QueueDropsSustained | queue_drops > 0 for 10 min | warning | investigate backpressure |
| AdmissionRejections | admission_rejections > 0 for 5 min | warning | check Shield and connection quotas |
| ShieldRejectionsSpike | shield_rejections > baseline + 50% for 10 min | warning | possible attack; review |
| EconomyFailureSpike | economy_operations{result=error} > 0 for 5 min | critical | page; data integrity risk |
| WALGrowthAnomaly | wal_bytes grows > 2x baseline for 30 min | warning | check compaction |
| TlsExpiryWarning | tls_expiry_seconds < 30 d | warning | renew |
| TlsExpiryCritical | tls_expiry_seconds < 7 d | critical | renew immediately |
| ProcessDown | process liveness fails | critical | restart; page if repeated |
| RSSHigh | process_rss_bytes > 384 MiB | warning | memory leak investigation |

## Alert routing

- Critical: page on-call (owner or designate), 24/7 during qualification.
- Warning: ticket + notification, next business day.
- All alerts include: metric, current value, threshold, host, revision,
  runbook link.

## Dashboards

1. Session overview: active sessions, admission rate, reply p99, drops.
2. Tick performance: p50/p95/p99/p99.9 by world, CPU, RSS.
3. Security: Shield rejections by rule, integrity events, auth failures.
4. Storage: WAL bytes, recovered records, economy operations by result.
5. TLS: expiry per domain.

## Structured logging

JSON to journald/stdout. Fields: timestamp, level, message, session_id
(pseudonymous), world_id, tick, rule, error_code. Never log tokens, passwords
or payloads. Retain 30 days.

## Limitations

- Metrics are process-local; no multi-host aggregation in v1.2.
- Cardinality is bounded by SentinelMetrics design (no unbounded label sets).
- No distributed tracing in v1.2.
