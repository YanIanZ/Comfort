# Developer Tooling

Last verified against revision `3f91e79` on `engineering/v1.2-active-qualification`
(2026-12-27).

## Scripts

| Script | Platforms | Purpose |
|---|---|---|
| `scripts/dev-check.sh` | macOS, Linux | Full quality gate: fmt, clippy, tests, doc tests, docs, examples |
| `scripts/dev-check.ps1` | Windows | Same gate in PowerShell |
| `scripts/fuzz-smoke.sh` | macOS, Linux | Bounded fuzz runs for every target with crash archiving |

All scripts:
- `cd` to the repository root relative to their own location.
- Report each stage as `[PASS]` or `[FAIL]` with the exit code.
- Return nonzero on the first failing stage (fail fast).
- Never silently skip a failing command.

## Usage

```sh
# Full gate (~10-15 min, CLI template test dominates at ~450s)
./scripts/dev-check.sh

# Windows
powershell -File scripts\dev-check.ps1

# Fuzz smoke (~30s at default 2000 runs/target)
./scripts/fuzz-smoke.sh
FUZZ_RUNS=20000 FUZZ_TIMEOUT_SEC=60 ./scripts/fuzz-smoke.sh
```

## Repository commands (canonical)

```sh
cargo build --workspace
cargo test --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo doc --no-deps
cargo run -p minimal-server
```

The quality gate runs the same commands; use it as the single entry point.

## Existing tooling (owned by other agents)

| Tool | Owner | Purpose |
|---|---|---|
| `tools/comfort-cli` | FABLE scope adjacent | Project scaffolding CLI |
| `tools/loadlab` | CARBON | Performance/load generation |
| `tools/integrity` | FABLE | Gameplay integrity tooling |
| `tools/release-qualify.py` | release scope | Release qualification |
| `tools/dependency-diff.py` | shared | Dependency diffing |
| `tools/secret-scan.sh` | shared | Secret scanning |
| `tools/docs-check.sh` | shared | Docs build check |

DEEPSEEK does not modify these without owner assignment.

## Local environment notes

- Rust 1.99 (see `rust-toolchain.toml`).
- `fuzz/` builds locally without `cargo-fuzz`; coverage-guided fuzzing needs
  `cargo install cargo-fuzz` (see `docs/testing/FUZZING_GUIDE.md`).
- Postgres-backed tests are skipped without a live server.
