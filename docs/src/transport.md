# TCP and UDP Transport

## Pre-Validated Wire Framing (`comfort_net::FrameCodec`)

Every generic TCP/UDP Comfort wire packet carries an 8-byte header:
- Bytes `0..2`: Magic `0x4346` (`"CF"`)
- Byte `2`: Protocol version (`1`)
- Byte `3`: Channel (`0..=127`, or `0x80` bit set for MTU-coalesced frame batches)
- Bytes `4..8`: Big-endian `u32` payload length

`FrameCodec::prevalidate_header` checks magic, version, and `len <= max_frame_bytes` **before** allocating or waiting for payload bytes. `FrameCodec::encode_batch` packs up to 64 small frames into one MTU-sized write to reduce syscall overhead.

## Quantum Round-Robin Fairness (`ConnectionTable`)

`ConnectionTable` enforces:
1. Global `max_connections` and per-IP `max_connections_per_ip` quotas.
2. Bounded per-session inbound and outbound queues (`session_queue_capacity`), incrementing `inbound_backpressure_drops` / `outbound_backpressure_drops` when full rather than growing memory unboundedly.
3. **Quantum Fair Scheduling (`poll_fair_inbound`)**: Drains at most `fair_quantum_frames` per session per rotation so a flooding connection cannot starve normal players.

## Comfort reliable UDP (`comfort-adapter-enet`)

`comfort_adapter_enet::EnetEndpoint` implements a pure-Rust (`#[forbid(unsafe_code)]`) reliable/sequenced UDP transport:
- **Anti-Amplification Cookie Handshake**: `ClientHello` (`>= 48` bytes) -> stateless HMAC-SHA256 `CookieChallenge` (`43` bytes) -> `ConnectConfirm` -> `ConnectAck`.
- **`DeliveryMode::ReliableOrdered`**: Sequence numbers, 32-packet sliding selective-ACK bitmask, bounded unacknowledged window (`max_unacked_per_channel`), and RTO retransmission (`tick_maintenance`).
- **`DeliveryMode::UnreliableSequenced`**: Drops late out-of-order movement packets without head-of-line blocking.

The existing adapter uses a Comfort-specific wire protocol. Standard ENet clients require a separate interoperable adapter. TLS configured for the HTTP gateway covers only the gateway connection.

The loopback probe uses reference ENet via the local C toolchain and `pkg-config`. Run `cargo test -p comfort-adapter-enet --test reference_enet -- --ignored --nocapture` with libenet installed. The Comfort endpoint rejects the reference CONNECT datagram and accepts a Comfort hello on the same path. [Reference ENet](https://github.com/lsalzman/enet).
