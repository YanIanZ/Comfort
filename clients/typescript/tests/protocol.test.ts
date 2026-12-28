import assert from "node:assert/strict";
import { test } from "node:test";
import {
  MessageId,
  ProtocolError,
  WEBSOCKET_CAPS,
  decodeEntityState,
  decodeMessage,
  encodeMessage,
  encodeHandshakePayload,
  encodePlayerInput,
  PROTOCOL_MAGIC,
  PROTOCOL_VERSION,
} from "../src/index.js";

const sessionId = 7;
const sequence = 3;

function sample(messageId: MessageId, payload: Uint8Array): Uint8Array {
  return encodeMessage({ sessionId, sequence, messageId, payload });
}

test("encode/decode round-trips a PlayerInput", () => {
  const wire = sample(MessageId.PlayerInput, encodePlayerInput(0.25, -0.5));
  const msg = decodeMessage(wire);
  assert.equal(msg.sessionId, sessionId);
  assert.equal(msg.sequence, sequence);
  assert.equal(msg.messageId, MessageId.PlayerInput);
  assert.equal(msg.payload.byteLength, 8);
  const dv = new DataView(msg.payload.buffer, msg.payload.byteOffset, 8);
  assert.ok(Math.abs(dv.getFloat32(0) - 0.25) < 1e-6);
  assert.ok(Math.abs(dv.getFloat32(4) + 0.5) < 1e-6);
});

test("decode rejects bad magic", () => {
  const wire = sample(MessageId.Ping, new Uint8Array(8));
  wire[1] = (wire[1] ?? 0) ^ 0xff;
  assert.throws(() => decodeMessage(wire), ProtocolError);
});

test("decode rejects truncated frames", () => {
  assert.throws(() => decodeMessage(new Uint8Array(10)), ProtocolError);
});

test("decode rejects unknown message ids", () => {
  const wire = sample(MessageId.Ping, new Uint8Array(8));
  wire[16] = 0x12;
  wire[17] = 0x34;
  assert.throws(() => decodeMessage(wire), ProtocolError);
});

test("handshake frames set the handshake flag bit", () => {
  const wire = sample(MessageId.Handshake, new Uint8Array(8));
  assert.equal((wire[5] ?? 0) & 0x80, 0x80);
  const plain = sample(MessageId.Ping, new Uint8Array(8));
  assert.equal((plain[5] ?? 0) & 0x80, 0x00);
});

test("decodeEntityState parses big-endian fields", () => {
  const payload = new Uint8Array(12);
  const dv = new DataView(payload.buffer);
  dv.setUint32(0, 42);
  dv.setFloat32(4, 3.5);
  dv.setFloat32(8, 9.25);
  const state = decodeEntityState(payload);
  assert.deepEqual(state, { id: 42, x: 3.5, y: 9.25 });
});

test("websocket capability preset is reliable and ordered", () => {
  assert.equal(WEBSOCKET_CAPS.reliable, true);
  assert.equal(WEBSOCKET_CAPS.ordered, true);
  assert.equal(WEBSOCKET_CAPS.datagram, false);
});


test("PROTOCOL_MAGIC matches the Rust wire format", () => {
  assert.equal(PROTOCOL_MAGIC, 0x43504700);
  assert.equal(PROTOCOL_VERSION, 1);
});

test("handshake wire bytes match the golden single-ID frame", () => {
  const payload = encodeHandshakePayload(WEBSOCKET_CAPS);
  assert.equal(payload.byteLength, 6);
  const wire = encodeMessage({
    sessionId: 0,
    sequence: 0,
    messageId: MessageId.Handshake,
    payload,
  });
  const hex = Array.from(wire)
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
  assert.equal(hex, "43504700018000000000000000000008000101330000ea60");
});

test("gameplay decoder rejects reserved and mismatched flags", () => {
  for (const id of [MessageId.Handshake, MessageId.HandshakeAck, MessageId.Ping]) {
    const wire = sample(id, new Uint8Array(0));
    const expected = id === MessageId.Ping ? 0 : 0x80;
    for (let flags = 0; flags <= 255; flags++) {
      wire[5] = flags;
      if (flags === expected) assert.equal(decodeMessage(wire).messageId, id);
      else assert.throws(() => decodeMessage(wire), ProtocolError);
    }
  }
});

test("gameplay size cap includes the two-byte message id", () => {
  const wire = sample(MessageId.Custom, new Uint8Array(65_505));
  assert.equal(decodeMessage(wire).payload.byteLength, 65_505);
  assert.throws(() => sample(MessageId.Custom, new Uint8Array(65_506)), ProtocolError);
  const oversized = new Uint8Array(wire.length + 1);
  oversized.set(wire);
  new DataView(oversized.buffer).setUint16(14, 65_508);
  assert.throws(() => decodeMessage(oversized), ProtocolError);
});
