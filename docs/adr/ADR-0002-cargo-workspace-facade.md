# ADR-0002: Cargo workspace with a single facade crate

Status: accepted

## Context

Multiple internal crates risk a wide public API surface and version drift.
Game developers need one dependency and one prelude.

## Decision

Use a Cargo workspace with small internal crates and one public facade
crate (comfort). Internal crates may be published later; the facade is the
stable entry point.

## Consequences

- One dependency for game code.
- Internal refactoring is cheap.
- Facade re-exports must stay curated to avoid leaking internals.
