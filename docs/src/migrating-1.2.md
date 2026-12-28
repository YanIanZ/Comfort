# Moving from 1.1 or RC.1 to the 1.2 candidate

Keep the existing configuration and save data for rollback. First run your own application against the candidate with the same Cargo features, Rust 1.89 and a copy of your test fixtures. The candidate retains the v1 wire header and adds no required service.

## Gateway and listeners

- Keep the pre-RC.1 `GatewayConfig` struct layout. Move the RC.1-only Rust field `ws_allowed_origins` to the deployment configuration and pass the list to `spawn_gateway_with_limits_and_origins`. The TOML key stays under `[gateway]`. Use exact origins. An empty list permits only clients without Origin, which still need authentication.
- Serve JavaScript and CSS as same-origin assets. Verify your CSP, reverse proxy chain, TLS and WebSocket upgrade before switching traffic.
- Engine TCP and UDP listeners apply Shield admission before creating a session. Set each IP and subnet burst to at least two tokens for a normal admission and allow four for admission under adaptive pressure. Size the global rate and per-IP connection quota for your expected ramp. Keep the overload thresholds in force. A TCP client must deliver its first valid frame within ten seconds or the shorter configured idle deadline.
- Unauthenticated UDP replies spend a limited byte allowance from accepted datagrams. Bind identity in trusted code before sending larger replies. Ensure that your client can retry a connection after an old TCP session finishes closing.

## Gameplay

Resolve the player from the connection and call `move_intent` with an increasing sequence. Reserve `move_player` for trusted simulation. Remove the entity with `despawn_player` at logout. Check [Comfort Integrity](integrity.md) for ownership, payment and rate checks. A fresh connection is a new identity until your application authenticates it. Upgrade the web preview client and server together because the example now orders movement and chat.

## Rollback and verification

Run the [loopback regression suite](SDD.md#web-preview-regression-coverage), check replay handling, and run the [LoadLab profile](benchmarks.md#loadlab-loopback-qualification) against your target host. Compare queue drops, rejection counts, latency and RSS. Revert binaries, browser assets and configuration together if checks regress. The changes do not require a database schema migration. Reconcile in-flight payments before retrying them with the same idempotency keys.

## Testing the 1.3 development branch

The workspace still reports 1.2.0-rc.1. Pin a Git revision when testing
unreleased changes and keep your existing lockfile for rollback.

- Send gameplay v1 flags 0x80 on Handshake and HandshakeAck and 0x00 on
  every other message. Keep the payload within 65,507 bytes including the
  two-byte ID. Upgrade custom senders before enforcing the stricter decoder.
- Rebaseline Shield dashboards. `admitted_total` counts successful pre-auth
  checks. HTTP may charge both connection and request checks. Authenticated
  traffic no longer increments this counter.
- For exposed ENet endpoints, configure `with_challenge_rate_limit` before
  serving. Choose a positive endpoint rate and burst based on measured
  join traffic. Draining the queue does not restore tokens.
- Follow the [WAL staging guidance](storage.md#wal-compaction-files).
  Test compaction and restart with a copy of your ledger. A failed
  replacement keeps the original handle open.
