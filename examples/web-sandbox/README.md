# Comfort Web Sandbox (B1 Comfort Web)

Playable browser multiplayer sandbox demonstrating Comfort Framework 1.2 web support.

## Run

```bash
cargo run -p comfort-example-web-sandbox
```

Open http://127.0.0.1:8080/ in two browser tabs on the same machine. The default
bind is loopback; remote devices need a separately configured TLS reverse proxy and
an explicit browser Origin allowlist.

Verify startup and then exercise the live WebSocket protocol on isolated loopback ports.

```bash
cargo run -p comfort-example-web-sandbox -- --smoke-test
cargo test --locked -p comfort-example-web-sandbox --test loopback_regression
```

## Architecture

- `server/` - Rust binary: Comfort HTTP/WS gateway serving the static client from
  `client/public` and driving an authoritative 32x32 tile world over WebSocket using
  the `comfort-protocol` binary framing.
- `client/` - dependency-free HTML, external CSS and JavaScript Canvas 2D client.

### Server authority

The browser client is never authoritative:
- Positions are computed server-side; client input is a movement direction only.
- Input deltas are validated as finite floats and clamped server-side.
- Chat is limited to 200 bytes after lossy UTF-8 conversion.
- A valid handshake must arrive within 10 seconds. A duplicate handshake ID closes the connection.
- Each socket receives world events independently. The server disconnects clients that fall behind the 256-event buffer or exceed the five-second application write deadline.
- Path traversal is rejected before filesystem access.

### Protocol

All gameplay messages use `comfort-protocol` (magic `0x43504700`, version 1,
16-byte header, big-endian). See `crates/comfort-protocol` for the wire format.

Message flow:

```
client -> server: Handshake (version + transport capabilities)
server -> client: HandshakeAck (session id assigned)
server -> all:    PlayerJoined
client -> server: PlayerInput { dx: f32, dy: f32 }  (20 Hz)
server -> all:    EntityState { id: u32, x: f32, y: f32 }
client -> server: Chat { text }
server -> all:    Chat { id, text }
client -> server: Ping { timestamp: f64 }
server -> client: Pong { timestamp }
disconnect -> all: PlayerLeft
```

## Controls

- WASD / arrow keys to move.
- Touch: drag anywhere to steer.
- Enter to focus chat, Escape to unfocus.
- Reconnect button forces a new session.

## Security notes

- Development mode binds loopback and runs plain HTTP/WS. For production, terminate
  TLS at the gateway (`GatewayConfig` + `TlsCertManager`) and serve `wss://`.
- Origin validation, rate limiting, and Shield protections are enforced by the
  Comfort HTTP adapter before handlers run. The example explicitly allows
  `http://127.0.0.1:8080` and `http://localhost:8080`; remote origins must be configured
  explicitly. Origin validation does not authenticate users.
- Administrative endpoints are isolated on a separate loopback admin plane.

## Not production capacity claims

Local example only. No DDoS-proof or production-capacity claims are made from this
example; see `docs/benchmarks/` for qualified LoadLab numbers.
