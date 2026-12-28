//! S3 Comfort Shield: Bounded LRU+TTL per-IP, NAT-subnet (IPv4 `/24`, IPv6 `/64`), and session
//! token-bucket rate limiters, pre-auth admission budget, replay protection, and hysteresis overload shedding.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Mutex;

use comfort_core::{ComfortError, ComfortResult, SessionId, ShieldConfig};

use crate::proxy::canonicalize_ip;

/// Aggregated subnet key (`IPv4 /24` or `IPv6 /64`) to protect shared carrier-grade NAT and prevent
/// IPv6 `/64` address-rotation evasion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubnetKey {
    /// IPv4 `/24` prefix.
    V4Slash24(u32),
    /// IPv6 `/64` prefix.
    V6Slash64(u64),
}

impl SubnetKey {
    /// Computes the subnet bucket key for an IP address.
    pub fn from_ip(ip: IpAddr) -> Self {
        match canonicalize_ip(ip) {
            IpAddr::V4(v4) => Self::V4Slash24(u32::from(v4) & 0xFFFF_FF00),
            IpAddr::V6(v6) => {
                let hi = (u128::from(v6) >> 64) as u64;
                Self::V6Slash64(hi)
            }
        }
    }
}

#[derive(Clone, Debug)]
struct TokenBucket {
    tokens_milli: u64,
    capacity_milli: u64,
    refill_per_sec_milli: u64,
    last_refill_ms: u64,
    last_seen_ms: u64,
}

impl TokenBucket {
    fn new(rps: u32, burst: u32, now_ms: u64) -> Self {
        let cap = u64::from(burst.max(1)) * 1000;
        Self {
            tokens_milli: cap,
            capacity_milli: cap,
            refill_per_sec_milli: u64::from(rps.max(1)) * 1000,
            last_refill_ms: now_ms,
            last_seen_ms: now_ms,
        }
    }

    fn try_acquire(&mut self, cost: u32, now_ms: u64) -> bool {
        let elapsed_ms = now_ms.saturating_sub(self.last_refill_ms);
        if elapsed_ms > 0 {
            let added = (elapsed_ms.saturating_mul(self.refill_per_sec_milli)) / 1000;
            self.tokens_milli = (self.tokens_milli.saturating_add(added)).min(self.capacity_milli);
            self.last_refill_ms = now_ms;
        }
        self.last_seen_ms = self.last_seen_ms.max(now_ms);
        let needed = u64::from(cost.max(1)) * 1000;
        if self.tokens_milli >= needed {
            self.tokens_milli -= needed;
            true
        } else {
            false
        }
    }
}

#[derive(Debug)]
struct BoundedBucketMap<K: Copy + Eq + std::hash::Hash> {
    capacity: usize,
    ttl_ms: u64,
    map: HashMap<K, TokenBucket>,
    order: VecDeque<(K, u64)>,
    evictions: u64,
}

impl<K: Copy + Eq + std::hash::Hash> BoundedBucketMap<K> {
    fn new(capacity: usize, ttl_ms: u64) -> Self {
        Self {
            capacity: capacity.max(16),
            ttl_ms: ttl_ms.max(1000),
            map: HashMap::with_capacity(capacity.min(4096)),
            order: VecDeque::with_capacity(capacity.min(4096)),
            evictions: 0,
        }
    }

    fn check(&mut self, key: K, rps: u32, burst: u32, cost: u32, now_ms: u64) -> bool {
        self.reclaim_expired(now_ms);
        if let Some(bucket) = self.map.get_mut(&key) {
            return bucket.try_acquire(cost, now_ms);
        }
        if self.map.len() >= self.capacity {
            // One queue entry per live key. Give recently used keys a second
            // chance, but never scan a full table under the admission lock.
            for attempt in 0..8 {
                let (old_key, stamp) = self
                    .order
                    .pop_front()
                    .expect("live bucket has a queue entry");
                let seen = self.map[&old_key].last_seen_ms;
                if seen <= stamp || attempt == 7 {
                    self.map.remove(&old_key);
                    self.evictions = self.evictions.saturating_add(1);
                    break;
                }
                self.order.push_back((old_key, seen));
            }
        }
        let mut bucket = TokenBucket::new(rps, burst, now_ms);
        let ok = bucket.try_acquire(cost, now_ms);
        self.map.insert(key, bucket);
        self.order.push_back((key, now_ms));
        ok
    }

    fn reclaim_expired(&mut self, now_ms: u64) {
        let mut steps = 0usize;
        while steps < 8 {
            steps += 1;
            let Some(&(front_key, _)) = self.order.front() else {
                break;
            };
            let expired = self
                .map
                .get(&front_key)
                .map(|b| now_ms.saturating_sub(b.last_seen_ms) > self.ttl_ms)
                .unwrap_or(true);
            if expired {
                self.order.pop_front();
                self.map.remove(&front_key);
            } else {
                break;
            }
        }
    }
}

/// Overload shedding operating state controlled with hysteresis watermarks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverloadMode {
    /// Normal operation: both pre-auth and authenticated traffic admitted within rate limits.
    Normal,
    /// Overload active: pre-authentication bursts are shed first while established sessions continue.
    SheddingPreAuth,
}

/// Operator override policy for [`ShieldEngine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatorShieldOverride {
    /// Automatic hysteresis control based on live utilization percentage.
    Auto,
    /// Force normal admission (operator bypass for false-positive mitigation).
    ForceNormal,
    /// Force pre-authentication shedding during active incident response.
    ForceShedPreAuth,
}

/// Strictly ordered replay guard. Zero is valid on a fresh stream. Never wraps.
///
/// ```
/// use comfort_security::shield::OrderedReplay;
/// let mut order = OrderedReplay::default();
/// assert!(order.accept(0));
/// assert!(order.accept(2));
/// assert!(!order.accept(1));
/// ```
#[derive(Clone, Debug, Default)]
pub struct OrderedReplay(Option<u64>);

impl OrderedReplay {
    /// Highest accepted sequence, or None before the first input.
    #[inline]
    pub fn highest(&self) -> Option<u64> {
        self.0
    }

    /// Check a strict sequence against a caller-owned cursor without modifying it.
    ///
    /// ```
    /// use comfort_security::shield::OrderedReplay;
    /// assert!(OrderedReplay::is_fresh(None, 0));
    /// assert!(!OrderedReplay::is_fresh(Some(u64::MAX), 0));
    /// ```
    #[inline]
    pub fn is_fresh(previous: Option<u64>, seq: u64) -> bool {
        previous.is_none_or(|last| seq > last)
    }

    /// Records a sequence only if it advances this stream.
    #[inline]
    pub fn accept(&mut self, seq: u64) -> bool {
        if !Self::is_fresh(self.0, seq) {
            return false;
        }
        self.0 = Some(seq);
        true
    }
}

/// Sliding 64-packet anti-replay window for sequenced authenticated protocol messages.
#[derive(Clone, Debug, Default)]
pub struct ReplayWindow {
    order: OrderedReplay,
    bitmap: u64,
}

impl ReplayWindow {
    /// Creates a fresh replay protection window.
    pub const fn new() -> Self {
        Self {
            order: OrderedReplay(None),
            bitmap: 0,
        }
    }

    /// Accepts only a new high-water mark on an ordered action stream.
    ///
    /// ```
    /// use comfort_security::shield::ReplayWindow;
    /// let mut window = ReplayWindow::new();
    /// assert!(window.accept_ordered(10));
    /// assert!(!window.accept_ordered(9));
    /// ```
    #[inline]
    pub fn accept_ordered(&mut self, seq: u64) -> bool {
        let previous = self.order.highest();
        if !self.order.accept(seq) {
            return false;
        }
        self.bitmap = match previous {
            Some(last) if seq - last < 64 => (self.bitmap << (seq - last)) | 1,
            _ => 1,
        };
        true
    }

    /// Validates and records `seq`, returning `false` if `seq` is a duplicate or older than the 64-packet window.
    pub fn accept(&mut self, seq: u64) -> bool {
        if self.accept_ordered(seq) {
            return true;
        }
        let delta = self.order.highest().expect("already initialized") - seq;
        if delta >= 64 || self.bitmap & (1 << delta) != 0 {
            return false;
        }
        self.bitmap |= 1 << delta;
        true
    }
}

/// Telemetry snapshot of Shield admission and rejection counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShieldSnapshot {
    /// Current overload mode.
    pub mode_shedding: bool,
    /// Active tracked IP entries (`<= limiter_table_capacity`).
    pub tracked_ips: usize,
    /// Active tracked subnet entries (`<= limiter_table_capacity`).
    pub tracked_subnets: usize,
    /// Successful pre-auth checks, including connection admission. This counts checks, not unique clients.
    pub admitted_total: u64,
    /// Total requests dropped by per-IP limiter.
    pub dropped_ip_rate: u64,
    /// Total requests dropped by NAT/IPv6 subnet limiter.
    pub dropped_subnet_rate: u64,
    /// Total pre-auth requests dropped by global pre-auth admission budget or overload shedding.
    pub dropped_pre_auth_shed: u64,
    /// Total bounded table evictions under high-cardinality IP churn.
    pub table_evictions: u64,
}

/// Counters for Shield's authenticated-session limiter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ShieldSessionMetrics {
    /// Active authenticated session buckets tracked by Shield.
    pub tracked_sessions: usize,
    /// Requests rejected by the authenticated-session limiter.
    pub dropped_session_rate: u64,
}

#[derive(Debug)]
struct ShieldInner {
    cfg: ShieldConfig,
    ip_buckets: BoundedBucketMap<IpAddr>,
    subnet_buckets: BoundedBucketMap<SubnetKey>,
    session_buckets: BoundedBucketMap<SessionId>,
    pre_auth_global: TokenBucket,
    mode: OverloadMode,
    override_mode: OperatorShieldOverride,
    utilization_pct: u8,
    admitted_total: u64,
    dropped_ip_rate: u64,
    dropped_subnet_rate: u64,
    dropped_session_rate: u64,
    dropped_pre_auth_shed: u64,
    events: VecDeque<ShieldEvent>,
}

/// Identity-free pressure transition. Only the last 64 transitions are retained.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShieldEvent {
    /// New admission mode.
    pub mode: OverloadMode,
    /// Bounded utilization sample that triggered this decision.
    pub utilization_pct: u8,
    /// Operator policy in effect.
    pub policy: OperatorShieldOverride,
}

/// Thread-safe, memory-bounded anti-DDoS admission, rate-limiting, and hysteresis shedding engine.
#[derive(Debug)]
pub struct ShieldEngine {
    inner: Mutex<ShieldInner>,
}

impl ShieldEngine {
    /// Builds a [`ShieldEngine`] from validated [`ShieldConfig`].
    pub fn new(cfg: ShieldConfig, now_ms: u64) -> Self {
        let cap = cfg.limiter_table_capacity;
        let ttl = cfg.entry_ttl_ms;
        let pre_rps = cfg.pre_auth_global_rps;
        Self {
            inner: Mutex::new(ShieldInner {
                cfg,
                ip_buckets: BoundedBucketMap::new(cap, ttl),
                subnet_buckets: BoundedBucketMap::new(cap / 2 + 16, ttl),
                session_buckets: BoundedBucketMap::new(cap, ttl),
                pre_auth_global: TokenBucket::new(pre_rps, pre_rps.saturating_mul(2), now_ms),
                mode: OverloadMode::Normal,
                override_mode: OperatorShieldOverride::Auto,
                utilization_pct: 0,
                admitted_total: 0,
                dropped_ip_rate: 0,
                dropped_subnet_rate: 0,
                dropped_session_rate: 0,
                dropped_pre_auth_shed: 0,
                events: VecDeque::new(),
            }),
        }
    }

    /// Updates hysteresis overload state from current server utilization percentage (`0..=100`).
    pub fn update_utilization(&self, utilization_pct: u8) -> OverloadMode {
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.utilization_pct = utilization_pct.min(100);
        Self::refresh_mode(&mut guard);
        guard.mode
    }

    fn refresh_mode(guard: &mut ShieldInner) {
        let previous = guard.mode;
        let utilization_pct = guard.utilization_pct;
        match guard.override_mode {
            OperatorShieldOverride::ForceNormal => {
                guard.mode = OverloadMode::Normal;
            }
            OperatorShieldOverride::ForceShedPreAuth => {
                guard.mode = OverloadMode::SheddingPreAuth;
            }
            OperatorShieldOverride::Auto => match guard.mode {
                OverloadMode::Normal => {
                    if utilization_pct >= guard.cfg.overload_enter_utilization_pct {
                        guard.mode = OverloadMode::SheddingPreAuth;
                    }
                }
                OverloadMode::SheddingPreAuth => {
                    if utilization_pct <= guard.cfg.overload_exit_utilization_pct {
                        guard.mode = OverloadMode::Normal;
                    }
                }
            },
        }
        if previous != guard.mode {
            if guard.events.len() == 64 {
                guard.events.pop_front();
            }
            guard.events.push_back(ShieldEvent {
                mode: guard.mode,
                utilization_pct,
                policy: guard.override_mode,
            });
        }
    }

    /// Reads recent pressure transitions in chronological order.
    pub fn recent_events(&self) -> Vec<ShieldEvent> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .events
            .iter()
            .copied()
            .collect()
    }

    /// Sets operator override policy (for incident response or false-positive recovery).
    pub fn set_operator_override(
        &self,
        policy: OperatorShieldOverride,
        current_utilization_pct: u8,
    ) {
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.override_mode = policy;
        guard.utilization_pct = current_utilization_pct.min(100);
        Self::refresh_mode(&mut guard);
    }

    /// Evaluates pre-authentication admission (new handshakes, unauthenticated HTTP requests).
    pub fn check_pre_auth(&self, source_ip: IpAddr, cost: u32, now_ms: u64) -> ComfortResult<()> {
        let ip = canonicalize_ip(source_ip);
        let mut g = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        Self::admit_preauth(&mut g, ip, cost, now_ms)
    }

    fn admit_preauth(g: &mut ShieldInner, ip: IpAddr, cost: u32, now_ms: u64) -> ComfortResult<()> {
        // Adaptive traffic shedding: between exit and enter watermarks in Auto mode, apply 2x
        // token cost to pre-auth bursts so rising load throttles anonymous floods smoothly.
        let effective_cost = if g.override_mode == OperatorShieldOverride::Auto
            && g.mode == OverloadMode::Normal
            && g.utilization_pct > g.cfg.overload_exit_utilization_pct
        {
            cost.max(1).saturating_mul(2)
        } else {
            cost.max(1)
        };
        if g.mode == OverloadMode::SheddingPreAuth {
            g.dropped_pre_auth_shed += 1;
            return Err(ComfortError::overloaded(
                "pre-authentication traffic shed due to admission pressure",
            ));
        }
        let ip_rps = g.cfg.per_ip_rps;
        let ip_burst = g.cfg.per_ip_burst;
        if !g
            .ip_buckets
            .check(ip, ip_rps, ip_burst, effective_cost, now_ms)
        {
            g.dropped_ip_rate += 1;
            return Err(ComfortError::rate_limited("source IP rate limit exceeded"));
        }
        let subnet = SubnetKey::from_ip(ip);
        let sub_rps = g.cfg.per_subnet_rps;
        let sub_burst = g.cfg.per_subnet_burst;
        if !g
            .subnet_buckets
            .check(subnet, sub_rps, sub_burst, effective_cost, now_ms)
        {
            g.dropped_subnet_rate += 1;
            return Err(ComfortError::rate_limited("subnet rate limit exceeded"));
        }
        if !g.pre_auth_global.try_acquire(effective_cost, now_ms) {
            g.dropped_pre_auth_shed += 1;
            return Err(ComfortError::overloaded(
                "pre-authentication budget exhausted",
            ));
        }
        g.admitted_total += 1;
        Ok(())
    }

    /// Evaluates new connection admission composing global connection capacity, adaptive
    /// utilization hysteresis, IPv4 `/24` & IPv6 `/64` subnet limits, and per-IP quotas.
    pub fn check_connection_admission(
        &self,
        source_ip: IpAddr,
        active_connections: usize,
        max_connections: usize,
        now_ms: u64,
    ) -> ComfortResult<()> {
        let cap = max_connections.max(1);
        let at_capacity = active_connections >= max_connections;
        let pct = if at_capacity {
            100
        } else {
            u8::try_from((active_connections.saturating_mul(100) / cap).min(100)).unwrap_or(100)
        };
        let ip = canonicalize_ip(source_ip);
        let mut g = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        g.utilization_pct = pct;
        Self::refresh_mode(&mut g);

        if at_capacity {
            g.dropped_pre_auth_shed += 1;
            return Err(ComfortError::overloaded(
                "global deployment connection capacity reached",
            ));
        }
        Self::admit_preauth(&mut g, ip, 2, now_ms)
    }

    /// Evaluates authenticated session traffic (survives pre-auth overload shedding so active players stay stable!).
    /// The authenticated session ID alone owns the quota. IP changes (mobile roaming)
    /// cannot reset it. Callers must authenticate the session before this check.
    pub fn check_authenticated_session(
        &self,
        session_id: SessionId,
        _source_ip: IpAddr,
        cost: u32,
        now_ms: u64,
    ) -> ComfortResult<()> {
        let mut g = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        // Authenticated sessions get their own dedicated bucket (2x standard IP budget) so NAT neighbors don't drop them.
        let sess_rps = g.cfg.per_ip_rps.saturating_mul(2);
        let sess_burst = g.cfg.per_ip_burst.saturating_mul(2);
        if !g
            .session_buckets
            .check(session_id, sess_rps, sess_burst, cost, now_ms)
        {
            g.dropped_session_rate += 1;
            return Err(ComfortError::rate_limited("session rate limit exceeded"));
        }
        Ok(())
    }

    /// Returns the Shield admission and rejection counters.
    pub fn snapshot(&self) -> ShieldSnapshot {
        self.snapshot_with_session_metrics().0
    }

    /// Reads the admission and authenticated-session counters under the same lock.
    ///
    /// ```
    /// use comfort_core::ShieldConfig;
    /// use comfort_security::shield::ShieldEngine;
    ///
    /// let shield = ShieldEngine::new(ShieldConfig::default(), 0);
    /// let (admission, sessions) = shield.snapshot_with_session_metrics();
    /// assert_eq!(admission.admitted_total, 0);
    /// assert_eq!(sessions.tracked_sessions, 0);
    /// ```
    pub fn snapshot_with_session_metrics(&self) -> (ShieldSnapshot, ShieldSessionMetrics) {
        let g = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let admission = ShieldSnapshot {
            mode_shedding: g.mode == OverloadMode::SheddingPreAuth,
            tracked_ips: g.ip_buckets.map.len(),
            tracked_subnets: g.subnet_buckets.map.len(),
            admitted_total: g.admitted_total,
            dropped_ip_rate: g.dropped_ip_rate,
            dropped_subnet_rate: g.dropped_subnet_rate,
            dropped_pre_auth_shed: g.dropped_pre_auth_shed,
            table_evictions: g.ip_buckets.evictions
                + g.subnet_buckets.evictions
                + g.session_buckets.evictions,
        };
        let sessions = ShieldSessionMetrics {
            tracked_sessions: g.session_buckets.map.len(),
            dropped_session_rate: g.dropped_session_rate,
        };
        (admission, sessions)
    }
}
