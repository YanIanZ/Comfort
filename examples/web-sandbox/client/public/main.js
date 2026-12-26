'use strict';
// Comfort Web Sandbox browser client.
// Speaks the versioned comfort-protocol binary framing over WebSocket.
// The client is NOT authoritative: server validates and clamps all movement.

const MAGIC = 0x43504700;
const PROTOCOL_VERSION = 1;
const MSG = { Handshake: 0x0001, HandshakeAck: 0x0002, Error: 0x0003, PlayerInput: 0x0010, EntityState: 0x0011, PlayerJoined: 0x0012, PlayerLeft: 0x0013, Chat: 0x0014, Ping: 0x0020, Pong: 0x0021, Custom: 0xFFFF };
const WORLD = 32; // world tiles (server-authoritative)

const cv = document.getElementById("cv");
const ctx = cv.getContext("2d");
const dot = document.getElementById("dot");
const statusEl = document.getElementById("status");
const latencyEl = document.getElementById("latency");
const playersEl = document.getElementById("players");
const chatEl = document.getElementById("chat");
const logEl = document.getElementById("log");

let ws = null;
let myId = 0;
let sequence = 0;
let connected = false;
let entities = new Map(); // id -> {x, y}
let input = { dx: 0, dy: 0 };
let keys = new Set();
let pingTimer = null;
let reconnectTimer = null;
let touchId = null;
let lastPingSent = 0;

function log(text) {
  const div = document.createElement("div");
  div.textContent = text;
  logEl.appendChild(div);
  while (logEl.childElementCount > 60) logEl.removeChild(logEl.firstChild);
  logEl.scrollTop = logEl.scrollHeight;
}

function setStatus(on, text) {
  connected = on;
  dot.classList.toggle("on", on);
  statusEl.textContent = text;
}

// ---- comfort-protocol framing (big-endian) ----
function encodeMessage(sessionId, sequence, messageId, payload) {
  const header = 16;
  const buf = new ArrayBuffer(header + 2 + payload.length);
  const dv = new DataView(buf);
  dv.setUint32(0, MAGIC);
  dv.setUint8(4, PROTOCOL_VERSION);
  dv.setUint8(5, (messageId === MSG.Handshake || messageId === MSG.HandshakeAck) ? 0x80 : 0x00);
  dv.setUint32(6, sessionId);
  dv.setUint32(10, sequence);
  dv.setUint16(14, 2 + payload.length);
  dv.setUint16(header, messageId);
  new Uint8Array(buf, header + 2).set(payload);
  return new Uint8Array(buf);
}

function decodeMessage(bytes) {
  if (bytes.byteLength < 18) return null;
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (dv.getUint32(0) !== MAGIC) return null;
  const version = dv.getUint8(4);
  if (version !== PROTOCOL_VERSION) return null;
  const flags = dv.getUint8(5);
  const sessionId = dv.getUint32(6);
  const sequence = dv.getUint32(10);
  const len = dv.getUint16(14);
  if (bytes.byteLength !== 16 + len) return null;
  const messageId = dv.getUint16(16);
  const payload = bytes.slice(18);
  return { flags, sessionId, sequence, messageId, payload };
}

function handshakePayload() {
  // version(1) caps(1) max_payload(4); the outer encoder adds the message ID
  const buf = new ArrayBuffer(6);
  const dv = new DataView(buf);
  dv.setUint8(0, PROTOCOL_VERSION);
  // reliable, ordered, backpressure, lifecycle (WebSocket over TCP); no datagram, no encryption at frame layer (WSS handles it)
  dv.setUint8(1, 0b00110011);
  dv.setUint32(2, 60000);
  return new Uint8Array(buf);
}

function sendInput(dx, dy) {
  if (!connected) return;
  const buf = new ArrayBuffer(8);
  const dv = new DataView(buf);
  dv.setFloat32(0, dx);
  dv.setFloat32(4, dy);
  ws.send(encodeMessage(myId, ++sequence, MSG.PlayerInput, new Uint8Array(buf)));
}

function sendChat(text) {
  if (!connected || !myId || !text) return;
  ws.send(encodeMessage(myId, ++sequence, MSG.Chat, new TextEncoder().encode(text)));
}

function sendPing() {
  if (!connected) return;
  const buf = new ArrayBuffer(8);
  const dv = new DataView(buf);
  dv.setFloat64(0, performance.now());
  lastPingSent = performance.now();
  ws.send(encodeMessage(myId, ++sequence, MSG.Ping, new Uint8Array(buf)));
}

// ---- connection lifecycle ----
function connect() {
  clearTimeout(reconnectTimer);
  const proto = location.protocol === "https:" ? "wss://" : "ws://";
  ws = new WebSocket(proto + location.host + "/ws");
  ws.binaryType = "arraybuffer";
  ws.onopen = () => {
    setStatus(true, "handshaking");
    ws.send(encodeMessage(0, 0, MSG.Handshake, handshakePayload()));
  };
  ws.onmessage = (ev) => {
    const msg = decodeMessage(new Uint8Array(ev.data));
    if (!msg) return;
    handleMessage(msg);
  };
  ws.onclose = () => {
    setStatus(false, "disconnected");
    entities.clear();
    clearInterval(pingTimer);
    myId = 0;
    scheduleReconnect();
  };
  ws.onerror = () => { try { ws.close(); } catch (e) {} };
}

function scheduleReconnect() {
  reconnectTimer = setTimeout(connect, 1500);
}

function handleMessage(msg) {
  switch (msg.messageId) {
    case MSG.HandshakeAck: {
      if (msg.payload.length < 1) return;
      myId = msg.sessionId;
      sequence = 0;
      setStatus(true, "connected as #" + myId);
      pingTimer = setInterval(sendPing, 2000);
      sendPing();
      break;
    }
    case MSG.EntityState: {
      if (msg.payload.length < 12) return;
      const dv = new DataView(msg.payload.buffer, msg.payload.byteOffset, 12);
      const id = dv.getUint32(0);
      const x = dv.getFloat32(4);
      const y = dv.getFloat32(8);
      entities.set(id, { x, y });
      break;
    }
    case MSG.PlayerJoined: {
      log(new TextDecoder().decode(msg.payload));
      break;
    }
    case MSG.PlayerLeft: {
      const id = msg.sessionId;
      entities.delete(id);
      log(new TextDecoder().decode(msg.payload));
      break;
    }
    case MSG.Chat: {
      if (msg.payload.length < 4) return;
      const id = new DataView(msg.payload.buffer, msg.payload.byteOffset, 4).getUint32(0);
      const text = new TextDecoder().decode(msg.payload.slice(4));
      log("#" + id + ": " + text);
      break;
    }
    case MSG.Pong: {
      if (msg.payload.length < 8) return;
      const sent = new DataView(msg.payload.buffer, msg.payload.byteOffset, 8).getFloat64(0);
      latencyEl.textContent = Math.round(performance.now() - sent) + " ms";
      break;
    }
  }
}

// ---- input ----
window.addEventListener("keydown", (ev) => {
  if (document.activeElement === chatEl) {
    if (ev.key === "Escape") chatEl.blur();
    return;
  }
  if (ev.key === "Enter") { chatEl.focus(); ev.preventDefault(); return; }
  keys.add(ev.key.toLowerCase());
  updateKeyInput();
});
window.addEventListener("keyup", (ev) => {
  keys.delete(ev.key.toLowerCase());
  updateKeyInput();
});
function updateKeyInput() {
  let dx = 0, dy = 0;
  if (keys.has("a") || keys.has("arrowleft")) dx -= 1;
  if (keys.has("d") || keys.has("arrowright")) dx += 1;
  if (keys.has("w") || keys.has("arrowup")) dy -= 1;
  if (keys.has("s") || keys.has("arrowdown")) dy += 1;
  const len = Math.hypot(dx, dy) || 1;
  input.dx = dx / len;
  input.dy = dy / len;
}

// touch: drag anywhere on canvas to steer
cv.addEventListener("touchstart", (ev) => {
  const t = ev.changedTouches[0];
  touchId = t.identifier;
  updateTouch(t);
}, { passive: true });
cv.addEventListener("touchmove", (ev) => {
  for (const t of ev.changedTouches) if (t.identifier === touchId) updateTouch(t);
}, { passive: true });
cv.addEventListener("touchend", () => { touchId = null; input.dx = 0; input.dy = 0; });
let touchCenter = null;
function updateTouch(t) {
  if (!touchCenter) touchCenter = { x: t.clientX, y: t.clientY };
  const dx = (t.clientX - touchCenter.x) / 60;
  const dy = (t.clientY - touchCenter.y) / 60;
  const len = Math.hypot(dx, dy);
  if (len > 1) { input.dx = dx / len; input.dy = dy / len; } else { input.dx = dx; input.dy = dy; }
}
cv.addEventListener("touchstart", (ev) => { touchCenter = null; }, { passive: true });

// send input at a fixed 20 Hz cadence
setInterval(() => {
  if (!connected || myId === 0) return;
  if (input.dx !== 0 || input.dy !== 0) sendInput(input.dx, input.dy);
}, 50);

// chat
document.getElementById("send").addEventListener("click", () => {
  const text = chatEl.value.trim();
  chatEl.value = "";
  chatEl.blur();
  sendChat(text);
});
chatEl.addEventListener("keydown", (ev) => {
  if (ev.key === "Enter") {
    const text = chatEl.value.trim();
    chatEl.value = "";
    chatEl.blur();
    sendChat(text);
  }
});
document.getElementById("reconnect").addEventListener("click", () => {
  if (ws) try { ws.close(); } catch (e) {}
  connect();
});

// ---- render: Canvas 2D tile world + entities ----
const TILE = 24;
function resize() {
  cv.width = cv.clientWidth * devicePixelRatio;
  cv.height = cv.clientHeight * devicePixelRatio;
}
window.addEventListener("resize", resize);
resize();

function draw() {
  requestAnimationFrame(draw);
  const w = cv.width, h = cv.height;
  ctx.fillStyle = "#0d1117";
  ctx.fillRect(0, 0, w, h);
  // tile grid
  ctx.strokeStyle = "#161b22";
  ctx.lineWidth = 1;
  const cols = Math.ceil(w / TILE) + 1;
  const rows = Math.ceil(h / TILE) + 1;
  for (let c = 0; c < cols; c++) {
    ctx.beginPath(); ctx.moveTo(c * TILE, 0); ctx.lineTo(c * TILE, h); ctx.stroke();
  }
  for (let r = 0; r < rows; r++) {
    ctx.beginPath(); ctx.moveTo(0, r * TILE); ctx.lineTo(w, r * TILE); ctx.stroke();
  }
  // world border (server world is WORLD x WORLD tiles)
  ctx.strokeStyle = "#30363d";
  ctx.lineWidth = 2;
  ctx.strokeRect(TILE, TILE, WORLD * TILE, WORLD * TILE);
  // entities
  let count = 0;
  for (const [id, e] of entities) {
    count++;
    const px = (e.x + 0.5) * TILE;
    const py = (e.y + 0.5) * TILE;
    ctx.beginPath();
    ctx.arc(px, py, TILE * 0.38, 0, Math.PI * 2);
    ctx.fillStyle = id === myId ? "#3fb950" : "#58a6ff";
    ctx.fill();
    ctx.fillStyle = "#0d1117";
    ctx.font = Math.floor(TILE * 0.42) + "px monospace";
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText(String(id % 100), px, py);
  }
  playersEl.textContent = count + " online";
}
draw();

connect();
