# Changelog

All notable changes to **Comfort Framework** and **Comfort Engine** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### 1.6 runtime update

Runtime crates and the PostgreSQL adapter only. The SQLite, HTTP, ENet and Lua adapters,
the TypeScript SDK and the examples are unchanged. The package version is unchanged and
this is not a release.

#### Migration required

- WAL stores keep the highest deleted version and advance beyond it. After a key was
  deleted and the log compacted, older builds refuse the file. Never downgrade in
  place. Stop all writers and keep a verified backup of the old file first.
- The PostgreSQL adapter keeps the same floor in the new table `comfort_kv_floor` and
  audits deletes in the same transaction. Back it up and restore it together with
  `comfort_kv`. Do not run older writers against a migrated database.
- The SQLite adapter does not have this floor yet.

#### Changed

- Unknown configuration fields and configuration files above 1 MiB are rejected.
- Handshakes with malformed capabilities, mismatched message IDs, chat that is not
  UTF-8 and invalid deserialized identifiers are rejected.
- A session cannot take over the player of another one. Disconnect it first.
- `IDEMPOTENCY_KEY_EXPIRED` now tells callers to reconcile the original transaction.
  Never create a replacement key for a transfer with an unknown result.
- Writes to a WAL stop after a failed directory sync until the store is opened again.
- Tick periods keep the configured frequency, and a failed module tick stops the engine.
- World snapshots with impossible geometry are rejected.

#### Added

- Verified WAL backups with `WalStorage::backup_verified`, background compaction with
  at most one job per store, and an example for restoring a backup.
- One-use game tickets that end with their parent session.
- Optional byte limits for each receiver and each sender, and replacement of queued
  snapshots by newer ones.
- Position updates against acknowledged baselines, and checked travel between worlds.
- Review-only detectors in `Integrity`, validation helpers for application messages,
  client certificates for private TLS services, and further Shield and tick metrics.

#### Fixed

- PostgreSQL waits are bounded. Inconsistent receipts and invalid balances are refused.
- Invalid identities of trusted proxies are rejected before they are counted.

### 1.3 development

- Added an offline 5K workload calculator and a 5,000-transfer WAL recovery
  test. Live mixed qualification still needs a measured key retention budget.

- Gameplay v1 migration for custom clients. Send exactly `0x80` for Handshake and HandshakeAck and `0x00` otherwise. Rust and TypeScript now reject reserved bits and lengths above 65,507 bytes including the ID.

- Preserve the browser encoder’s ArrayBuffer type for WebSocket sends while keeping the public Uint8Array contract.

- WAL compaction now preserves existing sibling files and retains the original locked handle on replacement failure.

- Report client scheduling and exchange durations on LoadLab activity gaps. Keep the 750 ms deadline.
- Check scheduling fairness, world ordering and rejection of malformed datagram batches.

- Consume the owned datagram buffer during frame decode and release empty payloads.
- Count successful pre-auth checks in Shield admission metrics. Authenticated messages no longer increase this counter.
- Retry an initial interrupted, aborted or reset TCP accept immediately. Pace repeated failures with a cancellable delay up to 50 ms across gameplay and HTTP listeners.
- Add optional ENet challenge rate and burst limits that persist across queue drains.
- Keep 32 coordinator timings in LoadLab for diagnosing failed runs.
- Exercise repeated WAL compaction at the spent-key limit, session roaming and both ENet challenge drain paths.

### 1.2 qualification

- Verified the 24-hour, 5,000-session Linux loopback hold at e53e33f.
  The release remains at RC.1 pending the other gates. See ADR 0008.

### Fixed

- Restore the `comfort-bench` default for `cargo run -p comfort-benches` so the
  release smoke test still works with multiple profiling binaries.
- Keep compiler intermediates for all three CLI template tests inside their
  shared temporary directory, including with a global Cargo build directory.
- Keep nearby player IDs unique and ordered when merging interleaved spatial
  buckets. The B9 prototype now checks the engine against a sorted reference.
- Preserve original receipt balances across WAL compaction and recovery.
  Balance-only checkpoints no longer consume caller keys or replay-cache slots.
- Bound the WAL and in-memory idempotency index to 1,048,576 distinct keys by
  default. Use `WalStorage::open_wal_with_limits` to size the durable index.
  Older readers cannot open WALs containing the new `BalanceCheckpoint` record.

### Testing and quality (DEEPSEEK 1214)

- Add 31 property-based and regression tests: protocol codec round trips and
  corruption rejection (`comfort-protocol`), config validation bounds and TOML
  round trips (`comfort-core`), storage CAS/idempotency/WAL recovery
  (`comfort-storage`), inventory atomicity and conservation (`comfort-engine`).
- Add 12 engine lifecycle tests covering phase transitions, idempotent
  start/shutdown, restart rejection, tick monotonicity and clean `run_until_shutdown`.
- Add 6 failure-injection tests for WAL byte budgets, torn-tail recovery,
  idempotent replay, insufficient funds and compaction state preservation.
- Add two fuzz targets (`fuzz_gameplay_decode`, `fuzz_config_parse`) with seed
  corpora and fix a re-encode assertion in `fuzz_gameplay_decode`.
- Add cross-platform developer tooling: `scripts/dev-check.sh`,
  `scripts/dev-check.ps1`, `scripts/fuzz-smoke.sh`.
- Add testing documentation: `docs/testing/TEST_STRATEGY.md`,
  `docs/testing/REGRESSION_CATALOG.md`, `docs/testing/FUZZING_GUIDE.md`,
  `docs/testing/FAILURE_INJECTION.md`, `docs/development/DEVELOPER_TOOLING.md`,
  `docs/audits/DEEPSEEK_QUALITY_REPORT.md`.

### Documentation

- Limit the public benchmark claim to 5,000 concurrent TCP connections in short RC.1 loopback trials. Mark higher tiers as experimental and update the [roadmap](README.md#roadmap) through v2.5.
- Add the 5K production preparation set: hardware requirements, deployment
  architecture, resource budget, monitoring, backup/recovery, incident
  response, rollback procedure, 5K acceptance criteria, gameplay workload
  profile, load test plan, 24-hour soak plan and release readiness
  (docs/production/, docs/qualification/). Preparation only; no runtime
  change and no capacity claim beyond the existing 5,000-connection loopback
  result.

### Performance and qualification

- Add separate LoadLab server and generator executables with one-use authentication, measured cohort holds, configurable mixed payloads, reconnection and machine-readable reports.

- Wake TCP writers when outbound data arrives, reuse bounded socket buffers and retain the 128-connection listen backlog. Reject overlapping TCP endpoints until the old connection releases its identity.
- Avoid full player-map scans below the per-world budget and redundant spatial bucket scans on entry.
- Add experimental LoadLab tiers above 5,000 through 20,000, per-client reply checks, a full-cohort hold clock, bounded latency histograms and Linux process CPU deltas. Report incomplete runs as failures.
- Allow the minimal facade test suite to run independently of optional ENet, HTTP and SQLite adapters. See the [migration guide](docs/src/migrating-1.2.md).

### Measurement (2026-12-27)

- The [split-process screens](docs/benchmarks/2026-12-27-split-process-vps.md)
  on a shared x86_64 VPS passed at 5K, 10K and 15K for ten seconds.
  All sessions connected at 20K, but only 78.75% of scheduled requests
  received replies. The 25K overload experiment recorded 326,616 drops.

### Added

- Comfort Integrity adds server-side ordered gameplay intents, configurable detection,
  bounded responses, guarded item transfers and ledger payment authorization.
  LoadLab and the web preview validate gameplay. Browser movement and chat now
  require increasing sequence numbers. See [SDK integration](docs/src/integrity.md).

### Changed

- Reduce Comfort Integrity records from 48 to 40 bytes on arm64, preserve the
  full sequence range, share keys across sequential IDs and reuse the validated
  movement capacity across inputs.
  Single-step movements keep both collision checks and skip division.
- Compact Comfort Integrity player records and reclaim empty blocks on despawn.
  Add state-aware scoring rules, typed rejection reasons and configurable event
  history. The browser preview keeps counters without a per-socket event queue.


### Security

- Add opt-in absolute TCP authentication deadlines and bounded departure notifications for player cleanup.

- Apply Shield to engine TCP and UDP admission, isolate noisy sources, cap
  per-session frame rates and limit unauthenticated UDP reply bytes.
- Validate ENet sequence windows, forwarding chains, WebSocket handshakes
  and control frames. Bound credential reads and sandbox input and output.
- Gate package and binary releases on dependency and secret scans and
  include checksums in release attestations.

### Fixed

- Reject stale idempotency keys after the bounded receipt cache rotates (N-01, P2):
  a durable append-only index survives cache eviction, restart and WAL compaction, so a
  stale retry replays inside the replay window or fails with the deterministic
  `IDEMPOTENCY_KEY_EXPIRED` conflict instead of re-executing and moving balances twice.
- Preserve 256-slot inventory capacity and avoid allocating empty slots on failed deposits.
- Restore the pre-RC.1 `GatewayConfig` struct layout. TOML `gateway.ws_allowed_origins`
  is available via `DeploymentConfig`; pass it to `spawn_gateway_with_limits_and_origins`.
- Reject malformed and duplicate WebSocket Origin headers without treating them as
  native clients; disallow empty, opaque and wildcard allowlist entries.
- Allow same-origin external scripts and styles under the gateway CSP, and extract
  sandbox styles into a separate file rather than allow inline execution.
- Synchronize README, mdBook, npm scope/lockfile, SDK build entrypoints and A2NC license files/metadata for
  future distributions. Prior Apache grants and third-party licenses are unchanged.
- Add SDK build/test/package content verification and web-sandbox smoke to CI.
- Reopen affected release gates pending verification on the new revision. Previously
  published RC.1 artifacts are not changed by this follow-up.
- The browser sandbox and TypeScript SDK send one handshake ID. The sandbox returns framed acknowledgements and Pong replies. Duplicate handshake IDs and non-finite movement are rejected.
- Each sandbox connection now owns its socket. An idle player can no longer block other players' movement or broadcasts. The loopback regression suite starts the same server as the example.

### Threat model

- A slow reader can exhaust its own 256-event history or five-second application write deadline. The server disconnects that reader and retains the existing gateway connection budget, origin policy and handshake deadline. The HTTP adapter rejects further writes after an interrupted frame to prevent partial writes from corrupting the stream.

## [1.2.0-rc.1] - 2026-12-26

### RC1 Qualification Hardening

- WebSocket Origin allowlist (`gateway.ws_allowed_origins`): fail-closed per-origin
  validation on every RFC 6455 upgrade (403 for unlisted browser origins; native
  Origin-less clients unaffected). Wildcard allowlists rejected at config validation.
- Browser security headers on all gateway responses: `referrer-policy: no-referrer` and
  `content-security-policy` (default-src 'none'; script-src/style-src 'inline';
  connect-src 'self'; frame-ancestors 'none'; base-uri 'none').
- `web-sandbox` dev origin allowlist (127.0.0.1:8080 / localhost:8080).
- `fuzz/corpus/` gitignored.

### Verification

- Workspace: 85+ tests green (all-targets/all-features), fmt, clippy -D warnings, doc,
  doc-tests, cargo-deny, cargo-audit (workspace + fuzz locks) all clean.
- Live e2e: native/allowlisted WS handshake 101, cross-origin 403; CSP headers verified.
- Local ASAN fuzz: 200,000 runs per target, zero crashes.

## [1.2.0-beta.2] - 2026-12-26

### B2 Comfort LoadLab 2

- Extended LoadLab tiers to 7,500 and 10,000 (experimental) alongside 100-5,000.
- Harness: per-IP quota scaled to tier, hysteresis on resource-budget shedding
  (3 consecutive over-budget samples), fd_errors separated from server errors at
  experimental tiers, 95% session floor for 7.5k/10k, process-sample skip on
  transient ps failure.
- Qualified: 100/250/500/1,000/2,500/5,000 clean; 7,500 held at 97.8% (floor 95%)
  with tick p99 11.2 ms and RSS 131 MiB; 10,000 documented as host ceiling
  (macOS ephemeral ports) not engine capacity.
- Evidence: docs/benchmarks/2026-12-26-b2-loadlab2.md

### Packaging

- Container image target: ghcr.io/yanianz/comfort:1.2.0-beta.2 (release-packages.yml).
- npm target: @yanianz/comfort-client@1.2.0-beta.2 on the GitHub npm registry
  (publishConfig registry https://npm.pkg.github.com).

## [1.2.0-beta.1] - 2026-12-26

### B1 Comfort Web

### Added
- `examples/web-sandbox`: playable browser multiplayer sandbox. Rust server serves
  the static Canvas 2D client and drives an authoritative 32x32 tile world over
  WebSocket using `comfort-protocol` binary framing (handshake negotiation,
  session ids, player input, entity state, chat, ping/pong, join/leave).
- Browser client (`examples/web-sandbox/client/public`): dependency-free HTML + JS,
  keyboard + touch input, chat, latency display, and automatic reconnection.
  The client is never authoritative; the server validates and clamps all input.
- TypeScript client SDK preview (`clients/typescript`): connection, negotiation,
  typed messages, entity snapshots, structured `ProtocolError`, reconnection
  lifecycle. 7/7 codec tests pass; core is ~3.3 KiB gzip.
- Native-client interoperability test (`examples/web-sandbox/server/tests/`):
  verifies native comfort-protocol frames decode identically to browser frames.

### Security
- Handshake must complete within 10 seconds; chat bounded to 200 bytes;
  movement input validated as finite f32 and clamped server-side; path traversal
  rejected before filesystem access. Shield, rate limiting, and the isolated
  loopback admin plane remain enabled.

## [1.2.0-alpha.5] - 2026-12-26

### Changed (A5 Comfort Memory)

- `Inventory` now lazily allocates its slot backing storage on the first item deposit; empty inventories have zero heap allocation. `try_remove` on an unallocated inventory fails cleanly without allocating. Behavior contract (atomic add/remove/transfer, capacity, stack rules) unchanged.

### Performance Evidence

- A5 before/after in `docs/benchmarks/2026-12-26-a5-memory.md`: median peak RSS -272 KiB (-4.3%) with 250 players; idle RSS unchanged. Per-session target requires B2 LoadLab measurement.

## [1.2.0-alpha.4] - 2026-12-26

### Added (A4 Comfort Bridge)

- New `comfort-protocol` crate: transport-independent, versioned binary gameplay protocol with `TransportCapabilities` (reliability, ordering, datagram, max payload, encryption, backpressure, lifecycle; presets for TCP/UDP/ENet/secure WebSocket), `GameplayProtocol` codec (magic + version + flags + session ID + sequence + bounded payload), structured `MessageId` and `ProtocolError`, and handshake-based version/capability negotiation.
- Exposed as `comfort::protocol` in the SDK facade.

### Design

- Message ID carried in the payload's first two bytes (wire-explicit, extensible without version bumps); handshake flag marks pre-session messages; sequence numbers required for unreliable/unordered transports.
- WebTransport is not implemented; capability descriptions and versioned framing are the clean extension point (roadmap 1.7).

## [1.2.0-alpha.3] - 2026-12-26

### Changed (A3 Comfort Nexus)

- Remove one allocation + copy per received UDP datagram: the listener now decodes from a pooled `BytesMut` (bounded `BufferPool`) instead of allocating a fresh `Bytes` per packet. Buffer is recycled after processing.

### Performance Evidence

- A3 before/after in `docs/benchmarks/2026-12-26-a3-nexus.md`. Median tick p50 -7%; codec batching 26.6-38.0M fps (historical band). Full socket-level effect measured in B2 LoadLab.

## [1.2.0-alpha.2] - 2026-12-26

### Changed (A2 Comfort Reactor)

- Make `ComfortEngine::step_worlds_parallel` worker assignment deterministic: tasks are sorted by `WorldId` before chunking instead of relying on HashMap iteration order.
- Add per-world execution budget (`MAX_WORLDS_PER_TASK`) and formalize worker-cap (`MAX_PARALLEL_WORKERS`) and parallel-dispatch threshold (`PARALLEL_THRESHOLD`) constants.
- Add deterministic multi-world equivalence test (`parallel_world_equivalence.rs`) covering world insertion-order independence.

### Performance Evidence

- A2 before/after in `docs/benchmarks/2026-12-26-a2-multicore.md`. Single-world bench is within trial noise (sort overhead); multi-world scaling measured in B2.

## [1.2.0-alpha.1] - 2026-12-25

### Changed (A1 Comfort Reactor)

- Remove per-tick allocation from `ComfortEngine::step_tick` activity scheduling: transitions now use a reusable preallocated scratch buffer, and `GameEvent::ActivityPhaseChanged` carries a static phase name instead of an allocated `String`.

### Performance Evidence

- Reproduced 1.1.1 baseline (cold + 3 warm trials) in `docs/benchmarks/2026-12-25-baseline-1.1.1.md`.
- A1 before/after in `docs/benchmarks/2026-12-25-a1-reactor.md`: median tick p50 7.71 us -> 5.12 us (-34%); p99 inconclusive across trials and documented honestly.

### Added

- `crates/comfort-engine/tests/activity_transitions.rs` deterministic equivalence regression test.
- `docs/roadmap/COMFORT_1.2_ROADMAP.md`, `docs/roadmap/RELEASE_GATES.md`, `docs/roadmap/PERFORMANCE_BUDGET.md` (HyperCore milestone plan and gates).

## [1.1.0-rc.1] - 2026-12-25

- Complete `mdBook` chapters, strict `RUSTDOCFLAGS="-D warnings"` Rustdoc API reference (resolving `comfort` CLI/library doc target collision and broken intra-doc links), and `.github/workflows/pages.yml` GitHub Pages bundle validation workflow (`dist/pages`).
- Verify `cargo package --workspace --locked` across all 13 publishable crates in topological order (`comfort-core` through `comfort-adapter-wasm` and `comfort`), confirming Apache-2.0 `LICENSE` and packaged integration fixtures in every `.crate` archive.
- Verify two-pass byte-for-byte reproducible `1.1.0-rc.1` release binaries, CycloneDX 1.3 SBOMs (`97` components minimal / `138` components gateway), `SHA256SUMS.txt`, isolated Linux ARM64 `deploy/docker/Dockerfile` (`UID 10001`, `--network none`) smoke tests, and uncontended 6-trial Apple M2 benchmarks (`487,856 B` `release-minimal` binary, `2,512 KiB` median idle RSS, `1.82 ms` / `15 µs` pure engine startup, `5.77 µs` median tick `p99`, and `38.90M checks/sec` median Shield throughput).

## [1.1.0-beta.2] - 2026-12-25

- Re-qualify `comfort-loadlab` across all six progressive concurrency tiers (`100`, `250`, `500`, `1,000`, `2,500`, and `5,000` simultaneous TCP sessions) on the integrated `DeploymentConfig` + shared transport queue-budget + WASM/plugin stack in isolated Linux ARM64 (`0` errors, `0` drops, `5.82 ms` tick `p99`, `92,672 KiB` peak RSS, `74.5%` CPU at `5,000` sessions).
- Verify native runtime execution across macOS ARM64 (`aarch64-apple-darwin`, including live PostgreSQL `16.13` TLS + `pg_terminate_backend` reconnect and C `libenet 1.3.18` wire interop) and isolated Linux ARM64 (`aarch64-unknown-linux-gnu` on `rustc 1.89.0`, including dual-stack `nftables` apply/reapply/rollback) and record verified vs pending/unverified targets in `docs/audits/PLATFORM_QUALIFICATION.md`.

## [1.1.0-beta.1] - 2026-12-25

- Add optional capability-sandboxed WebAssembly plugin runtime (`comfort-adapter-wasm` / `comfort::adapters::wasm`, powered by `wasmi 2.0.6` per ADR 0006) enforcing instruction fuel budgets, `StoreLimitsBuilder` linear memory/table/instance caps, zero-WASI deny-by-default imports, bounded host-output accounting, and `PluginRegistry` hook integration while keeping `minimal` free of WASM dependencies.
- Add out-of-process subprocess plugin fault isolation (`comfort-adapter-lua::subprocess::SubprocessPluginSandbox`) isolating child crashes, hangs (wall-clock `kill()` deadline), stdout floods, and capability spoofing from the authoritative `ComfortEngine` process.
- Expand `comfort-cli` (`comfort`) with `comfort doctor`, `comfort firewall-plan`, `DeploymentConfig`-aware `comfort config check`, and runnable `--template minimal|sandbox|https-gateway` project scaffolding verified end-to-end by automated execution tests.
- Add runnable Rustdoc examples (`cargo test --workspace --all-features --doc`) across `comfort`, `comfort-core`, `comfort-engine`, `comfort-security`, `comfort-storage`, `comfort-adapter-lua`, and `comfort-adapter-wasm`.

## [1.1.0-alpha.3] - 2026-12-25

- Add bounded on-disk WAL ceilings (`WalStorage::open_wal_with_max_bytes`), crash-safe atomic WAL compaction (`WalStorage::compact`), and mid-record `ENOSPC` torn-write recovery tests preserving double-entry balance conservation and idempotency receipts.
- Reuse inbound tick and spatial query buffers, store validated world identifiers inline, and support deterministic batched movement across independent worlds.
- Require verified TLS for remote PostgreSQL traffic and support custom CA roots. Redact the PostgreSQL DSN in debug output.
- Preserve compare-and-swap, ledger balances, and receipt replay across independent PostgreSQL connections. Verify recovery after PostgreSQL backend termination and forced process termination for SQLite and embedded WAL. Enable full SQLite commit synchronization and validate a restored SQLite snapshot. Reject retries that reuse a receipt key for another transaction.
- Enforce a shared transport frame queue byte allowance. Isolate TCP and UDP replies, reclaim queued bytes on disconnect, expire idle UDP sessions, and reject oversized UDP frames before enqueuing.
- Preserve the v1.0 Rust configuration and Shield snapshot struct layouts. Expose custom deployment limits and authenticated-session counters through additive APIs.
- Integrate the SDK/CLI, package qualification, LoadLab, and WAL termination branches into a single Alpha.3 candidate. Migrate LoadLab to DeploymentConfig so load tests enforce deployment-wide resource budgets.
- Add a bounded, deny-by-default plugin registry (comfort-adapter-lua::plugin) with capability-checked manifests, per-plugin hook budgets, registry-wide limits, lifecycle status, and dispatch output caps.

## [1.1.0-alpha.2] - 2026-12-24

- Default the gateway to TLS 1.3. Deployments with TLS 1.2 clients can explicitly set `gateway.allow_tls12 = true`.
- Add complete RFC 8555 ACME client (`AcmeClient`, `AcmeAccountKey`, `spawn_acme_renewal_worker`) supporting `ES256` JWS, `badNonce` recovery, HTTP-01 and RFC 8737 TLS-ALPN-01 challenges, multi-domain PKCS#10 CSR issuance, atomic SNI rotation, mode `0600` key persistence, and automated expiry-window renewal.
- Add first-class RFC 6455 Secure WebSocket (`wss://` / `ws://`) gateway upgrades (`spawn_gateway_with_ws`, `WsSession`) with dedicated connection budgets, `max_response_body_bytes` caps, and RFC 8737 `acme-tls/1` immediate handshake termination.
- Enforce deployment-wide `ResourceBudgetConfig` (worst-case memory ceiling, `max_worlds`, `max_players_per_world`, and `PasswordVault` Argon2id concurrency/PHC parameter bounds).
- Improve `ShieldEngine` with connection admission (`check_connection_admission`), adaptive pre-auth throttling, per-session rate tracking, and IPv4-mapped / IPv6 `/64` rotation verification; verified IPv4 + IPv6 `nftables` dry-run, dynamic timeout sets, idempotent reapply, and rollback in an isolated Linux namespace.
- Add pure-Rust standard ENet 1.3 wire interoperability (`comfort_adapter_enet::reference_wire::Enet13Host`) verified live against C `libenet 1.3.18`, alongside exponential RTO backoff, fair per-peer outbound draining, and 20%-loss / 25ms-jitter / reconnect tests on `EnetEndpoint`.
- Deduplicated `base64` and `x509-parser` dependency trees across both Cargo lockfiles.

## [Unreleased] - B1 Comfort Web (feat/comfort-1.2-beta1-web)

### Added
- `examples/web-sandbox`: playable browser multiplayer sandbox. Rust server serves
  the static Canvas 2D client and drives an authoritative 32x32 tile world over
  WebSocket using `comfort-protocol` binary framing (handshake negotiation,
  session ids, player input, entity state, chat, ping/pong, join/leave).
- Browser client (`examples/web-sandbox/client/public`): dependency-free HTML + JS,
  keyboard + touch input, chat, latency display, and automatic reconnection.
  The client is never authoritative; the server validates and clamps all input.
- TypeScript client SDK preview (`clients/typescript`): connection, negotiation,
  typed messages, entity snapshots, structured `ProtocolError`, reconnection
  lifecycle. 7/7 codec tests pass; core is ~3.3 KiB gzip.
- Native-client interoperability test (`examples/web-sandbox/server/tests/`):
  verifies native comfort-protocol frames decode identically to browser frames.

### Security
- Handshake must complete within 10 seconds; chat bounded to 200 bytes;
  movement input validated as finite f32 and clamped server-side; path traversal
  rejected before filesystem access. Shield, rate limiting, and the isolated
  loopback admin plane remain enabled.

## [1.1.0-alpha.1] - 2026-12-24

- Fixed the mdBook build and added bounded CI parser fuzzing and explicit documentation tests.
- Updated bundled SQLite for RUSTSEC-2026-0459 and removed the unmaintained PEM parser. The workspace now requires Rust 1.89.
- Made session rotation atomic, bounded account revocation by the live session table, and removed internal vault data from Debug output.
- Repair an incomplete WAL tail before resuming writes, preserve complete corrupt records, and enforce a single writer.
- Added development release checks for reproducible binaries, per-binary CycloneDX reports, SHA-256 checksums and tag-scoped provenance.

## [1.0.0] - 2026-12-24

### Qualified
- Completed full **C0–C9**, **S0–S8**, and **P0–P6** qualification across all 16 workspace crates, adapters, examples, and benchmarks.
- Verified second independent consumer (`ArenaMatchmaker` PvP escrow + reliable/unreliable ENet simulation) alongside `comfort-example-sandbox-game` and `comfort-example-https-gateway`.
- Verified S7 security suite: live atomic `rustls` TLS 1.3 certificate rotation, ACME HTTP-01 & TLS-ALPN-01 responders, slowloris TLS deadline enforcement, client hostname verification, right-to-left CIDR `X-Forwarded-For` proxy spoofing mitigation, 10,000-IP bounded Shield memory & hysteresis pre-auth shedding with 100% authenticated session survival, Argon2id + session rotation + loopback admin RBAC, and seeded fuzz-corpus checks.
- Recorded P0–P6 release metrics on `aarch64-apple-darwin` (`rustc 1.99.0`): `476 KiB` `release-minimal` binary, `5.29 ms` cold startup, `2.5 MiB` idle / `6.1 MiB` peak RSS, `12.46 us` p50 / `19.71 us` p99 tick latency (250 players), `20.49M frames/s` packet batching, and `32.22M checks/s` Shield admission throughput.

## [0.1.0] - 2026-12-24

### Added
- Bootstrapped Cargo workspace (`comfort`, `comfort-core`, `comfort-testkit`, `comfort-net`, `comfort-storage`, `comfort-security`, `comfort-engine`) and optional adapters (`enet`, `http`, `sqlite`, `postgres`, `lua`).
- Typed IDs, validated `ComfortConfig`, structured `ComfortError`, secret-redacting `BoundedLogger`, and cycle-checked topological `ModuleManager` + `TypedRegistry`.
- `BufferPool`, zero-preallocation `FrameCodec` with MTU packet batching, quantum round-robin `ConnectionTable`, and generic async TCP/UDP transports.
- Pure-Rust `EnetEndpoint` reliable/unreliable-sequenced UDP adapter with stateless HMAC-SHA256 anti-amplification cookies.
- Chunked `WorldInstance`, `SpatialInterestGrid`, swept `Aabb2D` collision, 4-wide SoA batch AOI kernel, `ItemRegistry`, atomic `Inventory`, `CommandRouter`, validated `DialogSpec` DSL, `EventBus`, `QuestTracker`, and `ScheduledActivity`.
- `WalStorage` (SHA-256 crash-recoverable WAL), `SqliteStorage` (worker-isolated bundled WAL SQLite), and `PostgresStorage` (deadlock-ordered async PostgreSQL) implementing `KeyValueStore` and idempotent double-entry `EconomyLedger`.
- `TlsCertManager` (`rustls` TLS 1.3/1.2, atomic PEM hot-reload, X.509 expiry status, `AcmeChallengeStore` HTTP-01 & TLS-ALPN-01), `TrustedProxyPolicy`, `ShieldEngine` (bounded LRU+TTL IP/`/24`/`/64`/session limiters, `ReplayWindow`, hysteresis overload shedding), dry-run `FirewallPlanner` (`nftables`), `PasswordVault` (Argon2id), `AuthGuardVault` (HMAC-SHA256 session tokens + RBAC), and `SentinelMetrics` (Prometheus).
- Capability-sandboxed `ComfortScriptVm` and optional Roblox `LuauSandbox` (`--features luau`).
- Runnable examples (`minimal-server`, `sandbox-game`, `https-gateway`), integration/security/second-consumer test suite, `cargo-fuzz` targets, reproducible `comfort-benches`, Docker/systemd/proxy deployment profiles, GitHub Actions CI/Security/Release workflows, ADRs, and full `mdBook` developer documentation.
