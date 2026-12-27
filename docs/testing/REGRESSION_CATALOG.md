# Regression Catalog

Defects found and fixed during DEEPSEEK quality qualification. Every entry has a
reproducer and a fixed-in revision. Defects in other agents' components are
recorded as findings, not silently fixed.

## Fixed defects

### REG-001: Fuzz target re-encode assertion ignored message ID prefix

- **Component**: `fuzz` (DEEPSEEK scope)
- **Revision found**: `3f91e79`
- **Symptom**: `fuzz_gameplay_decode` crashed on a valid handshake message:
  `assertion left == right failed: re-encode must be byte-identical` (left was
  16 bytes, right 18 bytes).
- **Root cause**: `GameplayProtocol::decode` strips the 2-byte message ID prefix
  from the payload; the fuzz harness re-encoded the stripped payload without
  prepending the ID.
- **Severity**: Low (test infrastructure only; protocol behavior was correct).
- **Fix**: `fuzz/fuzz_targets/fuzz_gameplay_decode.rs` prepends
  `(msg.message_id as u16).to_be_bytes()` before re-encoding.
- **Reproducer**: `cd fuzz && ./target/debug/fuzz_gameplay_decode
  corpus/fuzz_gameplay_decode/handshake`

## Findings in other agents' components (not fixed by DEEPSEEK)

### FIND-001: LoadLab clippy warnings (CARBON scope)

- **Revision found**: `3f91e79`
- **Location**: `tools/loadlab/src/main.rs:100` (manual clamp),
  `tools/loadlab/src/main.rs:380` (collapsible if).
- **Severity**: Low (style).
- **Note**: These were fixed by uncommitted changes in the working tree at the
  time of reporting; they were present on the base revision.

### FIND-002: fuzz/ workspace target-dir inconsistency

- **Revision found**: `3f91e79`
- **Symptom**: `cargo build --bins` in `fuzz/` produced binaries in a shared
  DevCache workspace directory rather than `fuzz/target/debug`, and
  `cargo clean -p comfort-fuzz` left stale state that made incremental builds
  report "Finished" without producing outputs.
- **Root cause**: missing local `.cargo/config.toml` in `fuzz/`.
- **Severity**: Low (developer tooling).
- **Fix**: added `fuzz/.cargo/config.toml` pinning the target dir (DEEPSEEK
  scope, fuzz infrastructure).
