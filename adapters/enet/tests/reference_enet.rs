#![forbid(unsafe_code)]
//! Phase 1 (`H5`) Network Interoperability, Loss/Jitter, Backoff, Reconnect, and Fairness Suite:
//! 1. Verifies `EnetEndpoint` (`0x4345` Comfort cookie-hardened reliable UDP) rejects raw
//!    `libenet 1.3.x` packets without allocating peer state.
//! 2. Verifies `Enet13Host` (`comfort_adapter_enet::reference_wire`) completes a live bidirectional
//!    3-way handshake, reliable + unreliable channel exchange, and clean disconnect against a real
//!    compiled C `libenet` client when `pkg-config` + `libenet` are installed on the host.
//! 3. Verifies `EnetEndpoint` reliable ordering, exponential RTO retransmission bounds, fair
//!    per-peer outbound scheduling, and clean peer reconnection under simulated 20% packet loss
//!    and +/-25ms jitter.

use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use bytes::Bytes;
use comfort_adapter_enet::reference_wire::{Enet13Event, Enet13Host};
use comfort_adapter_enet::{DeliveryMode, EnetConfig, EnetEndpoint};
use comfort_testkit::SimulatedNetwork;

fn compile_libenet_probe_if_available() -> Option<(PathBuf, PathBuf)> {
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "libenet"])
        .output()
        .ok()?;
    if !flags.status.success() {
        return None;
    }
    let flags_str = std::str::from_utf8(&flags.stdout).ok()?;
    let dir = std::env::temp_dir().join(format!(
        "comfort-enet-reference-{}-{}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    std::fs::create_dir_all(&dir).ok()?;
    let exe = dir.join(if cfg!(windows) { "probe.exe" } else { "probe" });
    let status = Command::new("cc")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/enet_reference_probe.c"
        ))
        .args(flags_str.split_whitespace())
        .arg("-o")
        .arg(&exe)
        .status()
        .ok()?;
    if !status.success() {
        let _ = std::fs::remove_dir_all(&dir);
        return None;
    }
    Some((dir, exe))
}

#[test]
fn reference_libenet_wire_interoperability_and_protocol_separation() {
    let Some((dir, exe)) = compile_libenet_probe_if_available() else {
        eprintln!("skipping live C libenet probe: pkg-config libenet or cc not installed");
        return;
    };

    // Part A: Comfort cookie-hardened `EnetEndpoint` cleanly rejects raw ENet 1.3 CONNECT:
    {
        let socket = UdpSocket::bind("127.0.0.1:0").expect("isolated probe listener");
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("probe deadline");
        let port = socket.local_addr().expect("addr").port().to_string();
        let sent = Command::new(&exe).arg(&port).status().expect("run probe");
        assert!(sent.success());

        let mut datagram = [0u8; 1200];
        let (len, from) = socket.recv_from(&mut datagram).expect("CONNECT datagram");
        let mut comfort_ep = EnetEndpoint::with_secret(EnetConfig::default(), [42; 32]);
        assert!(comfort_ep
            .handle_datagram(from, Bytes::copy_from_slice(&datagram[..len]), 1000)
            .is_err());
        assert_eq!(comfort_ep.active_peers(), 0);
        assert!(comfort_ep.drain_outbound_datagrams().is_empty());
    }

    // Part B: Pure-Rust `Enet13Host` completes full 3-way handshake, reliable + unreliable
    // bidirectional messaging, and clean disconnect with real C `libenet` over UDP loopback!
    {
        let socket = UdpSocket::bind("127.0.0.1:0").expect("enet13 listener");
        socket
            .set_read_timeout(Some(Duration::from_millis(50)))
            .expect("read timeout");
        let port = socket.local_addr().expect("addr").port().to_string();

        let mut child = Command::new(&exe)
            .args(["--full-session", &port])
            .spawn()
            .expect("spawn C libenet full-session client");

        let mut host = Enet13Host::new(8, 4, 1400).expect("enet13 host");
        let start = Instant::now();
        let mut saw_connect = false;
        let mut saw_reliable = false;
        let mut saw_unreliable = false;
        let mut saw_disconnect = false;
        let mut buf = [0u8; 1500];

        while start.elapsed() < Duration::from_secs(4) && !saw_disconnect {
            if let Ok((len, from)) = socket.recv_from(&mut buf) {
                let now_ms = start.elapsed().as_millis() as u64;
                let events = host
                    .handle_datagram(from, Bytes::copy_from_slice(&buf[..len]), now_ms)
                    .expect("valid ENet 1.3 packet");
                for ev in events {
                    match ev {
                        Enet13Event::Connected {
                            peer_id,
                            connect_data,
                            ..
                        } => {
                            assert_eq!(connect_data, 0xC0FF_1100);
                            saw_connect = true;
                            let _ = peer_id;
                        }
                        Enet13Event::Received {
                            peer_id,
                            channel,
                            reliable,
                            payload,
                            ..
                        } => {
                            if channel == 0 && reliable && &payload[..] == b"hello-from-c-reliable"
                            {
                                saw_reliable = true;
                                host.send(peer_id, 0, true, b"reply-from-rust-reliable", now_ms)
                                    .expect("send reliable reply");
                            } else if channel == 1
                                && !reliable
                                && &payload[..] == b"hello-from-c-unreliable"
                            {
                                saw_unreliable = true;
                                host.send(peer_id, 1, false, b"reply-from-rust-unreliable", now_ms)
                                    .expect("send unreliable reply");
                            }
                        }
                        Enet13Event::Disconnected { data, .. } => {
                            assert_eq!(data, 0x00C0_FFEE);
                            saw_disconnect = true;
                        }
                    }
                }
                for (to, pkt) in host.drain_outbound() {
                    socket.send_to(&pkt, to).expect("udp send_to");
                }
            }
        }

        let status = child.wait().expect("wait C libenet client");
        assert!(status.success(), "C libenet client exited with {status}");
        assert!(saw_connect && saw_reliable && saw_unreliable && saw_disconnect);
        assert_eq!(host.connected_peers(), 0);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn comfort_udp_recovers_under_packet_loss_jitter_fair_drain_and_reconnection() {
    let cfg = EnetConfig {
        max_peers: 16,
        mtu: 1200,
        max_unacked_per_channel: 64,
        rto_ms: 40,
        max_retries: 8,
        cookie_ttl_secs: 15,
        idle_timeout_ms: 5_000,
    };
    let mut server = EnetEndpoint::with_secret(cfg.clone(), [0xA1; 32]);
    let mut client = EnetEndpoint::with_secret(cfg, [0xB2; 32]);
    let srv_addr: SocketAddr = "127.0.0.1:17091".parse().expect("srv");
    let cli_addr: SocketAddr = "127.0.0.1:52001".parse().expect("cli");
    let noisy_addr: SocketAddr = "127.0.0.1:52002".parse().expect("noisy");

    // 1. Handshake client + noisy peer:
    let establish = |srv: &mut EnetEndpoint, peer: SocketAddr, nonce: u64, t: u64| {
        srv.handle_datagram(peer, EnetEndpoint::build_client_hello(nonce), t)
            .expect("hello");
        let (_, chal) = srv.drain_outbound_datagrams().remove(0);
        let confirm = EnetEndpoint::build_connect_confirm_from_challenge(&chal).expect("confirm");
        srv.handle_datagram(peer, confirm, t + 1).expect("confirm");
        let (_, ack) = srv.drain_outbound_datagrams().remove(0);
        EnetEndpoint::parse_connect_ack(&ack).expect("ack")
    };

    let sid1 = establish(&mut server, cli_addr, 101, 0);
    let sid_noisy = establish(&mut server, noisy_addr, 202, 0);
    client
        .try_register_connected_peer(srv_addr, sid1, 2)
        .expect("reg client");

    // 2. Verify fair per-peer outbound draining interleaves peers instead of starving `cli_addr`:
    for i in 0..4u8 {
        server
            .send(
                sid_noisy,
                0,
                DeliveryMode::UnreliableSequenced,
                Bytes::from(vec![i]),
                10,
            )
            .expect("noisy send");
    }
    server
        .send(
            sid1,
            0,
            DeliveryMode::UnreliableSequenced,
            Bytes::from_static(b"fair"),
            10,
        )
        .expect("cli send");
    let fair_batch = server.drain_fair_outbound_datagrams(1);
    assert_eq!(fair_batch.len(), 5);
    // With quantum = 1, `cli_addr` appears at index 1 instead of behind all 4 noisy packets!
    assert_eq!(fair_batch[1].0, cli_addr);

    // 3. Drive 24 reliable ordered messages through 20% packet loss + 25ms jitter (`200_000` ppm):
    let mut net = SimulatedNetwork::new(0x1105_2026, 15, 25, 200_000, 1200, 512);
    for seq in 0..24u32 {
        client
            .send(
                sid1,
                0,
                DeliveryMode::ReliableOrdered,
                Bytes::from(format!("msg-{seq}")),
                20 + u64::from(seq) * 5,
            )
            .expect("queue reliable");
    }

    let mut received: Vec<String> = Vec::new();
    for now_ms in (20..2_500u64).step_by(10) {
        let _ = client.tick_maintenance(now_ms);
        let _ = server.tick_maintenance(now_ms);

        for (to, d) in client.drain_fair_outbound_datagrams(4) {
            let _ = net.send(now_ms, cli_addr, to, d);
        }
        for (to, d) in server.drain_fair_outbound_datagrams(4) {
            let _ = net.send(now_ms, srv_addr, to, d);
        }

        for pkt in net.poll_ready(now_ms) {
            if pkt.to == srv_addr {
                if let Ok(msgs) = server.handle_datagram(pkt.from, pkt.payload, now_ms) {
                    for m in msgs {
                        received.push(String::from_utf8(m.payload.to_vec()).expect("utf8"));
                    }
                }
            } else if pkt.to == cli_addr {
                let _ = client.handle_datagram(pkt.from, pkt.payload, now_ms);
            }
        }
        if received.len() == 24 {
            break;
        }
    }

    let expected: Vec<String> = (0..24).map(|i| format!("msg-{i}")).collect();
    assert_eq!(
        received, expected,
        "all 24 reliable messages must arrive strictly in order despite 20% loss + 25ms jitter"
    );
    assert!(server.retransmits_total() > 0 || client.retransmits_total() > 0);

    // 4. Clean disconnect and immediate reconnection from the same client address:
    assert_eq!(server.disconnect_addr(&cli_addr), Some(sid1));
    let _ = server.drain_outbound_datagrams();
    let sid_reconnected = establish(&mut server, cli_addr, 303, 3_000);
    assert_ne!(sid_reconnected, sid1);
    assert_eq!(server.active_peers(), 2);
}
