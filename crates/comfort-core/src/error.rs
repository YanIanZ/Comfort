//! Structured error model with stable machine-readable categories and retry hints.

use std::fmt;

/// Result alias using [`ComfortError`].
pub type ComfortResult<T> = Result<T, ComfortError>;

/// High-level error classification for metrics, HTTP mapping, and overload control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// Invalid static or runtime configuration.
    Config,
    /// Malformed input, frame, identifier, or domain precondition failure.
    Validation,
    /// Hard capacity, payload size, or resource ceiling exceeded.
    LimitExceeded,
    /// Missing or invalid authentication credentials.
    Unauthorized,
    /// Authenticated actor lacks required permission.
    Forbidden,
    /// Requested entity or record does not exist.
    NotFound,
    /// Optimistic concurrency conflict, duplicate key, or invariant conflict.
    Conflict,
    /// Request rejected by per-source or per-session rate limiter.
    RateLimited,
    /// Request shed due to global overload / admission pressure.
    Overloaded,
    /// Socket, framing, or connection transport failure.
    Transport,
    /// TLS certificate, handshake, or ACME error.
    Tls,
    /// Persistence backend or WAL integrity error.
    Storage,
    /// Sandboxed script syntax, runtime, fuel, or memory error.
    Script,
    /// Operation cancelled because engine or subsystem is shutting down.
    Shutdown,
    /// Unexpected internal invariant error.
    Internal,
}

impl ErrorKind {
    /// Stable lowercase slug suitable for bounded-cardinality metric labels.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Config => "config_error",
            Self::Validation => "validation_error",
            Self::LimitExceeded => "limit_exceeded",
            Self::Unauthorized => "unauthorized",
            Self::Forbidden => "forbidden",
            Self::NotFound => "not_found",
            Self::Conflict => "conflict",
            Self::RateLimited => "rate_limited",
            Self::Overloaded => "overloaded",
            Self::Transport => "transport_error",
            Self::Tls => "tls_error",
            Self::Storage => "storage_error",
            Self::Script => "script_error",
            Self::Shutdown => "shutting_down",
            Self::Internal => "internal_error",
        }
    }

    /// Indicates whether a well-behaved client may retry after backoff.
    pub const fn is_retryable(self) -> bool {
        matches!(
            self,
            Self::RateLimited | Self::Overloaded | Self::Transport | Self::Conflict
        )
    }

    /// Suggested HTTP status code for gateway error mapping.
    pub const fn http_status(self) -> u16 {
        match self {
            Self::Config | Self::Internal | Self::Storage | Self::Script => 500,
            Self::Validation => 400,
            Self::Unauthorized => 401,
            Self::Forbidden => 403,
            Self::NotFound => 404,
            Self::Conflict => 409,
            Self::LimitExceeded => 413,
            Self::RateLimited => 429,
            Self::Overloaded | Self::Shutdown => 503,
            Self::Transport | Self::Tls => 502,
        }
    }
}

/// Structured error type shared across all Comfort crates and adapters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComfortError {
    kind: ErrorKind,
    message: String,
}

impl ComfortError {
    /// Constructs a new structured error.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// Returns the [`ErrorKind`] category.
    pub const fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// Returns the human-readable diagnostic message (must never contain secrets).
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Stable machine-readable error code.
    pub const fn code(&self) -> &'static str {
        self.kind.code()
    }

    /// Whether the failure is transient/retryable with backoff.
    pub const fn is_retryable(&self) -> bool {
        self.kind.is_retryable()
    }

    /// Helper constructor for [`ErrorKind::Config`].
    pub fn config(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Config, msg)
    }

    /// Helper constructor for [`ErrorKind::Validation`].
    pub fn validation(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Validation, msg)
    }

    /// Helper constructor for [`ErrorKind::LimitExceeded`].
    pub fn limit_exceeded(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::LimitExceeded, msg)
    }

    /// Helper constructor for [`ErrorKind::Unauthorized`].
    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Unauthorized, msg)
    }

    /// Helper constructor for [`ErrorKind::Forbidden`].
    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Forbidden, msg)
    }

    /// Helper constructor for [`ErrorKind::NotFound`].
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::NotFound, msg)
    }

    /// Helper constructor for [`ErrorKind::Conflict`].
    pub fn conflict(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Conflict, msg)
    }

    /// Helper constructor for [`ErrorKind::RateLimited`].
    pub fn rate_limited(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::RateLimited, msg)
    }

    /// Helper constructor for [`ErrorKind::Overloaded`].
    pub fn overloaded(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Overloaded, msg)
    }

    /// Helper constructor for [`ErrorKind::Transport`].
    pub fn transport(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Transport, msg)
    }

    /// Helper constructor for [`ErrorKind::Tls`].
    pub fn tls(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Tls, msg)
    }

    /// Helper constructor for [`ErrorKind::Storage`].
    pub fn storage(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Storage, msg)
    }

    /// Helper constructor for [`ErrorKind::Script`].
    pub fn script(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Script, msg)
    }

    /// Helper constructor for [`ErrorKind::Shutdown`].
    pub fn shutdown(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Shutdown, msg)
    }

    /// Helper constructor for [`ErrorKind::Internal`].
    pub fn internal(msg: impl Into<String>) -> Self {
        Self::new(ErrorKind::Internal, msg)
    }
}

impl fmt::Display for ComfortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.kind.code(), self.message)
    }
}

impl std::error::Error for ComfortError {}

impl From<std::io::Error> for ComfortError {
    fn from(err: std::io::Error) -> Self {
        Self::transport(err.to_string())
    }
}
