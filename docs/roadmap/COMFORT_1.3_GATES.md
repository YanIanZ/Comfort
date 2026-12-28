# 1.3 development review

Base 1792ba9. Version remains 1.2.0-rc.1. Apply RELEASE_GATES.md.

## C7 local follow-up · 2026-12-28

[1.3 Linux 5K preflights](../benchmarks/cf13-5k-soak.md) passed with fixed sessions and 250 reconnects. The separate shared-host 24-hour hold is pending.

[Linux VPS paired benchmark](../benchmarks/cf13-linux-vps.md) completed 14 runs.
Tick p99 and minimal binary size remain above their objectives. The concurrent
1.2 soak is separate from 1.3 qualification.

Local development evidence on macOS ARM64, Rust 1.99.0. Base abe99b0 plus
the WAL and gameplay patches. SHA-256 of `git diff abe99b0 -- crates` at verification
was `58ccba6579703e3193d34af5b00988a7a1c26470668a5203a8df4602405e2cbe`.
Scope is this working tree only. The [release checklist](RELEASE_GATES.md)
still applies separately to the eventual candidate.

- [x] `cargo fmt --all -- --check` and `cargo build --workspace --locked`.
- [x] `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`.
- [x] `cargo doc --workspace --all-features --no-deps --locked`.
- [x] `cargo test --workspace --doc --all-features --locked` (30 passed).
- [x] Both workspace and fuzz manifests passed cargo-deny 0.22.3 with
  `--all-features --locked check advisories bans licenses sources`.
  Nonblocking warnings include duplicate versions and unmatched allowances.
  Both lockfiles passed `cargo audit --deny warnings`.
- [x] [Dependency review](../audits/COMFORT_1.3_DEPENDENCIES.md) for #33–42.
  No new dependencies or lockfile changes.
- [x] `cargo test --locked -p comfort --no-default-features --features minimal`
  passed four checks including the doctest.
- [x] Browser SDK core size objective. In isolated copies of clients/typescript,
  use the checked-in lock for 5.9.3 and apply only #37's package manifest and
  lock diff for 7.1.2. Both passed `npm ci --ignore-scripts`, `npm run build`,
  `npm test` (11 each) and `npm pack --dry-run`. The emitted index.js and
  index.d.ts compared byte-for-byte equal across compilers. Measured
  `gzip -n -c dist/src/index.js | wc -c` at 2,931 bytes in both builds.
  This excludes application code and does not verify a real browser.
- [x] Profile matrix with `cargo check --locked -p comfort --no-default-features --features PROFILE --lib`
  and the equivalent lib test. The lib harness contains zero unit tests.
  Running `cargo test` with those flags without `--lib` passed 4 checks on
  minimal and 6 each on standard, extended and experimental.
- [x] Local public API checks for legacy config and player struct literals,
  deployment TOML and WebSocket upgrade through the origin-aware constructor.
  Standalone Rust 1.89 consumers with only a path dependency on comfort
  passed four tests per profile at 5276319 (minimal + enet, and http).
  Checks covered legacy config literals, explicit deployment origins,
  HTTP constructor visibility, Shield initialization, ENet limits, replay
  and ownership rejection, observer lookup and despawn cleanup.
  Application-specific deployments were not tested.
- [x] Local fuzz campaign, 200,000 runs per target. Use cargo-fuzz 0.13.1
  with nightly-2026-12-20, a separate empty corpus directory per target,
  and `cargo fuzz run TARGET DIR -- -runs=200000 -seed=1301 -timeout=30`.
  Targets fuzz_config_parse, fuzz_enet_datagram, fuzz_frame_codec and
  fuzz_gameplay_decode completed in 52, 79, 61 and 1 seconds respectively.
  See [initial failure and replay](../audits/COMFORT_1.3_SECURITY.md).
- [x] `cargo test --workspace --all-targets --all-features --locked` passed
  190 tests with zero ignored. The environment-gated PostgreSQL test returned
  early because COMFORT_TEST_POSTGRES_URL was unset. Live PostgreSQL is open.
- [x] `rustup run 1.89.0 cargo check --locked --workspace` and
  `target/debug/comfort-example-minimal-server --smoke-test`.
- [x] [Locked release benchmark execution](../benchmarks/cf13-local-gates.md).
  Performance budgets remain open.
- [ ] Independent approval, owner approval and current cross-platform CI.
- [ ] Isolated 5,000 active clients and representative 24-hour soak.
  10,000–20,000 are optional experiments. 25,000+ are overload research.
  50,000 is a long-term objective with no release requirement.

## Migration and API

No new dependencies, schema, configuration keys or wire layout.
Custom gameplay clients must emit exactly 0x80 for Handshake and HandshakeAck
and zero otherwise. Payload length including the two-byte ID is 2–65,507.
Both SDKs reject reserved flag bits and oversized messages.
See the standalone consumer results above. ShieldSnapshot.admitted_total now
counts successful pre-auth checks only. Rebaseline dashboards that included
authenticated messages. Direct HTTP connection and request checks both count.
The new comfort_net::transport::accept_with_retry helper retries one
transient accept error immediately and caps repeated delays at 50 ms.
EnetEndpoint::with_challenge_rate_limit is opt-in. Existing endpoints
retain their queue policy. Tokio test-util is enabled for dev tests only.

## Local PR drafts and remaining gates

1. M0 audit and plan. Verify main provenance and gate inventory.
2. M1 codec probe then M2/M4 owned datagram handling subject to measurements.
   Check empty payload release, shared backing, malformed input and batching.
   Allocation, fragmentation, contention and CPU profiles remain open.
3. M5 security fixes. See docs/audits/COMFORT_1.3_SECURITY.md for threats,
   regression commands and residual N-03 and N-06 limits.
4. M6/M7 QA coverage and integration. Repeat compaction at receipt eviction,
   reject recovery below capacity and check equal capacity. Run CI, dependency
   audit, fuzz, API and gameplay fixtures, browser matrix, isolated soak
   and artifact reproducibility before candidate selection.

M3 requires worker fairness and deterministic equivalence measurements.
macOS ARM64 local only. Linux x86_64, Linux ARM64 and Windows x86_64 await
hosted CI on this diff. M8 awaits gates and owner approval. Include the
matching changelog and progress entry with each PR before publication.

## Verified locally on 69b35b6

Apple M2, macOS ARM64, Rust 1.99.0 except MSRV. Default features.
The initial concurrent baseline workspace run was interrupted due to host
load. The following integrated checks completed successfully.

```sh
cargo build --workspace --locked
cargo test --workspace --locked
cargo fmt --all -- --check
cargo clippy --workspace --locked -- -D warnings
cargo doc --workspace --no-deps --locked
cargo test --locked -p comfort --no-default-features --features minimal
rustup run 1.89.0 cargo check --locked --workspace
target/debug/comfort-example-minimal-server --smoke-test
```

204 passes and zero ignored across workspace test summaries. Extended WAL
recovery passed all four tests in a separate debug run (229.35 s) and on
the QA release branch (127.63 s). Review against main found no changed
public declarations or manifests. This is partial compatibility evidence.

[Codec measurements](../benchmarks/cf13-codec.md) support reduced process
CPU time on that workload only. [Integrated LoadLab](../benchmarks/cf13-integrated/README.md)
records three failed ramps and a separate baseline latency failure.
Qualification remains open, including isolated reruns and all-feature gates.

## Follow-up at 2ea0e65

93 targeted tests including doctests passed across comfort-net, comfort-engine
and comfort-loadlab. Coverage now includes malformed owned batches and
64/65 boundaries, 48 single-frame ticks with three ready peers, 33-world
ordering above the parallel scheduling threshold and activity-gap diagnostics.
No scheduler algorithm change. Strict all-target all-feature workspace
Clippy, formatting, local secret scan, cargo deny and cargo audit for both
lockfiles passed. See [quiet checks](../benchmarks/cf13-quiet/README.md),
[QA review](../audits/COMFORT_1.3_QA_COMPATIBILITY.md) and
[security review](../audits/COMFORT_1.3_INTEGRATION_SECURITY_REVIEW.md).
Owner authorized draft PRs for CI only. Earlier publication status refers
to the first local rehearsal. No release or merge authorization.

## Review follow-up through cde4c41

All changes after fee6454 are on the cumulative PR #46. Review the stack
together before considering any merge. Earlier checks belong to their SHAs.

- R01. The [bounded trace and control](../benchmarks/cf13-quiet/README.md) distinguish coordinator wake delay from engine work. Historical cause remains open.
- R02 and R05. Independent source review of 3172d3f and 84700c4 found no blocking regression. Persistent failures can still leave readiness green. The optional shared ENet limit cannot guarantee fairness or protect other packet classes. See the [threat model](../audits/COMFORT_1.3_SECURITY.md).
- R03. Serial moves matched the chunk-capable path at 6, 33, 64 and 128 worlds including bodies, collision flags, ordered events and observer queries. Worker count still depends on available CPUs.
- R04. See the [pooled probe and variance](../benchmarks/cf13-pooled.md). End-to-end UDP performance is unverified.
- R06. The [owned probe](../benchmarks/cf13-codec.md) can be reconstructed from 1792ba9 and 310357b. For the earlier HTTP and Shield correction use public 69b35b6. Local agent IDs in historical logs are provenance only.
- R07. Apple M2, macOS ARM64, rustc 1.99.0, cargo build --profile release-minimal --locked -p comfort-example-minimal-server. Main 1792ba9 measured 504608 bytes and the revision with the new retry helper measured 504624 bytes. Both exceed the 500000-byte objective. A first cached baseline was discarded after observing Cargo did not recompile the workspace. A separate build directory and verified recompilation supplied the reported baseline. Historical latency, throughput and memory objectives remain open.

The combined targeted test command below passed 117 tests including doctests.
Formatting, strict all-target all-feature Clippy and local secret scanning passed.

    cargo test --locked -p comfort-net -p comfort-engine -p comfort-adapter-http -p comfort-adapter-enet -p comfort-loadlab
