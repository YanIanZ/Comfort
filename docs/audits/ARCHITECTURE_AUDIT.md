# Comfort architecture audit

Baseline: main at `cf39f3d`, public tag `v1.0.0` at `a490715`. Fetched upstream before branching. The baseline snapshot had five open Dependabot PRs, no open issues and one release. The qualification ledger records the later PR outcomes. A separate local Comfort checkout had uncommitted edits. The audit branch started from a clean checkout.

## Workspace ownership and dependency graph

The table lists all 16 members. Arrows point from each owner to its direct workspace dependencies. Parentheses mark optional dependencies or dependencies used by tests. Third-party dependencies are reproducible with `cargo metadata --locked --all-features --format-version 1`, including feature activation and dependency kinds. The baseline graph had 206 external package entries across targets. The standalone fuzz workspace has a separate lockfile.

| Member | Modules and ownership | Direct workspace dependencies |
| --- | --- | --- |
| `comfort` | `lib` SDK facade, prelude, adapter reexports | core, engine, net, security, storage, (ENet, HTTP, Lua, PostgreSQL, SQLite, testkit). Integration tests also use ENet, HTTP, Lua, SQLite and testkit. |
| `comfort-core` | `config` typed limits, `error` taxonomy, `ids` identifiers, `logging` bounded logs, `module` lifecycle and typed registry, `lib` exports | None |
| `comfort-testkit` | `lib` seeded RNG, clock, simulated network and fault injection | core |
| `comfort-net` | `codec` frames and pool, `session` quotas and fair queues, `transport` TCP/UDP and cancellation, `lib` exports | core, (testkit for tests) |
| `comfort-storage` | `lib` storage traits, actor checks, economy, memory and WAL | core, (testkit for tests) |
| `comfort-security` | `auth` passwords and vault, `firewall` planner and local bans, `metrics` Sentinel, `proxy` forwarding policy, `shield` admission, `tls` certs and challenges, `lib` exports | core, (testkit for tests) |
| `comfort-engine` | `runtime` authoritative tick, `world` collision and spatial interest, `inventory` atomic item movement, `gameplay` commands and events, `lib` exports | core, net, security, storage, (testkit for tests) |
| `comfort-adapter-enet` | `lib` Comfort reliable UDP, handshake, retransmit and peer state | core, net, (testkit for tests) |
| `comfort-adapter-http` | `lib` HTTPS ingress, handler dispatch, admin, WS framing | core, net, security |
| `comfort-adapter-sqlite` | `lib` worker queue, schema, KV and economy | core, storage |
| `comfort-adapter-postgres` | `lib` connection, migrations, KV and economy | core, storage |
| `comfort-adapter-lua` | `lib` ComfortScript VM and optional `luau_vm` | core, engine |
| `comfort-example-minimal-server` | `main` TCP frame round trip and run loop | comfort (minimal) |
| `comfort-example-sandbox-game` | `main` independent game domain sample | comfort (standard) |
| `comfort-example-https-gateway` | `main` HTTPS and admin configuration sample | comfort (standard) |
| `comfort-benches` | `main` in-process benchmark workloads | comfort (standard, testkit) |

H0 API inventory covers facade exports, adapter entry points, public feature aliases and storage trait signatures. The Alpha.1 ledger records a successful 12-crate SemVer comparison against the tag. A repeat comparison is due on the later candidate. Normal-dependency profile checks should use `cargo check -p comfort --no-default-features --features minimal --lib --locked`. Facade unit tests may activate dev-dependency adapters, including SQLite.

## Legacy milestones at the initial audit

For current evidence and statuses, see the [1.1 progress ledger](../roadmap/PROGRESS.md).

| ID | Audit status | Evidence and outstanding work |
| --- | --- | --- |
| C0 | REVIEW | Five ADRs and the threat model exist. Review initial import provenance separately from license scanning. |
| C1 | IMPLEMENTED | Core owns typed configuration and module lifecycle. Minimal example covers TCP round trip. Validate runnable onboarding from a downstream checkout. |
| C2 | REVIEW | Fair queues, TCP/UDP transport and a single-owner tick loop exist. Network shutdown draining and scheduler bounds require qualification. |
| C3 | IMPLEMENTED | Grid, swept collision, inventory and world fixture exist. Differential replication and dirty tracking lack end-to-end evidence. |
| C4 | BLOCKED | Embedded WAL, SQLite and PostgreSQL exist. See A-03 and the recovery matrix in H7. |
| C5 | IMPLEMENTED | Gameplay DSLs, ComfortScript and optional Luau exist. Unified extension lifecycle remains open. |
| C6 | BLOCKED | HTTPS primitives exist. ACME issuance and WebSocket integration remain open. |
| C7 | VERIFIED | ArenaMatchmaker in `tests/integration/main.rs` is an independent consumer test using Comfort UDP and SQLite. |
| C8 | REVIEW | Book and deployment files exist. Latest hosted docs job failed, and tagged distribution has no successful run. |
| C9 | REVIEW | Tag and public release exist. Fuzz, benchmark methodology and release evidence have separate qualification gates. |
| P0 | REVIEW | Five trials are recorded, with measurement limitations in the performance baseline. |
| P1 | IMPLEMENTED | Buffer pool, SmallVec batching and spatial hash exist. Measure operational allocation traffic separately. |
| P2 | VERIFIED | SoA kernel and scalar comparison test exist. Actual emitted machine code and any native acceleration benefit remain unmeasured. |
| P3 | IMPLEMENTED | Both VMs enforce execution limits in tests. Full isolation and plugin lifecycle tests remain open. |
| P4 | DEFERRED | CPU batch path exists. No measured GPU or Zig comparison was found. |
| P5 | IMPLEMENTED | Embedded default adapters work without a daemon. PostgreSQL is optional. |
| P6 | REVIEW | Historical size numbers exist. The minimal baseline measurement was repeated. |
| S0 | REVIEW | Threat model exists. Findings below amend its assumptions. |
| S1 | BLOCKED | TLS 1.3/optional 1.2 and one active certificate plus challenge ALPN slots. ACME client lifecycle and multi-domain selection pending. |
| S2 | BLOCKED | HTTP limits, TLS deadlines and proxy policy exist. WS framing is a library primitive. |
| S3 | REVIEW | Shield tables and custom UDP replay state are bounded in unit tests. Whole-deployment admission and shed behavior need evidence. |
| S4 | IMPLEMENTED | Firewall planner and rollback text exist. Kernel apply, rollback and atomicity remain unverified. |
| S5 | REVIEW | Argon2id, session MAC and RBAC exist. The security audit records authentication fixes and remaining review. |
| S6 | IMPLEMENTED | Bounded Sentinel metrics exist. CPU, RSS and database latency monitoring remain open. |
| S7 | REVIEW | Integration probes and parser targets exist. Separate bounded fuzz runs from gateway stress and soak testing. |
| S8 | REVIEW | Runbooks exist. Validate recovery steps and certificate renewal from clean environments. |

## Findings register

| ID | Severity | Affected files and evidence | Remediation |
| --- | --- | --- | --- |
| A-01 | High | `adapters/enet/src/lib.rs` defines its own handshake, framing and channels. No reference ENet interoperability test exists. | Document the wire protocol as Comfort reliable UDP. Preserve existing protocol and qualify standard ENet separately. |
| A-02 | High | `adapters/http/src/lib.rs` serves HTTP connections and exports a separate WS frame codec. `crates/comfort-security/src/tls.rs` stores one active certificate and challenge certificates. | Wire secure WebSocket upgrades, drain connections and qualify multi-domain issuance and renewal. |
| A-03 | High | `crates/comfort-storage/src/lib.rs` loaded the entire WAL as strings and left discarded tail bytes before new appends. | Stream replay, repair incomplete tails under an exclusive lock, refuse completed corrupt records and test process termination. |
| A-04 | Medium | `Cargo.toml` advertised Rust 1.82 while locked runtime dependencies require newer Rust. The minimal profile selects ring and its platform build support. `experimental` aliases `extended`. | Verify Rust 1.89 and correct the feature/support documentation. |
| A-05 | Medium | SQL adapters and embedded WAL repeat mutation and receipt handling. SQL values are parameterized. SQLite and PostgreSQL use signed integer storage, while the public ledger exposes unsigned amounts. Embedded WAL caches 32,768 receipts. | Define backend parity and replay retention through shared contract tests before consolidating implementations. |
| A-06 | Medium | `runtime.rs::step_tick` allocates transition storage and polls owned frame batches. The benchmark clones a packet buffer per iteration. `wal_file.sync_data` runs on the caller thread in the embedded adapter. | Profile allocations and blocking latency under socket load before introducing pools or background ownership. |
| A-07 | Medium | The repository carries Apache-2.0 and the owner release commit records permission. Initial source arrived in one import, so commit history alone provides limited per-file provenance. | Review file-level provenance and third-party notices before distribution. Cargo policy checks registry licenses and source declarations. |
| A-08 | Medium | `tests/integration/main.rs` is referenced from the facade by a path outside its package root. The facade adds example/test peers through dev-dependencies. | Validate packaging and package test inclusion with staged dependencies. Review the publish order. |
| A-09 | Low | Workspace feature aliases and direct dependencies include candidates for cleanup. Manifest declarations alone are insufficient to prove dependencies are unused across features and targets. | Run dependency-usage checks across Cargo profiles before removing edges. |

## Candidate API compatibility

Review of public definitions between `v1.0.0` and the local Alpha.3 candidate found
new fields on the exhaustively constructible `ComfortConfig`, `GatewayConfig`, and
`ShieldSnapshot` structs. Downstream Rust literals or destructuring patterns that enumerate
every original field require source changes. Serde-defaulted configuration fields allow older
TOML to omit the new budgets. The Alpha.1 SemVer comparison predates these additions.
A 1.1 stable release requires either a compatible API shape or an explicit compatibility
decision with checked downstream migration.

The local stack at `eed2cea` restores the field names and types of all three
v1.0.0 structures. `ComfortConfig` and `GatewayConfig` retain their original Rust
literal forms. `DeploymentConfig` and `GatewayLimits` carry the added limits.
`ShieldSnapshot` retains its original fields and the gateway collects authenticated
session counters through the additive snapshot API. The original fields were
compared against the tag and verified in tests. Full candidate SemVer checks and
downstream consumer qualification remain separate release gates.
