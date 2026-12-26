#![no_main]
use comfort_protocol::{GameplayMessage, GameplayProtocol, MessageId};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let protocol = GameplayProtocol::default();
    if let Ok(msg) = protocol.decode(data) {
        // Decoded messages must be re-encodable without loss of framing:
        // decode strips the 2-byte message ID, so re-encode prepends it.
        let mut wire = Vec::with_capacity(msg.payload.len() + 2);
        wire.extend_from_slice(&(msg.message_id as u16).to_be_bytes());
        wire.extend_from_slice(&msg.payload);
        let mut dst = bytes::BytesMut::new();
        protocol
            .encode(
                &GameplayMessage {
                    session_id: msg.session_id,
                    sequence: msg.sequence,
                    message_id: msg.message_id,
                    payload: wire.into(),
                },
                &mut dst,
            )
            .expect("valid decoded messages must re-encode");
        assert_eq!(dst.as_ref(), data, "re-encode must be byte-identical");
        // Message ID discriminant must always be known.
        assert!(MessageId::from_u16(msg.message_id as u16).is_some());
    }
});
