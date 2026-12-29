//! Strongly typed identifiers and concurrency tokens across Comfort Framework.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::{ComfortError, ComfortResult};

macro_rules! define_u64_id {
    ($(#[$meta:meta])* $name:ident, $prefix:literal) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
        #[repr(transparent)]
        pub struct $name(u64);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D:serde::Deserializer<'de>>(d:D)->Result<Self,D::Error> {
                Self::new(u64::deserialize(d)?).ok_or_else(||serde::de::Error::custom("zero ID"))
            }
        }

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
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct SlugId(String);

impl<'de> Deserialize<'de> for SlugId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = String::deserialize(d)?;
        if v.trim() != v {
            return Err(serde::de::Error::custom("noncanonical identifier"));
        }
        Self::parse(v).map_err(serde::de::Error::custom)
    }
}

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

/// Validated world identifier (case-normalized to uppercase ASCII, stored inline on the stack
/// with zero heap allocations on `clone()`).
#[derive(Clone)]
pub struct WorldId {
    buf: [u8; Self::MAX_LEN],
    len: u8,
}

impl WorldId {
    /// Maximum length of a world name.
    pub const MAX_LEN: usize = 32;

    /// Parses and normalizes a world identifier (`[A-Z0-9_-]`, `1..=32` chars) without heap allocation.
    pub fn parse(input: impl AsRef<str>) -> ComfortResult<Self> {
        let raw = input.as_ref().trim().as_bytes();
        if raw.is_empty() || raw.len() > Self::MAX_LEN {
            return Err(ComfortError::validation(format!(
                "world ID length must be 1..={}",
                Self::MAX_LEN
            )));
        }
        let mut buf = [0u8; Self::MAX_LEN];
        for (i, &b) in raw.iter().enumerate() {
            let up = b.to_ascii_uppercase();
            if !(up.is_ascii_uppercase() || up.is_ascii_digit() || up == b'_' || up == b'-') {
                return Err(ComfortError::validation(
                    "world ID may only contain ASCII letters, digits, '_', or '-'",
                ));
            }
            buf[i] = up;
        }
        Ok(Self {
            buf,
            len: raw.len() as u8,
        })
    }

    /// Returns the normalized world name.
    #[inline]
    pub fn as_str(&self) -> &str {
        // Invariant: `buf[..len]` only ever contains validated uppercase ASCII bytes.
        std::str::from_utf8(&self.buf[..usize::from(self.len)]).unwrap_or("")
    }
}

impl PartialEq for WorldId {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.buf == other.buf
    }
}

impl Eq for WorldId {}

impl PartialOrd for WorldId {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for WorldId {
    #[inline]
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl std::hash::Hash for WorldId {
    #[inline]
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.buf[..usize::from(self.len)].hash(state);
    }
}

impl fmt::Debug for WorldId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("WorldId").field(&self.as_str()).finish()
    }
}

impl Serialize for WorldId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for WorldId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct WorldIdVisitor;
        impl serde::de::Visitor<'_> for WorldIdVisitor {
            type Value = WorldId;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a valid WorldId ASCII string")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                WorldId::parse(v).map_err(E::custom)
            }
        }
        deserializer.deserialize_str(WorldIdVisitor)
    }
}

impl fmt::Display for WorldId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Caller-supplied idempotency key for atomic storage and economy mutations.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct IdempotencyKey(String);

impl<'de> Deserialize<'de> for IdempotencyKey {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = String::deserialize(d)?;
        if v.trim() != v {
            return Err(serde::de::Error::custom("noncanonical identifier"));
        }
        Self::parse(v).map_err(serde::de::Error::custom)
    }
}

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

#[test]
fn deserialize_checks_identity_invariants() {
    assert!(serde_json::from_str::<AccountId>("0").is_err());
    assert!(serde_json::from_str::<IdempotencyKey>(r#"" key""#).is_err());
    assert!(serde_json::from_str::<SlugId>(r#""a/b""#).is_err());
    assert_eq!(serde_json::from_str::<AccountId>("1").unwrap().get(), 1);
}
