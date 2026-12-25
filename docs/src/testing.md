# Testing & Deterministic Simulation (S7)

## Deterministic Harness (`comfort-testkit`)

Flaky wall-clock `sleep` tests hide real race conditions. `comfort-testkit` provides:
- **`ManualClock`**: Deterministic millisecond clock (`advance(Duration)`, `now_ms()`).
- **`DeterministicRng`**: Seeded SplitMix64 + Xoshiro256** PRNG reproducing identical random workloads across macOS, Linux, and Windows.
- **`SimulatedNetwork`**: Virtual UDP datagram switch enforcing MTU limits, seeded packet loss (`loss_ppm`), base latency, and random jitter/reordering—used to prove `EnetEndpoint` reliable delivery recovers cleanly under 30% packet loss (`adapters/enet/src/lib.rs`).
- **`FaultInjector`**: Injects deterministic periodic storage/network errors (`FaultInjector::every(7)`) to verify double-entry economy conservation under partial failures (`crates/comfort/tests/integration.rs`).

## Security & Bounded Load Verification Policy (S7)

All load, malformed-packet, slow-client, and rate-limit tests in Comfort run **exclusively against local loopback (`127.0.0.1:0`) or in-memory state machines**. Never run stress tools against public or third-party hosts.

Covered adversarial test scenarios (`crates/comfort/tests/integration.rs` and per-crate unit suites):
1. Oversized frame & WebSocket length declarations rejected from 8-byte header before reading payload bytes.
2. Stalled TLS handshake (slowloris) terminated cleanly by `handshake_timeout_ms`.
3. Client TLS SAN/hostname mismatch rejected (`wrong.example` vs `localhost`).
4. Live atomic TLS certificate rotation (`reload_generation` 1 -> 2) verified over real `tokio-rustls` connections.
5. Forged `X-Forwarded-For` header from untrusted peer ignored; attacker-prepended `X-Forwarded-For` behind trusted proxy stripped via right-to-left CIDR traversal.
6. 10,000-IP spoofed pre-auth flood bounded strictly to `limiter_table_capacity` (`<= 128` entries) while authenticated player sessions achieve **100% (20/20)** admission success during `OverloadMode::SheddingPreAuth`, followed by clean hysteresis recovery once utilization drops below `70%`.
7. Seeded fuzz-corpus regression checks across `FrameCodec`, `BoundedWsCodec`, and `TrustedProxyPolicy`, plus `cargo-fuzz` targets in `fuzz/fuzz_targets/`.

## HyperCore web qualification

Run `cargo run -p comfort-example-web-sandbox -- --smoke-test`. Beta.1 reports 90 Rust tests and seven TypeScript codec tests passing, plus native/browser codec interoperability. Full browser/device and mixed-transport gameplay tests remain separate release gates.
