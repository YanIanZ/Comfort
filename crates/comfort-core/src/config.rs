//! Typed, validated configuration for Comfort Engine, transports, security, and storage.

use std::net::{IpAddr, SocketAddr};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{ComfortError, ComfortResult};

/// Top-level server configuration with secure, bounded defaults.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ComfortConfig {
    /// Human-readable server instance name.
    pub server_name: String,
    /// Fixed simulation tick configuration.
    pub engine: EngineConfig,
    /// TCP/UDP/ENet transport limits and addresses.
    pub transport: TransportConfig,
    /// HTTPS/HTTP gateway and admin plane configuration.
    pub gateway: GatewayConfig,
    /// Anti-DDoS Shield rate limits and overload watermarks.
    pub shield: ShieldConfig,
    /// World and spatial interest settings.
    pub world: WorldConfig,
    /// Persistence backend configuration.
    pub storage: StorageConfig,
}

impl Default for ComfortConfig {
    fn default() -> Self {
        Self {
            server_name: "comfort-node".to_owned(),
            engine: EngineConfig::default(),
            transport: TransportConfig::default(),
            gateway: GatewayConfig::default(),
            shield: ShieldConfig::default(),
            world: WorldConfig::default(),
            storage: StorageConfig::default(),
        }
    }
}

impl ComfortConfig {
    /// Parses a TOML configuration string and validates all invariants.
    pub fn from_toml_str(raw: &str) -> ComfortResult<Self> {
        let deployment = DeploymentConfig::from_toml_str(raw)?;
        if deployment.resource_budget != ResourceBudgetConfig::default()
            || deployment.gateway_limits != GatewayLimits::default()
            || !deployment.ws_allowed_origins.is_empty()
        {
            return Err(ComfortError::config(
                "custom deployment limits or WebSocket origins require DeploymentConfig::from_toml_str or DeploymentConfig::load_from_path",
            ));
        }
        Ok(deployment.config)
    }

    /// Loads a TOML configuration file from disk, applies `COMFORT_*` environment overrides, and validates.
    pub fn load_from_path(path: impl AsRef<Path>) -> ComfortResult<Self> {
        let content = read_config(path.as_ref())?;
        let mut cfg = Self::from_toml_str(&content)?;
        cfg.apply_env_overrides()?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Applies optional `COMFORT_*` environment variable overrides.
    pub fn apply_env_overrides(&mut self) -> ComfortResult<()> {
        if let Ok(name) = std::env::var("COMFORT_SERVER_NAME") {
            if !name.trim().is_empty() {
                self.server_name = name.trim().to_owned();
            }
        }
        if let Ok(bind) = std::env::var("COMFORT_TCP_BIND") {
            self.transport.tcp_bind = bind
                .parse()
                .map_err(|e| ComfortError::config(format!("invalid COMFORT_TCP_BIND: {e}")))?;
        }
        if let Ok(bind) = std::env::var("COMFORT_UDP_BIND") {
            self.transport.udp_bind = bind
                .parse()
                .map_err(|e| ComfortError::config(format!("invalid COMFORT_UDP_BIND: {e}")))?;
        }
        if let Ok(bind) = std::env::var("COMFORT_HTTPS_BIND") {
            self.gateway.public_bind = bind
                .parse()
                .map_err(|e| ComfortError::config(format!("invalid COMFORT_HTTPS_BIND: {e}")))?;
        }
        if let Ok(bind) = std::env::var("COMFORT_ADMIN_BIND") {
            self.gateway.admin_bind = bind
                .parse()
                .map_err(|e| ComfortError::config(format!("invalid COMFORT_ADMIN_BIND: {e}")))?;
        }
        Ok(())
    }

    /// Validates all safety bounds, capacities, deadlines, and security invariants.
    pub fn validate(&self) -> ComfortResult<()> {
        self.validate_with_limits(&ResourceBudgetConfig::default(), GatewayLimits::default())
    }

    fn validate_with_limits(
        &self,
        resource_budget: &ResourceBudgetConfig,
        gateway_limits: GatewayLimits,
    ) -> ComfortResult<()> {
        if self.server_name.trim().is_empty() || self.server_name.len() > 64 {
            return Err(ComfortError::config(
                "server_name must be 1..=64 characters",
            ));
        }
        if self.engine.tick_rate_hz == 0 || self.engine.tick_rate_hz > 240 {
            return Err(ComfortError::config("engine.tick_rate_hz must be 1..=240"));
        }
        if self.engine.max_commands_per_tick == 0 {
            return Err(ComfortError::config(
                "engine.max_commands_per_tick must be > 0",
            ));
        }
        if self.transport.max_connections == 0 || self.transport.max_connections > 200_000 {
            return Err(ComfortError::config(
                "transport.max_connections must be 1..=200000",
            ));
        }
        if self.transport.max_frame_bytes < 64 || self.transport.max_frame_bytes > 4 * 1024 * 1024 {
            return Err(ComfortError::config(
                "transport.max_frame_bytes must be 64..=4194304",
            ));
        }
        if self.transport.session_queue_capacity == 0 {
            return Err(ComfortError::config(
                "transport.session_queue_capacity must be > 0",
            ));
        }
        if self.gateway.max_body_bytes == 0 || self.gateway.max_body_bytes > 16 * 1024 * 1024 {
            return Err(ComfortError::config(
                "gateway.max_body_bytes must be 1..=16777216",
            ));
        }
        gateway_limits.validate()?;
        if self.gateway.max_header_bytes < 1024 || self.gateway.max_header_bytes > 65_536 {
            return Err(ComfortError::config(
                "gateway.max_header_bytes must be 1024..=65536",
            ));
        }
        if !self.gateway.admin_bind.ip().is_loopback() && !self.gateway.allow_non_loopback_admin {
            return Err(ComfortError::config(
                "gateway.admin_bind must bind loopback (127.0.0.1 / ::1) unless allow_non_loopback_admin is explicitly enabled",
            ));
        }
        if self.shield.per_ip_rps == 0
            || self.shield.per_subnet_rps == 0
            || self.shield.pre_auth_global_rps == 0
            || self.shield.max_connections_per_ip == 0
            || self.shield.per_ip_burst < 2
            || self.shield.per_subnet_burst < 2
        {
            return Err(ComfortError::config(
                "Shield rates and connection quotas must be positive and bursts must allow a two-token handshake",
            ));
        }
        if self.transport.idle_timeout_ms == 0
            || self.gateway.handshake_timeout_ms == 0
            || self.gateway.request_timeout_ms == 0
            || self.gateway.idle_timeout_ms == 0
        {
            return Err(ComfortError::config(
                "transport and gateway deadlines must be positive",
            ));
        }
        if self.shield.limiter_table_capacity < 64 {
            return Err(ComfortError::config(
                "shield.limiter_table_capacity must be >= 64",
            ));
        }
        if self.shield.overload_exit_utilization_pct >= self.shield.overload_enter_utilization_pct
            || self.shield.overload_enter_utilization_pct > 100
        {
            return Err(ComfortError::config(
                "shield hysteresis requires overload_exit_utilization_pct < overload_enter_utilization_pct <= 100",
            ));
        }
        self.world.validate_geometry()?;
        resource_budget.validate()?;
        let estimated_mib = self.estimate_admission_memory_mib(resource_budget, gateway_limits);
        if estimated_mib > resource_budget.max_deployment_memory_mib {
            return Err(ComfortError::config(format!(
                "configured worst-case admission buffers ({estimated_mib} MiB) exceed resource_budget.max_deployment_memory_mib ({} MiB)",
                resource_budget.max_deployment_memory_mib
            )));
        }
        Ok(())
    }

    /// Estimates configured request, WebSocket, password hashing and transport frame allowances
    /// in MiB. This estimate covers selected admission buffers.
    pub fn estimated_worst_case_memory_mib(&self) -> usize {
        self.estimate_admission_memory_mib(
            &ResourceBudgetConfig::default(),
            GatewayLimits::default(),
        )
    }

    fn estimate_admission_memory_mib(
        &self,
        resource_budget: &ResourceBudgetConfig,
        gateway_limits: GatewayLimits,
    ) -> usize {
        let http_bytes = self.gateway.max_concurrent_requests.saturating_mul(
            self.gateway
                .max_body_bytes
                .saturating_add(self.gateway.max_header_bytes),
        );
        let ws_bytes = gateway_limits
            .max_websocket_connections
            .saturating_mul(self.gateway.max_ws_frame_bytes);
        let transport_bytes = self.transport.queued_frame_budget_bytes();
        let password_bytes = resource_budget
            .max_concurrent_password_ops
            .saturating_mul(19_456 * 1024);
        let total_bytes = http_bytes
            .saturating_add(ws_bytes)
            .saturating_add(transport_bytes)
            .saturating_add(password_bytes);
        total_bytes.div_ceil(1024 * 1024)
    }
}

fn read_config(path: &Path) -> ComfortResult<String> {
    use std::io::Read;
    let mut content = String::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(1_048_577).read_to_string(&mut content))
        .map_err(|err| {
            ComfortError::config(format!("failed to read config {}: {err}", path.display()))
        })?;
    if content.len() > 1_048_576 {
        return Err(ComfortError::limit_exceeded("configuration exceeds 1 MiB"));
    }
    Ok(content)
}

/// A server configuration together with the additional resource and gateway limits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DeploymentConfig {
    /// Base server configuration, available to existing application integrations.
    pub config: ComfortConfig,
    /// Limits for deployment resources including worlds and hashing.
    pub resource_budget: ResourceBudgetConfig,
    /// Limits for buffered responses and simultaneous WebSocket upgrades.
    pub gateway_limits: GatewayLimits,
    /// Explicit browser origins for WebSocket upgrades; empty permits only Origin-less clients.
    pub ws_allowed_origins: Vec<String>,
}

impl From<ComfortConfig> for DeploymentConfig {
    fn from(config: ComfortConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }
}

impl DeploymentConfig {
    /// Parses and validates a deployment file with optional resource and gateway limits.
    ///
    /// ```
    /// use comfort_core::DeploymentConfig;
    /// let cfg = DeploymentConfig::from_toml_str("[resource_budget]\nmax_worlds = 8")?;
    /// assert_eq!(cfg.resource_budget.max_worlds, 8);
    /// # Ok::<(), comfort_core::ComfortError>(())
    /// ```
    pub fn from_toml_str(raw: &str) -> ComfortResult<Self> {
        fn invalid_toml(err: toml::de::Error) -> ComfortError {
            ComfortError::config(format!("invalid TOML at byte range {:?}", err.span()))
        }

        if raw.len() > 1_048_576 {
            return Err(ComfortError::limit_exceeded("configuration exceeds 1 MiB"));
        }
        let mut root: toml::Table = toml::from_str(raw).map_err(invalid_toml)?;
        let resource_budget = root
            .remove("resource_budget")
            .unwrap_or_else(|| toml::Value::Table(toml::Table::new()))
            .try_into()
            .map_err(invalid_toml)?;
        let mut gateway_limits = toml::Table::new();
        let mut ws_allowed_origins = Vec::new();
        if let Some(gateway) = root.get_mut("gateway").and_then(toml::Value::as_table_mut) {
            if let Some(value) = gateway.remove("ws_allowed_origins") {
                ws_allowed_origins = value.try_into().map_err(invalid_toml)?;
            }
            for key in ["max_response_body_bytes", "max_websocket_connections"] {
                if let Some(value) = gateway.remove(key) {
                    gateway_limits.insert(key.to_owned(), value);
                }
            }
        }
        let deployment = Self {
            config: toml::Value::Table(root).try_into().map_err(invalid_toml)?,
            resource_budget,
            gateway_limits: toml::Value::Table(gateway_limits)
                .try_into()
                .map_err(invalid_toml)?,
            ws_allowed_origins,
        };
        deployment.validate()?;
        Ok(deployment)
    }

    /// Loads and validates a deployment configuration after applying `COMFORT_*` overrides.
    pub fn load_from_path(path: impl AsRef<Path>) -> ComfortResult<Self> {
        let mut deployment = Self::from_toml_str(&read_config(path.as_ref())?)?;
        deployment.config.apply_env_overrides()?;
        deployment.validate()?;
        Ok(deployment)
    }

    /// Validates the base configuration and explicitly chosen limits together.
    pub fn validate(&self) -> ComfortResult<()> {
        self.config
            .validate_with_limits(&self.resource_budget, self.gateway_limits)
    }
}

/// Additional configured limits for HTTP response buffering and WebSocket upgrades.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(default, deny_unknown_fields)]
pub struct GatewayLimits {
    /// Maximum buffered HTTP response body size in bytes.
    pub max_response_body_bytes: usize,
    /// Maximum simultaneous upgraded WebSocket connections.
    pub max_websocket_connections: usize,
}

impl Default for GatewayLimits {
    fn default() -> Self {
        Self {
            max_response_body_bytes: 1_048_576,
            max_websocket_connections: 512,
        }
    }
}

impl GatewayLimits {
    /// Validates response and upgrade limits before starting a listener.
    pub fn validate(&self) -> ComfortResult<()> {
        if self.max_response_body_bytes == 0 || self.max_response_body_bytes > 16 * 1024 * 1024 {
            return Err(ComfortError::config(
                "gateway.max_response_body_bytes must be 1..=16777216",
            ));
        }
        if self.max_websocket_connections == 0 || self.max_websocket_connections > 65_536 {
            return Err(ComfortError::config(
                "gateway.max_websocket_connections must be 1..=65536",
            ));
        }
        Ok(())
    }
}

/// Authoritative simulation loop parameters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EngineConfig {
    /// Simulation ticks per second (default: `20` Hz = 50 ms/tick).
    pub tick_rate_hz: u32,
    /// Maximum inbound player/system commands drained per tick.
    pub max_commands_per_tick: usize,
    /// Maximum graceful shutdown drain window in milliseconds.
    pub shutdown_timeout_ms: u64,
    /// Bounded ring-buffer capacity for structured logs.
    pub log_buffer_capacity: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            tick_rate_hz: 20,
            max_commands_per_tick: 4096,
            shutdown_timeout_ms: 5000,
            log_buffer_capacity: 2048,
        }
    }
}

/// Transport bind addresses and frame/queue limits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TransportConfig {
    /// Generic TCP transport bind address.
    pub tcp_bind: SocketAddr,
    /// Generic UDP / ENet transport bind address.
    pub udp_bind: SocketAddr,
    /// Hard cap on simultaneous active sessions.
    pub max_connections: usize,
    /// Maximum wire frame payload size in bytes.
    pub max_frame_bytes: usize,
    /// Per-session bounded inbound/outbound queue depth.
    pub session_queue_capacity: usize,
    /// Per-tick fairness quantum (maximum frames drained per session per tick).
    pub fair_quantum_frames: usize,
    /// Idle session timeout in milliseconds.
    pub idle_timeout_ms: u64,
}

impl TransportConfig {
    /// Shared inbound and outbound frame queue allowance, including per-frame storage charges.
    /// Capacity is based on 256 bytes per configured session slot and permits one maximum-size
    /// frame even in small deployments.
    pub fn queued_frame_budget_bytes(&self) -> usize {
        self.max_connections
            .max(1)
            .saturating_mul(self.session_queue_capacity.max(1))
            .saturating_mul(256)
            .max(self.max_frame_bytes.saturating_add(128))
    }
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self {
            tcp_bind: SocketAddr::from(([127, 0, 0, 1], 17091)),
            udp_bind: SocketAddr::from(([127, 0, 0, 1], 17091)),
            max_connections: 2048,
            max_frame_bytes: 65_536,
            session_queue_capacity: 128,
            fair_quantum_frames: 16,
            idle_timeout_ms: 30_000,
        }
    }
}

/// HTTPS/HTTP gateway and management plane configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GatewayConfig {
    /// Public HTTP/HTTPS bind address.
    pub public_bind: SocketAddr,
    /// Management/metrics API bind address (loopback by default).
    pub admin_bind: SocketAddr,
    /// Explicit safety opt-in required to bind `admin_bind` to a non-loopback IP.
    pub allow_non_loopback_admin: bool,
    /// Maximum HTTP request header block size in bytes.
    pub max_header_bytes: usize,
    /// Maximum HTTP header count.
    pub max_headers: usize,
    /// Maximum HTTP request body size in bytes.
    pub max_body_bytes: usize,
    /// Maximum WebSocket frame payload size in bytes.
    pub max_ws_frame_bytes: usize,
    /// Upper limit for public connections and, independently, in-flight requests.
    pub max_concurrent_requests: usize,
    /// TLS handshake deadline in milliseconds.
    pub handshake_timeout_ms: u64,
    /// Request read/write deadline in milliseconds.
    pub request_timeout_ms: u64,
    /// Keep-alive idle timeout in milliseconds.
    pub idle_timeout_ms: u64,
    /// Enable `Strict-Transport-Security` header (opt-in after HTTPS verification).
    pub enable_hsts: bool,
    /// Allow TLS 1.2 in addition to TLS 1.3.
    pub allow_tls12: bool,
    /// Optional PEM certificate chain path.
    pub tls_cert_path: Option<String>,
    /// Optional PEM private key path.
    pub tls_key_path: Option<String>,
    /// Trusted reverse-proxy IP/CIDR strings (e.g. `127.0.0.1/32`). Empty = trust no proxy headers.
    pub trusted_proxies: Vec<String>,
    /// Allowed CORS origins (empty = same-origin only / deny cross-origin credentials).
    pub cors_allowed_origins: Vec<String>,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            public_bind: SocketAddr::from(([127, 0, 0, 1], 8443)),
            admin_bind: SocketAddr::from((IpAddr::from([127, 0, 0, 1]), 9100)),
            allow_non_loopback_admin: false,
            max_header_bytes: 16_384,
            max_headers: 64,
            max_body_bytes: 262_144,
            max_ws_frame_bytes: 65_536,
            max_concurrent_requests: 1024,
            handshake_timeout_ms: 5_000,
            request_timeout_ms: 10_000,
            idle_timeout_ms: 15_000,
            enable_hsts: false,
            allow_tls12: false,
            tls_cert_path: None,
            tls_key_path: None,
            trusted_proxies: Vec::new(),
            cors_allowed_origins: Vec::new(),
        }
    }
}

/// Anti-DDoS Shield rate limits, NAT subnet budgets, and hysteresis thresholds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShieldConfig {
    /// Bounded maximum entries in per-source rate-limiter table (prevents RAM exhaustion).
    pub limiter_table_capacity: usize,
    /// Entry idle TTL in milliseconds before automatic reclamation.
    pub entry_ttl_ms: u64,
    /// Per-IP token refill rate per second.
    pub per_ip_rps: u32,
    /// Per-IP token burst capacity.
    pub per_ip_burst: u32,
    /// Per-subnet (IPv4 `/24` or IPv6 `/64`) aggregate RPS to accommodate shared NAT fairly.
    pub per_subnet_rps: u32,
    /// Per-subnet burst capacity.
    pub per_subnet_burst: u32,
    /// Global pre-authentication admission budget per second.
    pub pre_auth_global_rps: u32,
    /// Maximum concurrent active connections permitted from a single source IP (NAT-friendly default: 16).
    pub max_connections_per_ip: u32,
    /// Utilization percentage (`1..=100`) at which overload shedding activates.
    pub overload_enter_utilization_pct: u8,
    /// Utilization percentage (`0..100`) below which overload shedding clears (hysteresis).
    pub overload_exit_utilization_pct: u8,
}

impl Default for ShieldConfig {
    fn default() -> Self {
        Self {
            limiter_table_capacity: 16_384,
            entry_ttl_ms: 60_000,
            per_ip_rps: 60,
            per_ip_burst: 120,
            per_subnet_rps: 300,
            per_subnet_burst: 600,
            pre_auth_global_rps: 500,
            max_connections_per_ip: 16,
            overload_enter_utilization_pct: 85,
            overload_exit_utilization_pct: 70,
        }
    }
}

/// World and spatial interest configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorldConfig {
    /// Width/height of each square chunk in tiles.
    pub chunk_size: u16,
    /// Default world width in chunks.
    pub default_width_chunks: u16,
    /// Default world height in chunks.
    pub default_height_chunks: u16,
    /// Spatial interest radius in chunks around an observer.
    pub interest_radius_chunks: u16,
    /// Default player inventory slot count.
    pub default_inventory_slots: usize,
}

impl WorldConfig {
    /// Checks allocation and observer search limits before materializing a world.
    pub fn validate_geometry(&self) -> ComfortResult<()> {
        let chunks = u64::from(self.default_width_chunks) * u64::from(self.default_height_chunks);
        let edge = u64::from(self.chunk_size);
        if !(1..=128).contains(&edge)
            || !(1..=65536).contains(&chunks)
            || chunks * edge * edge > 1_048_576
            || self.interest_radius_chunks > 64
        {
            return Err(ComfortError::config(
                "world geometry exceeds chunk, tile or observer bounds",
            ));
        }
        Ok(())
    }
}

impl Default for WorldConfig {
    fn default() -> Self {
        Self {
            chunk_size: 16,
            default_width_chunks: 8,
            default_height_chunks: 4,
            interest_radius_chunks: 2,
            default_inventory_slots: 36,
        }
    }
}

/// Persistence backend configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StorageConfig {
    /// Backend selector (`memory`, `wal`, `sqlite`, `postgres`).
    pub backend: String,
    /// Local file path for `wal` or `sqlite` backends.
    pub path: Option<String>,
    /// Maximum queued background persistence operations.
    pub max_pending_ops: usize,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            backend: "memory".to_owned(),
            path: None,
            max_pending_ops: 2048,
        }
    }
}

/// Deployment-wide memory, world, session, and password-hashing resource caps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResourceBudgetConfig {
    /// Ceiling for the admission buffer allowance estimated during configuration validation.
    pub max_deployment_memory_mib: usize,
    /// Maximum concurrent Argon2id password hash/verify executions.
    pub max_concurrent_password_ops: usize,
    /// Maximum active authentication vault sessions across the deployment.
    pub max_auth_sessions: usize,
    /// Maximum loaded world instances in a single engine process.
    pub max_worlds: usize,
    /// Maximum concurrent players permitted in a single world instance.
    pub max_players_per_world: usize,
}

impl Default for ResourceBudgetConfig {
    fn default() -> Self {
        Self {
            max_deployment_memory_mib: 1024,
            max_concurrent_password_ops: 8,
            max_auth_sessions: 16_384,
            max_worlds: 512,
            max_players_per_world: 1024,
        }
    }
}

impl ResourceBudgetConfig {
    /// Validates deployment-wide resource budget bounds.
    pub fn validate(&self) -> ComfortResult<()> {
        if self.max_deployment_memory_mib < 16 || self.max_deployment_memory_mib > 262_144 {
            return Err(ComfortError::config(
                "resource_budget.max_deployment_memory_mib must be 16..=262144",
            ));
        }
        if self.max_concurrent_password_ops == 0 || self.max_concurrent_password_ops > 256 {
            return Err(ComfortError::config(
                "resource_budget.max_concurrent_password_ops must be 1..=256",
            ));
        }
        if self.max_auth_sessions < 64 || self.max_auth_sessions > 1_000_000 {
            return Err(ComfortError::config(
                "resource_budget.max_auth_sessions must be 64..=1000000",
            ));
        }
        if self.max_worlds == 0 || self.max_worlds > 65_536 {
            return Err(ComfortError::config(
                "resource_budget.max_worlds must be 1..=65536",
            ));
        }
        if self.max_players_per_world == 0 || self.max_players_per_world > 65_536 {
            return Err(ComfortError::config(
                "resource_budget.max_players_per_world must be 1..=65536",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod listener_tests {
    use super::*;
    #[test]
    fn unknown_security_fields_fail_without_echoing_secrets() {
        for raw in [
            "[shield]\nper_ip_rpz=10",
            "[gateway]\nunknown='sensitive-value'",
            "unknown=1",
        ] {
            let err = DeploymentConfig::from_toml_str(raw).unwrap_err();
            assert!(!err.to_string().contains("sensitive-value"));
        }
    }

    #[test]
    fn admission_requires_two_tokens_even_on_an_empty_listener() {
        let mut config = ComfortConfig::default();
        config.shield.per_ip_burst = 1;
        assert!(config.validate().is_err());
        config.shield.per_ip_burst = 2;
        config.shield.per_subnet_burst = 1;
        assert!(config.validate().is_err());
        config.shield.per_subnet_burst = 2;
        assert!(config.validate().is_ok());
    }
}
