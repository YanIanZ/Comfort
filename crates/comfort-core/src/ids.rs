//! Strongly typed identifiers and concurrency tokens across Comfort Framework.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::{ComfortError, ComfortResult};

macro_rules! define_u64_id {
    ($(#[$meta:meta])* $name:ident, $prefix:literal) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[repr(transparent)]
        pub struct $name(u64);

        impl $name {
            /// Creates a new typed identifier from a raw `u64` (must be non-zero).
            pub const fn new(raw: u64) -> Option<Self> {
                if raw == 0 {
                    None
                } else {
                    Some(Self(raw))
                }
            }

            /// Creates a new identifier without zero check (for internal monotonic counters starting at 1).
            pub const fn from_raw_unchecked(raw: u64) -> Self {
                Self(raw)
            }

            /// Returns the underlying raw `u64`.
            pub const fn get(self) -> u64 {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}:{}", $prefix, self.0)
            }
        }
    };
}

define_u64_id!(
    /// Unique identifier for a persistent player account.
    AccountId,
    "acct"
);
define_u64_id!(
    /// Unique identifier for an active in-world player entity.
    PlayerId,
    "plyr"
);
define_u64_id!(
    /// Unique identifier for an active network session.
    SessionId,
    "sess"
);
define_u64_id!(
    /// Unique identifier for a registered item definition.
    ItemId,
    "item"
);

/// Monotonic authoritative simulation tick number (starts at `0`).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct TickNumber(pub u64);

impl TickNumber {
    /// Advances the tick counter by 1 using checked addition.
    pub fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

impl fmt::Display for TickNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "tick:{}", self.0)
    }
}

/// Optimistic concurrency control version token for persisted aggregates.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct VersionToken(pub u64);

impl VersionToken {
    /// Initial version for newly created records (`0` before first write, `1` after initial insert).
    pub const INITIAL: Self = Self(0);

    /// Increments the version token.
    pub const fn increment(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// Validated ASCII identifier for worlds, quests, activities, and idempotency keys.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SlugId(String);

impl SlugId {
    /// Maximum byte length for a slug identifier.
    pub const MAX_LEN: usize = 64;

    /// Parses and validates a slug (`[A-Za-z0-9_.:-]`, length `1..=64`).
    pub fn parse(input: impl AsRef<str>) -> ComfortResult<Self> {
        let s = input.as_ref().trim();
        if s.is_empty() || s.len() > Self::MAX_LEN {
            return Err(ComfortError::validation(format!(
                "identifier length must be between 1 and {} bytes",
                Self::MAX_LEN
            )));
        }
        if !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
        {
            return Err(ComfortError::validation(
                "identifier contains invalid characters (allowed: ASCII alphanumeric, '_', '-', '.', ':')",
            ));
        }
        Ok(Self(s.to_owned()))
    }

    /// Returns the validated string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SlugId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Validated world identifier (case-normalized to uppercase ASCII for deterministic lookup).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct WorldId(String);

impl WorldId {
    /// Maximum length of a world name.
    pub const MAX_LEN: usize = 32;

    /// Parses and normalizes a world identifier (`[A-Z0-9_-]`, `1..=32` chars).
    pub fn parse(input: impl AsRef<str>) -> ComfortResult<Self> {
        let raw = input.as_ref().trim();
        if raw.is_empty() || raw.len() > Self::MAX_LEN {
            return Err(ComfortError::validation(format!(
                "world ID length must be 1..={}",
                Self::MAX_LEN
            )));
        }
        let upper = raw.to_ascii_uppercase();
        if !upper
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return Err(ComfortError::validation(
                "world ID may only contain ASCII letters, digits, '_', or '-'",
            ));
        }
        Ok(Self(upper))
    }

    /// Returns the normalized world name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WorldId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Caller-supplied idempotency key for atomic storage and economy mutations.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    /// Maximum byte length of an idempotency key.
    pub const MAX_LEN: usize = 128;

    /// Parses and validates an idempotency key.
    pub fn parse(input: impl AsRef<str>) -> ComfortResult<Self> {
        let s = input.as_ref().trim();
        if s.is_empty() || s.len() > Self::MAX_LEN {
            return Err(ComfortError::validation(format!(
                "idempotency key length must be 1..={}",
                Self::MAX_LEN
            )));
        }
        if !s
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'\'' | b'"' | b'\\'))
        {
            return Err(ComfortError::validation(
                "idempotency key must contain printable non-quote ASCII characters",
            ));
        }
        Ok(Self(s.to_owned()))
    }

    /// Returns the underlying string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for IdempotencyKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Typed quest identifier alias.
pub type QuestId = SlugId;

/// Typed activity identifier alias.
pub type ActivityId = SlugId;
