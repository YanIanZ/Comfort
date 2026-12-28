# Comfort Release Gates

Every milestone and release candidate must satisfy all applicable gates before merge or publication.

## 1.2 scope

[ADR 0008](../adr/0008-qualification-scope.md) freezes features at RC.1.
The capacity gate covers 5,000 active TCP loopback sessions. Larger trials
remain experimental. Isolated Linux ARM64 **20K** qualification moves to 1.5.
Linux ARM64 CI, independent review and all other applicable gates still apply.

## Universal gates (every milestone)

- [ ] `cargo fmt --all -- --check` clean.
- [ ] `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` clean.
- [ ] `cargo test --workspace --all-targets --all-features --locked` green.
- [ ] `cargo test --workspace --doc --all-features --locked` green.
- [ ] `cargo doc --workspace --all-features --no-deps --locked` clean.
- [ ] `cargo run --release -p comfort-benches` completed and recorded.
- [ ] Minimal feature profile (`--no-default-features --features minimal`) compiles and tests pass.
- [ ] MSRV (1.89) check passes.
- [ ] `cargo deny` / supply-chain audit clean.
- [ ] No new dependency without PR justification.
- [ ] CHANGELOG.md and docs/roadmap/PROGRESS.md updated.
- [ ] Independent review approved.
- [ ] Owner approval for merge (protected main).

## Alpha gates (A1-A5)

- [ ] Baseline reproduced and committed before the change.
- [ ] Before/after profile in docs/benchmarks/ with raw trials.
- [ ] Deterministic simulation equivalence verified (serial vs parallel where applicable).
- [ ] No unbounded queues, maps, or buffers introduced.
- [ ] No unsafe code introduced without measured justification and review.
- [ ] No weakened security protections.

## Beta gates (B1-B2)

- [ ] Browser SDK core bundle <= 30 KiB gzip (research objective, measured and reported).
- [ ] Browser clients non-authoritative; server-side validation enforced.
- [ ] WebSocket origin validation, auth deadlines, bounded queues verified.
- [ ] Native + browser interop demonstrated in one authoritative world.
- [ ] LoadLab results recorded per tier with tick p50/p95/p99/p99.9, RSS, CPU, drops.
- [ ] Label all tiers above 5,000 concurrent TCP connections as experimental. Keep simulated sessions separate from live socket results.

## RC gates

- [ ] Full workspace audit and independent code review of the final candidate.
- [ ] Security review including independent confirmation of N-01. The [dependency audit](https://github.com/YanIanZ/Comfort/actions/runs/52078225453) passed at `e53e33f`.
- [ ] Fuzz testing (existing targets + new surfaces). (RC.1 historical 200k runs per target, 0 crashes; repeat on the follow-up.)
- [ ] Cross-platform CI on the final candidate. [PR #32](https://github.com/YanIanZ/Comfort/actions/runs/52078225488) passed macOS ARM64, Linux x64/ARM64 and Windows at `e53e33f`.
- [ ] Browser matrix: Chrome, Firefox, Safari, Edge (automated); Android/iOS Safari documented as device-tested or not. [Two-tab smoke test](../src/SDD.md#web-preview-regression-coverage) passed in headless Chrome 159 on macOS. Other browsers and mobile devices remain unverified on this revision.
- [ ] Public API compatibility tested (restore legacy struct-literal shape and verify the new deployment-origin constructor; root-module symbol scan alone is insufficient).
- [ ] Release artifacts reproducible and checksum verified. (Historical RC.1: 16/16 SHA-256 OK; SBOMs parse; container amd64+arm64 verified. Regenerate and verify the follow-up.)
- [x] [Passed on e53e33f](../benchmarks/2026-12-27-5k-soak.md) for 1.2. Run the [5K protocol](../src/benchmarks.md#comfort-12-soak) on Linux. Pass the short hold and the separate reconnect scenario, then complete one uninterrupted 86,400-second hold with all 5,000 authenticated sessions. Archive the summaries, logs, host profile, binary hashes and revision. Inspect RSS and queue trends and verify recovery. A missing final report, interruption or shorter run leaves this gate open.
- [ ] Critical/high issues resolved. (no open critical/high; S-07 branch policy remains owner-side)

## Stable gates

- [ ] Limit public connection claims to the [5,000-connection RC.1 TCP loopback result](../benchmarks/2026-12-26-rc1-loadlab-linux-x64.md) with its workload and duration. Label larger counts as roadmap targets until separately qualified.
- [ ] All RC gates closed.
- [ ] Signed tag, GitHub Release with artifacts.
- [ ] crates.io publication authorized by owner.
- [ ] Migration guide and release notes published.
- [ ] No preview API advertised as stable.
