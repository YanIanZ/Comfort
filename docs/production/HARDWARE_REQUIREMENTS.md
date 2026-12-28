# Comfort 5K Hardware Requirements

Status: PREPARATION. Figures marked **estimate** are derived from measured
LoadLab data on a shared 16-vCPU VPS; they are planning inputs, not verified
production results. Measure on the dedicated host before purchase.

## Measured basis

| Data point | Value | Source |
|---|---|---|
| Server CPU at 5K, split-process | 197% peak (2 cores of 16) | docs/benchmarks/2026-12-27-split-process-vps.md |
| Server RSS at 5K, split-process | 27.1 MiB peak | same |
| Memory per session (in-process, 20K-25K) | 5.5-6.8 KiB | docs/benchmarks/2026-12-27-x86_64-vps-baseline.md |
| Reply p99 at 5K | 188 ms (10 s hold) | split-process trial |
| Tick p99 at 5K | 4.6-12.6 ms depending on generator coupling | both baselines |

The 5K server footprint is small. The binding constraints are tail latency
stability under sustained mixed traffic and host interference, not raw CPU or
RAM. Do not over-provision CPU.

## Configurations

All configurations assume Linux x86_64 (Ubuntu 22.04 LTS or newer), the
release build, and the documented 5K workload.

### Minimum (qualification-only; not recommended for production)

| Resource | Value | Basis |
|---|---|---|
| vCPU | 4 dedicated | Measured 4-vCPU trial passed 5K with 150% CPU; limited headroom |
| RAM | 8 GiB | Server 27 MiB + OS + generators; 4x headroom on server RSS |
| Storage | 40 GB SSD | WAL + compaction working space + logs |
| Network | 1 Gbps, loopback or LAN | 5K x 24 B x 5 Hz x 2 (echo) = 1.2 MB/s (9.6 Mbit/s) before framing and transport overhead |
| File descriptors | 8,192 (soft) | 5K sockets + headroom |

### Recommended (production target)

| Resource | Value | Basis |
|---|---|---|
| vCPU | 8 dedicated cores | 2x the measured 4-vCPU result; absorbs tail spikes and background OS work |
| RAM | 16 GiB | 8x server RSS headroom; OS page cache for WAL and logs |
| Storage | 100 GB SSD (NVMe preferred) | WAL growth between compactions + logs + backups staging |
| Network | 1 Gbps unmetered, low-jitter | 5K sessions with protocol overhead and retransmits |
| File descriptors | 65,535 (soft) | Matches the measured qualification configuration |

### Headroom (growth / burst)

| Resource | Value | Basis |
|---|---|---|
| vCPU | 16 dedicated cores | Matches the split-process qualification host; 8x measured 5K CPU |
| RAM | 32 GiB | Matches the qualification host |
| Storage | 250 GB NVMe | WAL retention, log retention, backup staging |
| Network | 2x 1 Gbps bonded or 10 Gbps | Burst and redundancy |
| File descriptors | 131,072 | Above any qualified tier |

## Load generator separation

Load generators are separate processes and must not share cores with the
server during qualification. The split-process trials showed generator CPU
shares saturating at 150% on a shared host, distorting results.

- Generator resources: 1 dedicated core per 2,500 simulated clients (2
  generators for 5K), 2 GiB RAM per generator, separate network namespace or
  separate host.
- During the 24h soak, the generator host must be distinct from the server
  host, or the server must have exclusive use of its cores via taskset.

## OS and kernel configuration

| Setting | Value | Reason |
|---|---|---|
| net.core.somaxconn | 4096 | Measured configuration; listen backlog is 128 in the listener, keep somaxconn above it |
| net.ipv4.tcp_max_syn_backlog | 2048 | Measured configuration |
| net.ipv4.ip_local_port_range | 32768-60999 | Measured configuration |
| ulimit -n (server) | 65535 | Measured qualification configuration |
| ulimit -n (generator) | 8192 | soak5k.sh default |
| CPU governor | performance | Tail latency stability |
| Swappiness | 10 or lower | Avoid swap pressure during soak |

## Database configuration

Comfort uses an embedded WAL-backed store by default; no external database is
required in the default configuration. The Postgres adapter is optional.

- WAL volume: SSD, at least 2x expected WAL size between compactions.
- Compaction: schedule during low-traffic windows; compaction is CPU-bound.
- Postgres (if used): dedicated instance, synchronous_commit=on for economy
  durability, connection pool sized to the server's actor concurrency.

## Firewall

- Default deny inbound; allow only the game port and the HTTPS gateway port.
- Allow SSH from an administrative allowlist only.
- Apply the nftables plan produced by comfort-security::firewall (dry-run
  first, then apply with rollback script ready).
- Rate-limit new connections per IP at the firewall as a second layer behind
  Shield.

## Reverse proxy and upstream protection

- TLS terminates at the server (rustls) or at a reverse proxy (nginx/Caddy)
  with the trusted-proxy CIDR allowlist configured so X-Forwarded-For is
  spoof-resistant.
- If a proxy is used, add it to comfort-security::proxy TrustedProxyPolicy.
- DDoS protection: upstream scrubbing or provider-level rate limiting; the
  framework makes no DDoS-proof claim.

## Backup infrastructure

- WAL + compaction snapshots to a separate volume or off-host object storage.
- Daily full backup, WAL shipping every 15 minutes (estimate; tune to the
  recovery point objective).
- Restore drills are part of qualification (see BACKUP_AND_RECOVERY.md).

## Cost control

Do not buy 16 cores if the 5K workload measures comfortably within 8. The
measured 5K server CPU is ~2 cores. Buy for tail-latency headroom and
redundancy, not for benchmark numbers.
