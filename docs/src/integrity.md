# Comfort Integrity

Comfort Integrity checks gameplay on the server. It needs no client scanner, device identifiers, extra database or external service. It covers the actions below. It cannot determine whether a player used automation to produce otherwise legal input.

## Integrate with the Rust SDK

Configure the policy before spawning players. The SDK exposes the module through `comfort::engine::integrity`. Configuration is in Rust and does not change deployment TOML or the wire header.

```rust
use comfort::prelude::*;
use comfort::engine::integrity::Action;

let mut engine = ComfortEngine::new(ComfortConfig::default())?;
let state = engine.state_mut();
state.integrity = Integrity::new(IntegrityConfig::observe_only())?;
state.integrity.register_rule(|ctx| match ctx.action {
    Action::Move(dx, _) if dx.abs() > 1.5 => 2,
    _ => 0,
})?;

let session = SessionId::new(1).unwrap();
let player = state.spawn_player(session, WorldId::parse("LOBBY")?, 4., 4.)?;
let (body, collided) = state.move_intent(session, player, 1, 0.25, 0.)?;
assert!(!collided);
assert_eq!(body.x, 4.25);
for event in state.integrity.drain() {
    // Forward selected fields to bounded, access-controlled telemetry.
    println!("{:?} score={}", event.reason, event.score);
}
state.despawn_player(player);
# Ok::<(), ComfortError>(())
```

1. Authenticate the connection before spawning. Use the server's `SessionEnvelope.session_id` in `set_frame_handler`. Resolve the actor from the server binding. Never treat an account, actor, position, time, permission or privilege flag supplied in a payload as authoritative.
2. Decode the game's payload. Submit movement through `move_intent`. For transfers construct `Intent { session, player, sequence }` from the same binding. Each entity uses a single strictly increasing unsigned sequence across gameplay actions. Gaps are fine. A rejected attempt consumes its fresh sequence after the ownership check. Reconnect before wrap. Order datagrams upstream if the game needs late input.
3. Replicate the returned position, including collision corrections. On rejection, retain the current body and send its authoritative snapshot only to the verified owner if resynchronization is needed. Do not echo a proposed position. Do not treat a collision as a violation.
4. Call `despawn_player` on disconnect, timeout or replacement. Persist inventory separately if needed. Spawn a fresh entity on reconnect. Do not reuse identities or mutate `players` directly.

The native LoadLab adapter reads its existing little-endian 64-bit counter from the 24-byte fixture. It simulates identities and echoes only accepted movement. The minimal TCP server is an echo example without gameplay. Arbitrary Rust callbacks, `move_player`, `step_worlds_parallel` and direct state writes are trusted simulation interfaces. A custom decoder must route untrusted actions through the guarded methods.

## Policy and false positives

| Setting | Default | Observe only | Hardened |
| --- | ---: | ---: | ---: |
| Constructor | `default()` | `observe_only()` | `hardened()` |
| Tiles per input and replenished per tick | 2 | 2 | 1 |
| Extra banked ticks for delayed packets | 2 | 2 | 1 |
| New actions per tick | 8 | 8 | 4 |
| Ticks between interaction attempts | 2 | 2 | 4 |
| Item transfer reach in tiles | 4 | 4 | 2 |
| Score threshold | 32 | 32 | 16 |
| Temporary hold in ticks | 2 | off | 5 |

Distance uses the Euclidean length of each requested displacement, including reversals. The bank starts full and holds at most `speed * (1 + jitter_ticks)`. An idle client cannot save up an unlimited jump. Server stalls do not enlarge the simulation tick budget. Set `fixed_step` for input where every move consumes one full step. Server knockback uses swept `move_player` physics. Authorized same-world respawn or teleport uses `teleport_player` after the game selects a valid, non-solid destination. Neither resets the replay window or earns action credit. No client teleport opcode exists.

`Mode::Disabled` skips rules and scoring. `Mode::Observe` runs rules without holds or advice. Both keep ownership, ordering, finite coordinates, movement, frequency, cooldown, reach, transaction and collision enforcement. Use `Integrity::new` to validate overrides. For example, a reviewed deployment can use the following policy.

```rust
use comfort::engine::integrity::*;
let policy = Integrity::new(IntegrityConfig {
    mode: Mode::Enforce,
    recommendation: Some(Recommendation::Quarantine),
    decay: 2,
    ..IntegrityConfig::hardened()
})?;
# Ok::<(), comfort::prelude::ComfortError>(())
```

Each new server tick removes `decay` points (default one), evaluated lazily at the next input. Stale, frequency and cooldown violations add one point each. Other mandatory failures add four. Wrong-owner events never affect the victim. Throttled fresh retries add zero. A rule returns zero or a positive number of points and cannot authorize a forbidden action. Register up to eight trusted, deterministic, inexpensive functions. They run in registration order after input checks and before world or transaction commit. They must avoid I/O, panics and unbounded work.

Scores and lifetime counts saturate at 65,535. Inspect `state.action_state(player)`. Drain events regularly. By default each `Integrity` keeps the latest 256 records. Use `Integrity::with_history(config, limit)` for a capacity from 0 to 256. Zero retains scoring and all checks without allocating an event queue. `dropped()` counts both evictions and skipped events. Leave history enabled to receive advice. An event describes one check. A custom signal alone leaves the current action eligible. Enforcement can hold subsequent actions for at most 200 ticks per trigger. Zero disables holds. Recommendations for temporary quarantine or disconnect are opt-in operator advice only. No automatic bans or score-driven disconnects occur.

Start with observation. Compare rates by reason and rule index against delayed-input, legitimate burst and server-stall fixtures. Check game speed, tick rate and operator logs before changing limits. Review recurrent false positives and disable the implicated rule or return to observation. Restrict event access, redact identifiers on export and set short retention. The module records no chat content, tokens or hardware data.

## Stateful rules and compact deployments

`register_history_rule` shares the eight-rule cap with `register_rule`. The callback sees the action count and movement credit after the proposed action was charged, plus the score after tick decay and any earlier rule signals. There is no per-player packet log. For example, observe repeated bursts that use all the allowed distance after a prior signal.

```rust
use comfort::engine::integrity::*;
let mut guard = Integrity::with_history(IntegrityConfig::observe_only(), 32)?;
guard.register_history_rule(|ctx, state| {
    if matches!(ctx.action, Action::Move(..))
        && state.actions_this_tick() >= 3
        && state.movement_credit() < 0.1
        && state.score() > 0
    {
        1
    } else {
        0
    }
})?;
# Ok::<(), comfort::prelude::ComfortError>(())
```

Delayed packets can match this example. Validate it with your own game traces before enabling responses. Do not let player-controlled data supply a score.

Use `Integrity::inspect` for a typed `Result<(), Violation>` without allocating an error string. The existing `check` adapter returns `ComfortResult<()>`. Call one of the two exactly once per action because both consume sequence numbers. Custom simulations must still apply authoritative physics, ownership and transaction checks. Native engine integrations should continue using the guarded engine methods above.

The engine allocates slots in blocks of at most 256 and frees the storage of each empty block on despawn. Player ID comparisons include the full generation. Live collisions keep separate records. The common movement path skips the square root for axial and fixed-step inputs. Time counters update on demand, including after long gaps. Sequence numbers and server ticks keep their full 64-bit range.

### Memory and performance budgets

On arm64, each action record takes 40 bytes. A block shares a base player ID and an occupancy bitmap until two ID generations share it. The 20,000-player fixture uses 838,976 bytes for the guard and table with sequential IDs, all accounts bound, eight rules and 256 retained events. This counts allocated capacity and inline data. It excludes allocator overhead and process memory used by the rest of the engine. Sparse IDs can occupy more pages. Mixed blocks add up to 2 KiB each for complete player IDs. Simultaneous occupants of the same slot require a separate map. Budget extra memory for churn and monitor resident memory on the deployment host.

Reproduce the allocation test with `cargo test -p comfort-engine sequential_20k -- --nocapture`. For a release comparison, run `python3 tools/integrity/compare.py --trusted-control --shared-window --rounds 9`. This compares the original engine, the current trusted simulation and the current guarded path. The trusted path is a benchmark control only. Keep all network movement on `move_intent`. See the [measurement report](../benchmarks/2026-12-27-integrity-small.md) for scope and uncertainty.

## Inventory and economy

`give_item(intent, recipient, item, quantity)` checks the current same-world positions, rejects self-transfers, then borrows distinct inventories together under exclusive engine access. The existing catalog and atomic transfer enforce registration, tradeability, stock and capacity. Reach is between player origins. There is no line-of-sight, combat or remote shop mechanic in this path.

After authentication, call `bind_account(player, session, &principal)` once. On each payment, refresh the principal through the authentication service and pass it to `prepare_payment(intent, &principal, now_ms, recipient, amount, key)`. Use server UNIX time and a unique server-scoped key per logical operation. The debit source comes from the bound principal. Dispatch the returned `Payment` promptly to a bounded worker and call `execute(&ledger).await`. Authorization is checked at submission. Cancellation after submission is application policy. An insufficient balance or key mismatch is a ledger error, not proof of misconduct.

Use the same transaction key and a fresh action sequence for a settlement retry. Respect the selected backend's receipt retention window. Item movement is in memory. A combined item-for-money exchange would require its own atomic settlement design. Never interpret a replayed receipt as a new grant.

## Web preview

The sandbox has a separate 32×32 simulation. Its connection owns its assigned ID, position, replay window and counters. Movement and chat use the shared guard with a monotonic 50 ms tick. Controls retain the half-tile per-axis clamp, a 0.71-tile diagonal ceiling, a full step per input and the existing map bounds. Duplicate, stale and excess actions do not broadcast. Malformed movement and session mismatch close only the sender. Ping is a transport diagnostic. Browser clients must send increasing gameplay sequences after the handshake. The preview uses `inspect` with a zero-length event history because no event consumer runs in the socket task. Connection teardown drops all private state.

Run `cargo test -p comfort-engine --test integrity` and `cargo test -p comfort-example-web-sandbox --test loopback_regression`. The paired simulation driver is `python3 tools/integrity/compare.py` from a checkout containing the baseline commit.
