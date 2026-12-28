# Comfort 5K Gameplay Workload Profile

Status: PREPARATION. This defines the representative 5K workload for
qualification. It replaces the synthetic movement+echo-only profile used in
the RC.1 and split-process trials.

## Design principles

1. Server-authoritative: every client action validated by the engine
   (Integrity policy, Shield, inventory/economy conservation).
2. Mixed traffic: not all players do the same thing at the same rate.
3. Bounded: every queue, map and buffer bounded; no unbounded growth.
4. Deterministic: the same seed produces the same offered load; trials are
   comparable.
5. Realistic churn: connections depart and reconnect; the cohort is not
   static.

## Population (5,000 sessions)

| Segment | Share | Count | Behavior |
|---|---|---|---|
| Active movers | 50% | 2,500 | Movement at 5 Hz, 24-256 B frames, within world bounds |
| Social | 20% | 1,000 | Chat at 0.5 Hz, occasional movement (0.5 Hz) |
| Traders | 15% | 750 | Inventory operations at 0.2 Hz, economy transfers at 0.1 Hz |
| Explorers | 10% | 500 | Movement at 2 Hz, world transitions every 5 min |
| Idle/authenticated | 5% | 250 | Connected, authenticated, minimal traffic (1 frame / 30 s) |

## Traffic mix

| Operation | Rate (per session) | Payload | Validation |
|---|---|---|---|
| Movement | 2.5 Hz average (segment-weighted) | 24 B | Integrity speed check |
| Chat | 0.1 Hz average (social segment) | 64-256 B | Cooldown, content bounds |
| Inventory query | 0.03 Hz (traders) | 32 B | Bounded response |
| Inventory transfer | 0.02 Hz (traders) | 48 B | Conservation, reach, cooldown |
| Economy transfer | 0.01 Hz (traders) | 48 B | Double-entry ledger, idempotency |
| World transition | 1/300 s (explorers) | 32 B | World capacity, spawn validation |
| Echo/heartbeat | 0.2 Hz (all) | 24 B | Round-trip measurement |

## Aggregate offered load (5,000 sessions)

| Metric | Value |
|---|---|
| Movement frames/s | 12,500 |
| Chat messages/s | 100 |
| Inventory operations/s | 37 |
| Economy transfers/s | 19 |
| World transitions/s | 17 |
| Heartbeats/s | 1,000 |
| Total frames/s | ~13,700 |
| Application bandwidth | ~0.5-1.5 Mbps |

## Connection churn and reconnection

- Baseline churn: 1% of sessions depart and reconnect every 10 min
  (50 departures + 50 reconnections per 10 min).
- Reconnect storm scenario: 20% of sessions (1,000) reconnect within a
  60-second window, simulating a network interruption recovery.
- Every departure is a graceful client close; every reconnection is a fresh
  authenticated handshake.

## Worlds

- 4 worlds: 2 high-population (2,000 each), 2 low-population (500 each).
- Explorers transition between worlds; the rest are assigned at connect.
- Spatial interest: players see nearby players (chunked interest grid).

## Failure scenarios (during soak)

| Scenario | Timing | Expected |
|---|---|---|
| Network partition (server side) | 1 min at t=4h | Clients time out, reconnect after partition; zero data corruption |
| Server graceful restart | t=8h | Clients reconnect; WAL recovery; no economy loss |
| Generator failover | t=12h | Remaining generators absorb the cohort; no gap in offered load > 5 s |
| Disk pressure (WAL volume) | t=16h | Bounded errors; no corruption; recovery after freeing space |

## Metrics to record per trial

- Tick p50/p95/p99/p99.9 (per world and aggregate).
- Reply p99.
- Server CPU (process and system), RSS.
- Frames offered, responses, drops, admission rejections, errors.
- Economy operations by result (success, insufficient funds, expired key,
  rejection).
- Integrity events by rule.
- Reconnections completed.
- ListenOverflows / ListenDrops (kernel counters).

## What this profile does not cover

- WAN conditions (packet loss, jitter, NAT rebinding).
- Malicious clients (covered by NEON security review and fuzzing).
- Client rendering or browser performance.
- Cross-transport play (ENet + TCP + WebSocket simultaneously) beyond the
  gateway smoke test.
