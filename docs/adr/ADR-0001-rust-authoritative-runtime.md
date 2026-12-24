# ADR-0001: Rust as the authoritative runtime

Status: accepted

## Context

Comfort needs a single native process with predictable latency, memory
safety and no mandatory runtime (JVM, Node, Python) in deployment.

## Decision

Rust is the authoritative runtime. All authoritative state and hot paths
are Rust. Optional languages (Zig, Lua, Luau, WASM) are adapters with
measured benefit and an ADR each.

## Consequences

- Memory safety without a garbage collector.
- Cross-platform static binaries.
- Smaller talent pool; mitigated by documentation and examples.
