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

## Comfort Reliable UDP vs Standard Reference ENet 1.3 (`comfort-adapter-enet`)

`comfort-adapter-enet` exposes two distinct, `#![forbid(unsafe_code)]` UDP protocol endpoints:
1. **`EnetEndpoint` (Comfort Cookie-Hardened Reliable UDP, `ENET_MAGIC = 0x4345`)**:
   - **Anti-Amplification Cookie Handshake**: `ClientHello` (`>= 48` bytes) -> stateless HMAC-SHA256 `CookieChallenge` (`43` bytes) -> `ConnectConfirm` -> `ConnectAck`.
   - **`DeliveryMode::ReliableOrdered`**: Sequence numbers, 32-packet sliding selective-ACK bitmask, bounded unacknowledged window (`max_unacked_per_channel`), exponential RTO backoff (`tick_maintenance`), and fair per-peer outbound scheduling (`drain_fair_outbound_datagrams`).
   - **`DeliveryMode::UnreliableSequenced`**: Drops late out-of-order movement packets without head-of-line blocking.
2. **`reference_wire::Enet13Host` (Standard ENet 1.3 Wire Interoperability)**:
   - Implements the binary wire protocol of [Reference ENet 1.3](https://github.com/lsalzman/enet) (`CONNECT`, `VERIFY_CONNECT`, `ACKNOWLEDGE`, `PING`, `SEND_RELIABLE`, `SEND_UNRELIABLE`, `DISCONNECT`).
   - Verified live over UDP loopback against compiled C `libenet 1.3.18` in `cargo test -p comfort-adapter-enet --test reference_enet`. Because standard ENet 1.3 allocates peer slots prior to the third-leg `ACKNOWLEDGE` without a stateless cookie, pair `Enet13Host` with `ShieldEngine` pre-auth rate limiting on public interfaces.

### Shared hubs and listener ownership

TCP and UDP listeners can share a transport hub. Each listener keeps its own sessions and
reply path, even when a client uses the same source address and port for both protocols.
Connection limits and frame queue bytes are shared across the hub. UDP listener shutdown
and idle expiration reclaim that listener's queued frames and connection slots.
The UDP send path rejects frames that exceed its 1,200-byte packet limit before queuing them.

## HyperCore gameplay protocol

`comfort-protocol` adds transport capability presets, version negotiation, session identifiers, sequence numbers and bounded binary gameplay framing. Its 16-byte header is distinct from the 8-byte generic transport header above. UDP receive processing now reuses pooled `BytesMut` buffers. See [browser protocol usage](web.md). WebTransport is not implemented in 1.2.
