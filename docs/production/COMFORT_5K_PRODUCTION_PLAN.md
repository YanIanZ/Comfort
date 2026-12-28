# Comfort 5K Production Plan

Status: PREPARATION (this document plans qualification; it does not claim it).

Owner: YanIanZ (sole approval authority for push, merge, tag, publication and
deployment). This plan changes no code and no runtime limit.

## 1. Mission

Prepare Comfort Framework for its first production-oriented deployment sized
for 5,000 concurrent players. This is a preparation and qualification-planning
phase. No large architectural rewrite starts from this plan.

## 2. Verified baseline (repository state at 0fd4145, 2026-12-27)

The following are verified on this working tree, branch perf/opus-tail-latency:

| Area | State | Evidence |
|---|---|---|
| Workspace tests | 202/202 pass (all features, doctests included) | cargo test --workspace --all-features --locked |
| Formatting | clean | cargo fmt --all -- --check |
| Strict clippy | clean | cargo clippy --workspace --all-targets --all-features --locked -- -D warnings |
| Engine | fixed-timestep ComfortEngine, chunked worlds, spatial interest grid, swept AABB collision, inventory, dialog DSL, quest tracker | crates/comfort-engine |
| Networking | bounded FrameCodec with MTU batching, ConnectionTable with global/per-IP quotas, bounded queues, quantum fair scheduling, async TCP/UDP listeners | crates/comfort-net |
| Security (Shield S1-S6) | rustls TLS 1.3/1.2 with atomic PEM reload + ACME HTTP-01/TLS-ALPN-01, trusted-proxy XFF, bounded LRU+TTL Shield token buckets, replay window, hysteresis overload shedding, nftables dry-run planner, Argon2id + rotating session tokens + RBAC, bounded Sentinel metrics + Prometheus exporter | crates/comfort-security |
| Integrity / anti-cheat | Integrity policy engine (speed, action rate, cooldown, reach, decay, throttling, quarantine/disconnect recommendations) running per live player | crates/comfort-engine/src/integrity.rs |
| Storage | optimistic concurrency, durable idempotency index (N-01 remediated), double-entry economy ledger, actor authorization, audit log, SHA-256 checksummed WAL with crash recovery, compaction | crates/comfort-storage |
| Adapters | ENet, HTTP, SQLite, Postgres, Lua, WASM | adapters/ |
| SDK | TypeScript browser SDK + web-sandbox example (B1); public SDK integration example compile-verified for Wureta | docs/src/wureta-readiness.md |

### Verified LoadLab evidence (distinct workloads, not interchangeable)

| Trial | Host | Result | Caveat |
|---|---|---|---|
| RC.1 loopback, in-process, 3 affinity configs | Ubuntu 22.04 x86_64 VPS, 16 vCPU | 5,000 sessions pass all three (tick p99 12.6/28.0/26.7 ms); 7,500+ fails with TCP connect deadline | In-process generator inflates server CPU; listen overflows observed in failed tiers |
| Split-process 5K/10K/15K | Same shared VPS | 5K: tick p99 9.6 ms, reply p99 188 ms, server RSS 27.1 MiB, 197% CPU, zero errors | 10-second hold, shared host |
| x86_64 VPS baseline (in-process) | Same shared VPS | 5K hold tick p99 4.6 ms; 20K hold tick p99 28.7 ms, zero errors; 25K overload experiment | In-process generator shares cores |
| 24h soak (W-06) | Shared macOS host | Two attempts, no result; host contention, not a Comfort defect | Must re-run on quiet/dedicated host |

The 5.5 ms tick p99 figure is a **research target**, not a gate. The current
soak gate is 40 ms p99 with the documented 5K workload.

### Experimental vs verified

- Verified: 5,000 concurrent TCP loopback sessions, short holds, multiple
  configurations, on Linux x86_64.
- Verified: 202/202 workspace tests, fmt, strict clippy, rustdoc, dependency
  audit (cargo deny + cargo audit clean at b571b27), secret scan.
- NOT verified: sustained 24-hour 5K hold (W-06 blocked on host), production
  WAN conditions, cross-transport play, NEON confirmation of N-01 closure
  (W-02), cross-platform CI on the final candidate (W-07/S-07), reproducible
  release artifacts on the final revision.

## 3. Release blockers

| ID | Blocker | Owner | Path to closure |
|---|---|---|---|
| B-01 | NEON confirmation of N-01 closure (W-02) | NEON | Confirm against docs/audits/NEON_RELEASE_VERDICT.md step 4; verdict upgrades to APPROVED WITH DOCUMENTED LIMITATIONS |
| B-02 | 24-hour 5K soak on dedicated host (W-06) | CARBON | Run tools/loadlab/soak5k.sh soak on a quiet host; archive summary, logs, host profile, binary hashes |
| B-03 | Cross-platform CI on final candidate (W-07, S-07) | Owner | Rerun the full gate after the local default-run fix lands; branch-protection evidence remains owner-side |
| B-04 | Reproducible artifacts + SBOM + checksums on final revision | SOL | Rebuild, verify SHA-256, regenerate SBOMs |
| B-05 | Production infrastructure not provisioned (TLS, firewall, backup, monitoring) | SOL | Execute deployment runbook; see DEPLOYMENT_ARCHITECTURE.md |
| B-06 | 5K workload is synthetic loopback, not representative gameplay | FABLE + DEEPSEEK | Implement and validate the GAMEPLAY_WORKLOAD_PROFILE.md mix |
| B-07 | Storage failure injection + recovery evidence at production scale | SOL | Run backup/restore and disk-full drills per BACKUP_AND_RECOVERY.md |

## 4. Agent assignments

| Agent | Lane | Tasks |
|---|---|---|
| OPUS | Engine and tick profiling | Per-world CPU accounting; tick p50/p95/p99/p99.9 under the 5K mixed workload; headroom measurement; no security weakening |
| CARBON | Networking, memory, LoadLab | Run 5K baseline + repeated trials + 24h soak on dedicated host; accept-queue tuning evidence; RSS and queue trend reports |
| DEEPSEEK | Benchmark scripts and regression automation | Deterministic workload mix; soak/reconnect automation; CI regression alerts on tick p99 and RSS |
| SOL | Security, TLS, storage, backup, recovery, reliability | Deployment runbook, TLS provisioning, firewall, backup/restore drills, disk-full injection, incident runbooks |
| FABLE | Gameplay validation, AntiCheat, inventory/economy correctness | Workload realism (movement, chat, inventory, economy); integrity-rule validation under load; no correctness shortcuts |
| NEON | Independent security and integrity audit | Confirm N-01 closure; audit the production deployment configuration; approve release only after B-01..B-04 |

One implementation owner per task. Parallel execution where scopes do not
overlap. No agent merges or publishes without owner approval.

## 5. Qualification phases

1. Baseline: reproduce the 5K split-process result on the dedicated host.
   Record tick p50/p95/p99/p99.9, reply p99, server CPU, server RSS, errors,
   drops, admission rejections.
2. Repeated controlled trials: 6+ warm runs of the 5K mixed workload; report
   all trials; median aggregate; no cherry-picking.
3. 24-hour representative soak: one uninterrupted 86,400-second hold with all
   5,000 authenticated sessions using the gameplay workload mix. Inspect RSS
   and queue trends; verify recovery.
4. Failure injection: storage failure (disk full, WAL corruption, restore),
   network interruption (partition, reconnect storm), reconnection.
5. Independent NEON approval and owner sign-off.

## 6. Performance budget

- Target: tick p99 <= 5.5 ms under the documented 5K workload (research
  target, not a gate).
- Soak gate: tick p99 < 40 ms, reply p99 < 200 ms, zero errors, zero drops,
  zero admission rejections, server RSS <= 384 MiB.
- Server CPU budget: <= 400% of available cores at 5K sustained.
- No weakening of Shield, integrity rules or gameplay correctness to meet the
  5.5 ms target.

## 7. Capacity claim policy

Public capacity claims stay at 5,000 or lower until the corresponding
qualification is complete. 20K remains a future scalability objective
(isolated Linux ARM64, v1.5). No DDoS-proof or production-capacity claim from
local simulations.

## 8. Out of scope

Distributed simulation, multi-region scaling, WebTransport, WebGPU rendering,
game editor. No mandatory external services in the default configuration.
