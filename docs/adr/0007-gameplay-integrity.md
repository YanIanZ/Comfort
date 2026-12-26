# ADR 0007 — Server-authoritative gameplay integrity

Status: proposed for 1.2 integration, 2026-12-26.

## Threat model and audit

A connected client may forge an actor or session field, submit non-finite or excessive movement, accelerate through repeated deltas, replay ordered actions or retry a transfer against changed state. A valid transport frame does not authorize a gameplay mutation. The trusted computing base includes the application handler, world simulation, verified principal provider, item registry and ledger. Malicious Rust plugins, compromised hosts and client automation that stays within legal inputs are outside scope.

- Shield, quotas, authentication and gateway validation remain upstream. Raw native frames carry opaque bytes. The engine dispatches fair inbound frames to game code. The only native network movement handler in this tree is LoadLab. Its payload already has a sequence.
- World sweeps check finite deltas, a 16-tile per-axis sanity limit, solid cells and map boundaries. This alone does not cap cumulative distance across packets. Server simulation and batched movement remain trusted.
- Inventory already implements exact capacity checks and all-or-nothing transfers. The 256-slot maximum needed a wider capacity field. Quests already guard repeat claims. Dialog submissions and command permissions remain in their existing handlers.
- Storage already authorizes actors, checks amounts and balances, binds receipt keys to operations and audits settlement. These invariants belong in the ledger. The engine binds the debit source and checks authorization at submission.
- Browser gameplay runs inside a socket task. Its old client reused sequence zero. Both ends now support ordered movement and chat without changing protocol framing.

## Decision

Use one engine-owned action record per spawned player, removed with the entity. Preserve the public player struct. Index a lazily grown slot array by server player ID, capped at the connection limit rounded up to a power of two or 65,536, whichever is smaller. Compare the complete ID before access. Live collisions use a separate map bounded by admitted players. This avoids a second hash lookup on the usual path without recycling an older player’s action history. Use the same ordered sequence check as Shield, without keeping the unordered datagram bitmap for gameplay. Keep mandatory validation independent of optional scores. Bound per-tick work, history, custom rule count, counters, movement credit and hold duration. No automation can permanently ban a player. No extra dependency, storage service or client inspection is required.

## Compact storage revision, 2026-12-27

Allocate up to 256 slots per block on demand and release empty blocks. Store the account binding using the existing nonzero ID invariant. Cooldown and hold counters count down from their validated limits with saturating arithmetic. Sequence numbers and tick timestamps stay 64-bit. The guard still rejects stale input, overspeed, invalid ownership and exhausted limits in every mode. The web sandbox retains counters but omits the per-socket FIFO because it has no event consumer. Trusted servers can read the charged counters in a custom rule without retaining client packets.

## Smaller cursor and movement cost, 2026-12-27

Within a block, derive the full player ID from a server-issued base and the slot offset. Each entry has a separate occupancy bit. If a free slot is reused by a different ID generation, expand just that block to explicit keys with zero marking vacancy. Live collisions still use the existing overflow map. Clearing an entry resets all private data. Reject player counter exhaustion before wrap.

Represent an empty replay cursor with private negative initial distance credit. Only server code writes the credit, it becomes nonnegative on the first owned input and a zero balance remains an initialized cursor. A failed ownership check leaves that cursor untouched. The same Shield predicate decides strict freshness for both cursor representations. This preserves sequences zero through `u64::MAX` and full-width ticks without an extra discriminant. The public credit accessor exposes zero before initialization.

Precompute the bank ceiling from validated immutable policy. Axial moves can use their absolute length. A movement that fits one sweep uses its original deltas directly. The solver still resolves X then Y and checks all solid cells and world boundaries. Regression tests cover non-finite components, exhausted credit, stale ticks, sequence wrap, diagonal wall contact and longer sweeps.

## Consequences

Applications supply authenticated bindings, fresh principals, server clocks, disconnect cleanup and bounded storage dispatch. Direct trusted simulation calls bypass input policy. Adapters must use the intent API. The web sandbox is a loopback preview with no account, inventory or payment protocol. The engine exposes Rust entry points for supported transactions without adding speculative network messages. Rule tuning and tier-specific performance measurements remain release responsibilities.

See [integration and operational guidance](../src/integrity.md).
