# ADR 0003: Transport Fairness, UDP Anti-Amplification, and Bounded Anti-DDoS Shield

- **Status**: Accepted
- **Date**: 2026-12-24

## Context
Multiplayer servers face connection churn, UDP source-IP spoofing/amplification, malformed packet floods, slowloris HTTP connections, and noisy neighbors behind carrier-grade NAT or IPv6 `/64` allocations. Unbounded per-IP hash maps allow attackers to exhaust server RAM simply by rotating source addresses.

## Decision
1. **Pre-Allocation Validation & Stateless UDP Cookies**: Validate frame magic, protocol version, and size bounds before allocating heap structures. Require a stateless HMAC cookie echo (`comfort-adapter-enet`) before allocating session state or sending responses larger than the request (preventing UDP amplification).
2. **Bounded LRU+TTL Rate Limiter State**: All IP, subnet (IPv4 `/24`, IPv6 `/64`), and session token buckets reside in fixed-capacity tables with TTL expiration and deterministic eviction under pressure.
3. **NAT-Aware Tiered Quotas**: Separate individual IP burst budgets from `/24` and `/64` aggregate budgets, and give authenticated sessions independent fair-scheduled queues so one abusive client behind shared NAT does not permanently ban legitimate peers on the same IP.
4. **Hysteresis Overload Shedding**: Enter `Elevated` and `Critical` shedding modes using separate high/low watermarks (hysteresis) to prevent oscillation, shedding unauthenticated handshakes before established authenticated sessions, with explicit operator override controls.
5. **Host Firewall Safety**: `FirewallPlanner` generates auditable Linux `nftables` sets in dry-run mode with explicit rollback manifests and never mutates host firewall tables automatically without operator execution.

## Consequences
- Memory usage of `ShieldEngine` has a strict compile- and config-time upper bound regardless of attacker IP cardinality.
- Legitimate authenticated players retain high success rates during pre-auth handshake floods.
