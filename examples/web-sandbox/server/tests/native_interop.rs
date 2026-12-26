//! In-memory v1 protocol fixtures. The live gateway tests are in loopback_regression.rs.

use bytes::Bytes;
use comfort_protocol::{GameplayMessage, GameplayProtocol, MessageId, PROTOCOL_VERSION};

fn encode_frame(msg: &GameplayMessage) -> Bytes {
    let protocol = GameplayProtocol::default();
    let mut payload = bytes::BytesMut::new();
    payload.extend_from_slice(&(msg.message_id as u16).to_be_bytes());
    payload.extend_from_slice(&msg.payload);
    let framed = GameplayMessage {
        session_id: msg.session_id,
        sequence: msg.sequence,
        message_id: msg.message_id,
        payload: payload.freeze(),
    };
    let mut dst = bytes::BytesMut::new();
    protocol.encode(&framed, &mut dst).expect("encode");
    dst.freeze()
}

#[test]
fn native_codec_matches_browser_message_shapes() {
    // This test exercises the protocol layer shared by native and browser clients.
    let protocol = GameplayProtocol::default();

    // Native handshake, same bytes a browser sends.
    let caps = comfort_protocol::TransportCapabilities {
        reliable: true,
        ordered: true,
        datagram: false,
        encrypted: false,
        backpressure: true,
        connection_lifecycle: true,
        max_payload_bytes: 60000,
    };
    let mut hs_wire = bytes::BytesMut::new();
    protocol
        .encode_handshake(0, &caps, &mut hs_wire)
        .expect("encode handshake");
    let wire = hs_wire.freeze();

    // Server-side decode must accept it.
    let decoded = protocol.decode(&wire).expect("decode handshake");
    assert_eq!(decoded.message_id, MessageId::Handshake);
    let (version, caps) = GameplayProtocol::decode_handshake(&decoded.payload).expect("caps");
    assert_eq!(version, PROTOCOL_VERSION);
    assert!(caps.reliable && caps.ordered && !caps.datagram);

    // Server HandshakeAck assigns a session id. The payload is the body only;
    // encode_frame prepends the message ID exactly once.
    let ack_payload: Bytes = Bytes::from_static(&[PROTOCOL_VERSION, 0, 0, 0, 0, 0, 0, 0]);
    let ack = GameplayMessage {
        session_id: 1,
        sequence: 0,
        message_id: MessageId::HandshakeAck,
        payload: ack_payload,
    };
    let ack_wire = encode_frame(&ack);
    let decoded_ack = protocol.decode(&ack_wire).expect("decode ack");
    assert_eq!(decoded_ack.session_id, 1);
    assert_eq!(decoded_ack.message_id, MessageId::HandshakeAck);

    // EntityState broadcast decodes identically for native and browser clients.
    let mut state = bytes::BytesMut::new();
    state.extend_from_slice(&1u32.to_be_bytes());
    state.extend_from_slice(&16.0f32.to_be_bytes());
    state.extend_from_slice(&16.0f32.to_be_bytes());
    let state_msg = GameplayMessage {
        session_id: 1,
        sequence: 1,
        message_id: MessageId::EntityState,
        payload: state.freeze(),
    };
    let state_wire = encode_frame(&state_msg);
    let decoded_state = protocol.decode(&state_wire).expect("decode state");
    assert_eq!(decoded_state.message_id, MessageId::EntityState);
    assert_eq!(decoded_state.payload.len(), 12);
    let id = u32::from_be_bytes([
        decoded_state.payload[0],
        decoded_state.payload[1],
        decoded_state.payload[2],
        decoded_state.payload[3],
    ]);
    assert_eq!(id, 1);

    // Ping/Pong: the server echoes the 8-byte timestamp in a fully framed
    // Pong whose payload starts with exactly one 0x0021 message ID.
    let timestamp = 1234.5f64.to_be_bytes();
    let pong = GameplayMessage {
        session_id: 1,
        sequence: 2,
        message_id: MessageId::Pong,
        payload: Bytes::from(timestamp.to_vec()),
    };
    let pong_wire = encode_frame(&pong);
    assert_eq!(&pong_wire[16..18], &[0x00, 0x21], "single Pong ID");
    let decoded_pong = protocol.decode(&pong_wire).expect("decode pong");
    assert_eq!(decoded_pong.message_id, MessageId::Pong);
    assert_eq!(&decoded_pong.payload[..], &timestamp[..], "timestamp echo");
}
