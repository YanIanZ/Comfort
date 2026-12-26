# comfort-net

Bounded, fairness-scheduled networking for **Comfort Framework**: buffer pools, zero-prealloc frame codecs, fair session scheduling, and generic TCP/UDP transports.

Part of [Comfort Framework](https://github.com/YanIanZ/Comfort), an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

## What's inside

- **Transport hub** (`transport.rs`): `TransportHub::from_config(cfg, max_per_ip)` / `with_queue_byte_limit(...)` — per-IP connection caps, shared frame queue byte allowance, `poll_fair_inbound` (quantum-fair session scheduling, no head-of-line blocking across sessions), `send_to`, `reap_idle`, `metrics`.
- **Frame codec** (`codec.rs`): `FrameCodec` — zero-prealloc header guard, bounded frame sizes, no allocation before the header validates.
- **Sessions** (`session.rs`): `SessionEnvelope`, `SessionId`, per-session bounded reply queues with byte accounting and reclaim-on-disconnect.
- **Shutdown** (`transport.rs`): `ShutdownController` for cooperative, broadcast-free termination.

## Usage

```rust
use comfort_net::{TransportHub, ShutdownController};
use comfort_core::TransportConfig;

let cfg = TransportConfig::default();
let hub = TransportHub::from_config(&cfg, 8); // max 8 connections per IP
let envelopes = hub.poll_fair_inbound(64);
```

## Part of Comfort Framework

Used by `comfort-engine` and every transport adapter (`comfort-adapter-enet`, `comfort-adapter-http`).

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
