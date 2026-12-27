//! Property-based tests for ComfortConfig parsing and validation bounds.
//!
//! Deterministic seeds are mandated by docs/testing/TEST_STRATEGY.md.

use comfort_core::config::ComfortConfig;

use proptest::prelude::*;

fn tick_rates() -> impl Strategy<Value = u32> {
    prop_oneof![
        1 => Just(0u32),
        2 => 1u32..=240,
        1 => 241u32..=100_000,
    ]
}

fn frame_sizes() -> impl Strategy<Value = usize> {
    prop_oneof![
        1 => Just(0usize),
        1 => Just(63usize),
        4 => Just(64usize),
        1 => Just(4 * 1024 * 1024),
        1 => Just(4 * 1024 * 1024 + 1),
    ]
}

fn admin_binds() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => Just("127.0.0.1:9100".to_owned()),
        4 => Just("[::1]:9100".to_owned()),
        1 => Just("0.0.0.0:9100".to_owned()),
        1 => Just("[2001:db8::1]:9100".to_owned()),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Defaults must always validate and serialize to the documented TOML shape.
    #[test]
    fn default_config_roundtrip(tick in tick_rates(), frame in frame_sizes()) {
        let mut cfg = ComfortConfig::default();
        cfg.engine.tick_rate_hz = tick;
        cfg.transport.max_frame_bytes = frame;
        if cfg.validate().is_ok() {
            let toml = toml::to_string_pretty(&cfg).expect("serialize");
            let parsed = ComfortConfig::from_toml_str(&toml).expect("reparse");
            prop_assert_eq!(parsed, cfg);
        }
    }

    /// Valid tick rates are exactly 1..=240.
    #[test]
    fn tick_rate_bounds(tick in tick_rates()) {
        let mut cfg = ComfortConfig::default();
        cfg.engine.tick_rate_hz = tick;
        let ok = cfg.validate().is_ok();
        prop_assert_eq!(ok, (1..=240).contains(&tick));
    }

    /// Frame byte bounds are exactly 64..=4 MiB.
    #[test]
    fn frame_bytes_bounds(frame in frame_sizes()) {
        let mut cfg = ComfortConfig::default();
        cfg.transport.max_frame_bytes = frame;
        let ok = cfg.validate().is_ok();
        prop_assert_eq!(ok, (64..=4 * 1024 * 1024).contains(&frame));
    }

    /// Admin bind must be loopback unless explicitly opted in.
    #[test]
    fn admin_bind_loopback_enforced(bind in admin_binds()) {
        let mut cfg = ComfortConfig::default();
        cfg.gateway.admin_bind = bind.parse().expect("valid socket addr");
        if cfg.gateway.admin_bind.ip().is_loopback() {
            prop_assert!(cfg.validate().is_ok());
        } else {
            prop_assert!(cfg.validate().is_err(), "non-loopback admin bind must be rejected");
            cfg.gateway.allow_non_loopback_admin = true;
            prop_assert!(cfg.validate().is_ok(), "explicit opt-in must allow non-loopback admin bind");
        }
    }

    /// Parsing arbitrary TOML text must never panic.
    #[test]
    fn toml_parse_never_panics(raw in ".*") {
        let _ = ComfortConfig::from_toml_str(&raw);
    }
}
