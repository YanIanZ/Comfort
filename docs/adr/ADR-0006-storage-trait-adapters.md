# ADR-0006: storage trait with SQLite and PostgreSQL adapters

Status: accepted

## Context

Single-process deployments need embedded storage; larger deployments need
a network database.

## Decision

Define a storage trait with transactional semantics. Ship SQLite (default)
and PostgreSQL (optional) adapters.

## Consequences

- Zero-config local deployments.
- PostgreSQL available without code changes.
- Trait must stay narrow to support both backends.
