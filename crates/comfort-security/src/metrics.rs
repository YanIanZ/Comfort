//! S6 Comfort Sentinel/Pulse: Zero-external-telemetry-by-default, bounded-cardinality metrics,
//! fixed tick latency histogram, health/readiness evaluator, and Prometheus text exposition.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::{collections::VecDeque, sync::Mutex};

use comfort_core::ErrorKind;

use crate::shield::{ShieldEngine, ShieldSnapshot};

const TICK_BUCKETS_US: [u64; 7] = [500, 1_000, 5_000, 12_000, 15_000, 50_000, 100_000];

/// Closed classifications keep untrusted values out of metrics and evidence.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[repr(u8)]
pub enum SecurityEvent {
    /// Rejected credentials or permissions.
    AuthDenied,
    /// Admission entered protective shedding.
    Pressure,
    /// Admission returned to normal.
    Recovery,
    /// Guardian observation.
    Guardian,
    /// Transaction conflict.
    Conflict,
    /// Storage error.
    Storage,
    /// Script failed or was denied.
    Script,
    /// Automatic admission restored by operator.
    OverrideAuto,
    /// Normal admission forced by operator.
    OverrideNormal,
    /// Shedding forced by operator.
    OverrideShed,
    /// TLS reload completed.
    CertReload,
}

/// Identity-free evidence for consecutive events of one class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Incident {
    /// Process-local correlation number.
    pub id: u64,
    /// Fixed category.
    pub event: SecurityEvent,
    /// First timestamp from this producer in milliseconds.
    pub first_ms: u64,
    /// Latest timestamp.
    pub last_ms: u64,
    /// Number of events in this group.
    pub count: u64,
}

#[derive(Debug)]
struct Evidence {
    next: u64,
    limit: usize,
    records: VecDeque<Incident>,
}

/// Bounded-cardinality metrics registry with nonblocking evidence writes (zero dynamic string label explosion).
#[derive(Debug)]
pub struct SentinelMetrics {
    evidence: Mutex<Evidence>,
    evidence_drops: AtomicU64,
    security: [AtomicU64; 11],
    ready: AtomicBool,
    active_connections: AtomicU64,
    transport: [AtomicU64; 5],
    overruns: AtomicU64,
    queue_depth: AtomicU64,
    http_requests_total: AtomicU64,
    http_rejected_total: AtomicU64,
    tls_expiry_remaining_secs: AtomicI64,
    ticks_total: AtomicU64,
    tick_sum_us: AtomicU64,
    tick_bucket_counts: [AtomicU64; TICK_BUCKETS_US.len() + 1],
    errors_by_kind: [AtomicU64; 15],
}

impl Default for SentinelMetrics {
    fn default() -> Self {
        Self::new()
    }
}

impl SentinelMetrics {
    /// Creates a zero-initialized bounded metrics collector.
    pub const fn new() -> Self {
        Self {
            security: [const { AtomicU64::new(0) }; 11],
            evidence: Mutex::new(Evidence {
                next: 1,
                limit: 64,
                records: VecDeque::new(),
            }),
            evidence_drops: AtomicU64::new(0),
            ready: AtomicBool::new(false),
            active_connections: AtomicU64::new(0),
            transport: [const { AtomicU64::new(0) }; 5],
            overruns: AtomicU64::new(0),
            queue_depth: AtomicU64::new(0),
            http_requests_total: AtomicU64::new(0),
            http_rejected_total: AtomicU64::new(0),
            tls_expiry_remaining_secs: AtomicI64::new(0),
            ticks_total: AtomicU64::new(0),
            tick_sum_us: AtomicU64::new(0),
            tick_bucket_counts: [const { AtomicU64::new(0) }; TICK_BUCKETS_US.len() + 1],
            errors_by_kind: [
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
            ],
        }
    }

    /// Sets retained groups, capped at 256. Zero disables evidence.
    pub fn set_incident_limit(&self, limit: usize) {
        let mut e = self.evidence.lock().unwrap_or_else(|p| p.into_inner());
        e.limit = limit.min(256);
        while e.records.len() > e.limit {
            e.records.pop_front();
        }
    }

    /// Increments the fixed counter even when evidence is unavailable.
    /// Adjacent equal events within one second of the first share an ID.
    ///
    /// ```
    /// use comfort_security::metrics::{SentinelMetrics,SecurityEvent};
    /// let metrics=SentinelMetrics::new();
    /// metrics.record_security(SecurityEvent::Guardian, 100);
    /// ```
    pub fn record_security(&self, event: SecurityEvent, now_ms: u64) {
        self.security[event as usize].fetch_add(1, Ordering::Relaxed);
        let Ok(mut e) = self.evidence.try_lock() else {
            self.evidence_drops.fetch_add(1, Ordering::Relaxed);
            return;
        };
        if e.limit == 0 {
            return;
        }
        if let Some(last) = e.records.back_mut() {
            if last.event == event && now_ms >= last.last_ms && now_ms - last.first_ms < 1000 {
                last.count = last.count.saturating_add(1);
                last.last_ms = now_ms;
                return;
            }
        }
        if e.records.len() == e.limit {
            e.records.pop_front();
        }
        let id = e.next;
        e.next = e.next.saturating_add(1);
        e.records.push_back(Incident {
            id,
            event,
            first_ms: now_ms,
            last_ms: now_ms,
            count: 1,
        });
    }

    /// Reads the most recent groups after fresh administrative authorization.
    pub fn incidents(
        &self,
        vault: &crate::auth::AuthGuardVault,
        bearer: &str,
        now_ms: u64,
    ) -> comfort_core::ComfortResult<Vec<Incident>> {
        vault.authorize(bearer, crate::auth::Permission::AdminMetricsRead, now_ms)?;
        let e = self.evidence.lock().unwrap_or_else(|p| p.into_inner());
        Ok(e.records.iter().copied().collect())
    }

    /// Marks server readiness status (`/readyz`).
    pub fn set_ready(&self, ready: bool) {
        self.ready.store(ready, Ordering::Relaxed);
    }

    /// Queries server readiness.
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Relaxed)
    }

    /// Updates live connection count gauge.
    pub fn set_active_connections(&self, count: u64) {
        self.active_connections.store(count, Ordering::Relaxed);
    }

    /// Update from one hub. Counters are lifetime totals for that hub.
    /// Queue bytes are sampled before dispatch and session counts after reaping.
    pub fn sample_transport(
        &self,
        authenticated: u64,
        accepted: u64,
        bytes: u64,
        inbound_drops: u64,
        outbound_drops: u64,
    ) {
        for (slot, value) in self.transport.iter().zip([
            authenticated,
            accepted,
            bytes,
            inbound_drops,
            outbound_drops,
        ]) {
            slot.store(value, Ordering::Relaxed);
        }
    }

    /// Record a completed tick exceeding its configured period.
    pub fn inc_tick_overrun(&self) {
        self.overruns.fetch_add(1, Ordering::Relaxed);
    }

    /// Updates pending queue depth gauge.
    pub fn set_queue_depth(&self, depth: u64) {
        self.queue_depth.store(depth, Ordering::Relaxed);
    }

    /// Updates remaining TLS certificate validity seconds gauge.
    pub fn set_tls_expiry_remaining_secs(&self, secs: i64) {
        self.tls_expiry_remaining_secs
            .store(secs, Ordering::Relaxed);
    }

    /// Increments total HTTP requests processed.
    pub fn inc_http_request(&self) {
        self.http_requests_total.fetch_add(1, Ordering::Relaxed);
    }

    /// Increments total HTTP rejections (rate-limited, oversized, unauthorized, overloaded).
    pub fn inc_http_rejected(&self) {
        self.http_rejected_total.fetch_add(1, Ordering::Relaxed);
    }

    /// Records a simulation tick duration in microseconds into fixed histogram buckets.
    pub fn observe_tick_duration_us(&self, duration_us: u64) {
        self.ticks_total.fetch_add(1, Ordering::Relaxed);
        self.tick_sum_us.fetch_add(duration_us, Ordering::Relaxed);
        let bucket = TICK_BUCKETS_US.partition_point(|&bound| bound < duration_us);
        self.tick_bucket_counts[bucket].fetch_add(1, Ordering::Relaxed);
    }

    /// Increments the fixed-slot counter for `kind` (strictly 15 possible values — bounded cardinality!).
    pub fn record_error(&self, kind: ErrorKind) {
        let idx = Self::kind_index(kind);
        self.errors_by_kind[idx].fetch_add(1, Ordering::Relaxed);
    }

    /// Total ticks observed.
    pub fn ticks_total(&self) -> u64 {
        self.ticks_total.load(Ordering::Relaxed)
    }

    const fn kind_index(kind: ErrorKind) -> usize {
        match kind {
            ErrorKind::Config => 0,
            ErrorKind::Validation => 1,
            ErrorKind::LimitExceeded => 2,
            ErrorKind::Unauthorized => 3,
            ErrorKind::Forbidden => 4,
            ErrorKind::NotFound => 5,
            ErrorKind::Conflict => 6,
            ErrorKind::RateLimited => 7,
            ErrorKind::Overloaded => 8,
            ErrorKind::Transport => 9,
            ErrorKind::Tls => 10,
            ErrorKind::Storage => 11,
            ErrorKind::Script => 12,
            ErrorKind::Shutdown => 13,
            ErrorKind::Internal => 14,
        }
    }

    /// Renders OpenMetrics / Prometheus text format 0.0.4 combining [`SentinelMetrics`] and optional [`ShieldSnapshot`].
    pub fn render_prometheus(&self, shield: Option<ShieldSnapshot>) -> String {
        let mut out = String::with_capacity(2048);
        for ((name, kind), value) in [
            ("authenticated_sessions", "gauge"),
            ("connections_accepted_total", "counter"),
            ("queued_frame_bytes", "gauge"),
            ("inbound_backpressure_drops_total", "counter"),
            ("outbound_backpressure_drops_total", "counter"),
            ("tick_overruns_total", "counter"),
        ]
        .into_iter()
        .zip(self.transport.iter().chain([&self.overruns]))
        {
            let _ = writeln!(
                out,
                "# TYPE comfort_{name} {kind}\ncomfort_{name} {}",
                value.load(Ordering::Relaxed)
            );
        }
        for (i, counter) in self.security.iter().enumerate() {
            let _ = writeln!(
                out,
                "comfort_security_events_total{{kind=\"{i}\"}} {}",
                counter.load(Ordering::Relaxed)
            );
        }
        let _ = writeln!(
            out,
            "comfort_security_evidence_dropped_total {}",
            self.evidence_drops.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            out,
            "# HELP comfort_ready Server readiness probe (1=ready, 0=draining/init)."
        );
        let _ = writeln!(out, "# TYPE comfort_ready gauge");
        let _ = writeln!(out, "comfort_ready {}", u8::from(self.is_ready()));

        let _ = writeln!(
            out,
            "# HELP comfort_active_connections Active client sessions."
        );
        let _ = writeln!(out, "# TYPE comfort_active_connections gauge");
        let _ = writeln!(
            out,
            "comfort_active_connections {}",
            self.active_connections.load(Ordering::Relaxed)
        );

        let _ = writeln!(
            out,
            "# HELP comfort_queue_depth Pending engine queue depth."
        );
        let _ = writeln!(out, "# TYPE comfort_queue_depth gauge");
        let _ = writeln!(
            out,
            "comfort_queue_depth {}",
            self.queue_depth.load(Ordering::Relaxed)
        );

        let _ = writeln!(
            out,
            "# HELP comfort_tls_expiry_remaining_seconds Seconds until leaf TLS certificate expires."
        );
        let _ = writeln!(out, "# TYPE comfort_tls_expiry_remaining_seconds gauge");
        let _ = writeln!(
            out,
            "comfort_tls_expiry_remaining_seconds {}",
            self.tls_expiry_remaining_secs.load(Ordering::Relaxed)
        );

        let _ = writeln!(
            out,
            "# HELP comfort_http_requests_total Total gateway HTTP requests."
        );
        let _ = writeln!(out, "# TYPE comfort_http_requests_total counter");
        let _ = writeln!(
            out,
            "comfort_http_requests_total {}",
            self.http_requests_total.load(Ordering::Relaxed)
        );

        let _ = writeln!(
            out,
            "# HELP comfort_http_rejected_total Total rejected HTTP requests."
        );
        let _ = writeln!(out, "# TYPE comfort_http_rejected_total counter");
        let _ = writeln!(
            out,
            "comfort_http_rejected_total {}",
            self.http_rejected_total.load(Ordering::Relaxed)
        );

        let _ = writeln!(
            out,
            "# HELP comfort_tick_duration_us Simulation tick latency histogram (microseconds)."
        );
        let _ = writeln!(out, "# TYPE comfort_tick_duration_us histogram");
        // Accumulate disjoint buckets once so concurrent ticks cannot make
        // the exported count differ from +Inf or invert adjacent buckets.
        let mut count = 0u64;
        for (i, &bound) in TICK_BUCKETS_US.iter().enumerate() {
            count += self.tick_bucket_counts[i].load(Ordering::Relaxed);
            let _ = writeln!(
                out,
                "comfort_tick_duration_us_bucket{{le=\"{bound}\"}} {count}"
            );
        }
        count += self.tick_bucket_counts[TICK_BUCKETS_US.len()].load(Ordering::Relaxed);
        let _ = writeln!(
            out,
            "comfort_tick_duration_us_bucket{{le=\"+Inf\"}} {count}"
        );
        let _ = writeln!(out, "comfort_tick_duration_us_count {count}");
        let _ = writeln!(
            out,
            "comfort_tick_duration_us_sum {}",
            self.tick_sum_us.load(Ordering::Relaxed)
        );

        let all_kinds = [
            ErrorKind::Config,
            ErrorKind::Validation,
            ErrorKind::LimitExceeded,
            ErrorKind::Unauthorized,
            ErrorKind::Forbidden,
            ErrorKind::NotFound,
            ErrorKind::Conflict,
            ErrorKind::RateLimited,
            ErrorKind::Overloaded,
            ErrorKind::Transport,
            ErrorKind::Tls,
            ErrorKind::Storage,
            ErrorKind::Script,
            ErrorKind::Shutdown,
            ErrorKind::Internal,
        ];
        let _ = writeln!(
            out,
            "# HELP comfort_errors_total Structured error counts by bounded category."
        );
        let _ = writeln!(out, "# TYPE comfort_errors_total counter");
        for k in all_kinds {
            let c = self.errors_by_kind[Self::kind_index(k)].load(Ordering::Relaxed);
            let _ = writeln!(out, "comfort_errors_total{{kind=\"{}\"}} {c}", k.code());
        }

        if let Some(s) = shield {
            let _ = writeln!(
                out,
                "# HELP comfort_shield_shedding Overload pre-auth shedding active (1/0)."
            );
            let _ = writeln!(out, "# TYPE comfort_shield_shedding gauge");
            let _ = writeln!(out, "comfort_shield_shedding {}", u8::from(s.mode_shedding));
            let _ = writeln!(out, "comfort_shield_tracked_ips {}", s.tracked_ips);
            let _ = writeln!(out, "comfort_shield_tracked_subnets {}", s.tracked_subnets);
            let _ = writeln!(out, "comfort_shield_admitted_total {}", s.admitted_total);
            let _ = writeln!(out, "comfort_shield_dropped_ip_total {}", s.dropped_ip_rate);
            let _ = writeln!(
                out,
                "comfort_shield_dropped_subnet_total {}",
                s.dropped_subnet_rate
            );
            let _ = writeln!(
                out,
                "comfort_shield_dropped_preauth_total {}",
                s.dropped_pre_auth_shed
            );
            let _ = writeln!(out, "comfort_shield_evictions_total {}", s.table_evictions);
        }
        out
    }

    /// Renders Prometheus metrics including Shield's authenticated-session counters.
    pub fn render_prometheus_with_shield(&self, shield: &ShieldEngine) -> String {
        let (admission, sessions) = shield.snapshot_with_session_metrics();
        let mut out = self.render_prometheus(Some(admission));
        let (state, drops) = shield.defense_metrics();
        let _ = writeln!(out, "comfort_shield_defense_state {}", state as u8);
        let _ = writeln!(out, "comfort_shield_scoped_drops_total {drops}");
        let _ = writeln!(
            out,
            "comfort_shield_tracked_sessions {}",
            sessions.tracked_sessions
        );
        let _ = writeln!(
            out,
            "comfort_shield_dropped_session_total {}",
            sessions.dropped_session_rate
        );
        out
    }
}

#[test]
fn bounded_evidence_requires_live_metrics_permission() {
    use crate::auth::{AuthGuardVault, Role};
    let v = AuthGuardVault::new(64);
    let m = SentinelMetrics::new();
    m.set_incident_limit(2);
    let a = comfort_core::AccountId::new(1).unwrap();
    let t = v
        .issue_session(a, vec![Role::MetricsReader], 5000, 0)
        .unwrap();
    let token = std::str::from_utf8(t.expose_bytes()).unwrap();
    m.record_security(SecurityEvent::Pressure, 1);
    m.record_security(SecurityEvent::Pressure, 2);
    m.record_security(SecurityEvent::Recovery, 3);
    let r = m.incidents(&v, token, 4).unwrap();
    assert_eq!((r.len(), r[0].count), (2, 2));
    m.record_security(SecurityEvent::Script, 5);
    assert_eq!(m.incidents(&v, token, 6).unwrap()[0].id, 2);
    let lock = m.evidence.lock().unwrap();
    m.record_security(SecurityEvent::Script, 7);
    drop(lock);
    assert!(m
        .render_prometheus(None)
        .contains("comfort_security_evidence_dropped_total 1"));
    v.revoke_all_for_account(a, 8);
    assert!(m.incidents(&v, token, 9).is_err());
    m.set_incident_limit(0);
    assert!(m.evidence.lock().unwrap().records.is_empty());
}

#[test]
fn histogram_exposes_qualification_threshold_and_overflow() {
    let metrics = SentinelMetrics::new();
    for value in [500, 12000, 12001, 100001] {
        metrics.observe_tick_duration_us(value);
    }
    let report = metrics.render_prometheus(None);
    for line in [
        "comfort_tick_duration_us_bucket{le=\"500\"} 1",
        "comfort_tick_duration_us_bucket{le=\"12000\"} 2",
        "comfort_tick_duration_us_bucket{le=\"15000\"} 3",
        "comfort_tick_duration_us_bucket{le=\"+Inf\"} 4",
        "comfort_tick_duration_us_count 4",
        "comfort_tick_duration_us_sum 124502",
    ] {
        assert!(report.lines().any(|actual| actual == line));
    }
}
