# 1.3 development review

Base 1792ba9. Version remains 1.2.0-rc.1. Apply RELEASE_GATES.md.

## Migration and API

No new dependencies, schema, configuration keys or wire format.
External consumer builds remain open. ShieldSnapshot.admitted_total now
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
