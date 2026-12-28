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
    fn owned_datagram_rejects_invalid_batches_and_length_mismatches() {
        let codec = FrameCodec::new(512);
        let batch = |body: &[u8]| {
            let mut wire = BytesMut::new();
            codec
                .encode(
                    &WireFrame::new(0, Bytes::copy_from_slice(body)).unwrap(),
                    &mut wire,
                )
                .unwrap();
            wire[3] = CHANNEL_BATCH_FLAG;
            wire
        };
        for body in [&[][..], &[0, 0], &[0, 0, 1], &[CHANNEL_BATCH_FLAG, 0, 0]] {
            assert!(codec.decode_datagram(batch(body).freeze()).is_err());
        }
        let packet = batch(&[0; 3 * 64]);
        assert_eq!(
            codec
                .decode_datagram(packet.clone().freeze())
                .unwrap()
                .len(),
            64
        );
        assert_eq!(
            codec
                .decode_datagram(batch(&[0; 3 * 65]).freeze())
                .unwrap_err()
                .code(),
            "limit_exceeded"
        );
        let mut short = packet.clone();
        short.truncate(short.len() - 1);
        assert!(codec.decode_datagram(short.freeze()).is_err());
        let mut long = packet;
        long.extend_from_slice(&[0]);
        assert!(codec.decode_datagram(long.freeze()).is_err());
    }

    #[test]
    fn datagram_preserves_shared_input_and_releases_empty_buffers() {
        let codec = FrameCodec::new(32);
        for body in [b"".as_slice(), b"move"] {
            let frame = WireFrame::new(1, Bytes::copy_from_slice(body)).unwrap();
            let mut wire = BytesMut::with_capacity(256);
            codec.encode(&frame, &mut wire).unwrap();
            let packet = wire.freeze();
            let decoded = codec.decode_datagram(packet.clone()).unwrap();
            assert_eq!(decoded.as_slice(), &[frame]);
            assert_eq!(&packet[FRAME_HEADER_LEN..], body);
            if body.is_empty() {
                assert!(packet.is_unique());
            } else {
                assert_eq!(
                    decoded[0].payload.as_ptr(),
                    packet[FRAME_HEADER_LEN..].as_ptr()
                );
            }
        }
    }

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

    #[test]
    fn one_frame_ticks_rotate_across_continuously_ready_sessions() {
        // The tick budget is smaller than the per-session quantum. Every
        // peer remains ready, so fairness depends on preserving the cursor.
        let mut table = ConnectionTable::new(3, 3, 2, 4, 1000);
        let peers = [4000, 4001, 4002].map(|port| {
            table
                .admit(([127, 0, 0, 1], port).into(), 100)
                .expect("admit peer")
        });
        let frame = |sequence| WireFrame::new(0, Bytes::from(vec![sequence])).unwrap();
        for peer in peers {
            table.push_inbound(peer, frame(0), 100).unwrap();
            table.push_inbound(peer, frame(1), 100).unwrap();
        }

        let mut scratch = Vec::with_capacity(1);
        for sequence in 0..16 {
            for peer in peers {
                table.poll_fair_inbound_into(&mut scratch, 1);
                assert_eq!(scratch.len(), 1);
                assert_eq!(scratch[0].session_id, peer);
                assert_eq!(scratch[0].frame.payload.as_ref(), &[sequence]);
                table.push_inbound(peer, frame(sequence + 2), 100).unwrap();
            }
        }
    }

    #[test]
    fn shared_queue_budget_is_released_by_every_drain_and_disconnect_path() {
        use comfort_core::ErrorKind;

        let config = TransportConfig::default();
        let frame = || WireFrame::new(1, Bytes::from_static(b"payload")).expect("frame");
        let charge = std::mem::size_of::<WireFrame>() + frame().payload.len();
        let hub = TransportHub::with_queue_byte_limit(&config, 16, charge * 2);
        let (first, second) = hub.with_table(|table| {
            let first = table.admit("127.0.0.1:12001".parse().unwrap(), 10).unwrap();
            let second = table.admit("127.0.0.1:12002".parse().unwrap(), 10).unwrap();
            table.push_inbound(first, frame(), 10).unwrap();
            (first, second)
        });

        hub.send_to(second, frame()).unwrap();
        assert_eq!(hub.queued_frame_bytes(), charge * 2);
        assert_eq!(
            hub.send_to(first, frame()).unwrap_err().kind(),
            ErrorKind::Overloaded
        );
        hub.with_table(|table| {
            assert_eq!(
                table.push_inbound(second, frame(), 10).unwrap_err().kind(),
                ErrorKind::Overloaded
            );
            assert_eq!(table.poll_fair_inbound(1).len(), 1);
            table.push_inbound(second, frame(), 10).unwrap();
            assert_eq!(table.drain_outbound(second, 1), [frame()]);
        });
        assert_eq!(hub.queued_frame_bytes(), charge);
        hub.send_to(first, frame()).unwrap();
        hub.with_table(|table| {
            assert_eq!(table.drain_all_outbound(1).len(), 1);
            table.disconnect(second).unwrap();
        });
        assert_eq!(hub.queued_frame_bytes(), 0);
        let oversized = WireFrame::new(1, vec![0; config.max_frame_bytes + 1]).unwrap();
        assert_eq!(
            hub.send_to(first, oversized).unwrap_err().kind(),
            ErrorKind::LimitExceeded
        );
        assert_eq!(hub.queued_frame_bytes(), 0);
        assert_eq!(hub.metrics().inbound_backpressure_drops, 1);
        assert_eq!(hub.metrics().outbound_backpressure_drops, 1);
    }

    #[test]
    fn bounded_queue_detaches_a_frame_from_its_backing_buffer() {
        use std::sync::Arc;

        struct Backing(Arc<[u8]>);
        impl AsRef<[u8]> for Backing {
            fn as_ref(&self) -> &[u8] {
                &self.0
            }
        }

        let buffer: Arc<[u8]> = Arc::from([42; 8192]);
        let weak = Arc::downgrade(&buffer);
        let payload = Bytes::from_owner(Backing(buffer)).slice(0..1);
        let hub = TransportHub::with_queue_byte_limit(&TransportConfig::default(), 16, 128);
        hub.with_table(|table| {
            let session = table.admit("127.0.0.1:12001".parse().unwrap(), 10).unwrap();
            table
                .push_inbound(session, WireFrame::new(1, payload).unwrap(), 10)
                .unwrap();
            assert!(weak.upgrade().is_none());
            assert_eq!(table.poll_fair_inbound(1)[0].frame.payload.as_ref(), &[42]);
        });
    }

    #[test]
    fn idle_bound_tracks_refresh_reuse_and_earlier_admissions() {
        let mut table = ConnectionTable::new(3, 3, 1, 1, 500);
        assert!(table.reap_idle(4000).is_empty());
        let first = table.admit("127.0.0.1:1".parse().unwrap(), 1000).unwrap();
        let second = table.admit("127.0.0.1:2".parse().unwrap(), 1200).unwrap();
        table
            .push_inbound(first, WireFrame::new(1, Bytes::new()).unwrap(), 1400)
            .unwrap();
        assert!(table.reap_idle(1501).is_empty());
        assert!(table.reap_idle(1700).is_empty());
        assert_eq!(table.reap_idle(1701), [second]);
        let replacement = table.admit("127.0.0.1:2".parse().unwrap(), 1100).unwrap();
        assert_eq!(table.reap_idle(1702), [replacement]);
        assert_eq!(table.reap_idle(1901), [first]);
        assert_eq!(table.metrics().idle_reaped_total, 3);
        assert_eq!(table.queued_bytes(), 0);
    }

    #[test]
    fn session_burst_is_independent_of_drain_and_refills_with_time() {
        let mut table = ConnectionTable::new(2, 2, 256, 256, 500);
        let first = table.admit("127.0.0.1:1".parse().unwrap(), 10).unwrap();
        let other = table.admit("127.0.0.1:2".parse().unwrap(), 10).unwrap();
        let frame = WireFrame::new(1, Bytes::new()).unwrap();
        for _ in 0..240 {
            table.push_inbound(first, frame.clone(), 10).unwrap();
        }
        assert_eq!(table.poll_fair_inbound(256).len(), 240);
        assert!(table.push_inbound(first, frame.clone(), 10).is_err());
        table.push_inbound(other, frame.clone(), 10).unwrap();
        table.push_inbound(first, frame, 19).unwrap();
    }

    #[test]
    fn udp_responses_spend_verified_bytes_and_drops_do_not_extend_idle() {
        use crate::session::SessionRoute;
        let mut table = ConnectionTable::new(2, 2, 1, 1, 500);
        let route = SessionRoute::Udp("127.0.0.1:9101".parse().unwrap());
        let id = table
            .admit_on(route, "127.0.0.1:9001".parse().unwrap(), 0)
            .unwrap();
        let frame = WireFrame::new(1, Bytes::from_static(b"a")).unwrap();
        table.push_inbound(id, frame.clone(), 10).unwrap();
        table.credit_datagram(id, FRAME_HEADER_LEN + 1);
        table.push_outbound(id, frame.clone()).unwrap();
        table.drain_outbound(id, 1);
        assert!(table.push_outbound(id, frame.clone()).is_err());
        assert!(table.push_inbound(id, frame, 490).is_err());
        table.reap_listener_idle(route, 511);
        assert!(table.get(id).is_none());
    }

    #[test]
    fn udp_expiry_reclaims_only_its_sessions_and_releases_shared_quota() {
        use crate::session::SessionRoute;
        use comfort_core::ErrorKind;

        let config = TransportConfig {
            idle_timeout_ms: 500,
            ..TransportConfig::default()
        };
        let hub = TransportHub::from_config(&config, 2);
        hub.with_table(|table| {
            let udp = SessionRoute::Udp("127.0.0.1:9000".parse().unwrap());
            let tcp = SessionRoute::Tcp("127.0.0.1:9000".parse().unwrap());
            let peer = "127.0.0.1:12001".parse().unwrap();
            let udp_id = table.admit_on(udp, peer, 100).unwrap();
            let tcp_id = table.admit_on(tcp, peer, 100).unwrap();
            let mapped = "[::ffff:127.0.0.1]:12002".parse().unwrap();
            assert_eq!(
                table.admit_on(udp, mapped, 101).unwrap_err().kind(),
                ErrorKind::RateLimited
            );
            table
                .push_inbound(
                    udp_id,
                    WireFrame::new(1, Bytes::from_static(b"queued")).unwrap(),
                    100,
                )
                .unwrap();
            table.reap_listener_idle(udp, 601);
            assert!(table.get(udp_id).is_none());
            assert!(table.get(tcp_id).is_some());
            assert_eq!(table.queued_bytes(), 0);
            assert!(table.poll_fair_inbound(16).is_empty());
            assert_eq!(table.metrics().idle_reaped_total, 1);
            assert!(table.admit_on(udp, mapped, 602).is_ok());
        });
    }

    #[tokio::test]
    async fn ipv4_tcp_and_udp_keep_distinct_sessions_on_a_shared_hub() {
        exercise_shared_hub("127.0.0.1:0".parse().expect("IPv4 loopback")).await;
    }

    #[tokio::test]
    async fn ipv6_tcp_and_udp_keep_distinct_sessions_on_a_shared_hub() {
        use std::io::ErrorKind;

        let bind = "[::1]:0"
            .parse::<std::net::SocketAddr>()
            .expect("IPv6 loopback");
        match std::net::TcpListener::bind(bind) {
            Ok(listener) => drop(listener),
            Err(err)
                if matches!(
                    err.kind(),
                    ErrorKind::AddrNotAvailable | ErrorKind::Unsupported
                ) =>
            {
                eprintln!("IPv6 loopback unavailable: {err}");
                return;
            }
            Err(err) => panic!("failed to check IPv6 loopback: {err}"),
        }
        exercise_shared_hub(bind).await;
    }

    // TCP and UDP allocate ephemeral ports independently. Reserve both
    // before connecting so rejected candidates never create hub sessions.
    fn shared_source_sockets(
        bind: std::net::SocketAddr,
        mut bind_udp: impl FnMut(std::net::SocketAddr) -> std::io::Result<std::net::UdpSocket>,
    ) -> std::io::Result<(tokio::net::TcpSocket, tokio::net::UdpSocket)> {
        use tokio::net::{TcpSocket, UdpSocket};

        for attempt in 1..=16 {
            let tcp = if bind.is_ipv4() {
                TcpSocket::new_v4()?
            } else {
                TcpSocket::new_v6()?
            };
            tcp.bind(bind)?;
            match bind_udp(tcp.local_addr()?) {
                Ok(udp) => {
                    udp.set_nonblocking(true)?;
                    return Ok((tcp, UdpSocket::from_std(udp)?));
                }
                Err(err) => {
                    // Windows may report WSAEACCES for an excluded UDP port.
                    let conflict = err.kind() == std::io::ErrorKind::AddrInUse
                        || (cfg!(windows) && err.raw_os_error() == Some(10013));
                    if !conflict || attempt == 16 {
                        return Err(err);
                    }
                }
            }
        }
        unreachable!("last bind error is returned")
    }

    #[tokio::test]
    async fn shared_source_retries_only_port_conflicts_and_stops_at_the_limit() {
        use std::io::ErrorKind;

        let bind = "127.0.0.1:0".parse().unwrap();
        let mut attempts = 0;
        let err = shared_source_sockets(bind, |_| {
            attempts += 1;
            if cfg!(windows) && attempts == 1 {
                return Err(std::io::Error::from_raw_os_error(10013));
            }
            Err(ErrorKind::AddrInUse.into())
        })
        .unwrap_err();
        assert_eq!(attempts, 16);
        assert_eq!(err.kind(), ErrorKind::AddrInUse);

        let mut attempts = 0;
        let err = shared_source_sockets(bind, |_| {
            attempts += 1;
            Err(ErrorKind::InvalidInput.into())
        })
        .unwrap_err();
        assert_eq!(attempts, 1);
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
    }

    async fn exercise_shared_hub(bind: std::net::SocketAddr) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let config = TransportConfig::default();
        let frame_charge = std::mem::size_of::<WireFrame>() + 3;
        let hub = TransportHub::with_queue_byte_limit(&config, 16, frame_charge * 2);
        let tcp_shutdown = ShutdownController::new();
        let udp_shutdown = ShutdownController::new();
        let tcp_addr = spawn_tcp_listener(bind, hub.clone(), tcp_shutdown.clone())
            .await
            .expect("TCP listener");
        let (udp_addr, _) = spawn_udp_listener(bind, hub.clone(), udp_shutdown.clone())
            .await
            .expect("UDP listener");

        let (tcp, udp) = shared_source_sockets(bind, std::net::UdpSocket::bind)
            .expect("TCP and UDP clients with the same source address");
        let mut tcp = tcp.connect(tcp_addr).await.expect("TCP client");
        assert_eq!(tcp.local_addr().unwrap(), udp.local_addr().unwrap());
        let mut tcp_wire = BytesMut::new();
        let mut udp_wire = BytesMut::new();
        let codec = hub.codec();
        let tcp_frame = WireFrame::new(1, Bytes::from_static(b"tcp")).unwrap();
        let udp_frame = WireFrame::new(2, Bytes::from_static(b"udp")).unwrap();
        codec.encode(&tcp_frame, &mut tcp_wire).unwrap();
        codec.encode(&udp_frame, &mut udp_wire).unwrap();
        tcp.write_all(&tcp_wire).await.unwrap();
        udp.send_to(&udp_wire, udp_addr).await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while hub.queued_frame_bytes() < frame_charge * 2 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("both protocols enqueued");

        let inbound = hub.poll_fair_inbound(2);
        assert_eq!(inbound.len(), 2);
        assert_eq!(inbound[0].peer_addr, inbound[1].peer_addr);
        assert_ne!(inbound[0].session_id, inbound[1].session_id);
        for envelope in inbound {
            if envelope.frame.channel == udp_frame.channel {
                let oversized = WireFrame::new(2, vec![0; 1200 - FRAME_HEADER_LEN + 1]).unwrap();
                let error = hub.send_to(envelope.session_id, oversized).unwrap_err();
                assert_eq!(error.kind(), comfort_core::ErrorKind::LimitExceeded);
                assert!(error.message().contains("UDP packet size"));
            }
            hub.send_to(envelope.session_id, envelope.frame).unwrap();
        }

        let mut tcp_response = vec![0; tcp_wire.len()];
        let mut udp_response = [0; 64];
        let (udp_len, from) = tokio::time::timeout(Duration::from_secs(2), async {
            tcp.read_exact(&mut tcp_response).await.unwrap();
            udp.recv_from(&mut udp_response).await.unwrap()
        })
        .await
        .expect("responses on the correct listeners");
        assert_eq!(tcp_response.as_slice(), tcp_wire.as_ref());
        assert_eq!(&udp_response[..udp_len], udp_wire.as_ref());
        assert_eq!(from, udp_addr);
        assert_eq!(hub.queued_frame_bytes(), 0);

        udp_shutdown.trigger();
        tokio::time::timeout(Duration::from_secs(2), async {
            while hub.metrics().active_sessions != 1 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("UDP shutdown removes only its sessions");
        tcp_shutdown.trigger();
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
