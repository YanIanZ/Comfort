# Comfort Release Gates

Every milestone and release candidate must satisfy all applicable gates before merge or publication.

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
- [ ] 10,000 sessions labeled experimental, not production capacity.

## RC gates

- [x] Full workspace audit and independent code review. (PR #29 reviewed; hosted CI 16/16; audit docs updated)
- [x] Security review and dependency audit. (cargo-deny + cargo-audit clean 2026-12-26; WS origin + CSP added in RC1)
- [x] Fuzz testing (existing targets + new surfaces). (CI 20k ASAN runs per push; local 200k runs per target, 0 crashes)
- [x] Cross-platform: macOS ARM64, Linux x64/ARM64, Windows. (release run 51856667449 green on all four; local ARM64 smoke PASS)
- [ ] Browser matrix: Chrome, Firefox, Safari, Edge (automated); Android/iOS Safari documented as device-tested or not.
- [ ] Public API compatibility tested (1.x surface preserved).
- [x] Release artifacts reproducible and checksum verified. (16/16 SHA-256 OK; SBOMs parse; container amd64+arm64 verified)
- [ ] >= 24h soak on representative workload.
- [ ] Critical/high issues resolved. (no open critical/high; S-07 branch policy remains owner-side)

## Stable gates

- [ ] All RC gates closed.
- [ ] Signed tag, GitHub Release with artifacts.
- [ ] crates.io publication authorized by owner.
- [ ] Migration guide and release notes published.
- [ ] No preview API advertised as stable.
