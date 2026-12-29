# M5 review and local PR draft — admission accounting and TCP retries

Base 1792ba9. Scope is defense in depth. Two additive APIs. No change to existing signatures, config, wire or storage. Tokio test-util is enabled only for development. Owner approval, independent review and CI remain open.

## Threat model and compatibility

- **N-01 — historical defect, regression verified locally.** A duplicate economy retry must never reapply a committed credit or transfer. The durable regression fills 32,768 receipt slots, verifies expired-key conflict and both balances before and after restart and compaction, and checks retained receipt replay. This does not simulate a power loss.
- **N-02 — verified counter overlap, historical HTTP attribution inaccurate.** In comfort-security both successful pre-auth checks and authenticated traffic incremented the same counter. Repeated authenticated messages could distort admission monitoring. The metric now counts successful pre-auth checks including connection admission. Update dashboards using authenticated traffic in the old total. The HTTP adapter itself checks direct clients before handshake and again per request. It does not call check_authenticated_session. Keep both charges because they guard separate resources. This counter measures neither distinct connections nor successful logins.
- **N-03 — verified queue semantics, opt-in temporal limit tested locally.** ENet reserves at most one quarter of outbound slots for challenges. A drain recovers space immediately. Both drain modes are exercised with a full queue, zero peer allocation and replies no larger than requests. A rapid drain can still consume CPU and egress. Require ingress policing for exposed listeners. Adding an implicit per-second limit would change legitimate burst handling and needs a workload budget.
- **N-04 — verified intentional behavior.** The authenticated bucket follows the session across NAT or IP changes. Callers must authenticate session ownership. The regression exhausts the quota on IPv4 and retries via IPv6. No additional state or IP binding.
- **N-05 — bounded accept retries.** Resource exhaustion can monopolize a worker. The initial fixed delay on every error at 69b35b6 could also stall unrelated joins after an isolated connection abort. Public HTTP, admin and gameplay TCP now share `comfort_net::transport::accept_with_retry`. Retry an initial interruption, reset or abort immediately once. Otherwise sleep 10, 20, 40 and then 50 ms until recovery. One pending timer per listener, no task or queue allocation per failure. Shutdown drops the pending accept future. A successful accept starts the next call with fresh state. Paused-clock tests inject all four paths and cancellation during the second delay. Real descriptor exhaustion remains unverified.
- **N-06 — verified example limitation.** Both sandbox binds are IPv4 loopback. A connection ID does not establish an authenticated account. Keep this demo private and avoid public reverse proxies. No deployment authentication added.

## Reproduction

Run from this branch. The storage integration suite includes eviction, restart and compaction.

```sh
cargo test -j2 -p comfort-storage -p comfort-adapter-http
cargo test -j2 -p comfort-security -p comfort-adapter-enet
cargo test -j2 -p comfort-net -p comfort-example-web-sandbox
```

## Local evidence

On macOS ARM64, Rust 1.99.0, debug test profile, the initial HTTP compile failed on a Result versus Option mismatch. After correction on the local branch (the same HTTP and Shield sources are public at 69b35b6), HTTP and storage passed 28 tests including all four eviction tests (205.62 s for the eviction suite). Network, HTTP and sandbox passed 39 tests including the injected listener failure. Shield and ENet passed 32 tests with the same source for those packages. Counts include doctests and overlap across commands. No failed or ignored tests on these successful runs. The latter two commands ran with Cargo's default job count and the network run also selected HTTP. Formatting passed.


## R05 follow-up PR draft — optional ENet challenge rate

The queue regression demonstrates 32 challenges at one timestamp across two drains with a 16-slot challenge queue. None of the current MTU, peer, cookie TTL or retransmission settings specifies an admissible join rate. Existing endpoints retain their queue behavior. For exposed Comfort ENet listeners, configure `EnetEndpoint::with_challenge_rate_limit(per_second, burst)` once before serving. Choose positive values from measured legitimate join traffic and the endpoint's available reply budget. The separate reference wire protocol remains unchanged.

Padded hellos can consume cookie computation and outbound bandwidth even if no peer session is allocated. The optional shared bucket gates replies after validation and queue checks, before cookie computation. Its four numeric fields are independent of source count. For trusted monotonic timestamps, at most burst + floor(elapsed_ms × per_second / 1000) replies can be queued over an interval. Refills saturate at capacity, retain fractional credit and ignore clock rollback. Reconfiguration resets the bucket. Draining, rotating addresses and sending malformed hellos cannot replenish credit. Pending confirmations remain eligible under the existing cookie and queue constraints.

The bucket cannot prevent ingress saturation or guarantee fairness among new clients. One source can consume the shared budget. Maintain separate upstream policing. The added deterministic tests cover both drains, source changes, zero parameters, queue pressure, malformed input, partial refill, rollback, saturated time and a pending confirmation. Run locally via `cargo test -p comfort-adapter-enet`.

## C2 · WAL compaction follow-up to abe99b0

Replacing the extension made sibling WALs share a staging name. Opening
with truncation before locking could destroy another file or follow a
symlink. Compaction now exclusively creates a sibling using the complete
filename and a slot from 0 through 15. It skips occupied paths. On Windows
the previous code dropped the original handle before rename, so a failed
replacement could silently turn subsequent writes into volatile mutations.
Keep both locks through rename and retire the old handle only on success.

Assume a trusted storage directory. Exclusive creation does not protect
against a writer replacing directory entries during compaction. No schema
change. Directory sync remains best effort. Exercise the failure suite via
`cargo test --locked -p comfort-storage --test failure_injection`.

## C2 · Gameplay framing and browser ingress

On 2026-12-28 the gameplay fuzz target exited 77 with seed 1301 on the
abe99b0 decoder. The byte-identity assertion in the harness failed. The
decoder accepted a HandshakeAck with flags 0xb1 and the encoder wrote 0x80.
This was a harness panic, with no demonstrated runtime crash. Reproducer
`crash-d16aa560c6604fb419c1aad6a21257d6590911ed` is preserved byte for
byte in the Rust regression `gameplay_flags_and_length_must_roundtrip`.

Untrusted clients could present contradictory framing to different consumers.
Rust and TypeScript now require the exact v1 flags emitted by both encoders.
Custom transports must clear reserved bits, use 0x80 only for Handshake and
HandshakeAck, and limit application data to 65,505 bytes plus a two-byte ID.
The previous decoder accepted lengths beyond the Rust encoder limit.
Tests cover all 256 flags for both handshake IDs and Ping plus the exact
limit and its successor. The unmodified fuzz assertion passed replay and
200,000 subsequent iterations. The protocol still requires separate identity
and session checks.

The HTTP integration test `deployment_origins_reach_the_public_websocket_listener`
loads an explicit origin via DeploymentConfig and exercises the public gateway
constructor on loopback. It verifies 403 for a suffix lookalike and 101 for the
configured origin. This covers handshake policy only. Native clients and
browser sessions still require application authentication.
