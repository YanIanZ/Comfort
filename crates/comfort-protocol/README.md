# comfort-protocol

Transport-independent, versioned binary gameplay protocol for **Comfort Framework** (A4 Comfort Bridge).

Part of [Comfort Framework](https://github.com/YanIanZ/Comfort), an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

## What's inside

- **`TransportCapabilities`**: explicit description of what a transport provides — reliability, ordering, datagram support, max payload, encryption, backpressure, connection lifecycle. Preset constructors for `tcp()`, `udp()`, `enet()`, `secure_websocket()`.
- **`GameplayProtocol`**: versioned binary framing (magic + version + flags + session ID + sequence + payload length) carrying gameplay messages over any transport. Structured `MessageId` (handshake, input, entity state, join/leave, chat, ping/pong, custom) and `ProtocolError` (version mismatch, malformed, unknown session, message too large, sequence gap, replay, handshake required, rate limited).
- **Negotiation**: handshake message advertises max version + capabilities; receiver validates and acknowledges.

## Usage

```rust
use comfort_protocol::{GameplayProtocol, TransportCapabilities, MessageId, GameplayMessage};

let protocol = GameplayProtocol::default();
let mut dst = bytes::BytesMut::new();
let msg = GameplayMessage {
    session_id: 42,
    sequence: 7,
    message_id: MessageId::PlayerInput,
    payload: bytes::Bytes::from_static(&[1, 2, 3, 4]),
};
protocol.encode(&msg, &mut dst)?;
let decoded = protocol.decode(&dst)?;
```

## Part of Comfort Framework

Dependency-free besides `comfort-core` and `bytes`. The protocol supports native TCP, UDP and ENet clients and browser WebSocket clients. WebTransport is planned for v2.0.

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
