# Multiplayer SDK v1

The server adapter owns the transport session ID. Before spawning, consume
the ticket with a configured audience. Bind game_principal once. On every
sensitive action verify the live grant and session, charge check_action with
a trusted operation class, and call the authoritative engine method.
Do not cache a verified principal across requests. Treat observer queries
as candidates and filter permissions before encoding state.

Decode v1 with GameplayProtocol. The Rust encoder accepts exactly one ID
prefix in the payload, while decode strips it. Handshake maximum payload
includes that ID and must be 2 through 65,507. Reserve the top two capability
bits. Use validation::text, coordinates and DecodeBudget before allocating
game objects. Strictly order commands per lifetime and discard late input.
Never deserialize StorageActor or roles from client packets.

Use [Guardian](GUARDIAN.md) for signals and [storage](STORAGE_SECURITY.md)
for transaction retries. Send review-only signals to protected staff tools,
with SecurityEvent::Guardian for aggregate counts. Commit payments on a
bounded worker. On loss of ownership, stop accepting commands and despawn.
See the [local example](ARCHITECTURE.md). Cross-service fencing is still open.
