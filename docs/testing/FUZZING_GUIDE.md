# Fuzzing Guide

Last verified against revision `3f91e79` on `engineering/v1.2-active-qualification`
(2026-12-27).

## Targets

| Target | Exercises | Entry |
|---|---|---|
| `fuzz_frame_codec` | `FrameCodec` (TCP stream/datagram) + `BoundedWsCodec` (WebSocket) | `fuzz/fuzz_targets/fuzz_frame_codec.rs` |
| `fuzz_enet_datagram` | ENet endpoint datagram handling incl. client handshake | `fuzz/fuzz_targets/fuzz_enet_datagram.rs` |
| `fuzz_gameplay_decode` | `GameplayProtocol::decode` with byte-identity re-encode assertion | `fuzz/fuzz_targets/fuzz_gameplay_decode.rs` |
| `fuzz_config_parse` | `ComfortConfig::from_toml_str` + determinism of validation | `fuzz/fuzz_targets/fuzz_config_parse.rs` |

Each target asserts:
1. No panics on arbitrary input.
2. Decoded values re-encode (or validate) deterministically.
3. Bounded resource use (frame-size caps enforced by the code under test).

## Building

```sh
cd fuzz
cargo build --bins
```

Binaries land in `fuzz/target/debug/<target-name>`.

Note: `cargo-fuzz` (libFuzzer with coverage instrumentation) is not installed on
this workstation. The plain `cargo build` targets run libFuzzer's driver with
`-runs=N` semantics but without coverage feedback, so they exercise the seed
corpus and mutations of it rather than discovering new paths. Install `cargo-fuzz`
for full coverage-guided fuzzing:

```sh
cargo install cargo-fuzz
cd fuzz && cargo fuzz run fuzz_gameplay_decode -- -runs=100000
```

## Running a bounded smoke pass

```sh
./scripts/fuzz-smoke.sh                     # 2000 runs per target
FUZZ_RUNS=50000 ./scripts/fuzz-smoke.sh     # heavier pass
```

The script:
1. Builds every target in `fuzz/fuzz_targets/`.
2. Runs each for `FUZZ_RUNS` executions with a `FUZZ_TIMEOUT_SEC` per-run timeout.
3. Reports PASS/FAIL with elapsed time per target.
4. Archives any `crash-*` artifacts into `fuzz/artifacts/<target>/`.

## Corpus layout

```
fuzz/corpus/<target>/     # seed inputs, committed to the repository
fuzz/artifacts/<target>/  # crash reproductions, committed with a catalog entry
```

Seed corpus contents:

- `fuzz_frame_codec/`: 40 varied inputs from prior runs (committed).
- `fuzz_enet_datagram/`: 2 inputs.
- `fuzz_gameplay_decode/`: empty input + a valid handshake message.
- `fuzz_config_parse/`: empty input + a minimal valid server config.

## Recording results

Every fuzz campaign must record, in `docs/audits/DEEPSEEK_QUALITY_REPORT.md`:

- Source revision (git SHA).
- Target name.
- Execution count and runtime.
- Seed corpus state.
- Findings (crash, hang, or clean).

Never fabricate execution counts. If a target cannot run in an environment,
record it as unavailable with the reason.

## Crash handling

1. The crashing input is written by libFuzzer to `fuzz/crash-<hash>`.
2. Move it to `fuzz/artifacts/<target>/` and add a focused regression test
   (or a corpus entry that exercises the path) in the same change.
3. Record the finding in the quality report with reproduction instructions:

   ```sh
   cd fuzz && ./target/debug/<target> fuzz/artifacts/<target>/<hash>
   ```

4. A crash in a fuzz target is a P0 defect: file it against the owning agent's
   component with a minimal reproducer. Do not fix other agents' components.

## Historical findings

| Revision | Target | Outcome |
|---|---|---|
| `3f91e79` (2026-12-27) | `fuzz_gameplay_decode` | Initial assertion was wrong (decode strips the message ID; re-encode must prepend it). Test-harness defect, not a protocol defect. Fixed in the same change. |
| `3f91e79` (2026-12-27) | all four targets | Clean at 5000-20000 runs each (coverage-uninstrumented mode). |
