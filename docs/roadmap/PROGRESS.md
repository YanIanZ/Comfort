# Comfort Framework progress

## Fortress 1.4 · 30 December 2026

The [24-hour 5K TCP loopback run](https://github.com/YanIanZ/Comfort/blob/v1.4.0/docs/benchmarks/cf14-5k-soak.md) passed.
Tick p99 regressed by 1.323 ms compared with 1.3. Real player data,
mixed network qualification and higher capacity remain separate gates.
Earlier entries are historical.

Comfort 1.3.0 · [release notes and migration](https://github.com/YanIanZ/Comfort/blob/v1.3.0/docs/releases/1.3.0.md). Browser APIs remain previews. Earlier entries reflect the status at the time of testing.

See the [1.3 local gate record](COMFORT_1.3_GATES.md) and [dependency review](../audits/COMFORT_1.3_DEPENDENCIES.md) for the follow-up to abe99b0.

## 1.3 development, 2026-12-28

- Added an offline 5K workload calculator and a 5,000-transfer WAL recovery
  test. Live mixed qualification still needs a measured key retention budget.

The gameplay decoder now rejects noncanonical flags and oversized messages. See [wire migration and fuzz evidence](../audits/COMFORT_1.3_SECURITY.md).

PR #46 includes WAL compaction hardening. The primary qualification workload is 5,000 active clients. Larger runs are optional, including the 50,000-client research objective. The shared-host 1.2 soak passed. Independent review and remaining release checks stay open.

## 1.2 candidate follow-up, 2026-12-27

[PR #32](https://github.com/YanIanZ/Comfort/pull/32) restores benchmark
selection, checks spatial observer ordering and fixes receipt replay after
compaction. See the [engineering ledger](../PROGRESS.md) for the key budget,
local test results and the remaining qualification work. The release stays
at RC.1 pending independent review and remaining release gates. The
[24-hour 5K loopback hold](../benchmarks/2026-12-27-5k-soak.md) passed on e53e33f.

## Current connection benchmark

The [RC.1 Linux report](../benchmarks/2026-12-26-rc1-loadlab-linux-x64.md) supports a public benchmark of 5,000 simultaneous TCP loopback connections in 10–30 second trials. The [split-process screens](../benchmarks/2026-12-27-split-process-vps.md) missed the traffic target at 20K and 25K. The [current roadmap](../../README.md#roadmap) prioritizes the [24-hour 5K trial](../benchmarks/2026-12-27-5k-soak.md) for 1.2. Larger tiers are experiments for later releases.

## Comfort 1.2 gameplay integrity

See the [integration handoff](../PROGRESS.md) and [SDK guide](../src/integrity.md).

## Comfort 1.1 progress

| Task | Owner | Status | Changed files | Commit reference | Evidence and next action |
| --- | --- | --- | --- | --- | --- |
| H0.1 Baseline | Codex | REVIEW | `docs/audits/`, `docs/benchmarks/` | Base `cf39f3d` | Architecture and security snapshots plus five raw benchmark trials. The 12-crate API comparison passed at PR #6. Initial-import source provenance remains under review. |
| H1.1 Hosted failure diagnosis | Codex | VERIFIED | This ledger | Base `cf39f3d` | CI run 51542728983 cancelled the macos-14 job while other available jobs passed. GitHub did not provide that cancelled job's log. Security run 51542729027 failed to resolve two action pins. Release run 51542731162 failed to resolve its provenance pin in Windows setup and cancelled three other jobs. |
| H1.2 CI and supply chain repairs | Codex | VERIFIED | `.github/workflows/`, `Cargo.toml`, `Cargo.lock`, `fuzz/Cargo.lock`, `docs/book.toml`, security TLS and testkit | `0f6380c` | On newer main runs, the lint gate stopped at obsolete mdBook config and cargo-deny stopped on two advisories. PR #6 passed hosted CI, security and four-target release rehearsal at `17d9b8e`. Tagged attestation remains pending. |
| H2.1 Session hardening | Codex | VERIFIED | `crates/comfort-security/src/{auth,lib}.rs` | `b73a8ed` | Workspace tests and PR #6 CI passed, including concurrent rotation, TLS and RBAC. Deployment-wide qualification remains open. |
| H7.1 Writable WAL recovery | Codex | VERIFIED LOCALLY | `crates/comfort-storage/src/lib.rs` | `f119ba4` | Targeted storage suite passed reopen, continued writing, second recovery, complete corruption refusal, single-writer locking and writer exit without destructors. External process-kill coverage passed at `7b25867`. Disk-full coverage remains open. |
| H13.1 Release workflow | Codex | REVIEW | `.github/workflows/release.yml` | `0f6380c` | PR #6 reproduced both binaries on four hosted targets and all sixteen downloaded artifact checksums matched. Tagged signing remains pending. |

Hosted runs: [initial CI](https://github.com/YanIanZ/Comfort/actions/runs/51542728983), [initial security](https://github.com/YanIanZ/Comfort/actions/runs/51542729027), [initial release](https://github.com/YanIanZ/Comfort/actions/runs/51542731162), [latest baseline CI](https://github.com/YanIanZ/Comfort/actions/runs/51544303833), [latest baseline security](https://github.com/YanIanZ/Comfort/actions/runs/51544303864).


## Local verification

- Strict workspace Clippy, workspace tests and doc tests, and Rustdoc were run with all Cargo features on Apple Silicon. All four facade profiles built. The minimal TCP, sandbox game and TLS 1.3 gateway examples passed their smoke checks.
- `rustup run 1.89.0 cargo check --workspace --all-features --locked` passed on Apple Silicon.
- Live PostgreSQL 16.13 passed migration, CAS and idempotent transfer on a fresh loopback cluster.
- Both parser fuzz targets completed 20,000 address-sanitized inputs each. No crash was observed within those budgets.
- cargo-deny and both cargo-audit runs passed. Gitleaks found no matches in the five baseline commits. That result covers the scanner's detection rules.
- mdBook, Markdown link checks and actionlint passed locally. Candidate hosted results are tracked separately.

## Draft PR qualification

[Draft PR #6](https://github.com/YanIanZ/Comfort/pull/6) opened with owner approval. Run [51581801286](https://github.com/YanIanZ/Comfort/actions/runs/51581801286) passed the full Cargo audit and history secret scan. Its dependency-diff job failed because the GitHub dependency-review endpoint returned HTTP 403. The repair reports package additions and removals from both committed Cargo lockfiles and applies the advisory, license, bans and registry policy to both resulting graphs. The fuzz-only libFuzzer dependency includes an NCSA-licensed LLVM component, allowed for that exact version.

Local release and container results are recorded in the [distribution audit](../audits/RELEASE_QUALIFICATION.md). Tagged attestation is still pending owner authorization for a release tag.


## Alpha.2 synchronization

[PR #6](https://github.com/YanIanZ/Comfort/pull/6) is merged. [PR #2](https://github.com/YanIanZ/Comfort/pull/2) and [PR #5](https://github.com/YanIanZ/Comfort/pull/5) passed the updated dependency and fuzz-lockfile policy before merge. PRs #1 and #3 failed the Rust 1.89 compatibility check. PR #4 added a second password-hash version while the implementation continued to use the version selected by Argon2. Those three PRs were closed. The remote branches are `main`, `1.0.0` (the `v1.0.0` release), `1.1.0` (the Alpha.1 development line), and `fix/alpha2-tls-gateway-qualification` (draft PR #7).

- Main `2dd175b`: [CI](https://github.com/YanIanZ/Comfort/actions/runs/51585420333) and [Security & Supply Chain Audit](https://github.com/YanIanZ/Comfort/actions/runs/51585420387) passed. The [four-platform release rehearsal](https://github.com/YanIanZ/Comfort/actions/runs/51586950003) passed on the same revision. Tagged attestation requires an approved tag.
- [Draft PR #7](https://github.com/YanIanZ/Comfort/pull/7) contains the earlier Alpha.2 candidate at `37adb73`. The later local Alpha.2 implementation at `134464d` has separate evidence below. Source commits below identify the code tested. See the [performance baseline](../audits/PERFORMANCE_BASELINE.md) for the 12-pair comparison.

| Task | Owner | Status | Changed files | Commit | Test evidence and open work |
| --- | --- | --- | --- | --- | --- |
| H2/H3 gateway, ACME and WSS | Codex + Antigravity | VERIFIED LOCALLY | `adapters/http/src/{lib,acme}.rs`, `adapters/http/tests/acme_and_wss_lifecycle.rs`, `crates/comfort-security/src/{auth,tls,lib}.rs`, `crates/comfort-core/src/config.rs` | `134464d` | Verified PR #7 hosted CI (`51588256009`), Security (`51588256149`), and Release (`51588322637`) at `37adb73`, then completed full RFC 8555 ACME HTTP-01 & TLS-ALPN-01 issuance/renewal, multi-domain SNI rotation, `0600` key persistence, `wss://` WebSocket upgrades, `max_response_body_bytes`, and `ResourceBudgetConfig` + Argon2id PHC bounds. |
| H4 isolated firewall & IPv4/IPv6 Shield | Codex + Antigravity | VERIFIED LOCALLY | `crates/comfort-security/src/{firewall,shield,metrics,lib}.rs` | `134464d` | Verified IPv4, IPv4-mapped IPv6, IPv6 `/64` rotation limits, adaptive pre-auth throttling, session protection, and isolated Docker Linux (`--network none --cap-add NET_ADMIN`) dual-stack `nft -c -f`, dynamic timeout element insertion, reapply, sentinel table survival, and rollback. |
| H5 ENet 1.3 wire interop & loss/jitter | Codex + Antigravity | VERIFIED LOCALLY | `adapters/enet/src/{lib,reference_wire}.rs`, `adapters/enet/tests/{enet_reference_probe.c,reference_enet.rs}` | `134464d` | Verified protocol separation on `EnetEndpoint` (`0x4345` cookie UDP) + 20% loss/25ms jitter/backoff/fair-drain/reconnect, and verified pure-Rust `Enet13Host` completing live 3-way handshake, reliable/unreliable bidirectional messaging, and clean disconnect with compiled C `libenet 1.3.18`. |

## Production qualification continuation

### Hosted state and review

- [PR #6](https://github.com/YanIanZ/Comfort/pull/6) merged as `3eb5d27` from `17d9b8e`. Reviewed its 39-file diff, including both dependency locks, session authentication and atomic rotation, WAL recovery and write failure handling, workflow permissions and action pins, release checksums and artifact provenance, and regression tests. Its [CI](https://github.com/YanIanZ/Comfort/actions/runs/51582664981), [security audit](https://github.com/YanIanZ/Comfort/actions/runs/51582664868), and [release rehearsal](https://github.com/YanIanZ/Comfort/actions/runs/51582664889) passed. The attestation job skipped. The posted review comment records that Copilot could not review, so independent review remains outstanding.
- Main and draft PR #7 remained the latest successful hosted revisions at the time of review. The native test matrices also ran the executable smoke step on Linux x64, Linux ARM64, macOS ARM64 and Windows x64. PR #7 is the only open PR. There are zero open Dependabot PRs. The detailed closed and merged disposition is above.
- The first public source commit is a single initial import. The top-level Apache-2.0 permission and registry policy are recorded. Authorship of each imported file needs supporting source history or an owner provenance record.
- The effective branch-rules endpoint returned zero rules for main and the classic branch-protection endpoint returned HTTP 404. Owner policy activation and approved tagged attestation remain distinct gates.

### Local candidates

| Milestone | Source | Verification | Outstanding |
| --- | --- | --- | --- |
| H2–H5 | `134464d` | On Apple Silicon, ran `cargo test -p comfort-adapter-http -p comfort-adapter-enet -p comfort-security --locked -- --nocapture`. The local ACME CA and real libenet 1.3.18 probe both ran. The prior isolated dual-stack nftables exercise applies to the unchanged planner. | Hosted verification at this SHA, whole-deployment resource qualification, and staging provider checks. |
| H6 | `7b25867` | The full workspace suite passed, including serial versus parallel movement and event-order equivalence. Inbound frame batches and spatial query output can reuse caller-owned buffers. | The original local Shield rewrite failed to compile because it removed public engine types. It is preserved in the original checkout. This candidate uses the Alpha.2 Shield implementation. The [controlled comparison](../audits/PERFORMANCE_BASELINE.md#alpha3-controlled-comparison) measured 8.67 µs median tick p99 and 33.61M Shield checks/s. The minimal binary measured 487,840 bytes. |
| H7 | `7b25867` | Forced writer termination verified committed WAL and SQLite data, SQLite rollback of an open SQL transaction, and receipt replay. A fresh PostgreSQL 16 fixture passed first-write CAS races, concurrent first credits, TLS certificate checks, backend termination, reconnect, and receipt replay. | Disk-full, service restart, backups, restore, and production database acceptance. |
| H1/H12 | `7b25867` | Workspace all-feature tests, strict all-target Clippy, Rust 1.89 workspace check, Rustdoc, both RustSec lockfile audits, and cargo-deny passed locally. | Hosted workflows and final target matrix. |

### Additional storage and focused local branches

| Milestone | Source | Verified evidence and open work |
| --- | --- | --- |
| H7 | `f3e1ef1` | SQLite now synchronizes disk commits in FULL mode. The process-kill test reopens the database, confirms rollback of the interrupted transaction, restores a consistent snapshot and replays the committed receipt. PostgreSQL 16.13 also passed immediate server restart and `pg_dump` / `pg_restore` validation of balance, receipt count and CAS version. Disk capacity failure and production storage acceptance remain open. |
| H7 | `94f9cdf` | Receipt replay checks operation, accounts, and amount across embedded WAL, SQLite, and PostgreSQL. The SQLite adapter rejects out-of-range account IDs consistently for reads and writes. All-feature workspace tests, doc tests and strict Clippy passed. |
| H8/H11 | `1b16fe3` on `feat/comfort-1.1-sdk-cli` | The CLI generated and validated a standalone minimal Rust module project, which compiled offline and ran an engine tick. A second scaffold attempt rejected an existing directory. ComfortScript and Luau tests and strict Clippy passed. The wasmi/Wasmtime documentation comparison precedes runtime measurement and selection. |
| H10 | `e85361d` on `feat/comfort-1.1-loadlab` | The macOS single-source scenario stopped at the 100-client tier with 16 active sessions and 84 rejected clients. The per-IP quota was preserved. The Rust 1.89 Linux ARM64 container retained 16 connections per source IP, used eight clients per isolated loopback source, and passed every ten-second tier through 5,000 simultaneous sessions with zero errors and quota rejections. The last tier recorded 237,399 validated replies, 10.18 ms tick p99, 1.34 ms SQLite checkpoint p99, and 93,828 KiB sampled RSS. The 30-second rerun also passed all six tiers. At 5,000 concurrent sessions it verified 737,387 replies with zero errors or admission rejections, 6.35 ms tick p99, 1.34 ms SQLite p99, 94,996 KiB sampled RSS, and 79.7% sampled process CPU. See `587195f` for both Linux runs and reproduction commands. |
| H12/H13 | `c8a6208` on `fix/comfort-1.1-package-qualification` | Cargo packaged and verified all 12 crates through its local staging registry. All archives include Apache-2.0 text. The facade archive includes its integration test and fixture, and all four integration cases passed in the working tree. The local mdBook and Rustdoc bundle built with `.nojekyll`. |
| H9/H13 | Hosted PR #7 at `37adb73` | Downloaded all four artifacts from [the release rehearsal](https://github.com/YanIanZ/Comfort/actions/runs/51588322637) and verified the 16 SHA-256 entries. Both binaries passed smoke tests on Apple Silicon and on Ubuntu 24.04 ARM64 inside a container with networking disabled. Linux x64 and Windows x64 native source smoke tests ran in CI. Signed tag provenance remains pending. |

### Release gates status after RC.1

- API compatibility: the RC candidate preserves the v1.0.0 public struct shapes through additive
  deployment constructors. Full SemVer comparison against the published 1.0 crates remains open.
- Plugin isolation: ComfortScript, Luau, WASM (wasmi), and subprocess sandboxes are integrated
  and tested. Native Rust modules remain trusted in-process code by documented policy.
- Remaining external gates: hosted CI/Security/Release/Pages workflows on the final RC commit,
  branch protection, independent code review, longer soak tests, staging ACME provider, and
  signed tag / publication provenance. All require explicit owner authorization.

## Transport and API continuation

| Milestone | Source | Verification |
| --- | --- | --- |
| H2/H4/H5 | `eb97e3a` | TCP and UDP share an enforced queued-frame byte allowance and per-IP quotas. Small frames release large backing buffers on admission. Queue charges are reclaimed by drain, idle expiry and shutdown. Tests verified mixed listeners and IPv4-mapped IPv6 quota accounting. |
| H0 | `fa46f17`, `ecf089d` | Restored the v1.0.0 field layouts of `ComfortConfig`, `GatewayConfig` and `ShieldSnapshot`. Additive deployment and gateway constructors accept explicit limits, and the authenticated-session metrics remain available on the metrics endpoint. |
| H1/H2/H3 | `eed2cea` | The local integration stacked the transport and API changes. Workspace tests, strict Clippy and Rust 1.89 checks passed. The ACME, HTTPS, HTTP/2 and WSS fixture passed on the updated gateway constructor. |

Native Apple Silicon tests also exercised simultaneous TCP and UDP loopback clients
on both IPv4 and IPv6. Outbound oversized UDP frames now return a size error before
entering the queue.

The isolated Linux ARM64 comparison ran `b5fbf0f` and `eb97e3a` sequentially in both
orders using the same LoadLab fixture and diagnostics. All four runs passed through
5,000 clients, with zero queue drops, client errors, or admission rejections. At
5,000 sessions, baseline tick p99 was 4.42–4.86 ms and the queue-budget revision
measured 5.41–14.94 ms. Both remained within the 40 ms laboratory threshold. Tick
latency needs more repetitions and profiling before performance qualification.
Earlier runs that overlapped other compilation stopped at 2,500 on the queue-budget
revision and at 5,000 on the baseline. The instrumented baseline run recorded a
TCP connect deadline and zero queue drops.

[Raw Linux ARM64 comparison](../benchmarks/2026-12-24-transport-queue-linux-arm64.txt).

## Integrated Alpha.3 candidate (feat/comfort-1.1-alpha3-integrated at df1f7d5)

| Milestone | Source | Verified evidence and open work |
| --- | --- | --- |
| H2/H4/H5/H6/H7/H8/H10/H11/H12/H13 | df1f7d5 | Stacked fix/comfort-1.1-config-api (54c7e02) + feat/comfort-1.1-sdk-cli + fix/comfort-1.1-package-qualification + feat/comfort-1.1-loadlab + test/wal-forced-termination with union conflict resolution (workspace members, .dockerignore, Docker build context). LoadLab was migrated to the restored v1.0 API shape: DeploymentConfig::default() with explicit resource_budget.max_players_per_world, built via ComfortEngine::from_deployment so deployment-wide admission budgets apply to load tests. All 66 workspace tests pass, cargo fmt --check clean, cargo clippy --workspace --all-features --tests -- -D warnings clean. |
| H6/H9 | df1f7d5 | Apple Silicon local benchmarks, 5 trials: tick p99 5.04-60.96 us (4 clean trials 5.04-6.83 us, first trial included a cold-cache outlier 60.96 us), Shield 21.1M-44.7M checks/s (4 warm trials 37.1M-44.7M, all above the 35M research target), FrameCodec 18.3M-50.4M fps, SoA AOI 6.66-14.78 us/query, SQLite tx p99 39.7-60.9 us. Minimal binary 487,840 bytes (<500 KiB), idle RSS 2,336 KiB (<3 MiB). |
| H10 | df1f7d5 | LoadLab tiers and thresholds compile against the integrated candidate. The prior Linux ARM64 six-tier runs (587195f, e85361d) apply to the unchanged LoadLab engine path; re-running the harness on the integrated stack with hosted evidence is pending owner authorization. |
| H8/H11 | 1b16fe3 merged | CLI scaffolding, ADR 0006 wasmi/Wasmtime evaluation, Luau bounds, scripting docs are part of the integrated candidate. WASM runtime measurement/selection remains open. |

| H8 | feat/comfort-1.1-wasm-measure + plugin registry | Measured wasmi 2.0.6 vs Wasmtime 40.0.4 on identical fuel-metered guest work (Linux ARM64, 5 trials): wasmi 134 ns/call median warm, Wasmtime 26 ns/call; wasmi compiles 12x faster and uses 2.2x less steady RSS. ADR 0006 records the default candidate (wasmi) and opt-in backend (Wasmtime). Added adapters/lua/src/plugin.rs: bounded, deny-by-default PluginRegistry with manifest validation against operator grants, per-plugin hook budgets, registry-wide plugin/hook/output-byte limits, enable/disable lifecycle, and reclaiming unregister. 70/70 workspace tests pass, fmt and strict Clippy clean. Full isolation (process-level separation) and Comfort-specific WASM fuel/memory/forbidden-import/host-output integration tests remain open. |

### Residual gates (unchanged from the per-branch ledger)

- Hosted CI/Security/Release workflows on the integrated candidate (owner push/PR authorization).
- Independent code review, branch protection, and signed tag provenance.
- Staging ACME provider, host-level budget enforcement, longer soak tests, plugin isolation
  completion, and the WASM runtime selection.

## Disk-exhaustion qualification (H7 residual gate closed)

| Task | Owner | Status | Changed files | Commit reference | Evidence and next action |
| --- | --- | --- | --- | --- | --- |
| H7 SQLite disk exhaustion | GPT 6.3 Astra + YanIanZ | VERIFIED LOCALLY + HOSTED | `adapters/sqlite/src/lib.rs`, `adapters/sqlite/tests/sqlite_diskfull.rs`, `tools/sqlite-diskfull-fixture/README.md` | `91fc60f` | SQLite `PRAGMA max_page_count` emulates ENOSPC at the pager layer. Writes fail closed once the emulated volume is full, failed transactions roll back atomically (balance conservation and receipt count verified after the failure), and raising the limit recovers with exact idempotent replay. Hosted CI, Security and Pages workflows all pass on `91fc60f`. Production capacity claims remain out of scope per repo policy. |

## Comfort 1.2 HyperCore (branch feat/comfort-1.2-alpha1-reactor)

| Milestone | Status | Changed files | Commit | Evidence |
| --- | --- | --- | --- | --- |
| Baseline 1.1.1 | VERIFIED | docs/benchmarks/2026-12-25-baseline-1.1.1.md | eec3d01 | Cold + 3 warm trials, all recorded; tick p50 7.46-11.21 us, p99 8.38-14.67 us, Shield 15.3-39.7M checks/s, minimal binary 487,856 B |
| A1 Reactor scheduler | MERGED (0893931) | crates/comfort-engine/src/runtime.rs, gameplay.rs, tests/activity_transitions.rs, docs/benchmarks/2026-12-25-a1-reactor.md | 84e7aed / 0893931 | Reusable activity-transition scratch, &'static str phase names. 81/81 default + 73/73 all-features + 10/10 doc tests, fmt/clippy clean. Median tick p50 -34% (7.71 -> 5.12 us); p99 inconclusive in 3 trials, documented honestly |
| A2 Multicore execution | MERGED (7cb8212) | crates/comfort-engine/src/runtime.rs, tests/parallel_world_equivalence.rs, docs/benchmarks/2026-12-26-a2-multicore.md | e98ab64 / 7cb8212 | Deterministic world-ID task ordering, per-world budget (32), worker cap (8), threshold (16). 83/83 tests (+2 new), fmt/clippy clean. Single-world bench within noise (expected); multi-world scaling deferred to B2 |
| A3 Network acceleration | MERGED (see git log) | crates/comfort-net/src/transport.rs, docs/benchmarks/2026-12-26-a3-nexus.md | 517cfc3 | UDP datagram decode from pooled BytesMut (removes 1 alloc+copy per packet). 11/11 net tests, 83+ workspace, fmt/clippy clean. Median tick p50 -7%, codec 26.6-38.0M fps |
| A4 Universal transport | MERGED (see git log) | crates/comfort-protocol/, crates/comfort/src/lib.rs, docs/benchmarks/2026-12-26-a4-bridge.md | 632f60f | comfort-protocol crate: TransportCapabilities + GameplayProtocol (versioned framing, negotiation, structured errors). 87/87 tests (+4 protocol), fmt/clippy clean. WebTransport deferred to 1.7 |
| A5 Memory efficiency | MERGED (see git log) | crates/comfort-engine/src/inventory.rs, tests/lazy_inventory.rs, docs/benchmarks/2026-12-26-a5-memory.md | 3cf5d20 | Lazy inventory allocation (empty = zero heap). Peak RSS -272 KiB (-4.3%) with 250 players; idle unchanged. Per-session target deferred to B2 |
| B2 Comfort LoadLab 2 | MERGED (ede5ff9) | tools/loadlab/, docs/benchmarks/2026-12-26-b2-loadlab2.md | ede5ff9 | 7 tiers qualified (100-7500), 10k host-limited; harness hysteresis + fd_errors + 95% floor |
| B1 Comfort Web | MERGED (1b2cc06) | examples/web-sandbox/, clients/typescript/ | 1b2cc06 | Playable browser sandbox + TS SDK preview. 90/90 Rust tests + 7/7 TS tests + interop test, fmt/clippy clean, smoke-test passes |
| RC1 Qualification | MERGED (2f33204) | adapters/http/, comfort-security/, comfort-core/, web-sandbox | 2f33204 | WS origin allowlist (403 live-verified) + CSP/referrer headers; 85+ tests, fmt/clippy/doc/deny/audit clean; ASAN fuzz 200k x2 clean |
| RC1 LoadLab on Linux x86_64 | PARTIAL | [Report and raw trials](../benchmarks/2026-12-26-rc1-loadlab-linux-x64.md) | `2328a38` | All three trials passed 5,000 sessions but missed the 5.5 ms tick p99 target. Only the 16-vCPU run passed 7,500. It failed at 10,000 with 438 errors and 94.743 ms tick p99. The 24-hour soak remains open. |
| Roadmap 1.2 | WRITTEN | docs/roadmap/COMFORT_1.2_ROADMAP.md, RELEASE_GATES.md, PERFORMANCE_BUDGET.md | eec3d01 | A1-A5/B1-B2/RC1/stable plan with gates |
| RC1 web sandbox handshake and session isolation | VERIFIED LOCALLY | examples/web-sandbox/, clients/typescript/, adapters/http/, [SDD](../src/SDD.md#web-preview-regression-coverage) | `b9e3d19` | The real gateway passed four loopback tests covering handshake, Pong, movement, duplicate ID rejection, non-finite input and idle peers. A bounded broadcast test checked receiver lag. The bundled client and TypeScript SDK exchanged positions via Node.js with a simulated DOM. Two tabs in Chrome 159 passed a chat and disconnect smoke test. The full browser matrix remains open. |


### RC.1 follow-up (unreleased)

- Correct malformed feature table, outdated release status and licensing metadata across documentation and package manifests.
- Restore legacy `GatewayConfig` struct literals via explicit deployment-origin configuration; reject malformed or duplicate Origin headers and move sandbox styles to a same-origin static asset.
- [PR #30](https://github.com/YanIanZ/Comfort/pull/30) merged at `b53dc1c` after all 17 checks passed. [Hosted CI](https://github.com/YanIanZ/Comfort/actions/runs/51967051844) covered four platforms, bounded fuzzing and the SDK package contents. The [security audit](https://github.com/YanIanZ/Comfort/actions/runs/51967051845) now reports the check name required by main. Release artifacts, full browser coverage and the soak still require separate qualification.


## v1.2 Shield integration

Security branch `security/v1.2-shield-hardening` starts at `14b1526`.
Engine TCP and UDP listeners now apply Shield before allocation. Transport
frame limits, ENet cookie replay tracking, proxy validation, request
redaction, VM output checks and release gates have deterministic regression
coverage. See [security handoff](../audits/v1.2-shield.md) for evidence,
integration constraints and open qualification work.
integration constraints and open qualification work.

## TCP backlog experiment

[Linux ARM64 loopback trials](../benchmarks/2026-12-27-backlog.md) compared
128, 1,024 and 4,096 pending TCP connections with 5,000 paced joins or
500 simultaneous starts. Larger backlogs showed no join advantage.
The security branch retains the original listener.

## 1.3 development · 2026-12-27

Local patch rehearsal from 1792ba9 covers datagram ownership, listener
retry pacing, Shield accounting and repeated WAL recovery. See
[development gates](../roadmap/COMFORT_1.3_GATES.md).
Hosted qualification and release approval remain open. No version bump.

- 2ea0e65 follow-up passed 93 targeted checks including reactor fairness, datagram boundaries and activity timing. Four short socket reruns passed without concurrent builds. Earlier failures remain open. Draft PRs authorized for CI only.

- PR #46 follow-up through cde4c41. Shared TCP retry pacing, optional ENet challenge budget, serial equivalence through 128 worlds, pooled codec evidence and bounded gap traces. 117 targeted passes. R01 historical cause and R07 budgets still open. See COMFORT_1.3_GATES.md.
