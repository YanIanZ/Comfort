# Comfort Framework Test Strategy

Status: maintained by DEEPSEEK 1214 (quality/tooling scope). Last verified against
revision `3f91e79` on `engineering/v1.2-active-qualification` (2026-12-27).

## Goals

1. Every confirmed regression gets a focused, reproducible test.
2. Property-based tests cover serialization, parsing, and conservation invariants
   with deterministic seeds.
3. Fuzz targets are bounded, reproducible, and archive crash inputs.
4. Failure-injection tests verify documented recovery contracts rather than
   implementation details.
5. Tests assert behavior, not internal state, unless the internal state is itself
   the documented contract (e.g. `EnginePhase`).

## Layered test architecture

| Layer | Location | Scope | Runtime |
|---|---|---|---|
| Unit tests | `crates/*/src/**/*.rs` (`#[cfg(test)]`) | Single-function invariants | <1s |
| Integration tests | `crates/*/tests/*.rs` | Cross-module behavior, lifecycle, recovery | <10s |
| Property tests | `crates/*/tests/*_properties.rs` | Invariants over generated inputs | Deterministic seeds |
| Fuzz targets | `fuzz/fuzz_targets/*.rs` | Parser robustness | Bounded runs |
| CLI template tests | `tools/comfort-cli/tests/cli_templates.rs` | End-to-end project generation | ~450s |

### Determinism policy

- Property tests use `ProptestConfig::with_cases(N)` with fixed case counts. A
  failing case is persisted by proptest to `proptest-regressions/` and committed.
- Integration tests never depend on wall-clock ordering, external services, or
  network access to third parties.
- Tests that require filesystem isolation use `tempfile::tempdir`.

## Component coverage map

| Component | Test files | Key invariants |
|---|---|---|
| `comfort-core` (config) | `tests/config_properties.rs` | Validation bounds, TOML round trip, admin loopback enforcement |
| `comfort-protocol` | `tests/protocol_properties.rs` | Encode/decode round trip, magic/version/flag enforcement, handshake capability bitflags |
| `comfort-storage` | `tests/storage_properties.rs`, `tests/failure_injection.rs` | CAS versioning, idempotency keys, WAL recovery, byte budgets, torn-tail truncation |
| `comfort-engine` | `tests/engine_lifecycle.rs`, `tests/inventory_properties.rs`, `tests/integrity.rs`, `tests/lazy_inventory.rs`, `tests/parallel_world_equivalence.rs`, `tests/activity_transitions.rs` | Phase transitions, shutdown semantics, tick monotonicity, inventory conservation and atomicity |
| `comfort-net` | inline `#[cfg(test)]` | Frame codec limits, session lifecycle |
| adapters (enet/http/sqlite/postgres/lua/wasm) | inline + `tests/` | Transport codec, TLS/ACME lifecycle, disk-full behavior, subprocess isolation |

## Running the suite

```sh
# Full gate (fmt + clippy + tests + doc tests + docs + examples)
./scripts/dev-check.sh              # macOS/Linux
./scripts/dev-check.ps1             # Windows

# Individual layers
cargo test --workspace
cargo test --workspace --doc
cargo test -p comfort-engine --test engine_lifecycle
cargo test -p comfort-protocol --test protocol_properties

# Fuzz smoke (bounded runs per target)
./scripts/fuzz-smoke.sh
FUZZ_RUNS=10000 ./scripts/fuzz-smoke.sh
```

## Property test inventory

| Suite | Properties |
|---|---|
| `protocol_properties.rs` | Message/protocol-error ID round trips; gameplay encode/decode round trip; handshake flag enforcement; magic corruption rejection; version bounds; handshake capability bitflag round trip; max message size |
| `config_properties.rs` | Default config TOML round trip; tick rate bounds (1..=240); frame byte bounds (64..=4 MiB); admin loopback enforcement with explicit opt-in; arbitrary TOML never panics |
| `storage_properties.rs` | Idempotency key validation and determinism; version token monotonicity; CAS conflict detection; WAL record recovery accounting |
| `inventory_properties.rs` | Add atomicity; count conservation across adds/removes; zero-quantity rejection; slot bounds (1..=256); transfer conservation; stack limits |

## Fuzzing

Targets live in `fuzz/fuzz_targets/`:

- `fuzz_frame_codec`: TCP frame + WebSocket codec decoding.
- `fuzz_enet_datagram`: ENet datagram handling with authentication handshake.
- `fuzz_gameplay_decode`: gameplay protocol decode with re-encode byte-identity assertion.
- `fuzz_config_parse`: TOML config parse + validation determinism.

See `docs/testing/FUZZING_GUIDE.md` for execution procedures and corpus layout.

## Failure injection

See `docs/testing/FAILURE_INJECTION.md`. Contracts verified:

- WAL append over `max_wal_bytes` fails closed with `limit_exceeded` and no state mutation.
- Torn WAL tails (partial final record) are truncated on reopen; committed records survive.
- Idempotent replay returns the original receipt and does not double-apply.
- Insufficient-funds debits fail with `conflict` and leave balances unchanged.
- Compaction preserves live KV and balances.

## Known gaps

- Postgres adapter tests are skipped without a live database (by design).
- CLI template test takes ~450s; excluded from fast iteration, included in the gate.
- No concurrency stress tests under a real network yet (D4 covers engine-level
  lifecycle; transport concurrency is owned by CARBON).
- LoadLab benchmarking remains CARBON-owned; DEEPSEEK contributes support tooling
  only.
