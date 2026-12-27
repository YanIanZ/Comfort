# M5 review and local PR draft — admission accounting and TCP retries

Base 1792ba9. Scope is defense in depth. No dependency, public signature, config, wire or storage changes. Owner approval, independent review and CI remain open.

## Threat model and compatibility

- **N-01 — historical defect, regression verified locally.** A duplicate economy retry must never reapply a committed credit or transfer. The durable regression fills 32,768 receipt slots, verifies expired-key conflict and both balances before and after restart and compaction, and checks retained receipt replay. This does not simulate a power loss.
- **N-02 — verified counter overlap, historical HTTP attribution inaccurate.** In comfort-security both successful pre-auth checks and authenticated traffic incremented the same counter. Repeated authenticated messages could distort admission monitoring. The metric now counts successful pre-auth checks including connection admission. Update dashboards using authenticated traffic in the old total. The HTTP adapter itself checks direct clients before handshake and again per request. It does not call check_authenticated_session. Keep both charges because they guard separate resources. This counter measures neither distinct connections nor successful logins.
- **N-03 — verified queue semantics, temporal limit open.** ENet reserves at most one quarter of outbound slots for challenges. A drain recovers space immediately. Both drain modes are exercised with a full queue, zero peer allocation and replies no larger than requests. A rapid drain can still consume CPU and egress. Require ingress policing for exposed listeners. Adding an implicit per-second limit would change legitimate burst handling and needs a workload budget.
- **N-04 — verified intentional behavior.** The authenticated bucket follows the session across NAT or IP changes. Callers must authenticate session ownership. The regression exhausts the quota on IPv4 and retries via IPv6. No additional state or IP binding.
- **N-05 — verified immediate retry paths.** Persistent OS errors such as descriptor exhaustion can monopolize a worker. Public HTTP, admin and game TCP listeners now wait 50 ms per failure, interruptible by shutdown. Each holds at most one retry timer with no new task or queue. A transient error can also delay a healthy connection. The HTTP helper test injects failure and polls for suspension and cancellation. OS descriptor exhaustion and transport-specific injection remain unverified.
- **N-06 — verified example limitation.** Both sandbox binds are IPv4 loopback. A connection ID does not establish an authenticated account. Keep this demo private and avoid public reverse proxies. No deployment authentication added.

## Reproduction

Run from this branch. The storage integration suite includes eviction, restart and compaction.

```sh
cargo test -j2 -p comfort-storage -p comfort-adapter-http
cargo test -j2 -p comfort-security -p comfort-adapter-enet
cargo test -j2 -p comfort-net -p comfort-example-web-sandbox
```

## Local evidence

On macOS ARM64, Rust 1.99.0, debug test profile, the initial HTTP compile failed on a Result versus Option mismatch. After correction in 7ec8316, HTTP and storage passed 28 tests including all four eviction tests (205.62 s for the eviction suite). Network, HTTP and sandbox passed 39 tests including the injected listener failure. Shield and ENet passed 32 tests with the same source for those packages. Counts include doctests and overlap across commands. No failed or ignored tests on these successful runs. The latter two commands ran with Cargo's default job count and the network run also selected HTTP. Formatting passed.
