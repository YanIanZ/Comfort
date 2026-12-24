## Summary & Scope

## Milestone / Subsystem
- [ ] Core / Runtime (`comfort-core`, `comfort-engine`)
- [ ] Transport (`comfort-net`, `comfort-adapter-enet`)
- [ ] Security / HTTPS (`comfort-security`, `comfort-adapter-http`)
- [ ] Storage (`comfort-storage`, `sqlite`, `postgres`)
- [ ] Scripting (`comfort-adapter-lua`)
- [ ] Documentation / CI / Benchmarks

## Verification Evidence
- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace --all-targets`
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`
- [ ] `bash tools/secret-scan.sh`

## Security & Resource Bounds Review
- Memory / queue ceilings verified:
- No locks held across `.await`:
- Benchmark impact (if hot path touched):

## Rollback Plan
