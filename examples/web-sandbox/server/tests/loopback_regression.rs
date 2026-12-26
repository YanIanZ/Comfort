//! Exercise the same loopback gateway and gameplay handler as the web sandbox binary.

use std::net::SocketAddr;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use comfort::prelude::ShutdownController;
use comfort_example_web_sandbox::spawn_sandbox;
use comfort_protocol::{GameplayMessage, GameplayProtocol, MessageId, PROTOCOL_VERSION};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

// Same golden bytes as the TypeScript SDK's handshake test.
const HANDSHAKE: &[u8] = b"CPG\0\x01\x80\0\0\0\0\0\0\0\0\0\x08\0\x01\x01\x33\0\0\xea\x60";
const DOUBLE_ID: &[u8] = b"CPG\0\x01\x80\0\0\0\0\0\0\0\0\0\x0a\0\x01\0\x01\x01\x33\0\0\xea\x60";

async fn with_server<F: AsyncFnOnce(SocketAddr)>(run: F) {
    let shutdown = ShutdownController::new();
    let server = spawn_sandbox(0, shutdown.clone())
        .await
        .expect("bind loopback");
    let result = timeout(Duration::from_secs(5), run(server.public_addr)).await;
    shutdown.trigger();
    result.expect("sandbox exchange exceeded five seconds");
}

struct Client {
    socket: TcpStream,
    id: u32,
}

impl Client {
    async fn upgrade(addr: SocketAddr) -> Self {
        let mut socket = TcpStream::connect(addr).await.unwrap();
        // Public example nonce from the opening handshake in RFC 6455 section 1.3.
        const RFC6455_NONCE: &str = "dGhlIHNhbXBsZSBub25jZQ==";
        let request = format!(
            "GET /ws HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: {RFC6455_NONCE}\r\nSec-WebSocket-Version: 13\r\n\
             Origin: http://127.0.0.1:8080\r\n\r\n"
        );
        socket.write_all(request.as_bytes()).await.unwrap();
        // Consume only the HTTP header even if TCP segments split it.
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") {
            assert!(header.len() < 8192, "oversized upgrade response");
            header.push(socket.read_u8().await.unwrap());
        }
        assert!(header.starts_with(b"HTTP/1.1 101 "));
        let header = String::from_utf8(header).unwrap();
        assert!(header.lines().any(|line| {
            line.split_once(':').is_some_and(|(name, value)| {
                name.eq_ignore_ascii_case("sec-websocket-accept")
                    && value.trim() == "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
            })
        }));
        Self { socket, id: 0 }
    }

    // Fixtures fit the RFC 6455 short frame format. Mask all client frames.
    async fn send_wire(&mut self, wire: &[u8]) {
        assert!(wire.len() < 126);
        let mut data = vec![0x82, 0x80 | wire.len() as u8, 7, 7, 7, 7];
        data.extend(wire.iter().map(|byte| byte ^ 7));
        self.socket.write_all(&data).await.unwrap();
    }

    async fn send(&mut self, message_id: MessageId, sequence: u32, body: &[u8]) {
        let mut payload = BytesMut::from(&(message_id as u16).to_be_bytes()[..]);
        payload.extend_from_slice(body);
        let msg = GameplayMessage {
            session_id: self.id,
            sequence,
            message_id,
            payload: payload.freeze(),
        };
        let mut wire = BytesMut::new();
        GameplayProtocol::default().encode(&msg, &mut wire).unwrap();
        self.send_wire(&wire).await;
    }

    async fn expect(&mut self, kind: MessageId, sequence: u32) -> GameplayMessage {
        assert_eq!(self.socket.read_u8().await.unwrap(), 0x82);
        let len = self.socket.read_u8().await.unwrap();
        assert!(len < 126, "expected short unmasked server frame");
        let mut wire = vec![0; len.into()];
        self.socket.read_exact(&mut wire).await.unwrap();
        let msg = GameplayProtocol::default().decode(&wire).unwrap();
        assert_eq!(msg.message_id, kind);
        assert_eq!(msg.sequence, sequence);
        msg
    }

    async fn join(addr: SocketAddr) -> Self {
        let mut client = Self::upgrade(addr).await;
        client.send_wire(HANDSHAKE).await;
        let ack = client.expect(MessageId::HandshakeAck, 0).await;
        assert_ne!(ack.session_id, 0);
        assert_eq!(&ack.payload[..], &[PROTOCOL_VERSION, 0, 0, 0, 0, 0, 0, 0]);
        client.id = ack.session_id;
        assert_eq!(
            client.expect(MessageId::PlayerJoined, 0).await.session_id,
            client.id
        );
        client
    }

    async fn expect_disconnect(&mut self) {
        let mut byte = [0];
        match self.socket.read(&mut byte).await {
            Ok(0) => {}
            Ok(_) => assert_eq!(byte[0], 0x88, "server sent data instead of closing"),
            Err(err) => assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset),
        }
    }
}

#[tokio::test]
async fn loopback_websocket_handshake_ping_pong_and_movement() {
    with_server(async |addr| {
        let mut client = Client::join(addr).await;
        let stamp = 1234.5f64.to_be_bytes();
        client.send(MessageId::Ping, 7, &stamp).await;
        let pong = client.expect(MessageId::Pong, 7).await;
        assert_eq!(pong.session_id, client.id);
        assert_eq!(pong.payload.as_ref(), stamp);
        let movement = [0.25f32.to_be_bytes(), (-2.0f32).to_be_bytes()].concat();
        client.send(MessageId::PlayerInput, 8, &movement).await;
        let state = client.expect(MessageId::EntityState, 8).await;
        assert_eq!(state.session_id, client.id);
        let expected = [
            client.id.to_be_bytes(),
            16.25f32.to_be_bytes(),
            15.5f32.to_be_bytes(),
        ]
        .concat();
        assert_eq!(state.payload, Bytes::from(expected));
    })
    .await;
}

#[tokio::test]
async fn duplicate_handshake_id_is_rejected_before_join() {
    with_server(async |addr| {
        let mut bad = Client::upgrade(addr).await;
        bad.send_wire(DOUBLE_ID).await;
        bad.expect_disconnect().await;
        assert_eq!(
            Client::join(addr).await.id,
            1,
            "invalid handshake consumed an ID"
        );
    })
    .await;
}

#[tokio::test]
async fn idle_peer_does_not_block_another_players_input_or_cleanup() {
    with_server(async |addr| {
        let mut idle = Client::join(addr).await;
        let mut active = Client::join(addr).await;
        assert_ne!(idle.id, active.id);
        active.send(MessageId::PlayerInput, 12, &[0; 8]).await;
        let state = active.expect(MessageId::EntityState, 12).await;
        assert_eq!(state.session_id, active.id);
        assert_eq!(
            idle.expect(MessageId::PlayerJoined, 0).await.session_id,
            active.id
        );
        assert_eq!(idle.expect(MessageId::EntityState, 12).await, state);
        let departed = active.id;
        drop(active);
        assert_eq!(
            idle.expect(MessageId::PlayerLeft, 0).await.session_id,
            departed
        );
        idle.send(MessageId::Ping, 13, &[0; 8]).await;
        idle.expect(MessageId::Pong, 13).await;
    })
    .await;
}

#[tokio::test]
async fn invalid_movement_disconnects_only_the_sender() {
    with_server(async |addr| {
        let mut observer = Client::join(addr).await;
        for dx in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut bad = Client::join(addr).await;
            assert_eq!(
                observer.expect(MessageId::PlayerJoined, 0).await.session_id,
                bad.id
            );
            let input = [dx.to_be_bytes(), 0.0f32.to_be_bytes()].concat();
            bad.send(MessageId::PlayerInput, 1, &input).await;
            bad.expect_disconnect().await;
            // No EntityState may be published for this input.
            assert_eq!(
                observer.expect(MessageId::PlayerLeft, 0).await.session_id,
                bad.id
            );
        }
        observer.send(MessageId::Ping, 2, &[0; 8]).await;
        observer.expect(MessageId::Pong, 2).await;
    })
    .await;
}

#[tokio::test]
async fn stale_and_duplicate_actions_cannot_move_or_broadcast_chat() {
    with_server(async |addr| {
        let mut client = Client::join(addr).await;
        let step = [0.5f32.to_be_bytes(), 0.0f32.to_be_bytes()].concat();
        client.send(MessageId::PlayerInput, 7, &step).await;
        client.expect(MessageId::EntityState, 7).await;
        client.send(MessageId::PlayerInput, 7, &step).await;
        client.send(MessageId::Chat, 6, b"stale").await;
        client.send(MessageId::PlayerInput, 8, &step).await;
        let state = client.expect(MessageId::EntityState, 8).await;
        assert_eq!(&state.payload[4..8], &17.0f32.to_be_bytes());
        client.id += 1;
        client.send(MessageId::PlayerInput, 9, &step).await;
        client.expect_disconnect().await;
    })
    .await;
}
