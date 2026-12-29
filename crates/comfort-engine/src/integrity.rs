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
    /// Strict fixed-cadence enforcement for hosts that never batch movement.
    /// Allows one action per tick and no banked movement. Review-only signals
    /// stay advisory. Use observation first to calibrate against legitimate lag.
    pub fn strict() -> Self {
        Self {
            fixed_step: true,
            jitter_ticks: 0,
            actions_per_tick: 1,
            ..Self::hardened()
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

/// One retained decision including the rule weight before decay or saturation.
/// The event carries authoritative tick, position, attempted input, reason,
/// rejection, resulting hold and any advisory recommendation.
#[derive(Clone, Copy, Debug)]
pub struct Decision {
    /// Existing decision context. Recommendations are never applied automatically.
    pub event: ViolationEvent,
    /// Rule severity points, even when scoring is disabled.
    pub severity: u16,
    /// Policy active when the decision was made.
    pub mode: Mode,
}

impl Decision {
    /// Stable built-in identifiers for policy version 1. IDs 256 and above
    /// denote legacy callback slots and require a pinned registration order.
    pub fn rule_id(&self) -> u16 {
        match self.event.reason {
            Violation::Ownership => 1,
            Violation::Stale => 2,
            Violation::Movement => 3,
            Violation::Frequency => 4,
            Violation::Cooldown => 5,
            Violation::Reach => 6,
            Violation::Inventory => 7,
            Violation::Economy => 8,
            Violation::Throttled => 9,
            Violation::Rule(index) => 256 + u16::from(index),
        }
    }
}

/// Fixed-size replay, budget and detection state. Drop on despawn.
#[derive(Debug, Clone)]
pub struct ActionState {
    last_sequence: u64,
    account: Option<NonZeroU64>,
    last_tick: u64,
    cooldown: u16,
    hold: u8,
    distance: f64,
    count: u8,
    score: u16,
    violations: u16,
}

impl Default for ActionState {
    fn default() -> Self {
        Self {
            last_sequence: 0,
            last_tick: 0,
            // Credit is always nonnegative after initialization. Use its unused
            // negative range for the empty cursor so every u64 sequence is valid.
            distance: -1.,
            account: None,
            cooldown: 0,
            hold: 0,
            count: 0,
            score: 0,
            violations: 0,
        }
    }
}

impl ActionState {
    /// Remaining movement credit in tiles after the current input.
    pub fn movement_credit(&self) -> f64 {
        self.distance.max(0.)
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

// A normal block needs one base ID and one occupancy bit per slot. When a
// reconnect reuses an index from a different generation, materialize full
// keys for just that block. A zero key is always vacant.
#[derive(Debug)]
enum Keys {
    Sequential { base: u64, used: [u64; PAGE / 64] },
    Mixed(Box<[u64]>),
}

impl Keys {
    #[inline]
    fn get(&self, index: usize) -> u64 {
        match self {
            Self::Sequential { base, used } => {
                if used[index / 64] & (1 << (index % 64)) == 0 {
                    0
                } else {
                    base + index as u64
                }
            }
            Self::Mixed(keys) => keys[index],
        }
    }

    fn set(&mut self, index: usize, id: u64, len: usize) {
        match self {
            Self::Sequential { base, used } if id == 0 || id - index as u64 == *base => {
                let mask = 1 << (index % 64);
                let word = &mut used[index / 64];
                if id == 0 {
                    *word &= !mask;
                } else {
                    *word |= mask;
                }
            }
            Self::Sequential { .. } => {
                let mut keys: Box<[_]> = (0..len).map(|i| self.get(i)).collect();
                keys[index] = id;
                *self = Self::Mixed(keys);
            }
            Self::Mixed(keys) => keys[index] = id,
        }
    }
}

#[derive(Debug)]
struct Page {
    slots: Box<[ActionState]>,
    keys: Keys,
    live: usize,
}

impl Page {
    fn new(base: u64, len: usize) -> Self {
        Self {
            slots: vec![ActionState::default(); len].into_boxed_slice(),
            keys: Keys::Sequential {
                base,
                used: [0; PAGE / 64],
            },
            live: 0,
        }
    }

    fn clear(&mut self, index: usize) {
        self.keys.set(index, 0, self.slots.len());
        self.slots[index] = ActionState::default();
        self.live -= 1;
    }
}

#[derive(Debug)]
pub(crate) struct ActionTable {
    pages: Vec<Option<Page>>,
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
            for block in &mut self.pages {
                let Some(page) = block else { continue };
                for index in 0..page.slots.len() {
                    if let Some(key) = PlayerId::new(page.keys.get(index)) {
                        if !players.contains_key(&key) {
                            page.clear(index);
                            self.occupied -= 1;
                        }
                    }
                }
                if page.live == 0 {
                    *block = None;
                }
            }
            self.overflow.retain(|key, _| players.contains_key(key));
        }
        self.insert(id);
    }

    fn insert(&mut self, id: PlayerId) {
        let (block, index) = self.index(id);
        if block >= self.pages.len() {
            self.pages.resize_with(block + 1, || None);
        }
        let page = self.pages[block]
            .get_or_insert_with(|| Page::new(id.get() - index as u64, PAGE.min(self.mask + 1)));
        if page.keys.get(index) == 0 {
            page.keys.set(index, id.get(), page.slots.len());
            page.live += 1;
            self.occupied += 1;
        } else {
            // A previous generation can still own this slot. Never overwrite it.
            self.overflow.insert(id, ActionState::default());
        }
    }

    pub(crate) fn remove(&mut self, id: &PlayerId) {
        let (block, index) = self.index(*id);
        if let Some(Some(page)) = self.pages.get_mut(block) {
            if id.get() != 0 && page.keys.get(index) == id.get() {
                page.clear(index);
                self.occupied -= 1;
                if page.live == 0 {
                    self.pages[block] = None;
                }
                return;
            }
        }
        if self.overflow.remove(id).is_some() && self.overflow.is_empty() {
            self.overflow.shrink_to_fit();
        }
    }

    fn get(&self, id: &PlayerId) -> Option<&ActionState> {
        let (block, index) = self.index(*id);
        match self.pages.get(block)? {
            Some(page) if id.get() != 0 && page.keys.get(index) == id.get() => {
                Some(&page.slots[index])
            }
            _ => self.overflow.get(id),
        }
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, id: &PlayerId) -> Option<&mut ActionState> {
        let (block, index) = self.index(*id);
        match self.pages.get_mut(block)? {
            Some(page) if id.get() != 0 && page.keys.get(index) == id.get() => {
                Some(&mut page.slots[index])
            }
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
    Signal(u32, u16, fn(&Context, &ActionState) -> Option<Signal>),
}

/// Review-only heuristic. Confidence never changes gameplay permissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signal {
    /// Operator-defined impact rating.
    pub severity: u8,
    /// Estimated confidence percentage, capped at 100 when recorded.
    pub confidence: u8,
}

/// Identity scoped to a server entity lifetime. Keep in protected operator storage.
#[derive(Debug, Clone, Copy)]
pub struct Review {
    /// Stable server-assigned detector identifier.
    pub rule_id: u32,
    /// Detector revision.
    pub version: u16,
    /// Entity at observation.
    pub player: PlayerId,
    /// Authoritative simulation time.
    pub tick: TickNumber,
    /// Bounded classification.
    pub signal: Signal,
}

/// Checks velocity and acceleration against server-defined limits in 2D or 3D.
/// Use authoritative time in seconds and reset the baseline on server impulses.
///
/// ```
/// assert!(comfort_engine::integrity::motion_allowed([0.;3],[1.,0.,0.],0.5,2.,2.));
/// ```
pub fn motion_allowed<const N: usize>(
    previous: [f32; N],
    velocity: [f32; N],
    seconds: f32,
    max_speed: f32,
    max_accel: f32,
) -> bool {
    if !matches!(N, 2 | 3)
        || !seconds.is_finite()
        || seconds <= 0.
        || !max_speed.is_finite()
        || max_speed < 0.
        || !max_accel.is_finite()
        || max_accel < 0.
    {
        return false;
    }
    let mut speed = 0.;
    let mut change = 0.;
    for (prev, v) in previous.into_iter().zip(velocity) {
        let v = f64::from(v);
        let delta = v - f64::from(prev);
        speed += v * v;
        change += delta * delta;
    }
    speed <= f64::from(max_speed).powi(2)
        && change <= (f64::from(max_accel) * f64::from(seconds)).powi(2)
}

/// Server policy with bounded FIFO telemetry and ordered rule registration.
#[derive(Debug)]
pub struct Integrity {
    config: IntegrityConfig,
    capacity: f64,
    rules: Vec<Rule>,
    events: VecDeque<Decision>,
    reviews: VecDeque<Review>,
    history: usize,
    dropped: u64,
}

impl Default for Integrity {
    fn default() -> Self {
        Self::from_config(IntegrityConfig::default(), HISTORY)
    }
}

impl Integrity {
    fn from_config(config: IntegrityConfig, history: usize) -> Self {
        Self {
            capacity: f64::from(config.speed) * f64::from(1 + config.jitter_ticks),
            config,
            rules: Vec::new(),
            events: VecDeque::new(),
            reviews: VecDeque::new(),
            history,
            dropped: 0,
        }
    }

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
        Ok(Self::from_config(config, history))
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

    /// Adds a Guardian detector to the shared eight-rule budget. Signals only
    /// enter a bounded review channel, even in enforcement mode.
    ///
    /// ```
    /// use comfort_engine::integrity::*;
    /// let mut policy=Integrity::default();
    /// policy.register_signal(100,1,|_,state| (state.actions_this_tick()>5)
    ///     .then_some(Signal{severity:1,confidence:40}))?;
    /// # Ok::<(),comfort_core::ComfortError>(())
    /// ```
    pub fn register_signal(
        &mut self,
        id: u32,
        version: u16,
        rule: fn(&Context, &ActionState) -> Option<Signal>,
    ) -> ComfortResult<()> {
        if id == 0
            || version == 0
            || self
                .rules
                .iter()
                .any(|r| matches!(r,Rule::Signal(existing,..) if *existing==id))
        {
            return Err(ComfortError::validation(
                "invalid or duplicate detector ID or version",
            ));
        }
        self.add_rule(Rule::Signal(id, version, rule))
    }

    /// Drains review-only signals in observation order.
    pub fn drain_reviews(&mut self) -> impl Iterator<Item = Review> + '_ {
        self.reviews.drain(..)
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
        self.drain_decisions().map(|d| d.event)
    }
    /// Drains the same bounded FIFO as drain, retaining severity and mode.
    /// Consume one view per tick. Keep evidence in private operator storage.
    ///
    /// ```
    /// let mut guard=comfort_engine::integrity::Integrity::default();
    /// assert_eq!(guard.drain_decisions().count(),0);
    /// ```
    pub fn drain_decisions(&mut self) -> impl Iterator<Item = Decision> + '_ {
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
        self.events.push_back(Decision {
            severity: points,
            mode: cfg.mode,
            event: ViolationEvent {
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
            },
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
    // Let fixed-action adapters discard unrelated branches and materialize
    // the full context only on rejection or when invoking a rule.
    #[inline(always)]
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
        let first = state.distance < 0.;
        if first || elapsed != 0 {
            state.distance = if elapsed > u64::from(cfg.jitter_ticks) || first {
                self.capacity
            } else {
                (state.distance + elapsed as f64 * speed).min(self.capacity)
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
        let previous = (!first).then_some(state.last_sequence);
        if now < state.last_tick || !OrderedReplay::is_fresh(previous, ctx.intent.sequence) {
            return Err(self.flag(state, ctx, Violation::Stale));
        }
        state.last_sequence = ctx.intent.sequence;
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
                let cost = if !cfg.fixed_step && (x == 0. || y == 0.) {
                    let length = x.abs() + y.abs();
                    if !length.is_finite() || length > speed {
                        return Err(self.flag(state, ctx, Violation::Movement));
                    }
                    length
                } else {
                    let squared = x * x + y * y;
                    if !squared.is_finite() || squared > speed * speed {
                        return Err(self.flag(state, ctx, Violation::Movement));
                    }
                    if cfg.fixed_step {
                        speed
                    } else {
                        squared.sqrt()
                    }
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
                Rule::Signal(rule_id, version, f) => {
                    if let Some(mut signal) = f(&ctx, state) {
                        signal.confidence = signal.confidence.min(100);
                        if self.reviews.len() == self.history {
                            self.dropped = self.dropped.saturating_add(1);
                            if self.history == 0 {
                                continue;
                            }
                            self.reviews.pop_front();
                        }
                        self.reviews.push_back(Review {
                            rule_id,
                            version,
                            player: ctx.intent.player,
                            tick: ctx.tick,
                            signal,
                        });
                    }
                    continue;
                }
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
    fn sequential_20k_with_full_history_and_rules_fits_one_decimal_mb() {
        let mut table = ActionTable::new(20_000);
        let mut guard = Integrity::default();
        for _ in 0..MAX_RULES {
            guard.register_rule(|_| 1).unwrap();
        }
        for n in 1..=20_000 {
            let player = PlayerId::new(n).unwrap();
            let session = SessionId::new(n).unwrap();
            table.insert(player);
            let state = table.get_mut(&player).unwrap();
            state.account = NonZeroU64::new(n);
            let ctx = Context {
                intent: Intent {
                    session,
                    player,
                    sequence: 0,
                },
                tick: TickNumber(0),
                position: (1., 1.),
                action: Action::Move(0.25, 0.),
            };
            guard.inspect(state, session, ctx).unwrap();
        }
        assert_eq!(guard.events.len(), HISTORY);
        assert_eq!(table.occupied, 20_000);
        assert_eq!(table.overflow.capacity(), 0);
        let slots: usize = table
            .pages
            .iter()
            .flatten()
            .map(|page| {
                assert!(matches!(page.keys, Keys::Sequential { .. }));
                size_of_val(&*page.slots)
            })
            .sum();
        let pages = table.pages.capacity() * size_of::<Option<Page>>();
        let events = guard.events.capacity() * size_of::<Decision>();
        let rules = guard.rules.capacity() * size_of::<Rule>();
        let fixed = size_of::<Integrity>() + size_of::<ActionTable>();
        let bytes = slots + pages + events + rules + fixed;
        println!("{slots} slots + {pages} pages + {events} events + {rules} rules + {fixed} fixed = {bytes} bytes");
        assert!(bytes < 1_000_000);
    }

    #[test]
    fn mixed_generations_preserve_cursor_identity_and_release_storage() {
        for capacity in [2, 64, 256, 512] {
            let mut table = ActionTable::new(capacity);
            let id = |n| PlayerId::new(n).unwrap();
            let first = id(1);
            let second = id(2);
            let other = id(1 + capacity as u64);
            let colliding = id(2 + capacity as u64);
            table.insert(first);
            table.insert(second);
            table.get_mut(&first).unwrap().score = 9;
            table.get_mut(&second).unwrap().last_sequence = u64::MAX;
            table.remove(&first);
            table.insert(other);
            table.insert(colliding);
            assert!(matches!(
                table.pages[0].as_ref().unwrap().keys,
                Keys::Mixed(_)
            ));
            assert!(table.get(&first).is_none());
            assert!(table.get(&PlayerId::from_raw_unchecked(0)).is_none());
            assert_eq!(table.get(&second).unwrap().last_sequence, u64::MAX);
            assert_eq!(table.get(&other).unwrap().score(), 0);
            table.get_mut(&colliding).unwrap().score = 12;
            table.remove(&second);
            table.remove(&other);
            assert!(table.pages[0].is_none());
            assert_eq!(table.get_mut(&colliding).unwrap().score, 12);
            table.remove(&colliding);
            assert_eq!(table.overflow.capacity(), 0);
            assert_eq!(table.occupied, 0);
        }
    }

    #[test]
    fn slot_budget_page_reclamation_and_zero_history_allocation() {
        assert!(size_of::<ActionState>() <= 40);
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
        assert!(s.actions.pages[0].is_none());
        assert_eq!(s.actions.pages[1].as_ref().unwrap().live, 1);
        s.integrity = Integrity::with_history(Default::default(), 0).unwrap();
        let last = players[PAGE];
        let session = s.players[&last].session_id;
        for seq in 0..1000 {
            assert!(s.move_intent(session, last, seq, 100., 0.).is_err());
        }
        assert_eq!(s.integrity.events.capacity(), 0);
        s.despawn_player(last).unwrap();
        assert!(s.actions.pages.iter().all(Option::is_none));
        assert!(s.actions.overflow.is_empty());
    }
}

/// Operator adjudication of a review-only detector observation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReviewOutcome {
    /// The operator confirmed the detector finding.
    Confirmed,
    /// The action was legitimate.
    FalsePositive,
    /// Insufficient evidence. Excluded from the decided sample.
    Inconclusive,
}

/// Constant-space counts for one detector version. These never change enforcement.
/// Submit each independently adjudicated review once. The caller owns deduplication.
///
/// ```
/// use comfort_engine::integrity::ReviewTally;
/// let tally = ReviewTally::new(12, 1)?;
/// assert_eq!(tally.counts(), (0,0,0));
/// # Ok::<(), comfort_core::ComfortError>(())
/// ```
#[derive(Debug)]
pub struct ReviewTally {
    detector: (u32, u16),
    counts: [u64; 3],
}

impl ReviewTally {
    /// Use the same nonzero identity as [Integrity::register_signal].
    pub fn new(rule_id: u32, version: u16) -> ComfortResult<Self> {
        if rule_id == 0 || version == 0 {
            return Err(ComfortError::validation("invalid detector identity"));
        }
        Ok(Self {
            detector: (rule_id, version),
            counts: [0; 3],
        })
    }
    /// Reject unrelated observations without retaining player identity or changing counts.
    pub fn record(&mut self, review: &Review, outcome: ReviewOutcome) -> ComfortResult<()> {
        if self.detector != (review.rule_id, review.version) {
            return Err(ComfortError::validation("detector mismatch"));
        }
        let count = &mut self.counts[outcome as usize];
        *count = count
            .checked_add(1)
            .ok_or_else(|| ComfortError::limit_exceeded("review count exhausted"))?;
        Ok(())
    }
    /// Confirmed, false positive and inconclusive counts, in that order.
    pub fn counts(&self) -> (u64, u64, u64) {
        (self.counts[0], self.counts[1], self.counts[2])
    }
}
