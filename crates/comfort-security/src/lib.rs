#![forbid(unsafe_code)]
//! # `comfort-security`
//!
//! Mandatory security and resilience subsystems (**S1–S6**) for Comfort Framework:
//! - [`tls`] (S1): `rustls` TLS 1.3/1.2 server & client builders, atomic zero-downtime PEM reload,
//!   X.509 expiry alerts, and ACME HTTP-01 / TLS-ALPN-01 challenge responder.
//! - [`proxy`] (S2): Trusted reverse-proxy CIDR allowlist, spoof-resistant `X-Forwarded-For` /
//!   `Forwarded` client IP resolver, IPv4-mapped IPv6 canonicalization, and safe CORS policy.
//! - [`shield`] (S3): Bounded LRU+TTL per-IP, NAT-subnet (`/24`, `/64`), and per-session token
//!   buckets, replay window protection, and hysteresis overload shedding with operator override.
//! - [`firewall`] (S4): Dry-run Linux `nftables` planner with rollback scripts and cross-platform
//!   temporary blocklist fallback.
//! - [`auth`] (S5): Argon2id password hashing, CSPRNG + HMAC-SHA256 session tokens with rotation &
//!   revocation, deny-by-default RBAC separating gameplay & admin privileges, and `SecretValue`.
//! - [`metrics`] (S6): Bounded-cardinality lock-free Sentinel metrics and Prometheus text exporter.
//!
//! ## Examples
//!
//! ```
//! use std::net::IpAddr;
//! use comfort_core::{AccountId, ShieldConfig};
//! use comfort_security::auth::{AuthGuardVault, Permission, Role};
//! use comfort_security::shield::ShieldEngine;
//!
//! let shield = ShieldEngine::new(ShieldConfig::default(), 1_000);
//! let peer: IpAddr = "203.0.113.10".parse().unwrap();
//! shield.check_pre_auth(peer, 1, 1_000)?;
//!
//! let vault = AuthGuardVault::new(64);
//! let token = vault.issue_session(AccountId::new(1).unwrap(), vec![Role::Player], 60_000, 1_000)?;
//! let wire = std::str::from_utf8(token.expose_bytes()).unwrap();
//! vault.authorize(wire, Permission::GameplayConnect, 1_500)?;
//! assert!(vault.authorize(wire, Permission::AdminCertReload, 1_500).is_err());
//! # Ok::<(), comfort_core::ComfortError>(())
//! ```

pub mod auth;
pub mod firewall;
pub mod metrics;
pub mod proxy;
pub mod shield;
pub mod tls;

#[cfg(test)]
mod tests {
    use std::net::IpAddr;
    use std::sync::Arc;

    use comfort_core::{AccountId, SessionId, ShieldConfig};

    use crate::auth::{AuthGuardVault, PasswordVault, Permission, Role, SecretValue};
    use crate::firewall::{AppFirewallFallback, FirewallPlanner, NftablesPlanSpec};
    use crate::metrics::SentinelMetrics;
    use crate::proxy::{CorsPolicy, TrustedProxyPolicy};
    use crate::shield::{OperatorShieldOverride, OverloadMode, ReplayWindow, ShieldEngine};
    use crate::tls::{
        generate_self_signed_pem, AcmeChallengeStore, CertExpiryStatus, TlsCertManager,
    };

    #[test]
    fn rejected_peers_cannot_spend_the_remaining_shared_budget() {
        let shield = ShieldEngine::new(
            ShieldConfig {
                per_ip_burst: 1,
                per_subnet_burst: 2,
                pre_auth_global_rps: 1,
                ..Default::default()
            },
            0,
        );
        let ip = IpAddr::from([192, 0, 2, 1]);
        shield.check_pre_auth(ip, 1, 0).unwrap();
        for _ in 0..50 {
            assert!(shield.check_pre_auth(ip, 1, 0).is_err());
        }
        shield
            .check_pre_auth(IpAddr::from([192, 0, 2, 2]), 1, 0)
            .unwrap();
        for _ in 0..100 {
            shield.update_utilization(100);
            shield.update_utilization(0);
        }
        let events = shield.recent_events();
        assert_eq!(events.len(), 64);
        assert_eq!(events.last().unwrap().mode, OverloadMode::Normal);
    }

    #[test]
    fn ambiguous_forwarding_never_selects_an_injected_client() {
        let policy = TrustedProxyPolicy::from_cidr_strings(&["10.0.0.0/8".into()]).unwrap();
        let peer = IpAddr::from([10, 0, 0, 1]);
        let long = "192.0.2.1,".repeat(16) + "198.51.100.9";
        for value in [
            long.as_str(),
            "192.0.2.1, bad",
            "192.0.2.1:bad",
            "[::1]junk",
        ] {
            assert_eq!(policy.resolve_client_ip(peer, Some(value), None), peer);
        }
        assert_eq!(
            policy.resolve_client_ip(peer, None, Some("for=192.0.2.1;For=192.0.2.2")),
            peer
        );
        assert_eq!(
            policy.resolve_client_ip(peer, None, Some("For=192.0.2.1:80, for=10.1.2.3")),
            IpAddr::from([192, 0, 2, 1])
        );
    }

    #[test]
    fn full_vault_reclaims_after_rotation_without_retaining_identity_in_events() {
        let account = AccountId::new(987654).unwrap();
        let vault = AuthGuardVault::new(64);
        let issue = |now| vault.issue_session(account, vec![Role::Player], 60000, now);
        let original = issue(0).unwrap();
        for _ in 1..64 {
            issue(0).unwrap();
        }
        assert!(issue(1).is_err());
        let raw = std::str::from_utf8(original.expose_bytes()).unwrap();
        vault.rotate_session(raw, 1000, 1).unwrap();
        assert!(issue(1000).is_err());
        issue(1001).unwrap();
        assert!(vault
            .recent_audits(128)
            .iter()
            .all(|e| e.subject == "account"));
    }

    #[test]
    fn revocation_survives_duplicate_roles_and_oversized_input() {
        let vault = AuthGuardVault::new(64);
        let account = AccountId::new(8).unwrap();
        let token = vault
            .issue_session(account, vec![Role::Player; 50], 60000, 0)
            .unwrap();
        let raw = std::str::from_utf8(token.expose_bytes()).unwrap();
        assert_eq!(vault.authenticate(raw, 1).unwrap().roles, [Role::Player]);
        assert!(vault
            .rotate_session(&format!("{raw:>256}"), 60000, 2)
            .is_err());
        assert!(vault.revoke_token(raw, 3).unwrap());
        assert!(vault.authorize(raw, Permission::GameplayTrade, 4).is_err());
    }

    #[test]
    fn nftables_enforces_ipv6_only_origin_allowlists() {
        let spec = NftablesPlanSpec {
            https_allowed_origin_cidrs: vec!["2001:db8::1 / 32".into()],
            ..NftablesPlanSpec::default()
        };
        let plan = FirewallPlanner::generate_nftables_plan(&spec).expect("IPv6 policy");
        assert!(plan
            .apply_script
            .contains("tcp dport 8443 ip6 saddr { 2001:db8::/32 } accept"));
        assert!(plan.apply_script.contains("tcp dport 8443 drop"));
        assert!(!plan.apply_script.contains("tcp dport 8443 accept"));
        assert!(!plan.apply_script.contains("ct state new"));
    }

    #[test]
    fn acme_registration_bounds_payloads_and_can_refresh_a_full_store() {
        let store = AcmeChallengeStore::new();
        assert!(store
            .register_http01("token", &"a".repeat(257), 60)
            .is_err());
        assert!(store
            .register_tls_alpn01("example.test", &"a".repeat(257), 60)
            .is_err());
        assert!(store
            .register_tls_alpn01(&"a".repeat(256), "ok.thumbprint", 60)
            .is_err());
        for index in 0..256 {
            store
                .register_http01(&format!("token-{index}"), "old.thumbprint", 60)
                .expect("within challenge capacity");
        }
        assert!(store
            .register_http01("another-token", "old.thumbprint", 60)
            .is_err());
        store
            .register_http01("token-0", "new.thumbprint", 60)
            .expect("refresh existing token");
        assert_eq!(
            store.resolve_http01("token-0").as_deref(),
            Some("new.thumbprint")
        );
    }

    #[test]
    fn tls_cert_hot_reload_rejects_mismatched_key_and_tracks_expiry() {
        let (cert1, key1) = generate_self_signed_pem(&["localhost", "127.0.0.1"]).expect("gen1");
        let (cert2, key2) = generate_self_signed_pem(&["localhost"]).expect("gen2");
        let acme = Arc::new(AcmeChallengeStore::new());

        let mgr = TlsCertManager::from_pem_bytes(cert1.as_bytes(), key1.as_bytes(), acme)
            .expect("init tls");
        let meta1 = mgr.metadata();
        assert_eq!(meta1.reload_generation, 1);
        assert_eq!(
            meta1.status_at(meta1.not_before_unix + 60),
            CertExpiryStatus::Healthy
        );
        assert_eq!(
            meta1.status_at(meta1.not_after_unix + 1),
            CertExpiryStatus::ExpiredOrNotYetValid
        );

        // Mismatched cert2 + key1 fails atomically without corrupting active cert1:
        assert!(mgr
            .reload_from_pem_bytes(cert2.as_bytes(), key1.as_bytes())
            .is_err());
        assert_eq!(mgr.metadata().reload_generation, 1);

        // Valid cert2 + key2 swaps atomically to generation 2:
        let meta2 = mgr
            .reload_from_pem_bytes(cert2.as_bytes(), key2.as_bytes())
            .expect("reload ok");
        assert_eq!(meta2.reload_generation, 2);
        let _srv_cfg = mgr.build_server_config(false).expect("tls13 config");
    }

    #[test]
    fn proxy_policy_blocks_xff_spoofing_from_untrusted_peers_and_left_injection() {
        let policy =
            TrustedProxyPolicy::from_cidr_strings(&["10.10.0.0/16".into(), "127.0.0.1/32".into()])
                .expect("policy");
        let direct_attacker: IpAddr = "198.51.100.77".parse().expect("ip");
        // Untrusted peer sends fake XFF -> ignored!
        assert_eq!(
            policy.resolve_client_ip(direct_attacker, Some("1.1.1.1"), None),
            direct_attacker
        );

        // Trusted proxy forwards chain where attacker prepended `1.1.1.1` before real `203.0.113.50`:
        let proxy_ip: IpAddr = "10.10.1.5".parse().expect("ip");
        let resolved =
            policy.resolve_client_ip(proxy_ip, Some("1.1.1.1, 203.0.113.50, 10.10.2.9"), None);
        assert_eq!(resolved, "203.0.113.50".parse::<IpAddr>().expect("ip"));

        assert!(CorsPolicy::new(vec!["*".into()]).is_err());
    }

    #[test]
    fn shield_bounds_memory_under_ip_churn_and_protects_authenticated_sessions_with_hysteresis() {
        let cfg = ShieldConfig {
            limiter_table_capacity: 64,
            overload_enter_utilization_pct: 85,
            overload_exit_utilization_pct: 70,
            ..Default::default()
        };

        let shield = ShieldEngine::new(cfg, 1000);
        // Churn 500 distinct spoofed IPs into a 64-entry table -> memory stays strictly <= 64!
        for i in 0..500u32 {
            let ip = IpAddr::from([203, 0, ((i >> 8) & 0xFF) as u8, (i & 0xFF) as u8]);
            let _ = shield.check_pre_auth(ip, 1, 1000 + u64::from(i));
        }
        let snap = shield.snapshot();
        assert!(snap.tracked_ips <= 64);
        assert!(snap.table_evictions > 0);

        // Hysteresis test: enter at 86%, stay shedding at 75%, clear only at 68%
        assert_eq!(shield.update_utilization(86), OverloadMode::SheddingPreAuth);
        assert!(shield
            .check_pre_auth("192.0.2.1".parse().expect("ip"), 1, 2000)
            .is_err());
        // Authenticated session STILL succeeds during pre-auth shedding!
        assert!(shield
            .check_authenticated_session(
                SessionId::new(1).expect("s"),
                "192.0.2.1".parse().expect("ip"),
                1,
                2000
            )
            .is_ok());

        assert_eq!(shield.update_utilization(75), OverloadMode::SheddingPreAuth);
        assert_eq!(shield.update_utilization(68), OverloadMode::Normal);

        // Operator override test:
        shield.set_operator_override(OperatorShieldOverride::ForceNormal, 95);
        assert!(shield
            .check_pre_auth("192.0.2.2".parse().expect("ip"), 1, 3000)
            .is_ok());
    }

    #[test]
    fn replay_window_blocks_duplicates_and_ancient_packets() {
        let mut win = ReplayWindow::new();
        assert!(win.accept(10));
        assert!(!win.accept(10)); // duplicate
        assert!(win.accept(12));
        assert!(win.accept(11)); // out-of-order within window
        assert!(!win.accept(11)); // duplicate
        assert!(win.accept(100));
        assert!(!win.accept(20)); // older than 64-slot window
    }

    #[test]
    fn a_session_token_can_only_be_rotated_once() {
        let vault = AuthGuardVault::with_signing_key([42; 32], 64);
        let account = AccountId::new(7).expect("account");
        let token = vault
            .issue_session(account, vec![Role::Player], 60_000, 1000)
            .expect("issue");
        let wire = std::str::from_utf8(token.expose_bytes()).expect("utf8");
        let barrier = std::sync::Barrier::new(2);
        let rotate = || {
            barrier.wait();
            vault.rotate_session(wire, 60_000, 2000)
        };
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(rotate);
            let second = rotate();
            (first.join().expect("rotation thread"), second)
        });

        assert_ne!(first.is_ok(), second.is_ok());
        assert_eq!(vault.revoke_all_for_account(account, 3000), 1);
        assert_eq!(format!("{vault:?}"), "AuthGuardVault { .. }");
    }

    #[test]
    fn argon2id_session_rotation_rbac_and_firewall_dry_run_work() {
        // Fast test params (4096 KiB, 1 iter) for unit test speed:
        let pvault = PasswordVault::new(4096, 1, 1).expect("pvault");
        let secret = SecretValue::new(*b"correct-horse-battery-staple");
        assert_eq!(format!("{secret:?}"), "SecretValue([REDACTED])");
        let hash = pvault.hash_password(&secret).expect("hash");
        pvault.verify_password(&secret, &hash).expect("verify ok");
        assert!(pvault
            .verify_password(&SecretValue::new(*b"wrong-password-123"), &hash)
            .is_err());

        let vault = AuthGuardVault::new(128);
        let acct = AccountId::new(7).expect("acct");
        let tok1 = vault
            .issue_session(acct, vec![Role::Player], 60_000, 1000)
            .expect("issue");
        let tok1_str = std::str::from_utf8(tok1.expose_bytes()).expect("utf8");

        // Gameplay allowed, Admin denied by default!
        vault
            .authorize(tok1_str, Permission::GameplayConnect, 1500)
            .expect("gameplay ok");
        assert!(vault
            .authorize(tok1_str, Permission::AdminCertReload, 1500)
            .is_err());

        // Session rotation invalidates tok1 immediately:
        let tok2 = vault
            .rotate_session(tok1_str, 60_000, 2000)
            .expect("rotate");
        assert!(vault.authenticate(tok1_str, 2001).is_err());
        let tok2_str = std::str::from_utf8(tok2.expose_bytes()).expect("utf8");
        assert!(vault.authenticate(tok2_str, 2001).is_ok());

        // Firewall dry-run & rollback plan:
        let plan = FirewallPlanner::generate_nftables_plan(&NftablesPlanSpec::default())
            .expect("nft plan");
        assert!(plan.dry_run_only);
        assert!(plan
            .apply_script
            .contains("tcp dport 9100 iif != \"lo\" drop"));
        assert!(plan
            .rollback_script
            .contains("delete table inet comfort_shield"));

        let fallback = AppFirewallFallback::new(64);
        let bad_ip: IpAddr = "198.51.100.88".parse().expect("ip");
        fallback.block_temporarily(bad_ip, 5000, 1000);
        assert!(fallback.is_blocked(bad_ip, 3000));
        assert!(!fallback.is_blocked(bad_ip, 7000)); // auto-expired!

        let metrics = SentinelMetrics::new();
        metrics.set_ready(true);
        metrics.observe_tick_duration_us(850);
        let prom = metrics.render_prometheus(None);
        assert!(prom.contains("comfort_ready 1"));
    }

    #[test]
    fn password_vault_rejects_phc_cost_bombs_and_oversized_inputs() {
        assert!(PasswordVault::new(512_000, 1, 1).is_err());
        assert!(PasswordVault::with_concurrency_limit(4096, 1, 1, 0).is_err());

        let vault = PasswordVault::with_concurrency_limit(4096, 1, 1, 2).expect("vault");
        let valid_pw = SecretValue::new(*b"hunter2-production");
        let valid_hash = vault.hash_password(&valid_pw).expect("hash");

        // Oversized password rejected before Argon2id runs:
        let huge_pw = SecretValue::new(vec![b'x'; 1024]);
        assert!(vault.verify_password(&huge_pw, &valid_hash).is_err());

        // PHC string advertising dangerous 1 GiB memory cost (`m=1048576`) rejected immediately:
        let bomb_phc = "$argon2id$v=19$m=1048576,t=4,p=1$c29tZXNhbHQxMjM0NTY$c29tZWhhc2gxMjM0NTY3ODkwMTIzNDU2Nzg5MDEy";
        assert!(vault.verify_password(&valid_pw, bomb_phc).is_err());
    }

    #[test]
    fn shield_enforces_ipv4_mapped_and_ipv6_slash64_limits_and_session_quotas() {
        let cfg = ShieldConfig {
            limiter_table_capacity: 64,
            per_ip_rps: 4,
            per_ip_burst: 4,
            per_subnet_rps: 6,
            per_subnet_burst: 6,
            pre_auth_global_rps: 100,
            overload_enter_utilization_pct: 85,
            overload_exit_utilization_pct: 70,
            ..Default::default()
        };
        let shield = ShieldEngine::new(cfg, 1000);

        // IPv4 and IPv4-mapped IPv6 share the exact same canonical IP bucket:
        let v4: IpAddr = "198.51.100.42".parse().expect("v4");
        let v4_mapped: IpAddr = "::ffff:198.51.100.42".parse().expect("mapped");
        for _ in 0..2 {
            shield.check_pre_auth(v4, 1, 1000).expect("v4 ok");
            shield
                .check_pre_auth(v4_mapped, 1, 1000)
                .expect("mapped ok");
        }
        assert!(
            shield.check_pre_auth(v4_mapped, 1, 1000).is_err(),
            "IPv4-mapped IPv6 must not bypass IPv4 rate bucket"
        );

        // Distinct hosts rotating within the same IPv6 /64 prefix hit the shared /64 subnet cap (6):
        for host in 1..=6u16 {
            let v6: IpAddr = format!("2001:db8:abcd:0012::{host:x}").parse().expect("v6");
            shield.check_pre_auth(v6, 1, 2000).expect("within /64 cap");
        }
        let v6_seventh: IpAddr = "2001:db8:abcd:0012::99".parse().expect("v6");
        assert!(
            shield.check_pre_auth(v6_seventh, 1, 2000).is_err(),
            "IPv6 /64 rotation must be bounded by subnet limiter"
        );
        assert!(shield.snapshot().dropped_subnet_rate >= 1);

        // Connection admission rejects when global deployment connection cap is reached:
        let peer: IpAddr = "203.0.113.5".parse().expect("peer");
        assert!(shield
            .check_connection_admission(peer, 100, 100, 3000)
            .is_err());
        assert!(shield.snapshot().mode_shedding);

        // Authenticated session continues during shedding up to its own per-session burst (2 * 4 = 8):
        let admissions = shield.snapshot().admitted_total;
        assert!(admissions > 0);
        let sess = SessionId::new(88).expect("sess");
        for _ in 0..8 {
            shield
                .check_authenticated_session(sess, peer, 1, 3000)
                .expect("authenticated session survives pre-auth shedding");
        }
        assert!(shield
            .check_authenticated_session(sess, v6_seventh, 1, 3000)
            .is_err());
        assert_eq!(shield.snapshot().admitted_total, admissions);
        let (snapshot, sessions) = shield.snapshot_with_session_metrics();
        let legacy = crate::shield::ShieldSnapshot {
            mode_shedding: snapshot.mode_shedding,
            tracked_ips: snapshot.tracked_ips,
            tracked_subnets: snapshot.tracked_subnets,
            admitted_total: snapshot.admitted_total,
            dropped_ip_rate: snapshot.dropped_ip_rate,
            dropped_subnet_rate: snapshot.dropped_subnet_rate,
            dropped_pre_auth_shed: snapshot.dropped_pre_auth_shed,
            table_evictions: snapshot.table_evictions,
        };
        assert_eq!(legacy, shield.snapshot());
        assert_eq!(sessions.dropped_session_rate, 1);
        let metrics = crate::metrics::SentinelMetrics::new().render_prometheus_with_shield(&shield);
        assert!(metrics.contains("comfort_shield_tracked_sessions 1\n"));
        assert!(metrics.contains("comfort_shield_dropped_session_total 1\n"));
    }

    #[test]
    fn multi_domain_sni_expiry_monitoring_reports_worst_domain_status() {
        let (default_cert, default_key) =
            generate_self_signed_pem(&["default.comfort.test"]).expect("default");
        let (api_cert, api_key) = generate_self_signed_pem(&["api.comfort.test"]).expect("api");
        let acme = Arc::new(AcmeChallengeStore::new());
        acme.register_http01("cleanup-tok", "cleanup.auth", 60)
            .expect("reg http01");
        assert!(acme.remove_http01("cleanup-tok"));
        assert!(acme.resolve_http01("cleanup-tok").is_none());

        let mgr =
            TlsCertManager::from_pem_bytes(default_cert.as_bytes(), default_key.as_bytes(), acme)
                .expect("mgr");
        let api_meta = mgr
            .set_domain_certificate("api.comfort.test", api_cert.as_bytes(), api_key.as_bytes())
            .expect("set domain");
        assert_eq!(mgr.configured_domains(), vec!["api.comfort.test"]);
        assert_eq!(
            mgr.domain_metadata("API.COMFORT.TEST"),
            Some(api_meta.clone())
        );
        assert_eq!(
            mgr.all_certificate_statuses(api_meta.not_before_unix + 10)
                .len(),
            2
        );
        assert_eq!(
            mgr.worst_expiry_status(api_meta.not_after_unix - 3 * 86_400),
            CertExpiryStatus::Critical
        );
    }
}
