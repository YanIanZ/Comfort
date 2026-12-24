//! Bounded structured logging with secret redaction and log-flooding suppression.

use std::collections::VecDeque;
use std::sync::Mutex;

/// Severity levels for structured log entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    /// Fine-grained diagnostic details.
    Debug,
    /// Normal operational lifecycle events.
    Info,
    /// Recoverable anomalies, rate-limit drops, or nearing limits.
    Warn,
    /// Subsystem failure requiring attention.
    Error,
}

impl LogLevel {
    /// Uppercase string label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

/// A structured log record stored in the bounded ring buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogRecord {
    /// Monotonic or UNIX timestamp in milliseconds.
    pub timestamp_ms: u64,
    /// Log severity.
    pub level: LogLevel,
    /// Subsystem or module name.
    pub target: String,
    /// Primary log message.
    pub message: String,
    /// Key-value fields with automatic secret redaction applied.
    pub fields: Vec<(String, String)>,
}

struct LoggerInner {
    records: VecDeque<LogRecord>,
    capacity: usize,
    min_level: LogLevel,
    window_second: u64,
    emitted_in_window: u32,
    max_per_second: u32,
    suppressed_total: u64,
}

/// Thread-safe, bounded ring-buffer logger that redacts credentials and prevents log-flood DoS.
#[derive(Debug)]
pub struct BoundedLogger {
    inner: Mutex<LoggerInner>,
}

impl std::fmt::Debug for LoggerInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoggerInner")
            .field("len", &self.records.len())
            .field("capacity", &self.capacity)
            .field("suppressed_total", &self.suppressed_total)
            .finish()
    }
}

impl BoundedLogger {
    /// Creates a bounded logger with explicit ring capacity and per-second rate budget.
    pub fn new(capacity: usize, min_level: LogLevel, max_per_second: u32) -> Self {
        Self {
            inner: Mutex::new(LoggerInner {
                records: VecDeque::with_capacity(capacity.clamp(16, 65_536)),
                capacity: capacity.clamp(16, 65_536),
                min_level,
                window_second: 0,
                emitted_in_window: 0,
                max_per_second: max_per_second.max(10),
                suppressed_total: 0,
            }),
        }
    }

    /// Returns `true` if `key` matches a sensitive credential/PII field name that must be redacted.
    pub fn is_sensitive_key(key: &str) -> bool {
        let lower = key.to_ascii_lowercase();
        [
            "password",
            "passwd",
            "secret",
            "token",
            "api_key",
            "apikey",
            "authorization",
            "cookie",
            "private_key",
            "credential",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
    }

    /// Emits a structured log record, redacting sensitive fields and enforcing rate budgets.
    pub fn log(
        &self,
        timestamp_ms: u64,
        level: LogLevel,
        target: impl Into<String>,
        message: impl Into<String>,
        fields: &[(&str, &str)],
    ) -> bool {
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if level < guard.min_level {
            return false;
        }
        let sec = timestamp_ms / 1000;
        if sec != guard.window_second {
            guard.window_second = sec;
            guard.emitted_in_window = 0;
        }
        if guard.emitted_in_window >= guard.max_per_second && level < LogLevel::Error {
            guard.suppressed_total = guard.suppressed_total.saturating_add(1);
            return false;
        }
        guard.emitted_in_window += 1;

        let sanitized_fields = fields
            .iter()
            .take(24)
            .map(|(k, v)| {
                let val = if Self::is_sensitive_key(k) {
                    "[REDACTED]".to_owned()
                } else if v.len() > 256 {
                    format!("{}...(truncated)", &v[..256])
                } else {
                    (*v).to_owned()
                };
                ((*k).to_owned(), val)
            })
            .collect();

        if guard.records.len() >= guard.capacity {
            guard.records.pop_front();
        }
        guard.records.push_back(LogRecord {
            timestamp_ms,
            level,
            target: target.into(),
            message: message.into(),
            fields: sanitized_fields,
        });
        true
    }

    /// Returns a snapshot of buffered log records.
    pub fn snapshot(&self) -> Vec<LogRecord> {
        let guard = match self.inner.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.records.iter().cloned().collect()
    }

    /// Total number of non-error log lines suppressed by flood protection.
    pub fn suppressed_total(&self) -> u64 {
        let guard = match self.inner.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.suppressed_total
    }
}
