# comfort-adapter-enet

Memory-safe, pure-Rust reliable/sequenced UDP adapter for **Comfort Framework**, with stateless anti-amplification handshake cookies.

Part of [Comfort Framework](https://github.com/YanIanZ/Comfort), an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

## What's inside

- **Stateless HMAC-SHA256 handshake cookies**: zero session state allocated before source-IP ownership is proven; pre-auth responses never exceed request byte size (anti-amplification).
- **Multi-channel delivery**:
  - `DeliveryMode::ReliableOrdered` — sliding 32-packet ACK bitmask, RTO retransmission, bounded unacked window, duplicate suppression.
  - `DeliveryMode::UnreliableSequenced` — stale out-of-order movement updates dropped without head-of-line blocking.
- **Generic transport boundary**: carries opaque channel payloads; game opcodes stay downstream.

> **Note**: this uses the **Comfort wire protocol**. Standard ENet clients use a different handshake and framing and will not interoperate. The crate also exposes a separate `Enet13Host` API for the reference ENet 1.3 subset (interop verified against C `libenet 1.3.18`).

## Usage

Enable via the `comfort` facade:

```toml
[dependencies]
comfort = { version = "1.1.1", features = ["enet"] }
```

Or directly:

```toml
[dependencies]
comfort-adapter-enet = "1.1.1"
```

## Part of Comfort Framework

Depends on `comfort-net` and `comfort-core`. Exposed as `comfort::adapters::enet` behind the `enet` feature.

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
