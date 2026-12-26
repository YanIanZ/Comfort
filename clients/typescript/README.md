# @yanianz/comfort-client (preview)

TypeScript client SDK for Comfort Framework gameplay servers over WebSocket.

## Install

```bash
npm install @yanianz/comfort-client@1.2.0-rc.1 --registry=https://npm.pkg.github.com
```

## Usage

```typescript
import { ComfortClient } from "@yanianz/comfort-client";

const client = new ComfortClient({
  url: "wss://your-host/ws",
  onError: (err) => console.error(err.code, err.message),
  onClose: () => console.log("disconnected"),
});

await client.ready; // resolves with the assigned session id after handshake

// Movement input (server-authoritative; server clamps and validates)
client.sendInput(0.5, 0);

// Chat
client.sendChat("hello comfort");

// Entity snapshots
for (const [id, e] of client.entities) {
  console.log(id, e.x, e.y);
}

// Latency probe
const sent = client.ping();

client.close();
```

## API

- `ComfortClient` - high-level WebSocket client with handshake negotiation,
  typed gameplay messages, entity snapshots, and structured errors.
- `encodeMessage` / `decodeMessage` - comfort-protocol binary framing.
- `encodePlayerInput` / `decodeEntityState` - typed payload codecs.
- `WEBSOCKET_CAPS` - transport capability preset for WebSocket.
- `ProtocolError` - structured errors with machine-readable `code`.

## Build & test

```bash
npm install
npm run build
npm test
```

## Scope

Preview SDK for Comfort 1.2. Not a stable production contract yet; expect
breaking changes through the 1.2 release candidates.

## License

A2NC 1.0 for covered portions. See the included LICENSE file; previously granted rights and third-party licenses are unaffected.
