# Software Design Document (SDD)

**Comfort Framework and Comfort Engine** · 1.2.0-rc.1 · 2026-12-26

**Baseline** [`2328a38`](https://github.com/YanIanZ/Comfort/tree/2328a38) on `main`. This document includes the [gateway changes](https://github.com/YanIanZ/Comfort/pull/30) and subsequent web sandbox fixes described in [regression coverage](#web-preview-regression-coverage).

## Protected LoadLab

The stable candidate integrates [Comfort Integrity](integrity.md) and Shield on top of the merged RC1 follow-ups. The test process owns one engine, one TCP listener, a fixed number of I/O workers, simulated clients and an in-memory SQLite checkpoint worker. The engine remains authoritative. A client must return from its first verified exchange before it counts toward the full cohort. The driver samples the entire cohort at the end of the hold before releasing any sockets. Timeout, missing response, queue loss, invalid movement and admission failure invalidate the run.

TCP writers use one retained notification per connection. Enqueueing the first frame wakes the owner. A drain removes at most 32 frames and rearms if more remain. A disconnected session wakes a waiting writer. The queue lock is released before writes. The TCP listener requests a backlog of 128 pending connections, subject to OS limits. Simultaneous accepted sockets cannot share a TCP identity. The engine applies listener admission and rate limits. LoadLab also checks the session budget on each frame and routes movement through the server-owned session, ordered sequence and action checks. The synthetic join models identity assignment, without measuring an account sign-in or an Internet connection.

See [measurement scope](benchmarks.md#loadlab-loopback-qualification) and [migration](migrating-1.2.md). Socket regression tests cover overlapping endpoints, a 33-frame burst, byte-budget accounting, shutdown, mixed transport identities and Shield override.

## Scope and design decisions

Comfort lets a game developer run an authoritative multiplayer server in one Rust process. The application selects listeners, registers game rules, binds connections to players and chooses when to persist state. A local server requires no external service. The framework owns scheduling and reusable infrastructure. Game-specific assets, rules and client rendering belong to consumers.

The [architecture overview](architecture.md) maps crate dependencies. The [decision records](https://github.com/YanIanZ/Comfort/tree/main/docs/adr) explain workspace layering (0001), security (0002), transport (0003), storage (0004), scripting (0005) and WASM (0006). This document follows the data and identifies the component responsible for each decision at runtime.

## Deployment and ownership

The `comfort` facade always exposes core, engine, networking, gameplay protocol, security and storage. With Cargo defaults disabled, `minimal` selects just that base. The default `standard` profile adds ENet, HTTP, SQLite and Lua. Both `extended` and `experimental` also enable PostgreSQL, Luau and WASM at this revision. Enabling an adapter makes it available to application code. The application still has to start it.

```text
minimal-server
  TCP socket <-> FrameCodec <-> TransportHub <-> ComfortEngine.step_tick
                                                    |
                                               game handler
                                                    |
                                               EngineState

web-sandbox (preview)
  browser <-> HTTP gateway <-> /ws <-> GameplayProtocol <-> handle_ws
                                                               |
                                                    session task and world events
```

These examples have separate state owners. The minimal server echoes a transport payload. The browser example keeps each player's authoritative position in the task that owns the connection. The shared world allocates IDs and distributes events. Neither example automatically writes player state to storage.

| Owner | State and responsibility | Boundary |
| --- | --- | --- |
| `comfort-core` | Validated configuration, typed identifiers, module dependencies and per-instance resources | A `SessionId` identifies a connection. The game establishes the authenticated account and player binding. |
| `comfort-net` | Routes, live sessions, pooled buffers and inbound/outbound queues | Socket tasks pass frames to the engine through `TransportHub`. |
| `comfort-engine` | Tick counter, players, worlds, spatial index, inventories, events and activities | The synchronous handler receives mutable `EngineState` and a `SessionEnvelope`. |
| `comfort-protocol` | Gameplay header, message IDs and capability encoding | The application selects which transports carry these bytes and which messages are legal in each session phase. |
| `comfort-security` and HTTP adapter | Admission policy, TLS, proxy trust, authentication, authorization and metrics | Each listener must wire in the controls it needs. |
| `comfort-storage` and database adapters | Versioned values, balances, transfer receipts and audit records | The application submits explicit operations and handles conflicts and failures. |

## Native request lifecycle

Source paths below are relative to the repository root. See `examples/minimal-server/src/main.rs`, `crates/comfort-net/src/transport.rs` and `crates/comfort-engine/src/runtime.rs`.

1. **Start.** Construct the engine from validated configuration, register modules and a frame handler, then bind a listener with the engine's hub and shutdown controller. On start, the module manager initializes and starts dependencies first. Sentinel reports readiness after startup succeeds.
2. **Admit.** The TCP listener reserves a session subject to global and per-IP limits. A rejected socket closes. The codec checks the header and configured frame size before waiting for the entire payload. The connection table accounts for per-session queue slots and a shared byte budget across both directions. A decode or inbound enqueue error ends this TCP connection.
3. **Schedule.** On each tick, the engine updates Shield utilization, then drains at most `max_commands_per_tick` frames. Round-robin scheduling grants each active session up to `fair_quantum_frames` per turn. A busy client must wait for its next turn while peers have work.
4. **Apply.** The game checks the session binding, permissions and input before mutating state. A handler error increments an error metric and processing continues. With no handler the engine discards the polled frames. The engine then advances scheduled activities and ticks modules. A module error propagates to the caller. A tick provides no transaction rollback.
5. **Reply and observe.** A handler can queue a reply with `send_to`. The socket task drains outbound frames independently. A full outbound queue returns an error to the sender. On a successful step the engine samples metrics, reaps idle sessions, increments the tick and returns a `TickReport`.
6. **Stop.** The managed loop skips missed intervals and clears events after each successful step. Manual callers of `step_tick` own event consumption and clearing. On normal shutdown the engine clears readiness, signals cancellation and stops modules in reverse dependency order.

### World mutation and concurrency

`spawn_player` checks the per-world player budget, calls `try_ensure_world` to enforce the world budget and checks the spawn box before indexing the player. Use the checked path for requests that can create worlds. Direct `ensure_world` skips the world count check.

`move_player` resolves swept collisions and updates the player's body and spatial interest entry. For a batch, `step_worlds_parallel` groups movements by world, sorts world IDs and calculates against read-only worlds with up to eight scoped workers. Repeated moves for one player use that player's preceding result. Workers finish before the engine commits positions, spatial updates and movement events in input order. A calculation failure leaves the batch unapplied.

Keep blocking work outside the tick. Capture an immutable command or snapshot, release state locks, perform I/O and validate the result against current state before applying it. Treat a durable write and an in-memory change as separate operations.

## Interfaces and trust boundaries

### Two frame formats

| Interface | Big-endian header, in wire order | Receiver contract |
| --- | --- | --- |
| `FrameCodec` in `comfort-net` | 8 bytes. Magic `0x4346` (2), version (1), channel (1), length (4) | Enforce `max_frame_bytes`. Channel bit 7 indicates a batch. Application channels use 0–127. |
| `GameplayProtocol` in `comfort-protocol` | 16 bytes. Magic `0x43504700` (4), version (1), flags (1), session (4), sequence (4), length (2) | Require one complete message with a known two-byte message ID at the start of the declared payload. Handshake and HandshakeAck require exactly `0x80`. Other IDs require `0x00`. The length including the ID is 2–65,507 bytes. |

For gameplay v1, include the message ID **exactly once** in the wire payload. Rust `GameplayProtocol::encode` writes the supplied payload verbatim. Its `decode` extracts the ID and returns the remaining bytes. The TypeScript `encodeMessage` helper adds the ID itself. The Rust `encode_handshake` helper builds the entire frame.

A WebSocket upgrade only establishes transport. The sandbox expects a `Handshake` (`0x0001`) within ten seconds. After the ID, six bytes describe version, capability bits and maximum payload size. The reply is `HandshakeAck` (`0x0002`) with a server-assigned session ID. The server associates movement with that connection and computes positions from input deltas. Reconnection creates a fresh session.

### Admission, administration and extensions

- The HTTP gateway resolves forwarded addresses using its trusted proxy policy, checks temporary blocks and applies Shield before upgrading a connection. The sandbox passes its exact browser origins to `spawn_gateway_with_limits_and_origins`. An unlisted, malformed or repeated Origin receives HTTP 403. Clients without an Origin can pass that check, so authenticate separately. Use TLS/WSS for remote access and isolate administrative routes behind loopback and RBAC.
- The engine TCP listener applies Shield admission, connection quotas, frame rate and queue limits. Application authentication remains explicit. The ENet adapter uses a cookie before allocating peer state. Direct UDP traffic remains unencrypted. Upstream link saturation requires upstream mitigation.
- Rust modules execute in the host process. Grant optional scripts only the host capabilities they need. The WASM adapter restricts imports, fuel, memory and output. See [scripting](scripting.md), [threat model](threat-model.md) and [operations](operations.md).

## Persistence and recovery

| Operation | Invariant | Failure handling |
| --- | --- | --- |
| `KeyValueStore::put_cas` | Supply the expected `VersionToken` when updating a value read earlier. A success returns the next version. | On conflict, reload and re-evaluate the change. In `WalStorage`, passing `None` skips the comparison. |
| `EconomyLedger::transfer` | Authorize the actor, debit and credit atomically using checked integer amounts, and preserve the sum of both balances. | Reject insufficient funds. Retry the same operation with its original `IdempotencyKey`. Reusing a retained key with different transfer details is a conflict. |
| `WalStorage` on disk | Lock the file for a single writer, append checksummed records and synchronize writes. Replay complete records on open. | Truncate an incomplete JSON tail at EOF. Fail opening on a checksum mismatch or malformed complete record. Preserve the file for investigation. |

The embedded receipt cache retains up to 32,768 operations. After eviction, applications cannot assume a retry will be deduplicated. Choose the retry window and persistence backend accordingly. For deployments with a disk budget, use `open_wal_with_max_bytes` and plan compaction. The SQLite adapter serializes work through a bounded worker queue. Optional PostgreSQL orders account locks consistently during transfers. See [storage and recovery](storage.md).

## Acceptance tests

Each row gives a requirement and an existing Rust test that exercises it. From the workspace root, run `cargo test --locked -p <package> <test-name>`. For the complete minimal TCP path, run `cargo run --locked -p comfort-example-minimal-server -- --smoke-test` and expect `pong:hello-comfort`.

| Requirement | Package | Test name |
| --- | --- | --- |
| Start dependencies first and reject cycles | `comfort-core` | `module_manager_orders_dependencies_and_detects_cycles` |
| Give quiet sessions a turn under load | `comfort-net` | `connection_table_enforces_fair_quantum_under_noisy_neighbor` |
| Release queued bytes on drain and disconnect | `comfort-net` | `shared_queue_budget_is_released_by_every_drain_and_disconnect_path` |
| Preserve serial movement results across worlds | `comfort-engine` | `parallel_multi_world_stepping_is_bit_equivalent_to_serial_execution` |
| Enforce world and player limits | `comfort-engine` | `explicit_deployment_limits_bound_world_and_player_admission` |
| Round-trip the Rust v1 handshake | `comfort-protocol` | `handshake_roundtrip` |
| Enforce browser origin policy | `comfort-adapter-http` | `ws_origin_policy_blocks_unlisted_and_accepts_native_or_listed` |
| Authorize transfers and prevent duplicate application while cached | `comfort-storage` | `economy_enforces_idempotency_conservation_and_authorization` |
| Recover durable state after process loss | `comfort-storage` | `wal_recovers_after_writer_process_is_killed` |
| Deny ungranted guest imports | `comfort-adapter-wasm` | `wasm_rejects_wasi_and_ungranted_capability_imports` |

## Web preview regression coverage

On 2026-12-26, the RC1 baseline sent a duplicated handshake ID from JavaScript and omitted the acknowledgement ID on the server. The sandbox and TypeScript SDK now put the ID on the wire once. Both the CLI and the tests call `spawn_sandbox` in `examples/web-sandbox/server/src/lib.rs`.

Run `cargo test --locked -p comfort-example-web-sandbox` on a machine that permits ephemeral loopback listeners. The socket suite performs a real HTTP upgrade on `/ws`. The smoke flag checks server startup only.

| Scenario | Expected result |
| --- | --- |
| Correct v1 handshake `43504700018000000000000000000008 0001 01330000ea60` | Receive a framed `HandshakeAck` with a nonzero session and version 1. Verify a timestamp round trip and the resulting clamped position. |
| Old duplicate ID `4350470001800000000000000000000a 0001 0001 01330000ea60` | Close before assigning an ID or announcing a player. The next valid connection on a fresh server gets ID 1. |
| Two connections, one idle | The active player moves, both receive the same state and the remaining player can ping after its peer leaves. |
| NaN or infinity | Disconnect the sender without publishing an invalid position to other players. |
| Subscriber lag | A deterministic channel test fills the history while another subscriber drains every update. Only the lagging receiver reports overload. |

Each session owns its socket. A bounded Tokio broadcast channel retains the latest 256 world events. A subscriber that misses retained events disconnects instead of processing an incomplete history. Application writes time out after five seconds. Receiving broadcasts leaves the 30-second input deadline unchanged. If a pending WebSocket control reply is interrupted, the HTTP adapter refuses another write on that socket to avoid mixing frame bytes.

### Desktop browser and native interoperability, 28 December 2026

Automated loopback smoke tests passed on macOS at `72f16b2`. Build with
`cargo build --locked -p comfort-example-web-sandbox`, start the debug
binary and open two isolated automation tabs at `http://127.0.0.1:8080/`.

| Browser | Automation | Result |
|---|---|---|
| Chrome 159.0.8154.113 | Puppeteer Core 26.3.0 | Pass |
| Edge 159.0.4402.72 | Puppeteer Core 26.3.0 | Pass |
| Firefox 162.0.2 | Puppeteer Core 26.3.0 | Pass |
| Firefox 162.0.1 | Playwright browser build 1589 | Pass |
| Safari 27.0.1 | SafariDriver WebDriver session | Pass |

1. Wait for both tabs to receive a session ID. Bring each to the foreground
   and hold D briefly to trigger authoritative EntityState broadcasts.
2. Check both tabs show two online players and a measured ping time.
3. Send a unique chat message in the second tab and confirm delivery in the first.
4. Close the second tab and verify the first returns to one player.

The initial Chrome and Edge probes timed out while idle. The counter uses
observed entity states, so it cannot count stationary peers before their
first move. The successful probes exercised movement. Firefox initially
failed to find its profile. A temporary isolated home and profile resolved
startup. Android and iOS Safari were not device-tested.

A separate local Rust integration probe reused the loopback regression
client with Chrome connected to the same WebSocket listener. Rust sent a
movement of +1.0 on X and checked the server-clamped result of 16.5 from
16.0, then sent chat. Chrome received the chat, moved and replied. Rust
verified the peer state and reply from a distinct session before dropping
the socket. Chrome returned to one player. This covers the sandbox on
loopback only. Mobile, public authentication and load testing are separate.
