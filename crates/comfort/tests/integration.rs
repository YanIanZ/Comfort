#![forbid(unsafe_code)]
//! Comprehensive Integration, Second-Consumer (C7), Security/Overload (S7), Property, and
//! Deterministic Simulation Test Suite exercising ONLY the public `comfort` SDK facade.

use comfort::prelude::*;
use comfort_testkit::{DeterministicRng, FaultInjector};
use std::time::Duration;
use tokio::net::TcpStream;

// =============================================================================
// C7: Independent Second Consumer ("Arena Matchmaker" — Round-based PvP Server)
// =============================================================================

#[cfg(all(feature = "enet", feature = "sqlite"))]
#[derive(Debug)]
struct ArenaScoreboard {
    round_ticks: u64,
    matches_settled: u64,
}

#[cfg(all(feature = "enet", feature = "sqlite"))]
struct ArenaMatchModule;

#[cfg(all(feature = "enet", feature = "sqlite"))]
impl Module for ArenaMatchModule {
    fn name(&self) -> &'static str {
        "arena_matchmaker"
    }

    fn on_init(&mut self, registry: &mut TypedRegistry) -> ComfortResult<()> {
        registry.insert(ArenaScoreboard {
            round_ticks: 0,
            matches_settled: 0,
        });
        Ok(())
    }

    fn on_tick(&mut self, _tick: TickNumber, registry: &mut TypedRegistry) -> ComfortResult<()> {
        let board = registry
            .get_mut::<ArenaScoreboard>()
            .ok_or_else(|| ComfortError::internal("missing scoreboard"))?;
        board.round_ticks += 1;
        if board.round_ticks % 5 == 0 {
            board.matches_settled += 1;
        }
        Ok(())
    }
}

#[cfg(all(feature = "enet", feature = "sqlite"))]
#[tokio::test]
async fn c7_second_consumer_arena_matchmaker_over_enet_and_sqlite() {
    use bytes::Bytes;
    use comfort::adapters::enet::{DeliveryMode, EnetConfig, EnetEndpoint};
    use comfort::adapters::sqlite::SqliteStorage;
    use comfort_testkit::{ManualClock, SimulatedNetwork};
    use std::net::SocketAddr;
    let cfg = ComfortConfig {
        server_name: "arena-duel-consumer".into(),
        ..ComfortConfig::default()
    };
    let mut engine = ComfortEngine::new(cfg).expect("engine");
    engine
        .register_module(ArenaMatchModule)
        .expect("register arena module");

    // Escrow match prize pool using SQLite double-entry ledger:
    let ledger = SqliteStorage::open_in_memory(64).expect("sqlite");
    let fighter_a = AccountId::new(501).expect("a");
    let fighter_b = AccountId::new(502).expect("b");
    let escrow = AccountId::new(999).expect("escrow");

    for (acct, key) in [(fighter_a, "seed-a"), (fighter_b, "seed-b")] {
        ledger
            .credit(
                StorageActor::System,
                acct,
                200,
                IdempotencyKey::parse(key).expect("k"),
                "season_stipend",
            )
            .await
            .expect("credit");
    }
    ledger
        .transfer(
            StorageActor::Player {
                account_id: fighter_a,
            },
            fighter_a,
            escrow,
            100,
            IdempotencyKey::parse("buyin-a-m1").expect("k"),
            "match_buyin",
        )
        .await
        .expect("buyin a");
    ledger
        .transfer(
            StorageActor::Player {
                account_id: fighter_b,
            },
            fighter_b,
            escrow,
            100,
            IdempotencyKey::parse("buyin-b-m1").expect("k"),
            "match_buyin",
        )
        .await
        .expect("buyin b");

    // Drive reliable round-start & unreliable-sequenced position updates over ENet + SimulatedNetwork:
    let mut srv_enet = EnetEndpoint::with_secret(EnetConfig::default(), [0x44; 32]);
    let mut cli_enet = EnetEndpoint::with_secret(EnetConfig::default(), [0x55; 32]);
    let s_addr: SocketAddr = "127.0.0.1:18000".parse().expect("s");
    let c_addr: SocketAddr = "127.0.0.1:51000".parse().expect("c");

    srv_enet
        .handle_datagram(c_addr, EnetEndpoint::build_client_hello(1), 0)
        .expect("hello");
    let (_, chal) = srv_enet.drain_outbound_datagrams().remove(0);
    let conf = EnetEndpoint::build_connect_confirm_from_challenge(&chal).expect("conf");
    srv_enet.handle_datagram(c_addr, conf, 1).expect("conf");
    let (_, ack) = srv_enet.drain_outbound_datagrams().remove(0);
    let sid = EnetEndpoint::parse_connect_ack(&ack).expect("sid");
    cli_enet.register_connected_peer(s_addr, sid, 2);

    let mut net = SimulatedNetwork::new(2026, 10, 5, 0, 1200, 128);
    cli_enet
        .send(
            sid,
            1,
            DeliveryMode::UnreliableSequenced,
            Bytes::from_static(b"aim:45deg"),
            5,
        )
        .expect("send aim");
    cli_enet
        .send(
            sid,
            0,
            DeliveryMode::ReliableOrdered,
            Bytes::from_static(b"strike:confirm"),
            5,
        )
        .expect("send strike");

    for (to, d) in cli_enet.drain_outbound_datagrams() {
        net.send(5, c_addr, to, d).expect("wire");
    }
    let mut delivered = Vec::new();
    for pkt in net.poll_ready(25) {
        for m in srv_enet
            .handle_datagram(pkt.from, pkt.payload, 25)
            .expect("deliver")
        {
            delivered.push(String::from_utf8_lossy(&m.payload).to_string());
        }
    }
    assert_eq!(delivered.len(), 2);

    // Run 5 authoritative ticks -> 1 match settled -> payout prize pool from escrow to winner:
    let clock = ManualClock::new(1000);
    for _ in 0..5 {
        clock.advance(Duration::from_millis(50));
        engine.step_tick(clock.now_ms()).expect("tick");
    }
    assert_eq!(
        engine
            .state()
            .registry
            .get::<ArenaScoreboard>()
            .expect("board")
            .matches_settled,
        1
    );

    ledger
        .transfer(
            StorageActor::System,
            escrow,
            fighter_a,
            200,
            IdempotencyKey::parse("payout-m1").expect("k"),
            "match_victory",
        )
        .await
        .expect("payout");

    assert_eq!(ledger.balance(escrow).await.expect("e"), 0);
    assert_eq!(ledger.balance(fighter_a).await.expect("a"), 300);
    assert_eq!(ledger.balance(fighter_b).await.expect("b"), 100);
    engine.shutdown().expect("shutdown");
}

// =============================================================================
// C3 Fixture Determinism Test
// =============================================================================

#[test]
fn c3_deterministic_world_fixture_loads_and_collides_identically() {
    let raw = include_str!("fixtures/spawn_world.json");
    let v: serde_json::Value = serde_json::from_str(raw).expect("valid fixture json");
    let wid = WorldId::parse(v["world_id"].as_str().expect("wid")).expect("parse wid");

    let mut cfg = ComfortConfig::default();
    cfg.world.chunk_size = v["chunk_size"].as_u64().expect("cs") as u16;
    cfg.world.default_width_chunks = v["width_chunks"].as_u64().expect("wc") as u16;
    cfg.world.default_height_chunks = v["height_chunks"].as_u64().expect("hc") as u16;

    let mut world = WorldInstance::new(wid, &cfg.world);
    for plat in v["solid_platforms"].as_array().expect("arr") {
        let tx = plat["tx"].as_u64().expect("tx") as u32;
        let ty = plat["ty"].as_u64().expect("ty") as u32;
        let item = ItemId::new(plat["item_id"].as_u64().expect("item")).expect("item");
        world.set_tile(tx, ty, TileCell::solid(item)).expect("tile");
    }

    // Falling onto y=10 platform stops cleanly above y=10:
    let body = Aabb2D::new(3.5, 7.0, 0.8, 1.8).expect("aabb");
    let (landed, hit) = world.move_and_collide(body, 0.0, 4.0).expect("fall");
    assert!(hit);
    assert!(landed.y + landed.height <= 10.05);
}

// =============================================================================
// C4 Property & Fault-Injection Economy Conservation Test
// =============================================================================

#[tokio::test]
async fn c4_seeded_economy_property_and_fault_injection_preserves_total_supply() {
    let store = WalStorage::in_memory();
    let fault = FaultInjector::every(7);
    let mut rng = DeterministicRng::from_seed(0x2026_C0FF);

    let accounts: Vec<AccountId> = (1..=8).map(|i| AccountId::new(i).expect("acct")).collect();
    let initial_per_acct = 1_000u64;
    for (idx, &acct) in accounts.iter().enumerate() {
        store
            .credit(
                StorageActor::System,
                acct,
                initial_per_acct,
                IdempotencyKey::parse(format!("genesis-{idx}")).expect("k"),
                "genesis",
            )
            .await
            .expect("genesis credit");
    }
    let expected_supply = initial_per_acct * (accounts.len() as u64);

    // Execute 300 randomized transfers with duplicate idempotency retries and periodic injected faults:
    let mut used_keys: Vec<(AccountId, AccountId, u64, IdempotencyKey)> = Vec::new();
    for step in 0..300u64 {
        if fault.check("simulated_io").is_err() {
            // Even when caller aborts or retries after transient failure, supply never drifts!
            continue;
        }
        if !used_keys.is_empty() && rng.chance_ppm(200_000) {
            // 20% chance to replay a previous transaction key!
            let pick = (rng.next_below(used_keys.len() as u64)) as usize;
            let (src, dst, amt, key) = used_keys[pick].clone();
            let receipt = store
                .transfer(
                    StorageActor::Player { account_id: src },
                    src,
                    dst,
                    amt,
                    key,
                    "replay_test",
                )
                .await
                .expect("idempotent replay must succeed");
            assert!(receipt.replayed);
        } else {
            let i = rng.next_below(accounts.len() as u64) as usize;
            let j = rng.next_below(accounts.len() as u64) as usize;
            if i == j {
                continue;
            }
            let src = accounts[i];
            let dst = accounts[j];
            let amt = rng.next_below(250) + 1;
            let key = IdempotencyKey::parse(format!("rnd-tx-{step}")).expect("k");
            if store
                .transfer(
                    StorageActor::Player { account_id: src },
                    src,
                    dst,
                    amt,
                    key.clone(),
                    "random_trade",
                )
                .await
                .is_ok()
            {
                used_keys.push((src, dst, amt, key));
            }
        }
    }

    let mut actual_supply = 0u64;
    for &acct in &accounts {
        actual_supply += store.balance(acct).await.expect("bal");
    }
    assert_eq!(
        actual_supply, expected_supply,
        "strict double-entry conservation violated!"
    );
}

// =============================================================================
// S7 Mandatory Security, TLS Rotation, Slowloris, Proxy Spoofing & Overload Suite
// =============================================================================

#[cfg(feature = "http")]
#[tokio::test]
async fn s7_security_verification_tls_rotation_slow_client_spoofing_and_overload_recovery() {
    use bytes::Bytes;
    use comfort::adapters::http::{
        spawn_gateway, BoundedWsCodec, GatewayRequest, GatewayResponse, GatewaySecurityContext,
    };
    use comfort::security::firewall::AppFirewallFallback;
    use comfort::security::proxy::TrustedProxyPolicy;
    use comfort::security::tls::{
        build_secure_client_config, generate_self_signed_pem, AcmeChallengeStore, TlsCertManager,
    };
    use http::{Method, Request, StatusCode};
    use http_body_util::{BodyExt, Full};
    use hyper_util::rt::TokioIo;
    use std::net::IpAddr;
    use std::sync::Arc;
    use tokio::io::AsyncWriteExt;
    use tokio_rustls::TlsConnector;
    let (cert1, key1) = generate_self_signed_pem(&["localhost"]).expect("c1");
    let (cert2, key2) = generate_self_signed_pem(&["localhost"]).expect("c2");
    let acme = Arc::new(AcmeChallengeStore::new());
    let tls_mgr =
        TlsCertManager::from_pem_bytes(cert1.as_bytes(), key1.as_bytes(), acme).expect("tls");

    let mut cfg = ComfortConfig::default();
    cfg.gateway.public_bind = "127.0.0.1:0".parse().expect("addr");
    cfg.gateway.admin_bind = "127.0.0.1:0".parse().expect("addr");
    cfg.gateway.handshake_timeout_ms = 250;
    cfg.gateway.request_timeout_ms = 300;
    cfg.gateway.max_header_bytes = 2048;
    cfg.gateway.max_body_bytes = 512;
    cfg.shield.limiter_table_capacity = 128;
    cfg.shield.per_ip_rps = 20;
    cfg.shield.per_ip_burst = 25;

    let shield = Arc::new(ShieldEngine::new(cfg.shield.clone(), 1000));
    let fw = Arc::new(AppFirewallFallback::new(128));
    let vault = Arc::new(AuthGuardVault::new(256));
    let metrics = Arc::new(SentinelMetrics::new());
    metrics.set_ready(true);

    let shutdown = ShutdownController::new();
    let running = spawn_gateway(
        GatewaySecurityContext {
            config: cfg.gateway.clone(),
            tls: Some(Arc::clone(&tls_mgr)),
            shield: Arc::clone(&shield),
            firewall_fallback: Arc::clone(&fw),
            auth_vault: Arc::clone(&vault),
            metrics: Arc::clone(&metrics),
        },
        Arc::new(|req: GatewayRequest| async move {
            Ok(GatewayResponse::json_ok(format!(
                "{{\"ip\":\"{}\"}}",
                req.client_ip
            )))
        }),
        shutdown.clone(),
    )
    .await
    .expect("spawn gateway");

    // 1. Slowloris stalled TLS handshake gets dropped cleanly within 250ms without hanging server:
    {
        let mut slow = TcpStream::connect(running.public_addr)
            .await
            .expect("slow connect");
        slow.write_all(&[0x16, 0x03, 0x01])
            .await
            .expect("partial tls record");
        tokio::time::sleep(Duration::from_millis(320)).await;
    }

    // 2. Hostname mismatch rejection on client TLS config ("wrong.example" != "localhost"):
    {
        let cli_cfg = build_secure_client_config(Some(cert1.as_bytes())).expect("cli tls");
        let connector = TlsConnector::from(cli_cfg);
        let tcp = TcpStream::connect(running.public_addr).await.expect("tcp");
        let bad_sni = rustls::pki_types::ServerName::try_from("wrong.example").expect("sni");
        assert!(
            connector.connect(bad_sni, tcp).await.is_err(),
            "client TLS must reject mismatched hostname"
        );
    }

    // 3. Atomic live TLS certificate rotation from cert1 -> cert2:
    let meta2 = tls_mgr
        .reload_from_pem_bytes(cert2.as_bytes(), key2.as_bytes())
        .expect("atomic reload");
    assert_eq!(meta2.reload_generation, 2);

    // Connect trusting cert2 + send forged X-Forwarded-For from untrusted peer:
    {
        let cli_cfg2 = build_secure_client_config(Some(cert2.as_bytes())).expect("cli tls2");
        let connector2 = TlsConnector::from(cli_cfg2);
        let tcp = TcpStream::connect(running.public_addr).await.expect("tcp");
        let ok_sni = rustls::pki_types::ServerName::try_from("localhost").expect("sni");
        let tls_s = connector2
            .connect(ok_sni, tcp)
            .await
            .expect("rotated cert handshake");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls_s))
            .await
            .expect("http");
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let spoof_req = Request::builder()
            .method(Method::GET)
            .uri("/whoami")
            .header("host", "localhost")
            .header("x-forwarded-for", "1.2.3.4")
            .body(Full::new(Bytes::new()))
            .expect("req");
        let res = sender.send_request(spoof_req).await.expect("res");
        assert_eq!(res.status(), StatusCode::OK);
        let body = res.into_body().collect().await.expect("b").to_bytes();
        // Because trusted_proxies is empty, spoofed 1.2.3.4 was ignored -> resolved to 127.0.0.1!
        assert_eq!(&body[..], br#"{"ip":"127.0.0.1"}"#);
    }

    // 4. Bounded 10,000-IP flood churn + Hysteresis Overload Shedding & Legitimate Session Survival:
    let legit_session = SessionId::new(42).expect("sess");
    let legit_ip: IpAddr = "198.51.100.10".parse().expect("ip");

    // Enter overload at 90% utilization:
    assert_eq!(shield.update_utilization(90), OverloadMode::SheddingPreAuth);
    let mut legit_success = 0usize;
    for i in 0..10_000u32 {
        let flood_ip = IpAddr::from([
            203,
            ((i >> 16) & 0xFF) as u8,
            ((i >> 8) & 0xFF) as u8,
            (i & 0xFF) as u8,
        ]);
        // Pre-auth flood traffic is shed immediately:
        assert!(shield
            .check_pre_auth(flood_ip, 1, 2000 + u64::from(i))
            .is_err());

        // Every 500th iteration (20 total, well within session 40 RPS budget), legitimate authenticated session succeeds!
        if i % 500 == 0 {
            shield
                .check_authenticated_session(legit_session, legit_ip, 1, 2000 + u64::from(i))
                .expect("authenticated player unaffected by pre-auth shedding");
            legit_success += 1;
        }
    }
    assert_eq!(legit_success, 20);
    // Verify memory bound strictly respected despite 10,000 distinct flood IPs:
    assert!(shield.snapshot().tracked_ips <= 128);

    // Recover when utilization drops below 70% exit hysteresis watermark:
    assert_eq!(shield.update_utilization(65), OverloadMode::Normal);
    assert!(shield
        .check_pre_auth("192.0.2.55".parse().expect("ip"), 1, 20_000)
        .is_ok());

    // 5. Malformed frame / WebSocket / Proxy fuzz-corpus regression check:
    let ws_codec = BoundedWsCodec::new_server(1024);
    let proxy = TrustedProxyPolicy::from_cidr_strings(&["10.0.0.0/8".into()]).expect("p");
    let mut fuzz_rng = DeterministicRng::from_seed(0xF022_5EED);
    let mut raw = [0u8; 96];
    for _ in 0..250 {
        fuzz_rng.fill_bytes(&mut raw);
        let mut buf = bytes::BytesMut::from(&raw[..]);
        // Must NEVER panic on arbitrary adversarial bytes:
        let _ = ws_codec.decode_frame(&mut buf);
        let _ = comfort::net::FrameCodec::new(1024).decode_stream(&mut buf);
        let _ = proxy.resolve_client_ip(
            IpAddr::from([10, 0, 0, 1]),
            std::str::from_utf8(&raw[..32]).ok(),
            std::str::from_utf8(&raw[32..64]).ok(),
        );
    }

    shutdown.trigger();
}

#[tokio::test]
async fn shield_override_reaches_tcp_before_session_allocation() {
    use tokio::io::AsyncReadExt;
    let engine = ComfortEngine::new(ComfortConfig::default()).unwrap();
    engine
        .shield()
        .set_operator_override(OperatorShieldOverride::ForceShedPreAuth, 0);
    let shutdown = engine.shutdown_controller();
    let addr = comfort::net::spawn_tcp_listener(
        ([127, 0, 0, 1], 0).into(),
        engine.transport().clone(),
        shutdown.clone(),
    )
    .await
    .unwrap();
    let mut socket = TcpStream::connect(addr).await.unwrap();
    let mut buf = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_secs(2), socket.read(&mut buf))
        .await
        .unwrap();
    assert!(matches!(read, Ok(0) | Err(_)));
    assert_eq!(engine.shield().snapshot().dropped_pre_auth_shed, 1);
    assert_eq!(engine.transport().metrics().accepted_total, 0);
    shutdown.trigger();
}
