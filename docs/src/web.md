# Browser Multiplayer Quickstart

Comfort 1.2 introduced an experimental browser multiplayer example and TypeScript SDK in Beta.1; both remain previews in RC.1. The server remains authoritative; browser rendering is separate from simulation.

## Run locally

```sh
cargo run -p comfort-example-web-sandbox
```

Open http://127.0.0.1:8080/ in two tabs. Move with WASD, arrow keys or touch; use Enter to focus chat. The example provides a 32 × 32 tile world, entity updates, chat, latency display and reconnection.

```sh
cargo run -p comfort-example-web-sandbox -- --smoke-test
```

## Client SDK and protocol

The preview SDK lives in [clients/typescript](https://github.com/YanIanZ/Comfort/tree/main/clients/typescript). It supports connection negotiation, typed messages, entity snapshots, structured errors and reconnection. The dependency-free example client uses Canvas 2D.

The gameplay protocol uses a versioned 16-byte big-endian header with magic 0x43504700. Handshake negotiation assigns a session ID; player input contains movement direction rather than trusted coordinates. The example sends input at 20 Hz. See [comfort-protocol](https://github.com/YanIanZ/Comfort/tree/main/crates/comfort-protocol) for the authoritative wire specification.

## Security and limitations

- Development binds loopback using HTTP/WS; remote deployments require correctly configured TLS/WSS.
- Handshake deadline: 10 seconds. Chat is limited to 200 bytes and validated as UTF-8.
- Movement values must be finite and are clamped server-side.
- Configure exact browser origins, rate limits, bounded queues and isolated administration.
  Origin-less native clients still require separate application authentication. The example
  uses same-origin external JavaScript and CSS to satisfy gateway CSP. Browser/device
  qualification must be completed before stable.
- Reconnection does not establish durable identity or session recovery by itself.
- Codec interoperability tests do not establish full native/browser gameplay interoperability.
- Browser/device qualification, mixed transport load tests and production capacity remain pending. WebTransport is future work.

See [example source and guide](https://github.com/YanIanZ/Comfort/tree/main/examples/web-sandbox), [gateway](gateway.md), [transport](transport.md) and [benchmarks](benchmarks.md).
