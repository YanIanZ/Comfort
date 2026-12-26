#![forbid(unsafe_code)]
//! # `comfort-core`
//!
//! Foundational zero-I/O building blocks for **Comfort Framework** and **Comfort Engine**:
//! - Strongly typed identifiers ([`ids`])
//! - Structured machine-readable errors ([`error`])
//! - Validated configuration with environment overrides ([`config`])
//! - Secret-redacting bounded structured logger ([`logging`])
//! - Instance-owned typed registry and topological module lifecycle ([`module`])
//!
//! ## Examples
//!
//! ```
//! use comfort_core::{DeploymentConfig, TypedRegistry, WorldId};
//!
//! let deployment = DeploymentConfig::from_toml_str(
//!     "server_name = \"edge-node\"\n[resource_budget]\nmax_worlds = 16\n",
//! )?;
//! assert_eq!(deployment.config.server_name, "edge-node");
//! assert_eq!(WorldId::parse("spawn_hub")?.as_str(), "SPAWN_HUB");
//!
//! let mut reg = TypedRegistry::new();
//! reg.insert(42_u64);
//! assert_eq!(reg.get::<u64>(), Some(&42));
//! # Ok::<(), comfort_core::ComfortError>(())
//! ```

pub mod config;
pub mod error;
pub mod ids;
pub mod logging;
pub mod module;

pub use config::{
    ComfortConfig, DeploymentConfig, EngineConfig, GatewayConfig, GatewayLimits,
    ResourceBudgetConfig, ShieldConfig, StorageConfig, TransportConfig, WorldConfig,
};
pub use error::{ComfortError, ComfortResult, ErrorKind};
pub use ids::{
    AccountId, ActivityId, IdempotencyKey, ItemId, PlayerId, QuestId, SessionId, SlugId,
    TickNumber, VersionToken, WorldId,
};
pub use logging::{BoundedLogger, LogLevel, LogRecord};
pub use module::{Module, ModuleManager, ModuleState, TypedRegistry};

#[cfg(test)]
mod tests {
    #[test]
    fn legacy_config_struct_literals_keep_their_fields() {
        use crate::{ComfortConfig, GatewayConfig};

        let defaults = ComfortConfig::default();
        let d = defaults.gateway;
        let gateway = GatewayConfig {
            public_bind: d.public_bind,
            admin_bind: d.admin_bind,
            allow_non_loopback_admin: d.allow_non_loopback_admin,
            max_header_bytes: d.max_header_bytes,
            max_headers: d.max_headers,
            max_body_bytes: d.max_body_bytes,
            max_ws_frame_bytes: d.max_ws_frame_bytes,
            max_concurrent_requests: d.max_concurrent_requests,
            handshake_timeout_ms: d.handshake_timeout_ms,
            request_timeout_ms: d.request_timeout_ms,
            idle_timeout_ms: d.idle_timeout_ms,
            enable_hsts: d.enable_hsts,
            allow_tls12: d.allow_tls12,
            tls_cert_path: d.tls_cert_path,
            tls_key_path: d.tls_key_path,
            trusted_proxies: d.trusted_proxies,
            cors_allowed_origins: d.cors_allowed_origins,
        };
        let config = ComfortConfig {
            server_name: defaults.server_name,
            engine: defaults.engine,
            transport: defaults.transport,
            gateway,
            shield: defaults.shield,
            world: defaults.world,
            storage: defaults.storage,
        };
        assert_eq!(config, ComfortConfig::default());
    }

    #[test]
    fn deployment_parser_preserves_config_and_requires_explicit_limit_consumers() {
        use crate::{ComfortConfig, DeploymentConfig};

        let raw = r#"
            server_name = "integration"
            [gateway]
            max_headers = 12
            max_response_body_bytes = 512
            max_websocket_connections = 8
            [resource_budget]
            max_worlds = 2
        "#;
        let deployment = DeploymentConfig::from_toml_str(raw).expect("deployment config");
        assert_eq!(deployment.config.server_name, "integration");
        assert_eq!(deployment.config.gateway.max_headers, 12);
        assert_eq!(deployment.gateway_limits.max_response_body_bytes, 512);
        assert_eq!(deployment.gateway_limits.max_websocket_connections, 8);
        assert_eq!(deployment.resource_budget.max_worlds, 2);
        assert!(ComfortConfig::from_toml_str(raw).is_err());
        assert!(
            DeploymentConfig::from_toml_str("[gateway]\nmax_websocket_connections = 0").is_err()
        );
        assert_eq!(
            ComfortConfig::from_toml_str("[gateway]\nmax_headers = 12")
                .unwrap()
                .gateway
                .max_headers,
            12,
        );
    }

    #[test]
    fn deployment_parser_preserves_explicit_websocket_origins() {
        let raw = "[gateway]\nws_allowed_origins = [\"https://game.example\"]";
        let deployment = crate::DeploymentConfig::from_toml_str(raw).expect("deployment config");
        assert_eq!(deployment.ws_allowed_origins, vec!["https://game.example"]);
        assert!(crate::ComfortConfig::from_toml_str(raw).is_err());
    }

    use super::*;

    #[test]
    fn config_rejects_public_admin_bind_by_default() {
        let mut cfg = ComfortConfig::default();
        cfg.gateway.admin_bind = "0.0.0.0:9100".parse().expect("valid addr");
        let err = cfg.validate().expect_err("must reject public admin bind");
        assert_eq!(err.kind(), ErrorKind::Config);

        cfg.gateway.allow_non_loopback_admin = true;
        cfg.validate().expect("explicit opt-in succeeds");
    }

    #[test]
    fn config_rejects_inverted_hysteresis() {
        let mut cfg = ComfortConfig::default();
        cfg.shield.overload_enter_utilization_pct = 75;
        cfg.shield.overload_exit_utilization_pct = 75;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn ids_enforce_bounds_and_normalization() {
        assert!(PlayerId::new(0).is_none());
        assert_eq!(PlayerId::new(42).expect("nonzero").to_string(), "plyr:42");

        let wid = WorldId::parse("spawn_hub-01").expect("valid world id");
        assert_eq!(wid.as_str(), "SPAWN_HUB-01");
        assert!(WorldId::parse("bad world!").is_err());

        assert!(IdempotencyKey::parse("tx:2026:abc-123").is_ok());
        assert!(IdempotencyKey::parse("bad\"quote").is_err());
    }

    #[test]
    fn logger_redacts_secrets_and_suppresses_floods() {
        let logger = BoundedLogger::new(32, LogLevel::Info, 10);
        assert!(logger.log(
            1_000,
            LogLevel::Info,
            "auth",
            "login attempt",
            &[
                ("user", "alice"),
                ("password", "super-secret"),
                ("api_token", "xyz")
            ],
        ));
        let snap = logger.snapshot();
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].fields[0], ("user".to_owned(), "alice".to_owned()));
        assert_eq!(
            snap[0].fields[1],
            ("password".to_owned(), "[REDACTED]".to_owned())
        );
        assert_eq!(
            snap[0].fields[2],
            ("api_token".to_owned(), "[REDACTED]".to_owned())
        );

        for _ in 0..25 {
            logger.log(1_000, LogLevel::Info, "net", "packet drop", &[]);
        }
        assert!(logger.suppressed_total() > 0);
        // Error logs still pierce flood suppression:
        assert!(logger.log(1_000, LogLevel::Error, "tls", "cert expired", &[]));
    }

    #[test]
    fn module_manager_orders_dependencies_and_detects_cycles() {
        struct TraceLog(Vec<String>);

        struct ModA;
        impl Module for ModA {
            fn name(&self) -> &'static str {
                "a"
            }
            fn on_start(&mut self, reg: &mut TypedRegistry) -> ComfortResult<()> {
                reg.get_mut::<TraceLog>()
                    .expect("trace")
                    .0
                    .push("start:a".into());
                Ok(())
            }
            fn on_stop(&mut self, reg: &mut TypedRegistry) -> ComfortResult<()> {
                reg.get_mut::<TraceLog>()
                    .expect("trace")
                    .0
                    .push("stop:a".into());
                Ok(())
            }
        }

        struct ModB;
        impl Module for ModB {
            fn name(&self) -> &'static str {
                "b"
            }
            fn dependencies(&self) -> &'static [&'static str] {
                &["a"]
            }
            fn on_start(&mut self, reg: &mut TypedRegistry) -> ComfortResult<()> {
                reg.get_mut::<TraceLog>()
                    .expect("trace")
                    .0
                    .push("start:b".into());
                Ok(())
            }
            fn on_stop(&mut self, reg: &mut TypedRegistry) -> ComfortResult<()> {
                reg.get_mut::<TraceLog>()
                    .expect("trace")
                    .0
                    .push("stop:b".into());
                Ok(())
            }
        }

        let mut reg = TypedRegistry::new();
        reg.insert(TraceLog(Vec::new()));

        let mut mgr = ModuleManager::new();
        // Register B before A to verify topological sort:
        mgr.register(ModB).expect("register b");
        mgr.register(ModA).expect("register a");
        mgr.init_and_start(&mut reg).expect("start");
        mgr.tick_all(TickNumber(1), &mut reg).expect("tick");
        mgr.stop_all(&mut reg).expect("stop");

        let events = &reg.get::<TraceLog>().expect("trace").0;
        assert_eq!(events, &["start:a", "start:b", "stop:b", "stop:a"]);

        // Cycle detection:
        struct Cyc1;
        impl Module for Cyc1 {
            fn name(&self) -> &'static str {
                "c1"
            }
            fn dependencies(&self) -> &'static [&'static str] {
                &["c2"]
            }
        }
        struct Cyc2;
        impl Module for Cyc2 {
            fn name(&self) -> &'static str {
                "c2"
            }
            fn dependencies(&self) -> &'static [&'static str] {
                &["c1"]
            }
        }
        let mut bad = ModuleManager::new();
        bad.register(Cyc1).expect("c1");
        bad.register(Cyc2).expect("c2");
        assert!(bad.resolve_order().is_err());
    }
}
