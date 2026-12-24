# ADR-0007: bounded queues everywhere

Status: accepted

## Context

Unbounded queues cause memory exhaustion under load.

## Decision

Every queue in the engine is bounded. Producers either block (game
critical) or shed (telemetry, chat) based on policy.

## Consequences

- Predictable memory.
- Backpressure is explicit.
- Overflow metrics are required.
