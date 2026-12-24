//! C2 Authoritative simulation runtime integrating configuration, modules, transport fairness,
//! Shield overload hysteresis, world management, Sentinel metrics, and graceful shutdown.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use comfort_core::{
    BoundedLogger, ComfortConfig, ComfortError, ComfortResult, LogLevel, Module, ModuleManager,
    PlayerId, SessionId, TickNumber, TypedRegistry, WorldId,
};
use comfort_net::{SessionEnvelope, ShutdownController, TransportHub};
use comfort_security::metrics::SentinelMetrics;
use comfort_security::shield::ShieldEngine;

use crate::gameplay::{
    ActivityPhase, CommandRouter, EventBus, GameEvent, QuestTracker, ScheduledActivity,
};
use crate::inventory::{Inventory, ItemRegistry};
use crate::world::{Aabb2D, WorldInstance};

/// Live in-world player session state managed by [`ComfortEngine`].
#[derive(Clone, Debug)]
pub struct PlayerEntity {
    /// Player entity ID.
    pub id: PlayerId,
    /// Bound network session ID.
    pub session_id: SessionId,
    /// Current world ID.
    pub world_id: WorldId,
    /// Bounding box & position in tile coordinates.
    pub body: Aabb2D,
    /// Player inventory.
    pub inventory: Inventory,
}

/// Summary statistics returned by a single authoritative [`ComfortEngine::step_tick`] invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickReport {
    /// Executed tick number.
    pub tick: TickNumber,
    /// Inbound transport frames processed during this tick.
    pub frames_processed: usize,
    /// Gameplay events emitted during this tick.
    pub events_emitted: usize,
    /// Wall-clock execution duration in microseconds.
    pub duration_us: u64,
}

/// Frame handler callback registered by downstream game servers.
pub type FrameHandlerFn =
    Box<dyn FnMut(&mut EngineState, SessionEnvelope) -> ComfortResult<()> + Send + Sync + 'static>;

/// Authoritative mutable domain state accessible inside tick modules and frame handlers.
#[derive(Debug)]
pub struct EngineState {
    /// Validated engine configuration.
    pub config: ComfortConfig,
    /// Current simulation tick counter.
    pub current_tick: TickNumber,
    /// Explicit typed resource registry (no global singletons).
    pub registry: TypedRegistry,
    /// Registered item definitions.
    pub items: ItemRegistry,
    /// Loaded worlds indexed by [`WorldId`].
    pub worlds: HashMap<WorldId, WorldInstance>,
    /// Connected player entities indexed by [`PlayerId`].
    pub players: HashMap<PlayerId, PlayerEntity>,
    /// Typed slash-command router.
    pub commands: CommandRouter,
    /// Bounded per-tick event bus.
    pub events: EventBus,
    /// Quest progression tracker.
    pub quests: QuestTracker,
    /// Active scheduled world/server activities.
    pub activities: Vec<ScheduledActivity>,
    next_player_raw: u64,
}

impl EngineState {
    /// Ensures world `world_id` is loaded (creating a default chunked world if absent).
    pub fn ensure_world(&mut self, world_id: WorldId) -> &mut WorldInstance {
        let cfg = self.config.world.clone();
        self.worlds
            .entry(world_id.clone())
            .or_insert_with(|| WorldInstance::new(world_id, &cfg))
    }

    /// Ensures world `world_id` is loaded while enforcing `resource_budget.max_worlds`.
    pub fn try_ensure_world(&mut self, world_id: WorldId) -> ComfortResult<&mut WorldInstance> {
        if !self.worlds.contains_key(&world_id)
            && self.worlds.len() >= self.config.resource_budget.max_worlds
        {
            return Err(ComfortError::limit_exceeded(format!(
                "deployment max_worlds budget ({}) reached",
                self.config.resource_budget.max_worlds
            )));
        }
        Ok(self.ensure_world(world_id))
    }

    /// Spawns an authenticated player entity into `world_id` at `(x, y)` and updates spatial interest.
    pub fn spawn_player(
        &mut self,
        session_id: SessionId,
        world_id: WorldId,
        x: f32,
        y: f32,
    ) -> ComfortResult<PlayerId> {
        let max_per_world = self.config.resource_budget.max_players_per_world;
        let current_in_world = self
            .players
            .values()
            .filter(|p| p.world_id == world_id)
            .count();
        if current_in_world >= max_per_world {
            return Err(ComfortError::limit_exceeded(format!(
                "world '{}' reached max_players_per_world budget ({max_per_world})",
                world_id.as_str()
            )));
        }
        let body = Aabb2D::new(x, y, 0.8, 1.8)?;
        let inv = Inventory::new(self.config.world.default_inventory_slots)?;
        let id = PlayerId::from_raw_unchecked(self.next_player_raw);
        self.next_player_raw += 1;

        let world = self.try_ensure_world(world_id.clone())?;
        if world.intersects_solid(body) {
            return Err(ComfortError::validation(
                "spawn coordinates intersect solid terrain or world bounds",
            ));
        }
        world.interest_mut().upsert_player(id, body.x, body.y);

        self.players.insert(
            id,
            PlayerEntity {
                id,
                session_id,
                world_id: world_id.clone(),
                body,
                inventory: inv,
            },
        );
        let _ = self.events.publish(GameEvent::PlayerJoinedWorld {
            player_id: id,
            world_id,
        });
        Ok(id)
    }

    /// Moves `player_id` by `(dx, dy)` using swept AABB collision and updates the spatial interest grid.
    pub fn move_player(
        &mut self,
        player_id: PlayerId,
        dx: f32,
        dy: f32,
    ) -> ComfortResult<(Aabb2D, bool)> {
        let (world_id, old_body) = {
            let p = self
                .players
                .get(&player_id)
                .ok_or_else(|| ComfortError::not_found("player not found"))?;
            (p.world_id.clone(), p.body)
        };
        let (new_body, collided) = {
            let world = self
                .worlds
                .get_mut(&world_id)
                .ok_or_else(|| ComfortError::not_found("world not loaded"))?;
            let res = world.move_and_collide(old_body, dx, dy)?;
            world
                .interest_mut()
                .upsert_player(player_id, res.0.x, res.0.y);
            res
        };
        if let Some(p) = self.players.get_mut(&player_id) {
            p.body = new_body;
        }
        let _ = self.events.publish(GameEvent::PlayerMoved {
            player_id,
            world_id,
            x: new_body.x,
            y: new_body.y,
        });
        Ok((new_body, collided))
    }
}

/// Primary Comfort Engine orchestrator owning modules, state, transport, security, and observability.
pub struct ComfortEngine {
    state: EngineState,
    modules: ModuleManager,
    transport: TransportHub,
    shield: Arc<ShieldEngine>,
    metrics: Arc<SentinelMetrics>,
    logger: Arc<BoundedLogger>,
    shutdown: ShutdownController,
    frame_handler: Option<FrameHandlerFn>,
    started: bool,
}

impl std::fmt::Debug for ComfortEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ComfortEngine")
            .field("server_name", &self.state.config.server_name)
            .field("tick", &self.state.current_tick)
            .field("started", &self.started)
            .finish()
    }
}

impl ComfortEngine {
    /// Constructs and validates a new [`ComfortEngine`] instance.
    pub fn new(config: ComfortConfig) -> ComfortResult<Self> {
        config.validate()?;
        let logger = Arc::new(BoundedLogger::new(
            config.engine.log_buffer_capacity,
            LogLevel::Info,
            500,
        ));
        let transport =
            TransportHub::from_config(&config.transport, config.shield.max_connections_per_ip);
        let shield = Arc::new(ShieldEngine::new(config.shield.clone(), 0));
        let metrics = Arc::new(SentinelMetrics::new());

        Ok(Self {
            state: EngineState {
                config,
                current_tick: TickNumber(0),
                registry: TypedRegistry::new(),
                items: ItemRegistry::new(),
                worlds: HashMap::new(),
                players: HashMap::new(),
                commands: CommandRouter::new(),
                events: EventBus::new(8192),
                quests: QuestTracker::new(),
                activities: Vec::new(),
                next_player_raw: 1,
            },
            modules: ModuleManager::new(),
            transport,
            shield,
            metrics,
            logger,
            shutdown: ShutdownController::new(),
            frame_handler: None,
            started: false,
        })
    }

    /// Registers a lifecycle [`Module`].
    pub fn register_module<M: Module + 'static>(&mut self, module: M) -> ComfortResult<()> {
        self.modules.register(module)
    }

    /// Installs a custom transport frame handler invoked for each fair-scheduled inbound frame.
    pub fn set_frame_handler<F>(&mut self, handler: F)
    where
        F: FnMut(&mut EngineState, SessionEnvelope) -> ComfortResult<()> + Send + Sync + 'static,
    {
        self.frame_handler = Some(Box::new(handler));
    }

    /// Mutable access to [`EngineState`] for bootstrapping worlds, items, quests, and commands.
    pub fn state_mut(&mut self) -> &mut EngineState {
        &mut self.state
    }

    /// Immutable access to [`EngineState`].
    pub fn state(&self) -> &EngineState {
        &self.state
    }

    /// Shared [`TransportHub`].
    pub fn transport(&self) -> &TransportHub {
        &self.transport
    }

    /// Shared [`ShieldEngine`].
    pub fn shield(&self) -> &Arc<ShieldEngine> {
        &self.shield
    }

    /// Shared [`SentinelMetrics`].
    pub fn metrics(&self) -> &Arc<SentinelMetrics> {
        &self.metrics
    }

    /// Shared [`BoundedLogger`].
    pub fn logger(&self) -> &Arc<BoundedLogger> {
        &self.logger
    }

    /// Cloneable [`ShutdownController`] for cooperative cancellation.
    pub fn shutdown_controller(&self) -> ShutdownController {
        self.shutdown.clone()
    }

    /// Initializes and starts all registered modules in topological dependency order.
    pub fn start(&mut self) -> ComfortResult<()> {
        if self.started {
            return Ok(());
        }
        self.modules.init_and_start(&mut self.state.registry)?;
        self.started = true;
        self.metrics.set_ready(true);
        self.logger.log(
            0,
            LogLevel::Info,
            "engine",
            "Comfort Engine started",
            &[("server", &self.state.config.server_name)],
        );
        Ok(())
    }

    /// Executes one deterministic simulation tick:
    /// 1. Updates Shield overload hysteresis from transport utilization
    /// 2. Polls up to `max_commands_per_tick` fair-scheduled transport frames
    /// 3. Advances scheduled activities and registered modules
    /// 4. Records tick duration metrics in Sentinel
    pub fn step_tick(&mut self, now_ms: u64) -> ComfortResult<TickReport> {
        if !self.started {
            self.start()?;
        }
        let t0 = Instant::now();
        let tick = self.state.current_tick;

        let util = self.transport.utilization_pct();
        self.shield.update_utilization(util);

        let batch = self
            .transport
            .poll_fair_inbound(self.state.config.engine.max_commands_per_tick);
        let frames_processed = batch.len();

        if let Some(handler) = self.frame_handler.as_mut() {
            for env in batch {
                if let Err(err) = (handler)(&mut self.state, env) {
                    self.metrics.record_error(err.kind());
                }
            }
        }

        // Advance scheduled activities:
        let mut transitions = Vec::new();
        for act in &mut self.state.activities {
            if let Some(new_phase) = act.advance(tick) {
                let phase_name = match new_phase {
                    ActivityPhase::Warmup => "warmup",
                    ActivityPhase::Active => "active",
                    ActivityPhase::Completed => "completed",
                };
                transitions.push((act.id.clone(), phase_name.to_owned()));
            }
        }
        for (activity_id, phase) in transitions {
            let _ = self
                .state
                .events
                .publish(GameEvent::ActivityPhaseChanged { activity_id, phase });
        }

        self.modules.tick_all(tick, &mut self.state.registry)?;

        let emitted = self.state.events.len();
        let t_metrics = self.transport.metrics();
        self.metrics
            .set_active_connections(t_metrics.active_sessions as u64);
        self.metrics.set_queue_depth(emitted as u64);

        let _ = self.transport.reap_idle(now_ms);
        self.state.current_tick = tick.next();

        let duration_us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(u64::MAX);
        self.metrics.observe_tick_duration_us(duration_us);

        Ok(TickReport {
            tick,
            frames_processed,
            events_emitted: emitted,
            duration_us,
        })
    }

    /// Runs the fixed-timestep authoritative loop until [`ShutdownController::trigger`] is invoked,
    /// then performs graceful reverse-order module shutdown.
    pub async fn run_until_shutdown(&mut self) -> ComfortResult<()> {
        self.start()?;
        let interval_ms = (1000 / self.state.config.engine.tick_rate_hz.max(1)).max(1);
        let mut ticker = tokio::time::interval(Duration::from_millis(u64::from(interval_ms)));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let mut shutdown_rx = self.shutdown.clone();
        let start_instant = Instant::now();

        loop {
            tokio::select! {
                biased;
                () = shutdown_rx.cancelled() => break,
                _ = ticker.tick() => {
                    let elapsed_ms = u64::try_from(start_instant.elapsed().as_millis()).unwrap_or(0);
                    self.step_tick(elapsed_ms)?;
                    // Clear consumed tick events after module processing:
                    let _ = self.state.events.drain();
                }
            }
        }
        self.shutdown()
    }

    /// Stops all modules in reverse dependency order and marks readiness `false`.
    pub fn shutdown(&mut self) -> ComfortResult<()> {
        self.metrics.set_ready(false);
        self.shutdown.trigger();
        if self.started {
            self.started = false;
            self.modules.stop_all(&mut self.state.registry)?;
        }
        Ok(())
    }
}
