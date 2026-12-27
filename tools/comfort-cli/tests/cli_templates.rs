#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[test]
fn cli_validates_configs_renders_firewall_plans_and_scaffolds_runnable_templates() {
    let bin = env!("CARGO_BIN_EXE_comfort");
    let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf();

    let temp_root = std::env::temp_dir().join(format!("comfort_cli_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&temp_root);
    fs::create_dir_all(&temp_root).expect("create temp dir");

    // 1. Scaffold all 3 templates and validate each generated comfort.toml + doctor + firewall-plan
    for (slug, template) in [
        ("demo_minimal", "minimal"),
        ("demo_sandbox", "sandbox"),
        ("demo_gateway", "https-gateway"),
    ] {
        let proj_dir = temp_root.join(slug);
        let new_out = Command::new(bin)
            .args([
                "new",
                proj_dir.to_str().expect("utf8"),
                "--sdk-path",
                workspace_root.to_str().expect("utf8"),
                "--template",
                template,
            ])
            .output()
            .expect("comfort new");
        assert!(
            new_out.status.success(),
            "scaffold {template} failed: {}",
            String::from_utf8_lossy(&new_out.stderr)
        );

        let cfg_file = proj_dir.join("comfort.toml");
        let check_out = Command::new(bin)
            .args(["config", "check", cfg_file.to_str().expect("utf8")])
            .output()
            .expect("comfort config check");
        assert!(
            check_out.status.success(),
            "config check {template} failed: {}",
            String::from_utf8_lossy(&check_out.stderr)
        );

        let doc_out = Command::new(bin)
            .args(["doctor", cfg_file.to_str().expect("utf8")])
            .output()
            .expect("comfort doctor");
        assert!(doc_out.status.success());
        assert!(String::from_utf8_lossy(&doc_out.stdout).contains("Comfort Doctor"));
    }

    // 2. Verify firewall-plan dry-run output contains isolated comfort_shield table + rollback
    let fw_cfg = temp_root.join("demo_gateway/comfort.toml");
    let fw_out = Command::new(bin)
        .args(["firewall-plan", fw_cfg.to_str().expect("utf8")])
        .output()
        .expect("comfort firewall-plan");
    assert!(fw_out.status.success());
    let fw_stdout = String::from_utf8_lossy(&fw_out.stdout);
    assert!(fw_stdout.contains("table inet comfort_shield"));
    assert!(fw_stdout.contains("delete table inet comfort_shield"));

    // 3. Reject invalid non-loopback admin config without redaction leaks
    let bad_cfg = temp_root.join("bad.toml");
    fs::write(
        &bad_cfg,
        "server_name = \"bad\"\n[gateway]\nadmin_bind = \"0.0.0.0:9100\"\n",
    )
    .expect("write bad toml");
    let bad_out = Command::new(bin)
        .args(["config", "check", bad_cfg.to_str().expect("utf8")])
        .output()
        .expect("bad config check");
    assert!(!bad_out.status.success());

    // Share dependencies across templates and keep all compiler output inside
    // this fixture, even if Cargo uses a global per-workspace build directory.
    let target_dir = temp_root.join("shared_target");
    for (slug, extra_arg) in [
        ("demo_minimal", None),
        ("demo_sandbox", None),
        ("demo_gateway", Some("--smoke-test")),
    ] {
        let proj_dir = temp_root.join(slug);
        // Copy workspace Cargo.lock so offline/locked dependency resolution reuses cached crates cleanly.
        fs::copy(
            workspace_root.join("Cargo.lock"),
            proj_dir.join("Cargo.lock"),
        )
        .expect("copy lockfile");
        let mut cmd = Command::new("cargo");
        cmd.current_dir(&proj_dir)
            .env("CARGO_TARGET_DIR", &target_dir)
            .env("CARGO_BUILD_BUILD_DIR", &target_dir)
            .arg("run")
            .arg("--quiet");
        if let Some(arg) = extra_arg {
            cmd.arg("--").arg(arg);
        }
        let run_out = cmd.output().expect("cargo run scaffolded template");
        assert!(
            run_out.status.success(),
            "scaffolded template {slug} failed execution:\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&run_out.stdout),
            String::from_utf8_lossy(&run_out.stderr)
        );
    }

    fs::remove_dir_all(&temp_root).expect("clean up scaffold projects and build cache");
}
