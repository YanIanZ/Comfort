# Current roadmap and historical milestones

Comfort 1.3.0 · [release notes and migration](https://github.com/YanIanZ/Comfort/blob/v1.3.0/docs/releases/1.3.0.md). Browser APIs remain previews. Earlier entries reflect the status at the time of testing.

Comfort 1.3 passed the [24-hour TCP hold](benchmarks.md#comfort-13-soak). Comfort 1.2 passed the [24-hour 5K loopback test](benchmarks.md#comfort-12-soak) on e53e33f. The [roadmap](https://github.com/YanIanZ/Comfort/blob/main/README.md#roadmap) keeps 5K as the primary 1.3 qualification target and schedules optional experiments at 10K, 15K and 20K in versions 1.3, 1.4 and 1.5 respectively. The [RC.1 TCP loopback tests](benchmarks.md#rc1-tcp-loopback-trials) passed 5,000 concurrent connections across all three configurations. Larger counts remain experimental.

The 1.2.0-rc.1 workspace records A1–A5, B1–B2 and RC.1 as implemented. RC.1 artifacts were verified on the tagged revision; desktop browser automation passed on 72f16b2. Mobile device testing remains open. See the [HyperCore roadmap](https://github.com/YanIanZ/Comfort/blob/main/docs/roadmap/COMFORT_1.2_ROADMAP.md) and [progress ledger](https://github.com/YanIanZ/Comfort/blob/main/docs/roadmap/PROGRESS.md).

The [software design document](SDD.md#web-preview-regression-coverage) records the WebSocket handshake and session isolation tests. See the [LoadLab results](benchmarks.md#rc1-tcp-loopback-trials) for per-tier limits on Linux x86_64.

## Historical 1.0 milestones

For current status and revised milestone evidence, see the [1.1 qualification ledger](https://github.com/YanIanZ/Comfort/blob/main/docs/roadmap/PROGRESS.md). The entries below record the original milestone claims.

Statuses follow the V3 governance contract:
- `DONE`: Implemented and verified locally with automated tests, smoke runs, or benchmarks.
- `REVIEW`: Implemented locally and awaiting owner approval (license & first public GitHub push).
- `UNVERIFIED`: Configured in CI/deploy templates (`Linux nftables` kernel execution, `Windows` native runner, live external `PostgreSQL` daemon) not executed directly on the macOS ARM64 build host.

## Framework Milestones (`C0–C9`)

| Milestone | Status | Evidence |
|---|---|---|
| **C0**: Workspace audit, provenance check, ADRs, threat model, empty repo `YanIanZ/Comfort` | `DONE` | `docs/adr/0001..0005`, `docs/src/threat-model.md`, `tools/secret-scan.sh`, `gh repo view YanIanZ/Comfort` |
| **C1**: Workspace, typed config, module lifecycle, typed registry, errors, bounded logger, testkit, minimal server | `DONE` | `crates/comfort-core`, `crates/comfort-testkit`, `examples/minimal-server` (`--smoke-test` PASS) |
| **C2**: Engine runtime, tick scheduler, TCP/UDP transport, bounded queues, quantum fairness, cancellation, metrics | `DONE` | `crates/comfort-net`, `crates/comfort-engine/src/runtime.rs`, `adapters/enet` (30% loss recovery test PASS) |
| **C3**: Chunked world, `SpatialInterestGrid`, swept `Aabb2D` collision, `ItemRegistry`, atomic `Inventory`, fixtures | `DONE` | `crates/comfort-engine/src/{world,inventory}.rs`, `crates/comfort/tests/fixtures/spawn_world.json` |
| **C4**: Lock-free-across-await storage traits, SQLite & PostgreSQL adapters, idempotent double-entry ledger, WAL recovery | `DONE` | `crates/comfort-storage`, `adapters/sqlite`, `adapters/postgres`, 300-tx seeded property/fault test PASS |
| **C5**: Typed RBAC commands, validated Dialog DSL, bounded EventBus, Quests, Activities, sandboxed Lua/Luau, sandbox example | `DONE` | `crates/comfort-engine/src/gameplay.rs`, `adapters/lua` (`--features luau` PASS), `examples/sandbox-game` PASS |
| **C6**: Hardened HTTPS gateway and mandatory Security & Shield roadmap `S0–S8` | `DONE` | `crates/comfort-security`, `adapters/http`, `examples/https-gateway` (`--smoke-test` PASS) |
| **C7**: Independent second consumer (`ArenaMatchmaker`), extension contracts, read-only Wureta compatibility guide | `DONE` | `crates/comfort/tests/integration.rs` (`c7_second_consumer_*` PASS), `docs/src/compatibility.md` |
| **C8**: Complete mdBook docs, Docker/systemd/proxy profiles, reproducible release workflow, cross-platform CI | `DONE` | `docs/src/*`, `deploy/{docker,systemd,proxy}`, `.github/workflows/{ci,security,release}.yml` |
| **C9**: Benchmarks, fuzz targets, fault injection, secret audit, `1.0.0` qualification & owner push approval gate | `DONE` | Verified locally; Apache-2.0 license and public release `v1.0.0` approved by owner (`YanIanZ/Comfort`) |

## Security & Networking Milestones (`S0–S8`)

| Milestone | Status | Evidence |
|---|---|---|
| **S0**: Threat model & residual risk documentation | `DONE` | `SECURITY.md`, `docs/src/threat-model.md` |
| **S1**: Comfort TLS (`rustls` 1.3/1.2, atomic PEM reload, expiry status, ACME HTTP-01 & TLS-ALPN-01) | `DONE` | `crates/comfort-security/src/tls.rs`, live TLS rotation integration test PASS |
| **S2**: Comfort Gateway (bounded headers/body/WS frames, deadlines, CIDR proxy sanitizer, loopback admin plane) | `DONE` | `adapters/http/src/lib.rs`, `crates/comfort-security/src/proxy.rs` |
| **S3**: Comfort Shield (bounded LRU+TTL IP/`/24`/`/64`/session buckets, UDP cookies, replay window, hysteresis) | `DONE` | `crates/comfort-security/src/shield.rs`, `adapters/enet/src/lib.rs` |
| **S4**: Comfort Firewall (dry-run `nftables` planner + rollback script + cross-platform `AppFirewallFallback`) | `DONE` (`nft` kernel exec `UNVERIFIED` on macOS) | `crates/comfort-security/src/firewall.rs`, `docs/src/anti-ddos.md` |
| **S5**: Comfort Auth/Guard/Vault (Argon2id, HMAC-SHA256 tokens, rotation/revocation, RBAC, `SecretValue` redaction) | `DONE` | `crates/comfort-security/src/auth.rs` |
| **S6**: Comfort Sentinel/Pulse (bounded-cardinality metrics, hysteresis override, Prometheus `/metrics`) | `DONE` | `crates/comfort-security/src/metrics.rs` |
| **S7**: Bounded local verification (malformed frames, slow TLS, 10k-IP churn, proxy spoofing, RBAC denial, fuzz corpus) | `DONE` | `crates/comfort/tests/integration.rs` (`s7_security_verification_*` PASS), `fuzz/fuzz_targets/*` |
| **S8**: Operational runbooks (incident response, cert renewal, backup/restore, `nftables` rollback, disclosure policy) | `DONE` | `docs/src/operations.md`, `SECURITY.md` |

## Lightweight Polyglot Optimization (`P0–P6`)

| Milestone | Status | Evidence |
|---|---|---|
| **P0**: Seeded baseline & release measurements (startup `5.29 ms`, idle RSS `2.5 MiB`, tick p99 `19.71 us`) | `DONE` | `benches/src/main.rs`, `docs/src/benchmarks.md` |
| **P1**: `BufferPool`, `SmallVec` spatial hash, MTU packet batching (`20.4M frames/s`), worker-isolated SQLite | `DONE` | `crates/comfort-net`, `crates/comfort-engine` |
| **P2**: Safe 4-wide SoA vectorizable spatial kernel (`12.21 us` / 10k entities) + differential scalar test | `DONE` | `crates/comfort-engine/src/world.rs` (`soa_batch_filter_matches_scalar_reference`) |
| **P3**: Capability-sandboxed scripting (`ComfortScriptVm` + optional `LuauSandbox` with fuel & memory ceilings) | `DONE` | `adapters/lua/src/lib.rs` |
| **P4**: Batch compute boundary evaluation (CPU SoA fallback verified sufficient without mandatory GPU dependency) | `DONE` | `docs/adr/0005-polyglot-and-scripting-boundaries.md`, `docs/src/benchmarks.md` |
| **P5**: Zero mandatory external daemons; embedded WAL & SQLite + optional PostgreSQL | `DONE` | `crates/comfort-storage`, `adapters/{sqlite,postgres}` |
| **P6**: Release profile comparison (`476 KiB` `release-minimal`, `624 KiB` `minimal`, `3.0 MiB` `standard`) | `DONE` | `docs/src/benchmarks.md` |
