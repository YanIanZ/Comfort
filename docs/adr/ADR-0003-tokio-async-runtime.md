# ADR-0003: Tokio async runtime

Status: accepted

## Context

The engine needs an async scheduler with timers, IO and cancellation.

## Decision

Use Tokio as the async runtime. Wrap it behind the engine; game code does
not touch Tokio APIs directly except through the facade.

## Consequences

- Mature ecosystem and tooling.
- One runtime dependency.
- Blocking storage I/O uses spawn_blocking.
