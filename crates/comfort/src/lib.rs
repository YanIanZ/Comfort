#![forbid(unsafe_code)]
//! # Comfort Framework (`comfort`)
//!
//! Public developer SDK facade for **Comfort Framework**, powered by **Comfort Engine**.
//!
//! ## Release Feature Profiles (P6)
//! - `minimal` (`--no-default-features --features minimal`): Single-process core, engine,
//!   TCP/UDP transport, WAL storage, and security primitives without the optional database, scripting, and HTTP adapters.
//! - `standard` (*default*): Adds `enet` (reliable UDP + anti-amplification cookies), `http`
//!   (`rustls` HTTPS gateway + loopback admin plane), `sqlite` (bundled WAL SQLite), and `lua`
//!   (capability-sandboxed scripting + out-of-process subprocess isolation).
//! - `extended`: Adds `postgres` (`tokio-postgres`), `luau` (sandboxed Roblox Luau VM), and `wasm`
//!   (`wasmi` capability-sandboxed WebAssembly runtime).
//! - `experimental`: Alias for `extended`.
//!
//! ## Quickstart Example
//!
//! ```
//! use comfort::prelude::*;
//!
//! struct TickCounter(u64);
//!
//! impl Module for TickCounter {
//!     fn name(&self) -> &'static str {
//!         "tick-counter"
//!     }
//!     fn on_tick(&mut self, _tick: TickNumber, _reg: &mut TypedRegistry) -> ComfortResult<()> {
//!         self.0 += 1;
//!         Ok(())
//!     }
//! }
//!
//! let mut engine = ComfortEngine::new(ComfortConfig::default())?;
//! engine.register_module(TickCounter(0))?;
//! engine.state_mut().try_ensure_world(WorldId::parse("SPAWN")?)?;
//! engine.start()?;
//! engine.step_tick(0)?;
//! engine.shutdown()?;
//! # Ok::<(), ComfortError>(())
//! ```

pub use comfort_core as core;
pub use comfort_engine as engine;
pub use comfort_net as net;
pub use comfort_protocol as protocol;
pub use comfort_security as security;
pub use comfort_storage as storage;

#[cfg(feature = "testkit")]
pub use comfort_testkit as testkit;

/// Optional transport, gateway, persistence, and scripting adapters.
pub mod adapters {
    #[cfg(feature = "enet")]
    pub use comfort_adapter_enet as enet;
    #[cfg(feature = "http")]
    pub use comfort_adapter_http as http;
    #[cfg(feature = "lua")]
    pub use comfort_adapter_lua as lua;
    #[cfg(feature = "postgres")]
    pub use comfort_adapter_postgres as postgres;
    #[cfg(feature = "sqlite")]
    pub use comfort_adapter_sqlite as sqlite;
    #[cfg(feature = "wasm")]
    pub use comfort_adapter_wasm as wasm;
}

/// Ergonomic imports for building multiplayer servers with Comfort SDK.
pub mod prelude {
    pub use comfort_core::{
        AccountId, ActivityId, ComfortConfig, ComfortError, ComfortResult, DeploymentConfig,
        ErrorKind, GatewayLimits, IdempotencyKey, ItemId, LogLevel, Module, PlayerId, QuestId,
        SessionId, SlugId, TickNumber, TypedRegistry, VersionToken, WorldId,
    };
    pub use comfort_engine::integrity::{Integrity, IntegrityConfig, Intent};
    pub use comfort_engine::{
        Aabb2D, ActivityPhase, ComfortEngine, CommandContext, CommandRouter, DialogSpec,
        EngineState, GameEvent, Inventory, ItemDef, ItemRegistry, QuestDefinition, TileCell,
        TileFlags, WorldInstance,
    };
    pub use comfort_net::{FramedTcpClient, SessionEnvelope, ShutdownController, WireFrame};
    pub use comfort_security::auth::{
        AuthGuardVault, AuthenticatedPrincipal, PasswordVault, Permission, Role, SecretValue,
    };
    pub use comfort_security::metrics::SentinelMetrics;
    pub use comfort_security::shield::{OperatorShieldOverride, OverloadMode, ShieldEngine};
    pub use comfort_storage::{
        EconomyLedger, KeyValueStore, LedgerReceipt, StorageActor, WalStorage,
    };
}
