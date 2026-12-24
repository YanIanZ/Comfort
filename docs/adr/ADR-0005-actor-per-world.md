# ADR-0005: actor-per-world state model

Status: accepted

## Context

Authoritative state must be free of data races and deadlocks.

## Decision

Each world is an actor (one task) owning its state. Messages arrive via
bounded mailboxes. Network tasks never touch world state.

## Consequences

- No locks on world state.
- Mailbox overflow sheds load instead of growing memory.
- Cross-world interaction goes through messages.
