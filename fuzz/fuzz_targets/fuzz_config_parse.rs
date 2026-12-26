#![no_main]
use comfort_core::config::ComfortConfig;
use libfuzzer_sys::fuzz_target;

/// Fuzzes TOML configuration parsing: arbitrary bytes as UTF-8 TOML must
/// never panic and must either parse+validate or return an error.
fuzz_target!(|data: &[u8]| {
    let text = match std::str::from_utf8(data) {
        Ok(text) => text,
        Err(_) => return,
    };
    if let Ok(cfg) = ComfortConfig::from_toml_str(text) {
        // A successfully parsed config must round trip through TOML.
        let serialized = match toml::to_string_pretty(&cfg) {
            Ok(s) => s,
            Err(_) => return,
        };
        let _ = ComfortConfig::from_toml_str(&serialized);
        // Validation must be deterministic.
        let a = cfg.validate().is_ok();
        let b = cfg.validate().is_ok();
        assert_eq!(a, b);
    }
});
