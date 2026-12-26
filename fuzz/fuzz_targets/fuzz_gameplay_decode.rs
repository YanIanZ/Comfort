#![no_main]
use comfort_protocol::{GameplayMessage, GameplayProtocol, MessageId};
use libfuzzer_sys::fuzz_target;

/// Fuzzes gameplay protocol decoding: arbitrary bytes must never panic and
/// must either decode to a well-formed message or return an error.
fuzz_target!(|data: &[u8]| {
    let protocol = GameplayProtocol::default();
    if let Ok(msg) = protocol.decode(data) {
        // Decoded messages must be re-encodable without loss of framing.
        let mut dst = bytes::BytesMut::new();
        protocol
            .encode(
                &GameplayMessage {
                    session_id: msg.session_id,
                    sequence: msg.sequence,
                    message_id: msg.message_id,
                    payload: msg.payload.clone(),
                },
                &mut dst,
            )
            .expect("valid decoded messages must re-encode");
        assert_eq!(dst.as_ref(), data, "re-encode must be byte-identical");
        // Message ID discriminant must always be known.
        assert!(MessageId::from_u16(msg.message_id as u16).is_some());
    }
});
