//! Comfort Integrity checks ordered player actions against server time and state.
//! Keep one [ActionState] per live player. Engine players do this automatically.
//!
//! ```
//! use comfort_engine::integrity::*;
//! let mut policy = Integrity::new(IntegrityConfig::observe_only())?;
//! policy.register_rule(|ctx| match ctx.action {
//!     Action::Move(dx, _) if dx.abs() > 1.5 => 2,
//!     _ => 0,
//! })?;
//! # Ok::<(), comfort_core::ComfortError>(())
//! ```
use std::collections::{HashMap, VecDeque};

use comfort_core::{
    AccountId, ComfortError, ComfortResult, IdempotencyKey, ItemId, PlayerId, SessionId, TickNumber,
};
use comfort_security::auth::{AuthenticatedPrincipal, Permission};
use comfort_security::shield::ReplayWindow;
use comfort_storage::{EconomyLedger, LedgerReceipt, StorageActor};

use crate::EngineState;

/// Optional detection policy. Mandatory checks run in every mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    /// Skip scoring and custom rules.
    Disabled,
    /// Score and report without changing admission.
    Observe,
    /// Enable configured temporary responses.
    Enforce,
}

/// Advisory response only. The application decides whether to act.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Recommendation {
    /// Consider a temporary hold and manual review.
    Quarantine,
    /// Consider closing this session.
    Disconnect,
}

/// Validated server policy. Tick durations refer to simulation ticks.
#[derive(Clone, Copy, Debug)]
pub struct IntegrityConfig {
    /// Optional rule and response policy.
    pub mode: Mode,
    /// Maximum distance per input and sustained tiles per tick (0, 16].
    pub speed: f32,
    /// Charge each movement a full tick of distance (fixed-cadence controls).
    pub fixed_step: bool,
    /// Additional ticks of banked distance for delayed packets (0..=8).
    pub jitter_ticks: u8,
    /// Maximum new actions processed per tick.
    pub actions_per_tick: u8,
    /// Minimum ticks between transfers or chat attempts.
    pub cooldown: u16,
    /// Maximum tile distance between players trading items.
    pub reach: f32,
    /// Points removed per elapsed tick, zero disables decay.
    pub decay: u16,
    /// Score triggering temporary throttling.
    pub threshold: u16,
    /// Ticks to hold subsequent actions (0..=200).
    pub throttle_ticks: u16,
    /// Optional advice emitted at threshold in enforcement mode.
    pub recommendation: Option<Recommendation>,
}

impl Default for IntegrityConfig {
    fn default() -> Self {
        Self {
            mode: Mode::Enforce,
            speed: 2.,
            fixed_step: false,
            jitter_ticks: 2,
            actions_per_tick: 8,
            cooldown: 2,
            reach: 4.,
            decay: 1,
            threshold: 32,
            throttle_ticks: 2,
            recommendation: None,
        }
    }
}

impl IntegrityConfig {
    /// Default mandatory policy with observation only.
    pub fn observe_only() -> Self {
        Self {
            mode: Mode::Observe,
            ..Self::default()
        }
    }
    /// Tighter limits for slower games, without automatic disconnections.
    pub fn hardened() -> Self {
        Self {
            speed: 1.,
            jitter_ticks: 1,
            actions_per_tick: 4,
            cooldown: 4,
            reach: 2.,
            threshold: 16,
            throttle_ticks: 5,
            ..Self::default()
        }
    }
}

/// Gameplay data exposed to read-only detectors. Never contains raw chat or credentials.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// Requested movement in tiles.
    Move(f32, f32),
    /// Chat submission.
    Chat,
    /// Item recipient, type and count.
    Give(PlayerId, ItemId, u16),
    /// Player payment in whole currency units.
    Pay(u64),
}

/// Trusted session and target player paired with an untrusted sequence.
#[derive(Clone, Copy, Debug)]
pub struct Intent {
    /// Server transport identity.
    pub session: SessionId,
    /// Acting entity.
    pub player: PlayerId,
    /// Strictly increasing within this entity lifetime.
    pub sequence: u64,
}

/// Snapshot supplied to a custom rule.
#[derive(Clone, Copy, Debug)]
pub struct Context {
    /// Identity and ordering.
    pub intent: Intent,
    /// Server time.
    pub tick: TickNumber,
    /// Proposed action.
    pub action: Action,
    /// Authoritative origin in tiles.
    pub position: (f32, f32),
}

/// Reason for an integrity event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Violation {
    /// Session does not control this entity.
    Ownership,
    /// Duplicate or older ordered input.
    Stale,
    /// Non-finite or excessive displacement.
    Movement,
    /// Tick budget exhausted.
    Frequency,
    /// Interaction attempted too early.
    Cooldown,
    /// Target absent, identical, in another world or beyond reach.
    Reach,
    /// Inventory transaction rejected.
    Inventory,
    /// Invalid payment or lack of authorization.
    Economy,
    /// Temporary score-based hold.
    Throttled,
    /// Index of a registered detector.
    Rule(u8),
}

/// Bounded event record. Ownership failures never charge the targeted player.
#[derive(Clone, Copy, Debug)]
pub struct ViolationEvent {
    /// Attempted action with server tick.
    pub context: Context,
    /// Classification.
    pub reason: Violation,
    /// Score after this event.
    pub score: u16,
    /// True for a mandatory rejection or an active hold.
    pub rejected: bool,
    /// Exclusive end of any temporary hold.
    pub throttle_until: TickNumber,
    /// Explicitly configured operator advice.
    pub recommendation: Option<Recommendation>,
}

/// Fixed-size replay, budget and detection state. Drop on despawn.
#[derive(Debug, Default, Clone)]
pub struct ActionState {
    window: ReplayWindow,
    account: Option<AccountId>,
    last_tick: u64,
    next_interaction: u64,
    hold: u64,
    distance: f64,
    count: u8,
    initialized: bool,
    score: u16,
    violations: u16,
}

impl ActionState {
    /// Saturating lifetime violation count, excluding throttled retries.
    pub fn violations(&self) -> u16 {
        self.violations
    }
    /// Score at the most recent input. Decay is applied lazily.
    pub fn score(&self) -> u16 {
        self.score
    }
}

// Monotonic server IDs normally hit one contiguous slot. A still-live older
// generation is never overwritten on wrap. Only colliding players need hashing.
// The same world admission limits bound both paths together.
#[derive(Debug)]
pub(crate) struct ActionTable {
    slots: Vec<Option<(PlayerId, ActionState)>>,
    mask: usize,
    occupied: usize,
    overflow: HashMap<PlayerId, ActionState>,
}

impl ActionTable {
    pub(crate) fn new(connections: usize) -> Self {
        Self {
            slots: Vec::new(),
            mask: connections.clamp(1, 65536).next_power_of_two() - 1,
            occupied: 0,
            overflow: HashMap::new(),
        }
    }

    #[inline]
    fn index(&self, id: PlayerId) -> usize {
        id.get().wrapping_sub(1) as usize & self.mask
    }

    pub(crate) fn spawn(&mut self, id: PlayerId, players: &HashMap<PlayerId, crate::PlayerEntity>) {
        // Also support legacy hosts that remove players directly.
        if self.occupied + self.overflow.len() > players.len() {
            for slot in &mut self.slots {
                if matches!(slot, Some((key,_)) if !players.contains_key(key)) {
                    *slot = None;
                    self.occupied -= 1;
                }
            }
            self.overflow.retain(|key, _| players.contains_key(key));
        }
        let index = self.index(id);
        if index >= self.slots.len() {
            self.slots.resize_with(index + 1, || None);
        }
        if self.slots[index].is_none() {
            self.slots[index] = Some((id, ActionState::default()));
            self.occupied += 1;
        } else {
            self.overflow.insert(id, ActionState::default());
        }
    }

    pub(crate) fn remove(&mut self, id: &PlayerId) {
        let index = self.index(*id);
        if matches!(self.slots.get(index), Some(Some((key, _))) if key == id) {
            self.slots[index] = None;
            self.occupied -= 1;
        } else {
            self.overflow.remove(id);
        }
    }

    fn get(&self, id: &PlayerId) -> Option<&ActionState> {
        match self.slots.get(self.index(*id)) {
            Some(Some((key, state))) if key == id => Some(state),
            _ => self.overflow.get(id),
        }
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, id: &PlayerId) -> Option<&mut ActionState> {
        let index = self.index(*id);
        match self.slots.get_mut(index) {
            Some(Some((key, state))) if key == id => Some(state),
            _ => self.overflow.get_mut(id),
        }
    }
}

const HISTORY: usize = 256;
const MAX_RULES: usize = 8;
type Rule = fn(&Context) -> u16;

/// Server policy with bounded FIFO telemetry and ordered rule registration.
#[derive(Debug, Default)]
pub struct Integrity {
    config: IntegrityConfig,
    rules: Vec<Rule>,
    events: VecDeque<ViolationEvent>,
    dropped: u64,
}

impl Integrity {
    /// Validates a policy before any player admission.
    pub fn new(config: IntegrityConfig) -> ComfortResult<Self> {
        if !(config.speed > 0.
            && config.speed <= 16.
            && config.reach > 0.
            && config.reach <= 65536.)
            || config.jitter_ticks > 8
            || config.actions_per_tick == 0
            || config.cooldown == 0
            || config.threshold == 0
            || config.throttle_ticks > 200
        {
            return Err(ComfortError::validation("invalid integrity limits"));
        }
        Ok(Self {
            config,
            ..Self::default()
        })
    }
    /// Returns the validated policy.
    pub fn config(&self) -> &IntegrityConfig {
        &self.config
    }
    /// Adds one of up to eight deterministic functions. Return zero or suspicion points.
    pub fn register_rule(&mut self, rule: fn(&Context) -> u16) -> ComfortResult<()> {
        if self.rules.len() >= MAX_RULES {
            return Err(ComfortError::limit_exceeded("integrity rule limit"));
        }
        self.rules.push(rule);
        Ok(())
    }
    /// Drains the last 256 events in insertion order.
    pub fn drain(&mut self) -> impl Iterator<Item = ViolationEvent> + '_ {
        self.events.drain(..)
    }
    /// Number of older events evicted before collection.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    #[cold]
    fn record(&mut self, state: &mut ActionState, ctx: Context, reason: Violation, points: u16) {
        let cfg = self.config;
        let mut advice = None;
        if points > 0 {
            state.violations = state.violations.saturating_add(1);
            if cfg.mode != Mode::Disabled {
                state.score = state.score.saturating_add(points);
                if cfg.mode == Mode::Enforce && state.score >= cfg.threshold {
                    if state.hold <= ctx.tick.0 {
                        state.hold = ctx.tick.0.saturating_add(u64::from(cfg.throttle_ticks));
                    }
                    advice = cfg.recommendation;
                }
            }
        }
        if self.events.len() == HISTORY {
            self.events.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
        self.events.push_back(ViolationEvent {
            context: ctx,
            reason,
            score: state.score,
            rejected: !matches!(reason, Violation::Rule(_)),
            throttle_until: TickNumber(state.hold),
            recommendation: advice,
        });
    }

    #[cold]
    pub(crate) fn reject(
        &mut self,
        state: &mut ActionState,
        ctx: Context,
        reason: Violation,
    ) -> ComfortError {
        let points = match reason {
            Violation::Throttled => 0,
            Violation::Stale | Violation::Cooldown | Violation::Frequency => 1,
            _ => 4,
        };
        self.record(state, ctx, reason, points);
        ComfortError::forbidden("gameplay intent rejected")
    }

    /// Validates an ordered action for a connection-local simulation such as the web preview.
    /// Supply the owner from server state. Apply world and transaction checks before commit.
    ///
    /// ```
    /// use comfort_engine::integrity::*;
    /// use comfort_core::{SessionId, PlayerId, TickNumber};
    /// let mut guard = Integrity::default();
    /// let mut state = ActionState::default();
    /// let owner = SessionId::new(1).unwrap();
    /// let intent = Intent {session:owner, player:PlayerId::new(9).unwrap(), sequence:1};
    /// guard.check(&mut state, owner, Context {intent, tick:TickNumber(0),
    ///     position:(5., 5.), action: Action::Move(0.25, 0.)})?;
    /// # Ok::<(), comfort_core::ComfortError>(())
    /// ```
    #[inline]
    pub fn check(
        &mut self,
        state: &mut ActionState,
        owner: SessionId,
        ctx: Context,
    ) -> ComfortResult<()> {
        if ctx.intent.session != owner || owner.get() == 0 {
            return Err(self.reject(&mut ActionState::default(), ctx, Violation::Ownership));
        }
        let now = ctx.tick.0;
        let cfg = &self.config;
        if !state.initialized || now > state.last_tick {
            let elapsed = now.saturating_sub(state.last_tick);
            let capacity = f64::from(cfg.speed) * (1. + f64::from(cfg.jitter_ticks));
            state.distance = if !state.initialized {
                capacity
            } else {
                (state.distance + elapsed as f64 * f64::from(cfg.speed)).min(capacity)
            };
            state.score = state.score.saturating_sub(
                u16::try_from(elapsed)
                    .unwrap_or(u16::MAX)
                    .saturating_mul(cfg.decay),
            );
            state.initialized = true;
            state.last_tick = now;
            state.count = 0;
        }
        if now < state.last_tick || !state.window.accept_ordered(ctx.intent.sequence) {
            return Err(self.reject(state, ctx, Violation::Stale));
        }
        if cfg.mode == Mode::Enforce && now < state.hold {
            return Err(self.reject(state, ctx, Violation::Throttled));
        }
        if state.count >= cfg.actions_per_tick {
            return Err(self.reject(state, ctx, Violation::Frequency));
        }
        state.count += 1;
        match ctx.action {
            Action::Move(dx, dy) => {
                let distance = (f64::from(dx).powi(2) + f64::from(dy).powi(2)).sqrt();
                let cost = if cfg.fixed_step {
                    f64::from(cfg.speed)
                } else {
                    distance
                };
                if !distance.is_finite() || distance > f64::from(cfg.speed) || cost > state.distance
                {
                    return Err(self.reject(state, ctx, Violation::Movement));
                }
                state.distance -= cost;
            }
            _ => {
                if now < state.next_interaction {
                    return Err(self.reject(state, ctx, Violation::Cooldown));
                }
                state.next_interaction = now.saturating_add(u64::from(cfg.cooldown));
            }
        }
        if cfg.mode != Mode::Disabled {
            for index in 0..self.rules.len() {
                let points = (self.rules[index])(&ctx);
                if points != 0 {
                    self.record(state, ctx, Violation::Rule(index as u8), points);
                }
            }
        }
        Ok(())
    }
}

/// Authorized payment with a server-derived debit account. Execute once on a storage worker.
#[derive(Debug)]
pub struct Payment {
    source: AccountId,
    target: AccountId,
    amount: u64,
    key: IdempotencyKey,
}

impl Payment {
    /// Commit using the ledger's atomic debit, credit, idempotency and audit checks.
    pub async fn execute(self, ledger: &dyn EconomyLedger) -> ComfortResult<LedgerReceipt> {
        ledger
            .transfer(
                StorageActor::Player {
                    account_id: self.source,
                },
                self.source,
                self.target,
                self.amount,
                self.key,
                "gameplay transfer",
            )
            .await
    }
}

impl EngineState {
    /// Inspect a live player's integrity counters.
    pub fn action_state(&self, player: PlayerId) -> Option<&ActionState> {
        self.actions.get(&player)
    }

    fn interaction(&mut self, intent: Intent, action: Action) -> ComfortResult<Context> {
        let p = self
            .players
            .get_mut(&intent.player)
            .ok_or_else(|| ComfortError::not_found("player not found"))?;
        let ctx = Context {
            intent,
            action,
            tick: self.current_tick,
            position: (p.body.x, p.body.y),
        };
        let state = self
            .actions
            .get_mut(&intent.player)
            .ok_or_else(|| ComfortError::forbidden("unregistered player"))?;
        self.integrity.check(state, p.session_id, ctx)?;
        Ok(ctx)
    }

    fn failed_interaction(&mut self, ctx: Context, reason: Violation) -> ComfortError {
        let state = self
            .actions
            .get_mut(&ctx.intent.player)
            .expect("checked actor");
        self.integrity.reject(state, ctx, reason)
    }

    /// Give tradeable items to a nearby player under exclusive simulation access.
    ///
    /// ```
    /// # use comfort_engine::{EngineState, integrity::Intent};
    /// # use comfort_core::{PlayerId, ItemId, ComfortResult};
    /// # fn give(state:&mut EngineState, intent:Intent, other:PlayerId, item:ItemId) -> ComfortResult<()> {
    /// state.give_item(intent, other, item, 1)
    /// # }
    /// ```
    pub fn give_item(
        &mut self,
        intent: Intent,
        target: PlayerId,
        item: ItemId,
        count: u16,
    ) -> ComfortResult<()> {
        let ctx = self.interaction(intent, Action::Give(target, item, count))?;
        if intent.player == target {
            return Err(self.failed_interaction(ctx, Violation::Reach));
        }
        let [Some(sender), Some(receiver)] =
            self.players.get_disjoint_mut([&intent.player, &target])
        else {
            return Err(self.failed_interaction(ctx, Violation::Reach));
        };
        let distance = (sender.body.x - receiver.body.x).hypot(sender.body.y - receiver.body.y);
        if sender.world_id != receiver.world_id
            || !distance.is_finite()
            || distance > self.integrity.config.reach
        {
            return Err(self.failed_interaction(ctx, Violation::Reach));
        }
        if sender
            .inventory
            .try_transfer_to(&mut receiver.inventory, &self.items, item, count)
            .is_err()
        {
            return Err(self.failed_interaction(ctx, Violation::Inventory));
        }
        Ok(())
    }

    /// Bind a verified principal once after server authentication. Reconnect on account switch.
    pub fn bind_account(
        &mut self,
        player: PlayerId,
        session: SessionId,
        principal: &AuthenticatedPrincipal,
    ) -> ComfortResult<()> {
        principal.require(Permission::GameplayConnect)?;
        let p = self
            .players
            .get_mut(&player)
            .ok_or_else(|| ComfortError::not_found("player not found"))?;
        let state = self
            .actions
            .get_mut(&player)
            .ok_or_else(|| ComfortError::forbidden("unregistered player"))?;
        if p.session_id != session || state.account.is_some() || principal.account_id.get() == 0 {
            return Err(ComfortError::forbidden("invalid account binding"));
        }
        state.account = Some(principal.account_id);
        Ok(())
    }

    /// Authorize a payment using a freshly authenticated principal, server clock and
    /// stable server-scoped transaction key. Send the result to a bounded storage worker.
    ///
    /// ```
    /// # use comfort_engine::{EngineState, integrity::Intent};
    /// # use comfort_core::{AccountId, IdempotencyKey, ComfortResult};
    /// # use comfort_security::auth::AuthenticatedPrincipal;
    /// # use comfort_storage::EconomyLedger;
    /// # async fn pay(state:&mut EngineState, intent:Intent, principal:&AuthenticatedPrincipal,
    /// # now_ms:u64, recipient:AccountId, key:IdempotencyKey, ledger:&dyn EconomyLedger) -> ComfortResult<()> {
    /// state.bind_account(intent.player, intent.session, principal)?;
    /// let payment = state.prepare_payment(intent, principal, now_ms, recipient, 10, key)?;
    /// let receipt = payment.execute(ledger).await?;
    /// # Ok(()) }
    /// ```
    pub fn prepare_payment(
        &mut self,
        intent: Intent,
        principal: &AuthenticatedPrincipal,
        now_ms: u64,
        target: AccountId,
        amount: u64,
        key: IdempotencyKey,
    ) -> ComfortResult<Payment> {
        let ctx = self.interaction(intent, Action::Pay(amount))?;
        let source = principal.account_id;
        if self.actions.get(&intent.player).and_then(|s| s.account) != Some(source)
            || principal.expires_at_ms <= now_ms
            || principal.require(Permission::GameplayTrade).is_err()
            || target == source
            || target.get() == 0
            || amount == 0
        {
            return Err(self.failed_interaction(ctx, Violation::Economy));
        }
        Ok(Payment {
            source,
            target,
            amount,
            key,
        })
    }
}
