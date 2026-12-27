#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::io::Write;
use std::thread;
use std::time::Duration;

use comfort_adapter_lua::subprocess::{SubprocessPluginConfig, SubprocessPluginSandbox};
use comfort_adapter_lua::ScriptCapability;
use comfort_core::ErrorKind;

const WORKER_MODE_ENV: &str = "COMFORT_SUBPROCESS_TEST_MODE";

fn main() {
    if let Ok(mode) = std::env::var(WORKER_MODE_ENV) {
        match mode.as_str() {
            "normal" => {
                SubprocessPluginSandbox::run_comfort_script_worker_stdio().expect("worker stdio");
            }
            "crash" => {
                eprintln!("simulated native plugin crash");
                std::process::exit(137);
            }
            "hang" => loop {
                thread::sleep(Duration::from_secs(5));
            },
            "flood" => {
                let chunk = [b'X'; 4096];
                let mut out = std::io::stdout();
                for _ in 0..8 {
                    let _ = out.write_all(&chunk);
                }
                let _ = out.flush();
            }
            "spoof_cap" => {
                let spoof = r#"{"ok":true,"error":null,"instructions_used":1,"memory_bytes_used":64,"vars":{},"events":[{"topic":"forged","payload":"ungranted"}],"score_awarded":0}"#;
                std::io::stdout()
                    .write_all(spoof.as_bytes())
                    .expect("write spoof json");
            }
            _ => {}
        }
        return;
    }

    let exe = std::env::current_exe().expect("test exe");
    let mut cfg = SubprocessPluginConfig {
        timeout: Duration::from_millis(400),
        max_stdout_bytes: 8192,
        ..SubprocessPluginConfig::default()
    };
    cfg.sandbox
        .capabilities
        .insert(ScriptCapability::EmitEvents);

    let mut inputs = HashMap::new();
    inputs.insert("streak".to_owned(), 3);

    // 1. Valid out-of-process ComfortScript execution
    let normal = SubprocessPluginSandbox::new(&exe, Vec::new(), cfg.clone())
        .expect("normal")
        .with_env(WORKER_MODE_ENV, "normal");
    let ok = normal
        .execute(
            "set bonus 15\nmul bonus streak\nemit combo_ready ok",
            &inputs,
        )
        .expect("valid subprocess run");
    assert_eq!(ok.vars.get("bonus"), Some(&45));
    assert_eq!(ok.emitted_events.len(), 1);

    // 2. Crashing child process isolated without harming host
    let crashing = SubprocessPluginSandbox::new(&exe, Vec::new(), cfg.clone())
        .expect("crash")
        .with_env(WORKER_MODE_ENV, "crash");
    let crash_err = crashing
        .execute("set x 1", &inputs)
        .expect_err("crash must fail cleanly");
    assert_eq!(crash_err.kind(), ErrorKind::Script);

    // 3. Infinite-hang child killed at 120ms deadline
    let mut hang_cfg = cfg.clone();
    hang_cfg.timeout = Duration::from_millis(120);
    hang_cfg.sandbox.max_memory_bytes = 512 * 1024;
    let hanging = SubprocessPluginSandbox::new(&exe, Vec::new(), hang_cfg)
        .expect("hang")
        .with_env(WORKER_MODE_ENV, "hang");
    let hang_err = hanging
        .execute(&" ".repeat(256 * 1024), &inputs)
        .expect_err("hang must time out");
    assert_eq!(hang_err.kind(), ErrorKind::LimitExceeded);

    // 4. Stdout flood (> 2048 B) rejected at byte ceiling
    let mut flood_cfg = cfg;
    flood_cfg.max_stdout_bytes = 2048;
    let flooding = SubprocessPluginSandbox::new(&exe, Vec::new(), flood_cfg)
        .expect("flood")
        .with_env(WORKER_MODE_ENV, "flood");
    let flood_err = flooding
        .execute("set x 1", &inputs)
        .expect_err("stdout flood must be capped");
    assert_eq!(flood_err.kind(), ErrorKind::LimitExceeded);

    // 5. Malicious child spoofing ungranted EmitEvents capability is rejected on host
    let unprivileged_cfg = SubprocessPluginConfig::default();
    let spoofing = SubprocessPluginSandbox::new(&exe, Vec::new(), unprivileged_cfg)
        .expect("spoof")
        .with_env(WORKER_MODE_ENV, "spoof_cap");
    let spoof_err = spoofing
        .execute("set x 1", &inputs)
        .expect_err("capability spoof must be rejected");
    assert_eq!(spoof_err.kind(), ErrorKind::Forbidden);

    println!("subprocess_isolation: all 5 isolation checks passed");
}
