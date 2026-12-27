# 1.3 development review

Base 1792ba9. Version remains 1.2.0-rc.1. Apply RELEASE_GATES.md.

## Migration and API

No new dependencies, schema, configuration keys or wire format.
External consumer builds remain open. ShieldSnapshot.admitted_total now
counts successful pre-auth checks only. Rebaseline dashboards that included
authenticated messages. Direct HTTP connection and request checks both count.
Listeners delay retries after accept errors by 50 ms, including transient
errors. Cancellation interrupts the wait.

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
