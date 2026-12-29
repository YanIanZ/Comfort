//! C2 Authoritative simulation runtime integrating configuration, modules, transport fairness,
//! Shield overload hysteresis, world management, Sentinel metrics, and graceful shutdown.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use comfort_core::{
    ActivityId, BoundedLogger, ComfortConfig, ComfortError, ComfortResult, DeploymentConfig,
    LogLevel, Module, ModuleManager, PlayerId, ResourceBudgetConfig, SessionId, TickNumber,
    TypedRegistry, WorldId,
};
use comfort_net::{SessionEnvelope, ShutdownController, TransportHub};
use comfort_security::metrics::{SecurityEvent, SentinelMetrics};
use comfort_security::shield::{DefenseState, PressureSample, ShieldEngine};

use crate::gameplay::{
    ActivityPhase, CommandRouter, EventBus, GameEvent, QuestTracker, ScheduledActivity,
};
use crate::integrity::{Action, ActionTable, Context, Integrity, Intent};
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

/// Explicit runtime lifecycle phase of a [`ComfortEngine`].
///
/// Transitions are deterministic:
/// `Created -> Starting -> Running -> Stopping -> Stopped`.
/// A failed start rolls back to `Created`; a failed stop still reaches `Stopped`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnginePhase {
    /// Constructed and configured, modules not yet initialized.
    Created,
    /// Modules are being initialized and started.
    Starting,
    /// Tick loop may run; modules are `Running`.
    Running,
    /// Reverse-order module shutdown in progress.
    Stopping,
    /// Shutdown completed; no further ticks are accepted until a new engine is built.
    Stopped,
}

/// Snapshot of framework diagnostics for health reporting and operational visibility.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineDiagnostics {
    /// Current lifecycle phase.
    pub phase: EnginePhase,
    /// Configured server name.
    pub server_name: String,
    /// Current simulation tick.
    pub tick: TickNumber,
    /// Number of registered modules.
    pub modules_registered: usize,
    /// Number of resources in the instance-owned typed registry.
    pub registry_resources: usize,
    /// Active transport sessions.
    pub active_sessions: usize,
    /// Authenticated transport sessions.
    pub authenticated_sessions: usize,
    /// Total sessions accepted over the engine lifetime.
    pub accepted_sessions_total: u64,
    /// Total connection attempts rejected by quotas or admission.
    pub rejected_sessions_total: u64,
    /// Bytes currently charged to the shared transport frame queues.
    pub queued_frame_bytes: usize,
    /// Loaded worlds.
    pub worlds_loaded: usize,
    /// Live players.
    pub players_online: usize,
    /// Readiness flag matching [`SentinelMetrics::is_ready`] and [`EnginePhase::Running`].
    pub ready: bool,
}

/// Upper bound on worker threads used by parallel world stepping (A2).
const MAX_PARALLEL_WORKERS: usize = 8;
/// Minimum batch size before paying parallel dispatch overhead (A2).
const PARALLEL_THRESHOLD: usize = 16;
/// Maximum worlds assigned to one worker task per dispatch (A2 per-world budget).
const MAX_WORLDS_PER_TASK: usize = 32;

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
    /// Gameplay policy and bounded violation history.
    pub integrity: Integrity,
    pub(crate) actions: ActionTable,
    next_player_raw: u64,
    resource_budget: ResourceBudgetConfig,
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
            && self.worlds.len() >= self.resource_budget.max_worlds
        {
            return Err(ComfortError::limit_exceeded(format!(
                "deployment max_worlds budget ({}) reached",
                self.resource_budget.max_worlds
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
        let max_per_world = self.resource_budget.max_players_per_world;
        // Total population is an upper bound, even if public player state
        // was edited by a module. Avoid quadratic scans during a cold ramp.
        if self.players.len() >= max_per_world
            && self
                .players
                .values()
                .filter(|p| p.world_id == world_id)
                .take(max_per_world)
                .count()
                >= max_per_world
        {
            return Err(ComfortError::limit_exceeded(format!(
                "world '{}' reached max_players_per_world budget ({max_per_world})",
                world_id.as_str()
            )));
        }
        let body = Aabb2D::new(x, y, 0.8, 1.8)?;
        let inv = Inventory::new(self.config.world.default_inventory_slots)?;
        let id = PlayerId::from_raw_unchecked(self.next_player_raw);
        self.next_player_raw = self
            .next_player_raw
            .checked_add(1)
            .ok_or_else(|| ComfortError::limit_exceeded("player IDs exhausted"))?;

        let world = self.try_ensure_world(world_id.clone())?;
        if world.intersects_solid(body) {
            return Err(ComfortError::validation(
                "spawn coordinates intersect solid terrain or world bounds",
            ));
        }
        world.interest_mut().upsert_player(id, body.x, body.y);

        self.actions.spawn(id, &self.players);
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

    /// Removes a player, including their spatial entry, replay and score state.
    pub fn despawn_player(&mut self, player: PlayerId) -> Option<PlayerEntity> {
        self.actions.remove(&player);
        let entity = self.players.remove(&player)?;
        if let Some(world) = self.worlds.get_mut(&entity.world_id) {
            world.interest_mut().remove_player(player);
        }
        Some(entity)
    }

    /// Handles an untrusted displacement using the transport session and server tick.
    /// Returns the authoritative correction and collision flag.
    ///
    /// ```
    /// use comfort_engine::ComfortEngine;
    /// use comfort_core::{SessionId, WorldId};
    /// let mut engine = ComfortEngine::new(Default::default())?;
    /// let s = SessionId::new(1).unwrap();
    /// let state = engine.state_mut();
    /// let p = state.spawn_player(s, WorldId::parse("HUB")?, 2., 2.)?;
    /// state.move_intent(s, p, 1, 0.25, 0.)?;
    /// assert!(state.move_intent(s, p, 1, 0.25, 0.).is_err());
    /// # Ok::<(), comfort_core::ComfortError>(())
    /// ```
    #[inline]
    pub fn move_intent(
        &mut self,
        session: SessionId,
        player: PlayerId,
        sequence: u64,
        dx: f32,
        dy: f32,
    ) -> ComfortResult<(Aabb2D, bool)> {
        self.apply_move(
            player,
            dx,
            dy,
            Some(Intent {
                session,
                player,
                sequence,
            }),
        )
    }

    /// Trusted simulation movement (e.g. knockback). For client input use [Self::move_intent].
    pub fn move_player(
        &mut self,
        player_id: PlayerId,
        dx: f32,
        dy: f32,
    ) -> ComfortResult<(Aabb2D, bool)> {
        self.apply_move(player_id, dx, dy, None)
    }

    #[inline]
    fn apply_move(
        &mut self,
        player_id: PlayerId,
        dx: f32,
        dy: f32,
        intent: Option<Intent>,
    ) -> ComfortResult<(Aabb2D, bool)> {
        let p = self
            .players
            .get_mut(&player_id)
            .ok_or_else(|| ComfortError::not_found("player not found"))?;
        if let Some(intent) = intent {
            self.integrity.check(
                self.actions
                    .get_mut(&player_id)
                    .ok_or_else(|| ComfortError::forbidden("unregistered player"))?,
                p.session_id,
                Context {
                    intent,
                    tick: self.current_tick,
                    action: Action::Move(dx, dy),
                    position: (p.body.x, p.body.y),
                },
            )?;
        }
        let world = self
            .worlds
            .get_mut(&p.world_id)
            .ok_or_else(|| ComfortError::not_found("world not loaded"))?;
        let (body, hit) = world.move_and_collide(p.body, dx, dy)?;
        Self::commit_position(p, world, &mut self.events, body);
        Ok((body, hit))
    }

    fn commit_position(
        p: &mut PlayerEntity,
        world: &mut WorldInstance,
        events: &mut EventBus,
        body: Aabb2D,
    ) {
        p.body = body;
        world.interest_mut().upsert_player(p.id, body.x, body.y);
        let _ = events.publish(GameEvent::PlayerMoved {
            player_id: p.id,
            world_id: p.world_id.clone(),
            x: body.x,
            y: body.y,
        });
    }

    /// Server-only teleport or respawn. Preserve all replay and action budgets.
    /// Never pass through a destination supplied by an untrusted client.
    ///
    /// ```
    /// # use comfort_engine::ComfortEngine;
    /// # use comfort_core::{SessionId, WorldId};
    /// # let mut engine = ComfortEngine::new(Default::default())?;
    /// # let state = engine.state_mut();
    /// # let p = state.spawn_player(SessionId::new(1).unwrap(), WorldId::parse("HUB")?, 2., 2.)?;
    /// state.teleport_player(p, 10., 10.)?;
    /// # Ok::<(), comfort_core::ComfortError>(())
    /// ```
    pub fn teleport_player(&mut self, player: PlayerId, x: f32, y: f32) -> ComfortResult<()> {
        let p = self
            .players
            .get_mut(&player)
            .ok_or_else(|| ComfortError::not_found("player not found"))?;
        let world = self
            .worlds
            .get_mut(&p.world_id)
            .ok_or_else(|| ComfortError::not_found("world not loaded"))?;
        let body = Aabb2D::new(x, y, p.body.width, p.body.height)?;
        if world.intersects_solid(body) {
            return Err(ComfortError::validation("invalid teleport destination"));
        }
        Self::commit_position(p, world, &mut self.events, body);
        Ok(())
    }

    /// Move an existing player to a different, already loaded world.
    /// The host authorizes travel. Session, inventory and replay state survive.
    /// All checks precede edits. Invalidate old replication baselines on success.
    ///
    /// ```
    /// # use comfort_engine::ComfortEngine;
    /// # use comfort_core::{SessionId, WorldId};
    /// let mut engine = ComfortEngine::new(Default::default())?;
    /// let state = engine.state_mut();
    /// let player = state.spawn_player(SessionId::new(1).unwrap(), WorldId::parse("A")?, 2., 2.)?;
    /// let target = WorldId::parse("B")?;
    /// state.try_ensure_world(target.clone())?;
    /// state.transfer_world(player, target, 3., 4.)?;
    /// # Ok::<(), comfort_core::ComfortError>(())
    /// ```
    pub fn transfer_world(
        &mut self,
        player: PlayerId,
        target: WorldId,
        x: f32,
        y: f32,
    ) -> ComfortResult<()> {
        let p = self
            .players
            .get(&player)
            .ok_or_else(|| ComfortError::not_found("player not found"))?;
        if p.world_id == target {
            return Err(ComfortError::conflict("use teleport within a world"));
        }
        let limit = self.resource_budget.max_players_per_world;
        if self.players.len() > limit
            && self
                .players
                .values()
                .filter(|p| p.world_id == target)
                .take(limit)
                .count()
                >= limit
        {
            return Err(ComfortError::limit_exceeded("destination world full"));
        }
        let [Some(source), Some(dest)] = self.worlds.get_disjoint_mut([&p.world_id, &target])
        else {
            return Err(ComfortError::not_found("world not loaded"));
        };
        let body = Aabb2D::new(x, y, p.body.width, p.body.height)?;
        if dest.intersects_solid(body) {
            return Err(ComfortError::validation("invalid world destination"));
        }
        let p = self.players.get_mut(&player).expect("validated player");
        source.interest_mut().remove_player(player);
        dest.interest_mut().upsert_player(player, x, y);
        p.world_id = target.clone();
        p.body = body;
        let _ = self.events.publish(GameEvent::PlayerJoinedWorld {
            player_id: player,
            world_id: target,
        });
        Ok(())
    }

    /// Executes trusted simulation movement (never raw network input) & spatial-interest updates across multiple independent worlds in
    /// parallel using scoped worker threads, committing entity positions and `PlayerMoved` events
    /// in deterministic caller input order. Invalid batches leave the world state unchanged.
    pub fn step_worlds_parallel(
        &mut self,
        moves: &[(PlayerId, f32, f32)],
    ) -> ComfortResult<Vec<(PlayerId, Aabb2D, bool)>> {
        if moves.is_empty() {
            return Ok(Vec::new());
        }
        type Movement = (usize, PlayerId, Aabb2D, f32, f32);
        type WorldMoves<'a> = (&'a WorldInstance, Vec<Movement>);
        type MoveResult = (usize, PlayerId, WorldId, Aabb2D, bool);

        let mut by_world = HashMap::<&WorldId, Vec<Movement>>::new();
        for (index, &(pid, dx, dy)) in moves.iter().enumerate() {
            let player = self
                .players
                .get(&pid)
                .ok_or_else(|| ComfortError::not_found("player not found"))?;
            by_world
                .entry(&player.world_id)
                .or_default()
                .push((index, pid, player.body, dx, dy));
        }

        // A2: deterministic task order — HashMap iteration order is random, so sort
        // by world ID before chunking. This makes worker assignment reproducible
        // across runs (required for deterministic simulation equivalence).
        let mut world_ids: Vec<&WorldId> = by_world.keys().copied().collect();
        world_ids.sort_unstable();
        let mut tasks = Vec::with_capacity(by_world.len());
        for id in world_ids {
            let commands = by_world.remove(id).expect("world id from keys");
            let world = self
                .worlds
                .get(id)
                .ok_or_else(|| ComfortError::not_found("world not loaded"))?;
            tasks.push((world, commands));
        }

        let calculate = |tasks: &[WorldMoves<'_>]| -> ComfortResult<Vec<MoveResult>> {
            let mut results = Vec::new();
            for (world, commands) in tasks {
                let mut bodies = HashMap::new();
                for &(index, pid, initial, dx, dy) in commands {
                    let body = *bodies.get(&pid).unwrap_or(&initial);
                    let (body, hit) = world.move_and_collide(body, dx, dy)?;
                    bodies.insert(pid, body);
                    results.push((index, pid, world.id.clone(), body, hit));
                }
            }
            Ok(results)
        };
        // A2: per-task world budget bounds the worst-case task size.
        let task_count = tasks.len().div_ceil(MAX_WORLDS_PER_TASK).max(1);
        let workers = std::thread::available_parallelism()
            .map_or(1, |count| count.get().min(MAX_PARALLEL_WORKERS))
            .min(task_count);
        let run_worker = |worker: usize, count: usize| -> ComfortResult<Vec<MoveResult>> {
            let width = tasks.len().div_ceil(count).min(MAX_WORLDS_PER_TASK);
            let mut chunks = tasks.chunks(width).skip(worker).step_by(count);
            let mut results = calculate(chunks.next().expect("one chunk per worker"))?;
            for chunk in chunks {
                results.extend(calculate(chunk)?);
            }
            Ok(results)
        };
        let mut flat = if workers <= 1 || moves.len() < PARALLEL_THRESHOLD {
            run_worker(0, 1)?
        } else {
            std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(workers);
                for worker in 0..workers {
                    let handle = std::thread::Builder::new()
                        .spawn_scoped(scope, move || run_worker(worker, workers))
                        .map_err(|_| ComfortError::overloaded("world worker unavailable"))?;
                    handles.push(handle);
                }
                let mut results = Vec::with_capacity(moves.len());
                let mut failure = None;
                for handle in handles {
                    match handle.join() {
                        Ok(Ok(batch)) => results.extend(batch),
                        Ok(Err(err)) => failure = Some(err),
                        Err(_) => failure = Some(ComfortError::internal("world worker panicked")),
                    }
                }
                failure.map_or(Ok(results), Err)
            })?
        };
        flat.sort_unstable_by_key(|item| item.0);

        let mut out = Vec::with_capacity(flat.len());
        for (_, pid, wid, new_body, hit) in flat {
            self.worlds
                .get_mut(&wid)
                .expect("world was validated before calculating movement")
                .interest_mut()
                .upsert_player(pid, new_body.x, new_body.y);
            if let Some(p) = self.players.get_mut(&pid) {
                p.body = new_body;
            }
            let _ = self.events.publish(GameEvent::PlayerMoved {
                player_id: pid,
                world_id: wid,
                x: new_body.x,
                y: new_body.y,
            });
            out.push((pid, new_body, hit));
        }
        Ok(out)
    }
}

/// Primary Comfort Engine orchestrator owning modules, state, transport, security, and observability.
pub struct ComfortEngine {
    state: EngineState,
    modules: ModuleManager,
    transport: TransportHub,
    shed_incident: bool,
    host_memory_pct: u8,
    unhealthy: bool,
    shield: Arc<ShieldEngine>,
    metrics: Arc<SentinelMetrics>,
    logger: Arc<BoundedLogger>,
    shutdown: ShutdownController,
    frame_handler: Option<FrameHandlerFn>,
    inbound_scratch: Vec<SessionEnvelope>,
    activity_transitions_scratch: Vec<(ActivityId, ActivityPhase)>,
    phase: EnginePhase,
}

impl std::fmt::Debug for ComfortEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ComfortEngine")
            .field("server_name", &self.state.config.server_name)
            .field("tick", &self.state.current_tick)
            .field("phase", &self.phase)
            .finish()
    }
}

#[derive(Debug)]
struct ShieldAdmission(Arc<ShieldEngine>);

impl comfort_net::session::ListenerAdmission for ShieldAdmission {
    fn admit(
        &self,
        ip: std::net::IpAddr,
        active: usize,
        capacity: usize,
        now_ms: u64,
    ) -> ComfortResult<()> {
        self.0
            .check_connection_admission(ip, active, capacity, now_ms)
    }
}

impl ComfortEngine {
    /// Constructs and validates a new [`ComfortEngine`] instance.
    pub fn new(config: ComfortConfig) -> ComfortResult<Self> {
        Self::from_deployment(config.into())
    }

    /// Constructs an engine with explicit deployment resource limits.
    pub fn from_deployment(deployment: DeploymentConfig) -> ComfortResult<Self> {
        deployment.validate()?;
        let config = deployment.config;
        let logger = Arc::new(BoundedLogger::new(
            config.engine.log_buffer_capacity,
            LogLevel::Info,
            500,
        ));
        let transport =
            TransportHub::from_config(&config.transport, config.shield.max_connections_per_ip);
        let shield = Arc::new(ShieldEngine::new(config.shield.clone(), 0));
        transport.with_table(|table| {
            table.set_listener_policy(
                Arc::new(ShieldAdmission(Arc::clone(&shield))),
                config.shield.per_ip_rps.saturating_mul(2),
                config.shield.per_ip_burst.saturating_mul(2),
            )
        });
        let metrics = Arc::new(SentinelMetrics::new());

        Ok(Self {
            state: EngineState {
                actions: ActionTable::new(config.transport.max_connections),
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
                integrity: Integrity::default(),
                next_player_raw: 1,
                resource_budget: deployment.resource_budget,
            },
            modules: ModuleManager::new(),
            transport,
            shed_incident: false,
            host_memory_pct: 0,
            unhealthy: false,
            shield,
            metrics,
            logger,
            shutdown: ShutdownController::new(),
            frame_handler: None,
            inbound_scratch: Vec::new(),
            activity_transitions_scratch: Vec::new(),
            phase: EnginePhase::Created,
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

    /// Supplies host memory budget utilization and health for subsequent ticks.
    /// Refresh from trusted monitoring. Values persist until explicitly replaced.
    pub fn set_host_pressure(&mut self, memory_pct: u8, unhealthy: bool) {
        self.host_memory_pct = memory_pct.min(100);
        self.unhealthy = unhealthy;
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

    /// Current explicit lifecycle phase.
    pub const fn phase(&self) -> EnginePhase {
        self.phase
    }

    /// Returns `true` only while the engine is in [`EnginePhase::Running`].
    pub const fn is_running(&self) -> bool {
        matches!(self.phase, EnginePhase::Running)
    }

    /// Returns `true` once shutdown has reached [`EnginePhase::Stopped`].
    pub const fn is_stopped(&self) -> bool {
        matches!(self.phase, EnginePhase::Stopped)
    }

    /// Consistent snapshot of lifecycle, resource, and transport state for health reporting.
    pub fn diagnostics(&self) -> EngineDiagnostics {
        let t_metrics = self.transport.metrics();
        EngineDiagnostics {
            phase: self.phase,
            server_name: self.state.config.server_name.clone(),
            tick: self.state.current_tick,
            modules_registered: self.modules.len(),
            registry_resources: self.state.registry.len(),
            active_sessions: t_metrics.active_sessions,
            authenticated_sessions: t_metrics.authenticated_sessions,
            accepted_sessions_total: t_metrics.accepted_total,
            rejected_sessions_total: t_metrics.rejected_quota_total,
            queued_frame_bytes: self.transport.queued_frame_bytes(),
            worlds_loaded: self.state.worlds.len(),
            players_online: self.state.players.len(),
            ready: matches!(self.phase, EnginePhase::Running),
        }
    }

    /// Initializes and starts all registered modules in topological dependency order.
    ///
    /// Calling `start` while already running is a no-op. If any module fails to
    /// initialize or start, previously started modules are stopped in reverse
    /// order and the engine returns to [`EnginePhase::Created`].
    pub fn start(&mut self) -> ComfortResult<()> {
        if matches!(self.phase, EnginePhase::Running) {
            return Ok(());
        }
        if matches!(self.phase, EnginePhase::Stopping | EnginePhase::Stopped) {
            return Err(ComfortError::shutdown(
                "engine cannot start after shutdown began",
            ));
        }
        if matches!(self.phase, EnginePhase::Starting) {
            return Err(ComfortError::internal("engine start is not re-entrant"));
        }
        self.phase = EnginePhase::Starting;
        if let Err(err) = self.modules.init_and_start(&mut self.state.registry) {
            // ModuleManager already rolled back started modules; return to a clean phase.
            self.phase = EnginePhase::Created;
            self.metrics.set_ready(false);
            self.logger.log(
                0,
                LogLevel::Error,
                "engine",
                "Comfort Engine start failed",
                &[
                    ("server", &self.state.config.server_name),
                    ("error", err.code()),
                ],
            );
            return Err(err);
        }
        self.phase = EnginePhase::Running;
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
        if matches!(self.phase, EnginePhase::Created) {
            self.start()?;
        }
        if !matches!(self.phase, EnginePhase::Running) {
            return Err(ComfortError::shutdown(
                "engine is not running; step_tick rejected",
            ));
        }
        let t0 = Instant::now();
        let tick = self.state.current_tick;

        let util = self.transport.utilization_pct();
        let queued = self.transport.queued_frame_bytes();
        let budget = self
            .state
            .config
            .transport
            .queued_frame_budget_bytes()
            .max(1);

        self.transport.poll_fair_inbound_into(
            &mut self.inbound_scratch,
            self.state.config.engine.max_commands_per_tick,
        );
        let frames_processed = self.inbound_scratch.len();

        if let Some(handler) = self.frame_handler.as_mut() {
            for env in self.inbound_scratch.drain(..) {
                if let Err(err) = (handler)(&mut self.state, env) {
                    self.metrics.record_error(err.kind());
                    let event = match err.kind() {
                        comfort_core::ErrorKind::Unauthorized
                        | comfort_core::ErrorKind::Forbidden => Some(SecurityEvent::AuthDenied),
                        comfort_core::ErrorKind::Storage => Some(SecurityEvent::Storage),
                        comfort_core::ErrorKind::Script => Some(SecurityEvent::Script),
                        comfort_core::ErrorKind::Conflict => Some(SecurityEvent::Conflict),
                        _ => None,
                    };
                    if let Some(event) = event {
                        self.metrics.record_security(event, now_ms);
                    }
                }
            }
        } else {
            self.inbound_scratch.clear();
        }

        // Advance scheduled activities (reusable scratch: no per-tick allocation):
        let transitions = &mut self.activity_transitions_scratch;
        transitions.clear();
        for act in &mut self.state.activities {
            if let Some(new_phase) = act.advance(tick) {
                transitions.push((act.id.clone(), new_phase));
            }
        }
        for (activity_id, phase) in transitions.iter() {
            let (activity_id, phase) = (activity_id.clone(), *phase);
            let phase_name = match phase {
                ActivityPhase::Warmup => "warmup",
                ActivityPhase::Active => "active",
                ActivityPhase::Completed => "completed",
            };
            let _ = self.state.events.publish(GameEvent::ActivityPhaseChanged {
                activity_id,
                phase: phase_name,
            });
        }

        self.modules.tick_all(tick, &mut self.state.registry)?;

        let emitted = self.state.events.len();
        let _ = self.transport.reap_idle(now_ms);
        let t_metrics = self.transport.metrics();
        self.metrics
            .set_active_connections(t_metrics.active_sessions as u64);
        self.metrics.set_queue_depth(emitted as u64);

        self.metrics.sample_transport(
            t_metrics.authenticated_sessions as u64,
            t_metrics.accepted_total,
            queued as u64,
            t_metrics.inbound_backpressure_drops,
            t_metrics.outbound_backpressure_drops,
        );
        self.state.current_tick = tick.next();

        let duration_us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(u64::MAX);
        let latency =
            duration_us.saturating_mul(u64::from(self.state.config.engine.tick_rate_hz)) / 10_000;
        let defense = self.shield.update_pressure(
            PressureSample {
                connections: util,
                queue: (queued.saturating_mul(100) / budget).min(100) as u8,
                latency: latency.min(100) as u8,
                memory: self.host_memory_pct,
                unhealthy: self.unhealthy,
            },
            now_ms,
        );
        let alarm = matches!(
            defense,
            DefenseState::Critical | DefenseState::Emergency | DefenseState::Recovery
        );
        if alarm != self.shed_incident {
            self.metrics.record_security(
                if alarm {
                    SecurityEvent::Pressure
                } else {
                    SecurityEvent::Recovery
                },
                now_ms,
            );
            self.shed_incident = alarm;
        }
        self.metrics.observe_tick_duration_us(duration_us);
        if duration_us.saturating_mul(u64::from(self.state.config.engine.tick_rate_hz)) > 1_000_000
        {
            self.metrics.inc_tick_overrun();
        }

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
        // Integer milliseconds turn 60 Hz into 62.5 Hz. Round once to ns.
        let hz = u64::from(self.state.config.engine.tick_rate_hz.clamp(1, 240));
        let mut ticker = tokio::time::interval(Duration::from_nanos((1_000_000_000 + hz / 2) / hz));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let mut shutdown_rx = self.shutdown.clone();
        let start_instant = tokio::time::Instant::now();

        loop {
            tokio::select! {
                biased;
                () = shutdown_rx.cancelled() => break,
                _ = ticker.tick() => {
                    let elapsed_ms = u64::try_from(start_instant.elapsed().as_millis()).unwrap_or(0);
                    if let Err(err)=self.step_tick(elapsed_ms){
                        if let Err(cleanup)=self.shutdown(){
                            self.metrics.record_error(cleanup.kind());
                        }
                        return Err(err);
                    }
                    // Clear consumed tick events after module processing without heap allocation:
                    self.state.events.clear();
                }
            }
        }
        self.shutdown()
    }

    /// Stops all modules in reverse dependency order and marks readiness `false`.
    pub fn shutdown(&mut self) -> ComfortResult<()> {
        if matches!(self.phase, EnginePhase::Stopped) {
            return Ok(());
        }
        self.phase = EnginePhase::Stopping;
        self.metrics.set_ready(false);
        self.shutdown.trigger();
        let result = self.modules.stop_all(&mut self.state.registry);
        self.phase = EnginePhase::Stopped;
        self.logger.log(
            0,
            LogLevel::Info,
            "engine",
            "Comfort Engine stopped",
            &[("server", &self.state.config.server_name)],
        );
        result
    }
}
