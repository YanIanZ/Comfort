/**
 * Comfort Framework TypeScript Client SDK (B1 preview).
 *
 * Lightweight, dependency-free client for the Comfort gameplay protocol.
 * Speaks the versioned binary framing over WebSocket. The client is never
 * authoritative; the Comfort server validates all gameplay state.
 */

export const PROTOCOL_MAGIC = 0x43504700;
export const PROTOCOL_VERSION = 1;
export const HEADER_LEN = 16;
const MAX_MESSAGE_BYTES = 65_507;

/** Comfort gameplay protocol message identifiers. */
export const MessageId = {
  Handshake: 0x0001,
  HandshakeAck: 0x0002,
  Error: 0x0003,
  PlayerInput: 0x0010,
  EntityState: 0x0011,
  PlayerJoined: 0x0012,
  PlayerLeft: 0x0013,
  Chat: 0x0014,
  Ping: 0x0020,
  Pong: 0x0021,
  Custom: 0xffff,
} as const;
export type MessageId = (typeof MessageId)[keyof typeof MessageId];

/** Structured transport capabilities advertised during negotiation. */
export interface TransportCapabilities {
  reliable: boolean;
  ordered: boolean;
  datagram: boolean;
  encrypted: boolean;
  backpressure: boolean;
  connectionLifecycle: boolean;
  maxPayloadBytes: number;
}

/** WebSocket preset: reliable, ordered, lifecycle-aware. */
export const WEBSOCKET_CAPS: TransportCapabilities = {
  reliable: true,
  ordered: true,
  datagram: false,
  encrypted: false, // frame-level; WSS provides transport encryption
  backpressure: true,
  connectionLifecycle: true,
  maxPayloadBytes: 60000,
};

/** One decoded gameplay message. */
export interface GameplayMessage {
  sessionId: number;
  sequence: number;
  messageId: MessageId;
  payload: Uint8Array;
}

/** Structured protocol error carrying a machine-readable reason. */
export class ProtocolError extends Error {
  constructor(
    public readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "ProtocolError";
  }
}

function u32be(value: number, dst: Uint8Array, offset: number): void {
  dst[offset] = (value >>> 24) & 0xff;
  dst[offset + 1] = (value >>> 16) & 0xff;
  dst[offset + 2] = (value >>> 8) & 0xff;
  dst[offset + 3] = value & 0xff;
}

function u16be(value: number, dst: Uint8Array, offset: number): void {
  dst[offset] = (value >>> 8) & 0xff;
  dst[offset + 1] = value & 0xff;
}

/** Encodes one gameplay message into the comfort-protocol wire format. */
export function encodeMessage(msg: GameplayMessage): Uint8Array {
  return encodeOwnedMessage(msg);
}

function gameplayFlags(id: MessageId): number {
  return id === MessageId.Handshake || id === MessageId.HandshakeAck ? 0x80 : 0;
}

// Preserve the fresh ArrayBuffer type internally for WebSocket.send on TS 7.
function encodeOwnedMessage(msg: GameplayMessage) {
  if (msg.payload.byteLength > MAX_MESSAGE_BYTES - 2) {
    throw new ProtocolError("PAYLOAD_TOO_LARGE", "payload exceeds gameplay frame budget");
  }
  const out = new Uint8Array(HEADER_LEN + 2 + msg.payload.byteLength);
  const dv = new DataView(out.buffer);
  dv.setUint32(0, PROTOCOL_MAGIC);
  dv.setUint8(4, PROTOCOL_VERSION);
  dv.setUint8(5, gameplayFlags(msg.messageId));
  dv.setUint32(6, msg.sessionId);
  dv.setUint32(10, msg.sequence);
  dv.setUint16(14, 2 + msg.payload.byteLength);
  u16be(msg.messageId, out, HEADER_LEN);
  out.set(msg.payload, HEADER_LEN + 2);
  return out;
}

/** Decodes one gameplay message from exact wire bytes. */
export function decodeMessage(bytes: Uint8Array): GameplayMessage {
  if (bytes.byteLength < HEADER_LEN + 2) {
    throw new ProtocolError("SHORT_FRAME", "frame shorter than header");
  }
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (dv.getUint32(0) !== PROTOCOL_MAGIC) {
    throw new ProtocolError("BAD_MAGIC", "invalid protocol magic");
  }
  const version = dv.getUint8(4);
  if (version !== PROTOCOL_VERSION) {
    throw new ProtocolError("VERSION", `unsupported protocol version ${version}`);
  }
  const sessionId = dv.getUint32(6);
  const sequence = dv.getUint32(10);
  const len = dv.getUint16(14);
  if (len > MAX_MESSAGE_BYTES || bytes.byteLength !== HEADER_LEN + len) {
    throw new ProtocolError("LENGTH", "frame length mismatch");
  }
  const rawId = dv.getUint16(HEADER_LEN);
  const messageId = Object.values(MessageId).find((id) => id === rawId);
  if (messageId === undefined) {
    throw new ProtocolError("MESSAGE_ID", `unknown message id 0x${rawId.toString(16)}`);
  }
  if (dv.getUint8(5) !== gameplayFlags(messageId)) {
    throw new ProtocolError("FLAGS", "invalid gameplay flags for message id");
  }
  return {
    sessionId,
    sequence,
    messageId,
    payload: bytes.slice(HEADER_LEN + 2),
  };
}

/** Encodes the six-byte v1 handshake body. encodeMessage adds the message ID. */
export function encodeHandshakePayload(caps: TransportCapabilities): Uint8Array {
  const out = new Uint8Array(6);
  const dv = new DataView(out.buffer);
  dv.setUint8(0, PROTOCOL_VERSION);
  const capByte =
    (caps.reliable ? 1 : 0) |
    (caps.ordered ? 2 : 0) |
    (caps.datagram ? 4 : 0) |
    (caps.encrypted ? 8 : 0) |
    (caps.backpressure ? 16 : 0) |
    (caps.connectionLifecycle ? 32 : 0);
  dv.setUint8(1, capByte);
  dv.setUint32(2, caps.maxPayloadBytes);
  return out;
}

function decodeHandshakeAckPayload(payload: Uint8Array): number {
  if (payload.byteLength < 1) {
    throw new ProtocolError("HANDSHAKE", "HandshakeAck missing version");
  }
  return payload[0]!;
}

/** Decodes an EntityState payload: { id: u32, x: f32, y: f32 }. */
export function decodeEntityState(payload: Uint8Array): { id: number; x: number; y: number } {
  if (payload.byteLength < 12) {
    throw new ProtocolError("ENTITY_STATE", "EntityState payload too short");
  }
  const dv = new DataView(payload.buffer, payload.byteOffset, 12);
  return { id: dv.getUint32(0), x: dv.getFloat32(4), y: dv.getFloat32(8) };
}

/** Encodes a PlayerInput payload: { dx: f32, dy: f32 }. */
export function encodePlayerInput(dx: number, dy: number): Uint8Array {
  const out = new Uint8Array(8);
  const dv = new DataView(out.buffer);
  dv.setFloat32(0, dx);
  dv.setFloat32(4, dy);
  return out;
}

/** Connection options for {@link ComfortClient}. */
export interface ComfortClientOptions {
  /** WebSocket URL, e.g. wss://host/ws */
  url: string;
  /** Handshake deadline in milliseconds (default 10000). */
  handshakeTimeoutMs?: number;
  /** Called on structured protocol errors. */
  onError?: (err: ProtocolError) => void;
  /** Called when the connection closes. */
  onClose?: () => void;
}

/** Typed live entity snapshot. */
export interface EntitySnapshot {
  id: number;
  x: number;
  y: number;
}

/** High-level Comfort gameplay client over WebSocket. */
export class ComfortClient {
  private ws: WebSocket | null = null;
  private sessionId = 0;
  private sequence = 0;
  private handshakeTimer: ReturnType<typeof setTimeout> | null = null;
  private readonly options: Required<Pick<ComfortClientOptions, "handshakeTimeoutMs">> &
    ComfortClientOptions;

  /** Resolves after successful handshake negotiation. */
  readonly ready: Promise<number>;
  private resolveReady!: (sessionId: number) => void;
  private rejectReady!: (err: Error) => void;

  /** Latest known entity states (server-authoritative). */
  readonly entities = new Map<number, EntitySnapshot>();

  constructor(options: ComfortClientOptions) {
    this.options = { handshakeTimeoutMs: 10000, ...options };
    this.ready = new Promise((resolve, reject) => {
      this.resolveReady = resolve;
      this.rejectReady = reject;
    });
    this.connect();
  }

  private connect(): void {
    const ws = new WebSocket(this.options.url);
    ws.binaryType = "arraybuffer";
    this.ws = ws;
    ws.onopen = () => {
      this.rawSend(
        encodeOwnedMessage({
          sessionId: 0,
          sequence: 0,
          messageId: MessageId.Handshake,
          payload: encodeHandshakePayload(WEBSOCKET_CAPS),
        }),
      );
      this.handshakeTimer = setTimeout(() => {
        const err = new ProtocolError("HANDSHAKE_TIMEOUT", "handshake deadline exceeded");
        this.options.onError?.(err);
        this.rejectReady(err);
        ws.close();
      }, this.options.handshakeTimeoutMs);
    };
    ws.onmessage = (ev) => {
      const bytes = new Uint8Array(ev.data as ArrayBuffer);
      let msg: GameplayMessage;
      try {
        msg = decodeMessage(bytes);
      } catch (err) {
        this.options.onError?.(
          err instanceof ProtocolError ? err : new ProtocolError("DECODE", String(err)),
        );
        return;
      }
      this.handle(msg);
    };
    ws.onclose = () => {
      if (this.handshakeTimer !== null) clearTimeout(this.handshakeTimer);
      this.options.onClose?.();
    };
    ws.onerror = () => {
      this.options.onError?.(new ProtocolError("TRANSPORT", "websocket error"));
    };
  }

  private handle(msg: GameplayMessage): void {
    switch (msg.messageId) {
      case MessageId.HandshakeAck: {
        if (this.handshakeTimer !== null) clearTimeout(this.handshakeTimer);
        const version = decodeHandshakeAckPayload(msg.payload);
        if (version !== PROTOCOL_VERSION) {
          const err = new ProtocolError("VERSION", `server protocol ${version} unsupported`);
          this.options.onError?.(err);
          this.rejectReady(err);
          this.ws?.close();
          return;
        }
        this.sessionId = msg.sessionId;
        this.resolveReady(msg.sessionId);
        return;
      }
      case MessageId.EntityState: {
        const state = decodeEntityState(msg.payload);
        this.entities.set(state.id, state);
        return;
      }
      case MessageId.PlayerLeft: {
        this.entities.delete(msg.sessionId);
        return;
      }
      default:
        return;
    }
  }

  private rawSend(bytes: ReturnType<typeof encodeOwnedMessage>): void {
    this.ws?.send(bytes);
  }

  private nextSequence(): number {
    this.sequence = (this.sequence + 1) >>> 0;
    return this.sequence;
  }

  /** Sends a movement input; the server clamps and validates it. */
  sendInput(dx: number, dy: number): void {
    this.rawSend(
      encodeOwnedMessage({
        sessionId: this.sessionId,
        sequence: this.nextSequence(),
        messageId: MessageId.PlayerInput,
        payload: encodePlayerInput(dx, dy),
      }),
    );
  }

  /** Sends a chat message (bounded to 200 bytes server-side). */
  sendChat(text: string): void {
    const payload = new TextEncoder().encode(text);
    if (payload.byteLength > 200) {
      throw new ProtocolError("CHAT_TOO_LARGE", "chat exceeds 200 bytes");
    }
    this.rawSend(
      encodeOwnedMessage({
        sessionId: this.sessionId,
        sequence: this.nextSequence(),
        messageId: MessageId.Chat,
        payload,
      }),
    );
  }

  /** Sends a latency probe; resolves via the returned timestamp in Pong payloads. */
  ping(): number {
    const t = performance.now();
    const payload = new Uint8Array(8);
    new DataView(payload.buffer).setFloat64(0, t);
    this.rawSend(
      encodeOwnedMessage({
        sessionId: this.sessionId,
        sequence: this.nextSequence(),
        messageId: MessageId.Ping,
        payload,
      }),
    );
    return t;
  }

  /** Cleanly closes the connection. */
  close(): void {
    this.ws?.close();
    this.ws = null;
  }
}
