#![forbid(unsafe_code)]
//! # `comfort-net`
//!
//! Bounded networking primitives for Comfort Framework:
//! - Reusable memory-capped [`BufferPool`]
//! - Zero-preallocation [`FrameCodec`] with MTU-aware packet batching
//! - [`ConnectionTable`] enforcing global & per-IP quotas, bounded queues, and quantum fair scheduling
//! - Async TCP & UDP listeners ([`spawn_tcp_listener`], [`spawn_udp_listener`]) with [`ShutdownController`]

pub mod codec;
pub mod session;
pub mod transport;

pub use codec::{
    BufferPool, FrameCodec, WireFrame, CHANNEL_BATCH_FLAG, FRAME_HEADER_LEN, FRAME_MAGIC,
    FRAME_VERSION,
};
pub use session::{
    ConnectionState, ConnectionTable, SessionEntry, SessionEnvelope, TransportMetrics,
};
pub use transport::{
    spawn_tcp_listener, spawn_udp_listener, FramedTcpClient, ShutdownController, TransportHub,
};

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bytes::{Bytes, BytesMut};
    use comfort_core::TransportConfig;

    use super::*;

    #[test]
    fn codec_rejects_oversized_header_before_body_and_batches_cleanly() {
        let codec = FrameCodec::new(256);
        let mut bad = BytesMut::new();
        bad.extend_from_slice(&FRAME_MAGIC.to_be_bytes());
        bad.extend_from_slice(&[FRAME_VERSION, 0]);
        bad.extend_from_slice(&999_999u32.to_be_bytes());
        // Only 8 header bytes supplied, yet immediately rejected without waiting for 1MB body!
        assert!(codec.decode_stream(&mut bad).is_err());

        let frames = vec![
            WireFrame::new(1, Bytes::from_static(b"ping")).expect("f1"),
            WireFrame::new(2, Bytes::from_static(b"move:10,20")).expect("f2"),
            WireFrame::new(3, Bytes::from_static(b"chat:hi")).expect("f3"),
        ];
        let mut wire = BytesMut::new();
        let packed = codec.encode_batch(&frames, 1200, &mut wire).expect("batch");
        assert_eq!(packed, 3);
        let decoded = codec.decode_datagram(wire.freeze()).expect("decode");
        assert_eq!(decoded.as_slice(), frames.as_slice());
    }

    #[test]
    fn batching_respects_the_packet_budget_and_falls_back_to_a_single_frame() {
        let codec = FrameCodec::new(65_536);
        let frames = [
            WireFrame::new(4, Bytes::from(vec![4; 16])).expect("first"),
            WireFrame::new(5, Bytes::from_static(b"small")).expect("second"),
        ];
        let mut wire = BytesMut::new();
        assert!(codec.encode_batch(&frames, 23, &mut wire).is_err());
        assert!(wire.is_empty());
        assert_eq!(
            codec
                .encode_batch(&frames, 24, &mut wire)
                .expect("single fallback"),
            1
        );
        assert_eq!(
            &codec.decode_datagram(wire.freeze()).expect("decode")[..],
            &frames[..1]
        );
    }

    #[test]
    fn buffer_pool_drops_oversized_buffers_to_prevent_rss_bloat() {
        let pool = BufferPool::new(4, 128, 512);
        let mut normal = pool.acquire();
        normal.resize(100, 0);
        pool.recycle(normal);
        assert_eq!(pool.available(), 1);

        let oversized = BytesMut::with_capacity(4096);
        pool.recycle(oversized);
        assert_eq!(pool.available(), 1);
    }

    #[test]
    fn connection_table_enforces_fair_quantum_under_noisy_neighbor() {
        let mut table = ConnectionTable::new(16, 4, 64, 2, 10_000);
        let noisy_id = table
            .admit("10.0.0.1:4000".parse().expect("addr"), 100)
            .expect("admit noisy");
        let quiet_id = table
            .admit("10.0.0.2:4000".parse().expect("addr"), 100)
            .expect("admit quiet");

        for _ in 0..20 {
            table
                .push_inbound(
                    noisy_id,
                    WireFrame::new(0, Bytes::from_static(b"flood")).expect("frame"),
                    100,
                )
                .expect("push noisy");
        }
        table
            .push_inbound(
                quiet_id,
                WireFrame::new(0, Bytes::from_static(b"legit")).expect("frame"),
                100,
            )
            .expect("push quiet");

        // Poll 3 frames with quantum=2: noisy gets 2, quiet immediately gets 3rd (no starvation!).
        let batch = table.poll_fair_inbound(3);
        assert_eq!(batch.len(), 3);
        assert_eq!(batch[0].session_id, noisy_id);
        assert_eq!(batch[1].session_id, noisy_id);
        assert_eq!(batch[2].session_id, quiet_id);
    }

    #[tokio::test]
    async fn tcp_listener_closes_idle_connections_without_an_engine() {
        use tokio::io::AsyncReadExt;

        let config = TransportConfig {
            idle_timeout_ms: 50,
            ..TransportConfig::default()
        };
        let hub = TransportHub::from_config(&config, 2);
        let shutdown = ShutdownController::new();
        let bound = spawn_tcp_listener(
            "127.0.0.1:0".parse().expect("address"),
            hub.clone(),
            shutdown.clone(),
        )
        .await
        .expect("listener");
        let mut stream = tokio::net::TcpStream::connect(bound)
            .await
            .expect("connection");
        let mut buffer = [0; 1];
        let bytes = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buffer))
            .await
            .expect("idle deadline")
            .expect("clean close");
        assert_eq!(bytes, 0);
        assert_eq!(hub.metrics().active_sessions, 0);
        shutdown.trigger();
    }

    #[tokio::test]
    async fn tcp_transport_roundtrip_and_graceful_shutdown() {
        let cfg = TransportConfig {
            tcp_bind: "127.0.0.1:0".parse().expect("addr"),
            ..Default::default()
        };
        let hub = TransportHub::from_config(&cfg, 8);
        let shutdown = ShutdownController::new();
        let bound = spawn_tcp_listener(cfg.tcp_bind, hub.clone(), shutdown.clone())
            .await
            .expect("bind tcp");

        let mut client = FramedTcpClient::connect(bound, cfg.max_frame_bytes)
            .await
            .expect("connect");
        client
            .send(&WireFrame::new(5, Bytes::from_static(b"hello-engine")).expect("frame"))
            .await
            .expect("send");

        tokio::time::sleep(Duration::from_millis(15)).await;
        let inbound = hub.poll_fair_inbound(8);
        assert_eq!(inbound.len(), 1);
        assert_eq!(&inbound[0].frame.payload[..], b"hello-engine");

        hub.send_to(
            inbound[0].session_id,
            WireFrame::new(5, Bytes::from_static(b"ack-client")).expect("frame"),
        )
        .expect("queue reply");

        let reply = client
            .recv_timeout(Duration::from_secs(1))
            .await
            .expect("recv reply");
        assert_eq!(&reply.payload[..], b"ack-client");

        // Three frames cross the batching budget. The final frame fits TCP but
        // exceeds the batched subframe length field and must be sent by itself.
        let expected = [(1, 7500), (2, 7500), (3, 7500), (4, 65_536)];
        for (byte, length) in expected {
            hub.send_to(
                inbound[0].session_id,
                WireFrame::new(5, Bytes::from(vec![byte; length])).expect("frame"),
            )
            .expect("queued");
        }
        for (byte, length) in expected {
            let frame = client
                .recv_timeout(Duration::from_secs(1))
                .await
                .expect("complete batch");
            assert_eq!(frame.payload.as_ref(), vec![byte; length].as_slice());
        }

        shutdown.trigger();
    }
}
