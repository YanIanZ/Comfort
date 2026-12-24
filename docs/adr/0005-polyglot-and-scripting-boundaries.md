# ADR 0005: Polyglot Optimization and Sandboxed Scripting Boundaries

- **Status**: Accepted
- **Date**: 2026-12-24

## Context
Game developers benefit from hot-reloadable scripting for quests, dialogs, and events, and occasionally seek SIMD/native acceleration for dense math kernels. However, unrestricted Lua/FFI access introduces infinite loops, OOM crashes, sandbox escapes, and cross-platform build fragility.

## Decision
1. **Rust Owns Authoritative State**: Core world, session, security, and economy state remain exclusively in safe Rust.
2. **Capability-Sandboxed Scripting (`comfort-adapter-lua`)**:
   - Provide a zero-C-dependency deterministic embedded Comfort Script engine by default, plus optional `luau` (Roblox Luau VM via `mlua`) behind a Cargo feature.
   - Enforce strict instruction fuel limits, memory byte caps, recursion limits, and an explicit capability allowlist (no filesystem, network, OS process, or raw pointer access).
3. **Measured Kernel Optimization (P1–P4)**:
   - Always ship a safe scalar Rust reference implementation.
   - Any optional vectorized/FFI/GPU batch kernel must expose a narrow versioned ABI, disallow unwinding across FFI, pass differential property tests against the scalar fallback, and demonstrate measurable gains on recorded benchmarks.

## Consequences
- Minimal builds compile everywhere with `cargo build` and zero external toolchains.
- Untrusted or buggy gameplay scripts terminate cleanly with `ScriptError::FuelExhausted` or `ScriptError::MemoryLimitExceeded` without stalling the authoritative engine tick loop.
