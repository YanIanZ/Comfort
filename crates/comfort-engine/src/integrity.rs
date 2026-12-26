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
use std::num::NonZeroU64;

use comfort_core::{
    AccountId, ComfortError, ComfortResult, IdempotencyKey, ItemId, PlayerId, SessionId, TickNumber,
};
use comfort_security::auth::{AuthenticatedPrincipal, Permission};
use comfort_security::shield::OrderedReplay;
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
    window: OrderedReplay,
    account: Option<NonZeroU64>,
    last_tick: u64,
    cooldown: u16,
    hold: u8,
    distance: f64,
    count: u8,
    score: u16,
    violations: u16,
}

impl ActionState {
    /// Remaining movement credit in tiles after the current input.
    pub fn movement_credit(&self) -> f64 {
        self.distance
    }

    /// Fresh actions charged this tick, including the current attempt.
    pub fn actions_this_tick(&self) -> u8 {
        self.count
    }

    /// Saturating lifetime violation count, excluding throttled retries.
    pub fn violations(&self) -> u16 {
        self.violations
    }
    /// Score at the most recent input. Decay is applied lazily.
    pub fn score(&self) -> u16 {
        self.score
    }
}

// Lazily allocate blocks. Unlike a flat vector, a single long-lived connection
// cycling through IDs cannot pin the whole connection budget in memory.
const PAGE: usize = 256;
type Slot = Option<(PlayerId, ActionState)>;

#[derive(Debug, Default)]
struct Page {
    slots: Box<[Slot]>,
    live: usize,
}

#[derive(Debug)]
pub(crate) struct ActionTable {
    pages: Vec<Page>,
    mask: usize,
    occupied: usize,
    overflow: HashMap<PlayerId, ActionState>,
}

impl ActionTable {
    pub(crate) fn new(connections: usize) -> Self {
        Self {
            pages: Vec::new(),
            mask: connections.clamp(1, 65536).next_power_of_two() - 1,
            occupied: 0,
            overflow: HashMap::new(),
        }
    }

    #[inline]
    fn index(&self, id: PlayerId) -> (usize, usize) {
        let index = id.get().wrapping_sub(1) as usize & self.mask;
        (index / PAGE, index % PAGE)
    }

    pub(crate) fn spawn(&mut self, id: PlayerId, players: &HashMap<PlayerId, crate::PlayerEntity>) {
        // Also support legacy hosts that remove players directly.
        if self.occupied + self.overflow.len() > players.len() {
            for page in &mut self.pages {
                for slot in &mut page.slots {
                    if matches!(slot, Some((key,_)) if !players.contains_key(key)) {
                        *slot = None;
                        self.occupied -= 1;
                        page.live -= 1;
                    }
                }
                if page.live == 0 {
                    *page = Page::default();
                }
            }
            self.overflow.retain(|key, _| players.contains_key(key));
        }
        let (block, index) = self.index(id);
        if block >= self.pages.len() {
            self.pages.resize_with(block + 1, Page::default);
        }
        let page = &mut self.pages[block];
        if page.live == 0 {
            page.slots = vec![None; PAGE.min(self.mask + 1)].into_boxed_slice();
        }
        if page.slots[index].is_none() {
            page.slots[index] = Some((id, ActionState::default()));
            page.live += 1;
            self.occupied += 1;
        } else {
            // A previous generation can still own this slot. Never overwrite it.
            self.overflow.insert(id, ActionState::default());
        }
    }

    pub(crate) fn remove(&mut self, id: &PlayerId) {
        let (block, index) = self.index(*id);
        if let Some(page) = self.pages.get_mut(block) {
            if matches!(page.slots.get(index),Some(Some((key,_))) if key==id) {
                page.slots[index] = None;
                self.occupied -= 1;
                page.live -= 1;
                if page.live == 0 {
                    *page = Page::default();
                }
                return;
            }
        }
        self.overflow.remove(id);
    }

    fn get(&self, id: &PlayerId) -> Option<&ActionState> {
        let (block, index) = self.index(*id);
        match self.pages.get(block)?.slots.get(index) {
            Some(Some((key, state))) if key == id => Some(state),
            _ => self.overflow.get(id),
        }
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, id: &PlayerId) -> Option<&mut ActionState> {
        let (block, index) = self.index(*id);
        match self.pages.get_mut(block)?.slots.get_mut(index) {
            Some(Some((key, state))) if key == id => Some(state),
            _ => self.overflow.get_mut(id),
        }
    }
}

const HISTORY: usize = 256;
const MAX_RULES: usize = 8;
#[derive(Debug, Clone, Copy)]
enum Rule {
    Input(fn(&Context) -> u16),
    History(fn(&Context, &ActionState) -> u16),
}

/// Server policy with bounded FIFO telemetry and ordered rule registration.
#[derive(Debug)]
pub struct Integrity {
    config: IntegrityConfig,
    rules: Vec<Rule>,
    events: VecDeque<ViolationEvent>,
    history: usize,
    dropped: u64,
}

impl Default for Integrity {
    fn default() -> Self {
        Self {
            config: IntegrityConfig::default(),
            rules: Vec::new(),
            events: VecDeque::new(),
            history: HISTORY,
            dropped: 0,
        }
    }
}

impl Integrity {
    /// Validates a policy before any player admission.
    pub fn new(config: IntegrityConfig) -> ComfortResult<Self> {
        Self::with_history(config, HISTORY)
    }

    /// Set a smaller event history (0 to 256). At zero, only counters, scoring,
    /// responses and typed results remain. No event buffer is allocated.
    ///
    /// ```
    /// use comfort_engine::integrity::Integrity;
    /// let guard = Integrity::with_history(Default::default(), 0)?;
    /// # Ok::<(), comfort_core::ComfortError>(())
    /// ```
    pub fn with_history(config: IntegrityConfig, history: usize) -> ComfortResult<Self> {
        if history > HISTORY
            || !(config.speed > 0.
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
            history,
            ..Self::default()
        })
    }
    /// Returns the validated policy.
    pub fn config(&self) -> &IntegrityConfig {
        &self.config
    }
    /// Adds one of up to eight deterministic functions. Return zero or suspicion points.
    pub fn register_rule(&mut self, rule: fn(&Context) -> u16) -> ComfortResult<()> {
        self.add_rule(Rule::Input(rule))
    }

    /// Score a pattern using bounded server counters and remaining movement credit.
    /// Rules run in registration order after charging this action.
    ///
    /// ```
    /// use comfort_engine::integrity::*;
    /// let mut policy = Integrity::new(IntegrityConfig::observe_only())?;
    /// policy.register_history_rule(|ctx, state| {
    ///     if matches!(ctx.action, Action::Move(..)) && state.actions_this_tick() >= 3
    ///         && state.movement_credit() < 0.1 && state.score() > 0 { 1 } else { 0 }
    /// })?;
    /// # Ok::<(), comfort_core::ComfortError>(())
    /// ```
    pub fn register_history_rule(
        &mut self,
        rule: fn(&Context, &ActionState) -> u16,
    ) -> ComfortResult<()> {
        self.add_rule(Rule::History(rule))
    }

    fn add_rule(&mut self, rule: Rule) -> ComfortResult<()> {
        if self.rules.len() >= MAX_RULES {
            return Err(ComfortError::limit_exceeded("integrity rule limit"));
        }
        self.rules.push(rule);
        Ok(())
    }
    /// Drains retained events (up to 256) in insertion order.
    pub fn drain(&mut self) -> impl Iterator<Item = ViolationEvent> + '_ {
        self.events.drain(..)
    }
    /// Number of events evicted or skipped because history was disabled.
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
                    if state.hold == 0 {
                        state.hold = cfg.throttle_ticks as u8;
                    }
                    advice = cfg.recommendation;
                }
            }
        }
        if self.events.len() == self.history {
            self.dropped = self.dropped.saturating_add(1);
            if self.history == 0 {
                return;
            }
            self.events.pop_front();
        }
        self.events.push_back(ViolationEvent {
            context: ctx,
            reason,
            score: state.score,
            rejected: !matches!(reason, Violation::Rule(_)),
            throttle_until: if state.hold == 0 {
                TickNumber(0)
            } else {
                TickNumber(state.last_tick.saturating_add(u64::from(state.hold)))
            },
            recommendation: advice,
        });
    }

    #[cold]
    fn flag(&mut self, state: &mut ActionState, ctx: Context, reason: Violation) -> Violation {
        let points = match reason {
            Violation::Throttled => 0,
            Violation::Stale | Violation::Cooldown | Violation::Frequency => 1,
            _ => 4,
        };
        self.record(state, ctx, reason, points);
        reason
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
        self.inspect(state, owner, ctx)
            .map_err(|_| ComfortError::forbidden("gameplay intent rejected"))
    }

    /// Like [Self::check], returning the typed rejection without constructing an
    /// error string. Suitable for connection-local ingress and burst filtering.
    ///
    /// ```
    /// # use comfort_engine::integrity::*;
    /// # use comfort_core::SessionId;
    /// # fn admit(guard:&mut Integrity, state:&mut ActionState, owner:SessionId, ctx:Context) {
    /// if let Err(reason) = guard.inspect(state,owner,ctx) {
    ///     // Discard the input. Scoring and counters already ran.
    /// }
    /// # }
    /// ```
    #[inline]
    pub fn inspect(
        &mut self,
        state: &mut ActionState,
        owner: SessionId,
        ctx: Context,
    ) -> Result<(), Violation> {
        if ctx.intent.session != owner || owner.get() == 0 {
            return Err(self.flag(&mut ActionState::default(), ctx, Violation::Ownership));
        }
        let now = ctx.tick.0;
        let cfg = &self.config;
        let speed = f64::from(cfg.speed);
        let elapsed = now.saturating_sub(state.last_tick);
        let first = state.window.highest().is_none();
        if first || elapsed != 0 {
            let ticks = 1 + u64::from(cfg.jitter_ticks);
            let capacity = speed * ticks as f64;
            state.distance = if first || elapsed >= ticks {
                capacity
            } else {
                (state.distance + elapsed as f64 * speed).min(capacity)
            };
            // Timers count down only on input. Even huge clock jumps cannot wrap.
            if state.score != 0 || state.cooldown != 0 || state.hold != 0 {
                let dt = u16::try_from(elapsed).unwrap_or(u16::MAX);
                state.cooldown = state.cooldown.saturating_sub(dt);
                state.hold = state.hold.saturating_sub(dt.min(255) as u8);
                state.score = state.score.saturating_sub(dt.saturating_mul(cfg.decay));
            }
            state.last_tick = now;
            state.count = 0;
        }
        if now < state.last_tick || !state.window.accept(ctx.intent.sequence) {
            return Err(self.flag(state, ctx, Violation::Stale));
        }
        if cfg.mode == Mode::Enforce && state.hold != 0 {
            return Err(self.flag(state, ctx, Violation::Throttled));
        }
        if state.count >= cfg.actions_per_tick {
            return Err(self.flag(state, ctx, Violation::Frequency));
        }
        state.count += 1;
        match ctx.action {
            Action::Move(dx, dy) => {
                let x = f64::from(dx);
                let y = f64::from(dy);
                let squared = x * x + y * y;
                // Reject impossible vectors before computing a square root.
                if !squared.is_finite() || squared > speed * speed {
                    return Err(self.flag(state, ctx, Violation::Movement));
                }
                let cost = if cfg.fixed_step {
                    speed
                } else if y == 0. {
                    x.abs()
                } else if x == 0. {
                    y.abs()
                } else {
                    squared.sqrt()
                };
                if cost > state.distance {
                    return Err(self.flag(state, ctx, Violation::Movement));
                }
                state.distance -= cost;
            }
            _ => {
                if state.cooldown != 0 {
                    return Err(self.flag(state, ctx, Violation::Cooldown));
                }
                state.cooldown = cfg.cooldown;
            }
        }
        if !self.rules.is_empty() && cfg.mode != Mode::Disabled {
            self.evaluate_rules(state, ctx);
        }
        Ok(())
    }

    #[cold]
    fn evaluate_rules(&mut self, state: &mut ActionState, ctx: Context) {
        for index in 0..self.rules.len() {
            let points = match self.rules[index] {
                Rule::Input(f) => f(&ctx),
                Rule::History(f) => f(&ctx, state),
            };
            if points != 0 {
                self.record(state, ctx, Violation::Rule(index as u8), points);
            }
        }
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
        self.integrity.flag(state, ctx, reason);
        ComfortError::forbidden("gameplay intent rejected")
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
        state.account = NonZeroU64::new(principal.account_id.get());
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
        if self
            .actions
            .get(&intent.player)
            .and_then(|s| s.account)
            .map(NonZeroU64::get)
            != Some(source.get())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ComfortEngine;

    #[test]
    fn slot_budget_page_reclamation_and_zero_history_allocation() {
        assert!(size_of::<ActionState>() <= 48);
        assert!(size_of::<Slot>() <= 56);
        let mut engine = ComfortEngine::new(Default::default()).unwrap();
        let s = engine.state_mut();
        let world = comfort_core::WorldId::parse("LOBBY").unwrap();
        let mut players = Vec::with_capacity(PAGE + 1);
        for id in 1..=PAGE + 1 {
            players.push(
                s.spawn_player(SessionId::new(id as u64).unwrap(), world.clone(), 1., 1.)
                    .unwrap(),
            );
        }
        assert_eq!(s.actions.pages.len(), 2);
        for &id in &players[..PAGE] {
            s.despawn_player(id).unwrap();
        }
        assert!(s.actions.pages[0].slots.is_empty());
        assert_eq!(s.actions.pages[1].live, 1);
        s.integrity = Integrity::with_history(Default::default(), 0).unwrap();
        let last = players[PAGE];
        let session = s.players[&last].session_id;
        for seq in 0..1000 {
            assert!(s.move_intent(session, last, seq, 100., 0.).is_err());
        }
        assert_eq!(s.integrity.events.capacity(), 0);
        s.despawn_player(last).unwrap();
        assert!(s.actions.pages.iter().all(|page| page.slots.is_empty()));
        assert!(s.actions.overflow.is_empty());
    }
}
