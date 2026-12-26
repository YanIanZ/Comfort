# Contributing to Comfort Framework

Thank you for your interest in contributing to **Comfort Framework** and **Comfort Engine**.

## License and contributions

Read [A2NC 1.0](LICENSE) before contributing. It is the repository's custom source-available license for covered portions; previous license grants and third-party licenses are unaffected. Do not submit or process A2NC-covered material through systems prohibited by that license.

## Architectural Guardrails

1. **Zero Unnecessary Dependencies**: Every dependency must justify its binary size, compile-time cost, and security footprint.
2. **Bounded Resource Consumption**: All network buffers, connection tables, rate-limiter maps, storage queues, and scripting sandboxes must enforce strict capacity and deadline limits.
3. **No Proprietary / Game-Specific Leakage**: Comfort is a general-purpose multiplayer game server framework. Downstream game packet mappings, proprietary assets, and commercial rules belong in downstream applications, never in Comfort crates.
4. **No Custom Cryptography**: Use audited primitives (`rustls`, `argon2`, `hmac`, `sha2`, `subtle`, OS CSPRNG).
5. **Measured Optimizations**: Performance changes require reproducible benchmarks (`cargo bench` or `benches/`) with recorded hardware, seed, and workload parameters.

## Local Development Workflow

### Prerequisites
- Rust `1.89+` (selected `stable` via `rust-toolchain.toml`, `rustfmt`, `clippy`)
- Platform C compiler and linker for `ring`. Bundled SQLite also uses C and optional Luau uses C++.

### Required Checks
```bash
# 1. Formatting
cargo fmt --all -- --check

# 2. Strict lints
cargo clippy --workspace --all-targets -- -D warnings

# 3. Full test suite (unit, integration, property, fault-injection, TLS, overload)
cargo test --workspace --all-targets

# 4. Minimal no-default-features build verification
cargo check -p comfort --no-default-features

# 5. API documentation check
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
```

## Pull Request Checklist
- Focused scope with clean commit history (Conventional Commits: `feat:`, `fix:`, `security:`, `perf:`, `docs:`, `test:`).
- Updated tests covering both happy paths and failure/overload/adversarial cases.
- Updated `CHANGELOG.md` and relevant `docs/src/` or `docs/adr/` entries.
- No secrets, private URLs, or untested operational claims.
