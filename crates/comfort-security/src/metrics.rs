//! S6 Comfort Sentinel/Pulse: Zero-external-telemetry-by-default, bounded-cardinality metrics,
//! fixed tick latency histogram, health/readiness evaluator, and Prometheus text exposition.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

use comfort_core::ErrorKind;

use crate::shield::{ShieldEngine, ShieldSnapshot};

const TICK_BUCKETS_US: [u64; 6] = [500, 1_000, 5_000, 15_000, 50_000, 100_000];

/// Bounded-cardinality lock-free metrics registry (zero dynamic string label explosion).
#[derive(Debug)]
pub struct SentinelMetrics {
    ready: AtomicBool,
    active_connections: AtomicU64,
    queue_depth: AtomicU64,
    http_requests_total: AtomicU64,
    http_rejected_total: AtomicU64,
    tls_expiry_remaining_secs: AtomicI64,
    ticks_total: AtomicU64,
    tick_bucket_counts: [AtomicU64; 7],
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
            ready: AtomicBool::new(false),
            active_connections: AtomicU64::new(0),
            queue_depth: AtomicU64::new(0),
            http_requests_total: AtomicU64::new(0),
            http_rejected_total: AtomicU64::new(0),
            tls_expiry_remaining_secs: AtomicI64::new(0),
            ticks_total: AtomicU64::new(0),
            tick_bucket_counts: [
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
            ],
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
        for (i, &bound) in TICK_BUCKETS_US.iter().enumerate() {
            if duration_us <= bound {
                self.tick_bucket_counts[i].fetch_add(1, Ordering::Relaxed);
            }
        }
        self.tick_bucket_counts[6].fetch_add(1, Ordering::Relaxed);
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
        for (i, &bound) in TICK_BUCKETS_US.iter().enumerate() {
            let _ = writeln!(
                out,
                "comfort_tick_duration_us_bucket{{le=\"{bound}\"}} {}",
                self.tick_bucket_counts[i].load(Ordering::Relaxed)
            );
        }
        let _ = writeln!(
            out,
            "comfort_tick_duration_us_bucket{{le=\"+Inf\"}} {}",
            self.tick_bucket_counts[6].load(Ordering::Relaxed)
        );
        let _ = writeln!(
            out,
            "comfort_tick_duration_us_count {}",
            self.ticks_total.load(Ordering::Relaxed)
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
