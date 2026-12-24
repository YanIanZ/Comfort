# AGENTS.md - Comfort Framework

Project-specific agent rules for Comfort Framework. These rules apply to
any AI agent working in this repository and supplement the global rules.

## Scope

- Comfort Framework is the sole implementation focus.
- Wureta is a read-only reference and optional downstream consumer. Never
  modify, migrate, or depend on Wureta repositories from this project.
- Never commit credentials, private source, player data, proprietary
  assets, or Wureta source.

## Build and test

    cargo build --workspace
    cargo test --workspace
    cargo fmt --check
    cargo clippy --workspace -- -D warnings
    cargo doc --no-deps

Run the minimal example:

    cargo run -p minimal-server

## Rules

- Rust is the authoritative runtime. Optional languages (Zig, Lua, Luau,
  WASM) only with measured benefit and ADR.
- No new dependency without justification in the PR description.
- No mandatory external services in the default configuration.
- No unbounded queues, maps, or buffers.
- Every public API item has a doc comment and an example where non-trivial.
- Tests must be deterministic; use comfort-testkit fixtures.
- Security-relevant changes require a threat-model note in the PR.
- Do not claim DDoS-proof or production capacity from local simulations.
- Update CHANGELOG.md and docs/PROGRESS.md with behavior changes.
- Request owner approval before any public push, merge, or deployment.

## Memory

Record durable decisions (ADRs) in docs/adr. Do not paste memory contents
into chat; reference file paths.
