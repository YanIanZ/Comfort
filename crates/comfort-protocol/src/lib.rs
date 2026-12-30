#![forbid(unsafe_code)]
//! # `comfort-protocol`
//!
//! Transport-independent, versioned binary gameplay protocol for Comfort Framework (A4 Comfort Bridge).
//!
//! Two halves:
//! - [`TransportCapabilities`]: explicit description of what a transport provides
//!   (reliability, ordering, datagram, max payload, encryption, backpressure, lifecycle).
//! - [`GameplayProtocol`]: versioned binary framing for gameplay messages on top of
//!   any transport, with negotiation, session IDs, sequence numbers, and structured errors.
//!
//! The protocol is deliberately transport-agnostic: TCP, Comfort UDP, the standard ENet
//! subset, secure WebSocket, and future WebTransport adapters all carry the same bytes.

pub mod validation;

use comfort_core::{ComfortError, ComfortResult};

/// Protocol magic: "CPG" (Comfort Protocol Gameplay) + high byte reserved.
pub const PROTOCOL_MAGIC: u32 = 0x43_50_47_00;
/// Current protocol version.
pub const PROTOCOL_VERSION: u8 = 1;
/// Header length: magic (4) + version (1) + flags (1) + session (4) + sequence (4) + payload_len (2).
pub const PROTOCOL_HEADER_LEN: usize = 16;
/// Maximum payload bytes per gameplay message.
pub const MAX_MESSAGE_BYTES: usize = 65_507;

/// Protocol message identifiers (A4). Downstream games extend via `Custom`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum MessageId {
    /// Protocol handshake / negotiation.
    Handshake = 0x0001,
    /// Handshake acceptance with negotiated parameters.
    HandshakeAck = 0x0002,
    /// Structured protocol error.
    Error = 0x0003,
    /// Player input (movement, actions).
    PlayerInput = 0x0010,
    /// Authoritative entity state snapshot.
    EntityState = 0x0011,
    /// Player joined the world.
    PlayerJoined = 0x0012,
    /// Player left the world.
    PlayerLeft = 0x0013,
    /// Chat message.
    Chat = 0x0014,
    /// Ping (latency measurement).
    Ping = 0x0020,
    /// Pong (latency response).
    Pong = 0x0021,
    /// Downstream custom message.
    Custom = 0xFFFF,
}

impl MessageId {
    /// Parses a message ID from its wire value.
    pub fn from_u16(value: u16) -> Option<Self> {
        Some(match value {
            0x0001 => Self::Handshake,
            0x0002 => Self::HandshakeAck,
            0x0003 => Self::Error,
            0x0010 => Self::PlayerInput,
            0x0011 => Self::EntityState,
            0x0012 => Self::PlayerJoined,
            0x0013 => Self::PlayerLeft,
            0x0014 => Self::Chat,
            0x0020 => Self::Ping,
            0x0021 => Self::Pong,
            0xFFFF => Self::Custom,
            _ => return None,
        })
    }
}

/// Structured protocol errors (carried in `MessageId::Error` payloads).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum ProtocolError {
    /// Unsupported protocol version.
    VersionMismatch = 0x0001,
    /// Invalid magic or malformed header.
    Malformed = 0x0002,
    /// Session ID unknown or expired.
    UnknownSession = 0x0003,
    /// Payload exceeds `MAX_MESSAGE_BYTES`.
    MessageTooLarge = 0x0004,
    /// Sequence gap beyond the reorder window.
    SequenceGap = 0x0005,
    /// Duplicate or replayed sequence number.
    ReplayedSequence = 0x0006,
    /// Handshake required before gameplay messages.
    HandshakeRequired = 0x0007,
    /// Rate limit exceeded.
    RateLimited = 0x0008,
}

impl ProtocolError {
    /// Parses a protocol error from its wire value.
    pub fn from_u16(value: u16) -> Option<Self> {
        Some(match value {
            0x0001 => Self::VersionMismatch,
            0x0002 => Self::Malformed,
            0x0003 => Self::UnknownSession,
            0x0004 => Self::MessageTooLarge,
            0x0005 => Self::SequenceGap,
            0x0006 => Self::ReplayedSequence,
            0x0007 => Self::HandshakeRequired,
            0x0008 => Self::RateLimited,
            _ => return None,
        })
    }
}

/// Explicit description of what a transport provides (A4).
///
/// Native and browser clients may use different transports; the protocol adapts
/// sequencing and acknowledgment to these capabilities instead of assuming them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransportCapabilities {
    /// Delivery is reliable (retransmission handled by the transport).
    pub reliable: bool,
    /// Messages arrive in send order.
    pub ordered: bool,
    /// Transport supports datagrams (UDP-like) vs only streams (TCP-like).
    pub datagram: bool,
    /// Maximum payload bytes per message the transport can carry.
    pub max_payload_bytes: usize,
    /// Transport encrypts payloads in transit (TLS / DTLS).
    pub encrypted: bool,
    /// Transport exposes backpressure (bounded sends that can return busy).
    pub backpressure: bool,
    /// Transport supports connection lifecycle events (connect/disconnect).
    pub connection_lifecycle: bool,
}

impl TransportCapabilities {
    /// Capabilities of the Comfort TCP transport (stream, reliable, ordered, unencrypted).
    pub const fn tcp() -> Self {
        Self {
            reliable: true,
            ordered: true,
            datagram: false,
            max_payload_bytes: MAX_MESSAGE_BYTES,
            encrypted: false,
            backpressure: false,
            connection_lifecycle: true,
        }
    }

    /// Capabilities of the Comfort UDP transport (datagram, unreliable, unordered, session cookies).
    pub const fn udp() -> Self {
        Self {
            reliable: false,
            ordered: false,
            datagram: true,
            max_payload_bytes: MAX_MESSAGE_BYTES,
            encrypted: false,
            backpressure: false,
            connection_lifecycle: false,
        }
    }

    /// Capabilities of the standard ENet subset (reliable channels + unreliable sequenced).
    pub const fn enet() -> Self {
        Self {
            reliable: true,
            ordered: true,
            datagram: true,
            max_payload_bytes: MAX_MESSAGE_BYTES,
            encrypted: false,
            backpressure: true,
            connection_lifecycle: true,
        }
    }

    /// Capabilities of secure WebSocket over TLS 1.3 (stream, reliable, ordered, encrypted).
    pub const fn secure_websocket() -> Self {
        Self {
            reliable: true,
            ordered: true,
            datagram: false,
            max_payload_bytes: MAX_MESSAGE_BYTES,
            encrypted: true,
            backpressure: false,
            connection_lifecycle: true,
        }
    }

    /// Returns true when this transport needs application-level sequencing
    /// (unreliable or unordered transports).
    pub const fn needs_sequence(&self) -> bool {
        !self.reliable || !self.ordered
    }
}

/// One decoded gameplay message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameplayMessage {
    /// Sender session identifier.
    pub session_id: u32,
    /// Sequence number (valid when the transport lacks reliability/ordering).
    pub sequence: u32,
    /// Message identifier.
    pub message_id: MessageId,
    /// Payload bytes (message-specific encoding).
    pub payload: bytes::Bytes,
}

/// Versioned binary gameplay protocol codec (A4).
#[derive(Clone, Copy, Debug)]
pub struct GameplayProtocol {
    /// Highest protocol version this endpoint accepts.
    pub max_version: u8,
}

impl Default for GameplayProtocol {
    fn default() -> Self {
        Self {
            max_version: PROTOCOL_VERSION,
        }
    }
}

fn gameplay_flags(id: MessageId) -> u8 {
    match id {
        MessageId::Handshake | MessageId::HandshakeAck => 0x80,
        _ => 0,
    }
}

impl GameplayProtocol {
    /// Creates a protocol endpoint accepting versions up to `max_version`.
    pub const fn new(max_version: u8) -> Self {
        Self { max_version }
    }

    /// Encodes a gameplay message into `dst`.
    ///
    /// Wire layout: magic(4) version(1) flags(1) session(4) sequence(4) len(2) payload.
    /// Flags bit 7 marks handshake messages (allowed before a session exists).
    /// The payload carries the message ID in its first two bytes.
    pub fn encode(&self, msg: &GameplayMessage, dst: &mut bytes::BytesMut) -> ComfortResult<()> {
        if msg.payload.len() > MAX_MESSAGE_BYTES {
            return Err(ComfortError::limit_exceeded(
                "gameplay message exceeds MAX_MESSAGE_BYTES",
            ));
        }
        if !msg
            .payload
            .starts_with(&(msg.message_id as u16).to_be_bytes())
        {
            return Err(ComfortError::validation("message ID prefix mismatch"));
        }
        let len = u16::try_from(msg.payload.len())
            .map_err(|_| ComfortError::limit_exceeded("gameplay message exceeds u16"))?;
        let flags = gameplay_flags(msg.message_id);
        dst.reserve(PROTOCOL_HEADER_LEN + msg.payload.len());
        dst.extend_from_slice(&PROTOCOL_MAGIC.to_be_bytes());
        dst.extend_from_slice(&[PROTOCOL_VERSION, flags]);
        dst.extend_from_slice(&msg.session_id.to_be_bytes());
        dst.extend_from_slice(&msg.sequence.to_be_bytes());
        dst.extend_from_slice(&len.to_be_bytes());
        dst.extend_from_slice(&msg.payload);
        Ok(())
    }

    /// Decodes one gameplay message from `src` (must contain exactly one message).
    pub fn decode(&self, src: &[u8]) -> ComfortResult<GameplayMessage> {
        if src.len() < PROTOCOL_HEADER_LEN {
            return Err(ComfortError::validation(
                "gameplay message shorter than header",
            ));
        }
        let magic = u32::from_be_bytes([src[0], src[1], src[2], src[3]]);
        if magic != PROTOCOL_MAGIC {
            return Err(ComfortError::validation("invalid gameplay protocol magic"));
        }
        let version = src[4];
        if version == 0 || version > self.max_version {
            return Err(ComfortError::validation(
                "unsupported gameplay protocol version",
            ));
        }
        let flags = src[5];
        let session_id = u32::from_be_bytes([src[6], src[7], src[8], src[9]]);
        let sequence = u32::from_be_bytes([src[10], src[11], src[12], src[13]]);
        let payload_len = u16::from_be_bytes([src[14], src[15]]) as usize;
        if src.len() != PROTOCOL_HEADER_LEN + payload_len {
            return Err(ComfortError::validation(
                "gameplay message length mismatch against declared payload length",
            ));
        }
        if payload_len > MAX_MESSAGE_BYTES {
            return Err(ComfortError::limit_exceeded(
                "gameplay message exceeds MAX_MESSAGE_BYTES",
            ));
        }
        let payload = &src[PROTOCOL_HEADER_LEN..];
        if payload_len < 2 {
            return Err(ComfortError::validation(
                "gameplay message missing message id",
            ));
        }
        let raw_id = u16::from_be_bytes([payload[0], payload[1]]);
        let message_id = MessageId::from_u16(raw_id)
            .ok_or_else(|| ComfortError::validation("unknown gameplay message id"))?;
        if flags != gameplay_flags(message_id) {
            return Err(ComfortError::validation(
                "invalid gameplay flags for message id",
            ));
        }
        Ok(GameplayMessage {
            session_id,
            sequence,
            message_id,
            payload: bytes::Bytes::copy_from_slice(&payload[2..]),
        })
    }

    /// Encodes a handshake message advertising this endpoint's max version and capabilities.
    pub fn encode_handshake(
        &self,
        session_id: u32,
        caps: &TransportCapabilities,
        dst: &mut bytes::BytesMut,
    ) -> ComfortResult<()> {
        // Payload: message_id(2) version(1) caps(reliable,ordered,datagram,encrypted,backpressure,lifecycle packed in 1 byte) max_payload(4)
        if self.max_version == 0 || !(2..=MAX_MESSAGE_BYTES).contains(&caps.max_payload_bytes) {
            return Err(ComfortError::validation("invalid handshake capabilities"));
        }
        let mut payload = bytes::BytesMut::with_capacity(8);
        payload.extend_from_slice(&(MessageId::Handshake as u16).to_be_bytes());
        payload.extend_from_slice(&[self.max_version]);
        let cap_byte = (caps.reliable as u8)
            | ((caps.ordered as u8) << 1)
            | ((caps.datagram as u8) << 2)
            | ((caps.encrypted as u8) << 3)
            | ((caps.backpressure as u8) << 4)
            | ((caps.connection_lifecycle as u8) << 5);
        payload.extend_from_slice(&[cap_byte]);
        payload.extend_from_slice(&(caps.max_payload_bytes as u32).to_be_bytes());
        let msg = GameplayMessage {
            session_id,
            sequence: 0,
            message_id: MessageId::Handshake,
            payload: payload.freeze(),
        };
        self.encode(&msg, dst)
    }

    /// Decodes a handshake payload into (version, capabilities).
    pub fn decode_handshake(payload: &[u8]) -> ComfortResult<(u8, TransportCapabilities)> {
        if payload.len() != 6 {
            return Err(ComfortError::validation(
                "handshake payload length mismatch",
            ));
        }
        let version = payload[0];
        let cap_byte = payload[1];
        let max_payload = u32::from_be_bytes([payload[2], payload[3], payload[4], payload[5]]);
        if version == 0
            || cap_byte & 0xc0 != 0
            || !(2..=MAX_MESSAGE_BYTES).contains(&(max_payload as usize))
        {
            return Err(ComfortError::validation("invalid handshake capabilities"));
        }
        let caps = TransportCapabilities {
            reliable: cap_byte & 0x01 != 0,
            ordered: cap_byte & 0x02 != 0,
            datagram: cap_byte & 0x04 != 0,
            encrypted: cap_byte & 0x08 != 0,
            backpressure: cap_byte & 0x10 != 0,
            connection_lifecycle: cap_byte & 0x20 != 0,
            max_payload_bytes: max_payload as usize,
        };
        Ok((version, caps))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_gameplay_message() {
        let protocol = GameplayProtocol::default();
        let msg = GameplayMessage {
            session_id: 42,
            sequence: 7,
            message_id: MessageId::PlayerInput,
            // Payload carries the message ID in its first two bytes (wire contract).
            payload: bytes::Bytes::from_static(&[0x00, 0x10, 1, 2, 3, 4]),
        };
        let mut dst = bytes::BytesMut::new();
        protocol.encode(&msg, &mut dst).expect("encode");
        let decoded = protocol.decode(&dst).expect("decode");
        assert_eq!(decoded.session_id, 42);
        assert_eq!(decoded.sequence, 7);
        assert_eq!(decoded.message_id, MessageId::PlayerInput);
        // decode strips the 2-byte message ID prefix.
        assert_eq!(decoded.payload, bytes::Bytes::from_static(&[1, 2, 3, 4]));
    }

    #[test]
    fn gameplay_flags_and_length_must_roundtrip() {
        let protocol = GameplayProtocol::default();
        // Original 26-byte libFuzzer input, seed 1301.
        let mut frame = vec![
            67, 80, 71, 0, 1, 177, 10, 0, 0, 148, 0, 212, 0, 0, 0, 10, 0, 2, 35, 0, 67, 80, 0, 71,
            0, 0,
        ];
        assert!(protocol.decode(&frame).is_err());
        for (id, expected) in [(1, 0x80), (2, 0x80), (0x20, 0)] {
            frame[17] = id;
            for flags in 0..=u8::MAX {
                frame[5] = flags;
                assert_eq!(protocol.decode(&frame).is_ok(), flags == expected);
            }
        }
        frame[5] = 0;
        for len in [MAX_MESSAGE_BYTES, MAX_MESSAGE_BYTES + 1] {
            frame.resize(PROTOCOL_HEADER_LEN + len, 0);
            frame[14..16].copy_from_slice(&(len as u16).to_be_bytes());
            assert_eq!(protocol.decode(&frame).is_ok(), len == MAX_MESSAGE_BYTES);
        }
    }

    #[test]
    fn rejects_wrong_magic() {
        let protocol = GameplayProtocol::default();
        let mut bad = bytes::BytesMut::new();
        bad.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
        bad.extend_from_slice(&[1, 0x80]);
        bad.extend_from_slice(&[0, 0, 0, 0]);
        bad.extend_from_slice(&[0, 0, 0, 0]);
        bad.extend_from_slice(&[0, 2]);
        bad.extend_from_slice(&[0, 1]);
        assert!(protocol.decode(&bad).is_err());
    }

    #[test]
    fn reject_invalid_handshake_before_writing() {
        for body in [
            [0, 0, 0, 0, 0, 8],
            [1, 64, 0, 0, 0, 8],
            [1, 0, 0, 0, 0, 0],
            [1, 0, 0, 1, 0, 0],
        ] {
            assert!(GameplayProtocol::decode_handshake(&body).is_err());
        }
        let mut caps = TransportCapabilities::tcp();
        caps.max_payload_bytes = usize::MAX;
        let mut dst = bytes::BytesMut::new();
        assert!(GameplayProtocol::default()
            .encode_handshake(0, &caps, &mut dst)
            .is_err());
        assert!(dst.is_empty());
    }

    #[test]
    fn handshake_roundtrip() {
        let protocol = GameplayProtocol::default();
        let mut dst = bytes::BytesMut::new();
        protocol
            .encode_handshake(1, &TransportCapabilities::udp(), &mut dst)
            .expect("hs");
        let decoded = protocol.decode(&dst).expect("decode hs");
        assert_eq!(decoded.message_id, MessageId::Handshake);
        let (version, caps) = GameplayProtocol::decode_handshake(&decoded.payload).expect("caps");
        assert_eq!(version, PROTOCOL_VERSION);
        assert_eq!(caps, TransportCapabilities::udp());
    }

    #[test]
    fn capability_predicates() {
        assert!(!TransportCapabilities::tcp().needs_sequence());
        assert!(TransportCapabilities::udp().needs_sequence());
        assert!(TransportCapabilities::secure_websocket().encrypted);
    }
}
