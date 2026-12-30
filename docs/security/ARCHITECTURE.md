# Fortress integration contract v1

Internal work on top of Comfort 1.3. Keep [workspace boundaries](../src/architecture.md).
The [matrix](SECURITY_MATRIX.md) distinguishes SDK helpers from active paths.
Use the [threat model](THREAT_MODEL.md) and [remaining gates](RESIDUAL_RISKS.md)
when selecting a deployment profile.

1. Terminate [TLS](SECURE_TRANSPORT.md) and enforce [admission](SHIELD.md)
   before allocating application state. Keep admin traffic on loopback.
2. Verify a principal. Issue a ticket for one audience. Consume once and
   attach its grant to the server transport session. No client-issued roles.
3. Validate frame lengths, ordering and game state. Apply [Guardian](GUARDIAN.md)
   and world checks before mutation. Keep score and currency independent.
4. Commit [storage](STORAGE_SECURITY.md) operations with persistent keys.
   Send receipts only after commit. Export [Sentinel](SENTINEL.md) counters.
5. Revoke grants and remove players, queued work and observer state on exit.

See the [service](NEMO_INTEGRATION.md) and [game](KELP_INTEGRATION.md) contracts.
Run `cargo run --locked -p comfort-engine --example fortress` to exercise the
in-process handoff, authorization, payment and account logout. Its clocks and
login are test fixtures. No external process or network is required.
