#![forbid(unsafe_code)]
//! Comfort Framework Developer CLI (`comfort`).
//!
//! Supports deployment configuration validation, dry-run `nftables` firewall plan generation,
//! security posture diagnostics (`doctor`), and multi-template project scaffolding.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{env, fs, process::ExitCode};

use comfort_core::DeploymentConfig;
use comfort_security::firewall::{FirewallPlanner, NftablesPlanSpec};

const USAGE: &str = "Usage:
  comfort config check <comfort.toml>
  comfort doctor [<comfort.toml>]
  comfort firewall-plan <comfort.toml>
  comfort new <directory> --sdk-path <Comfort checkout> [--template minimal|sandbox|https-gateway]";

type CliResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProjectTemplate {
    Minimal,
    Sandbox,
    HttpsGateway,
}

impl ProjectTemplate {
    fn parse(raw: &str) -> CliResult<Self> {
        match raw {
            "minimal" => Ok(Self::Minimal),
            "sandbox" | "sandbox-game" => Ok(Self::Sandbox),
            "https-gateway" | "gateway" => Ok(Self::HttpsGateway),
            other => Err(format!(
                "unknown template '{other}' (expected minimal, sandbox, or https-gateway)"
            )
            .into()),
        }
    }

    const fn comfort_features(self) -> &'static str {
        match self {
            Self::Minimal => "[\"minimal\"]",
            Self::Sandbox | Self::HttpsGateway => "[\"standard\"]",
        }
    }

    const fn needs_tokio_dep(self) -> bool {
        matches!(self, Self::HttpsGateway)
    }

    const fn main_source(self) -> &'static str {
        match self {
            Self::Minimal => include_str!("../templates/main.rs"),
            Self::Sandbox => include_str!("../templates/sandbox_main.rs"),
            Self::HttpsGateway => include_str!("../templates/https_gateway_main.rs"),
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[OsString]) -> CliResult<()> {
    match args {
        [] => println!("{USAGE}"),
        [help] if help == "--help" || help == "-h" => println!("{USAGE}"),
        [version] if version == "--version" || version == "-V" => {
            println!("comfort {}", env!("CARGO_PKG_VERSION"));
        }
        [config, check, path] if config == "config" && check == "check" => {
            // TOML parser errors may echo source lines containing credentials; emit category only.
            let deployment = DeploymentConfig::load_from_path(path)
                .map_err(|err| format!("Configuration validation failed ({:?})", err.kind()))?;
            println!(
                "Configuration is valid (server_name={}, worst_case_admission={} MiB / budget={} MiB).",
                deployment.config.server_name,
                deployment.config.estimated_worst_case_memory_mib(),
                deployment.resource_budget.max_deployment_memory_mib
            );
        }
        [doctor] if doctor == "doctor" => {
            run_doctor(None)?;
        }
        [doctor, path] if doctor == "doctor" => {
            run_doctor(Some(Path::new(path)))?;
        }
        [fw, path] if fw == "firewall-plan" => {
            run_firewall_plan(Path::new(path))?;
        }
        [new, rest @ ..] if new == "new" => {
            run_new(rest)?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn run_doctor(config_path: Option<&Path>) -> CliResult<()> {
    let deployment = match config_path {
        Some(path) => DeploymentConfig::load_from_path(path)
            .map_err(|err| format!("Doctor config check failed ({:?})", err.kind()))?,
        None => DeploymentConfig::default(),
    };
    let cfg = &deployment.config;
    let admin_loopback = cfg.gateway.admin_bind.ip().is_loopback();
    let tls13_only = !cfg.gateway.allow_tls12;
    let budget_mib = deployment.resource_budget.max_deployment_memory_mib;
    let est_mib = cfg.estimated_worst_case_memory_mib();

    println!("Comfort Doctor ({})", env!("CARGO_PKG_VERSION"));
    println!("  [OK] server_name: {}", cfg.server_name);
    println!(
        "  [{}] admin_bind loopback isolation: {} (allow_non_loopback_admin={})",
        if admin_loopback { "OK" } else { "WARN" },
        cfg.gateway.admin_bind,
        cfg.gateway.allow_non_loopback_admin
    );
    println!(
        "  [{}] TLS posture: {}",
        if tls13_only { "OK" } else { "INFO" },
        if tls13_only {
            "TLS 1.3 strict default"
        } else {
            "TLS 1.2 + TLS 1.3 compatibility enabled"
        }
    );
    println!(
        "  [OK] Shield hysteresis: enter={}% / exit={}% (table_capacity={})",
        cfg.shield.overload_enter_utilization_pct,
        cfg.shield.overload_exit_utilization_pct,
        cfg.shield.limiter_table_capacity
    );
    println!(
        "  [OK] Resource budget: admission={} MiB <= ceiling={} MiB (max_worlds={}, max_players_per_world={})",
        est_mib,
        budget_mib,
        deployment.resource_budget.max_worlds,
        deployment.resource_budget.max_players_per_world
    );
    Ok(())
}

fn run_firewall_plan(config_path: &Path) -> CliResult<()> {
    let deployment = DeploymentConfig::load_from_path(config_path)
        .map_err(|err| format!("Configuration validation failed ({:?})", err.kind()))?;
    let spec = NftablesPlanSpec {
        https_port: deployment.config.gateway.public_bind.port(),
        udp_game_port: deployment.config.transport.udp_bind.port(),
        admin_port: deployment.config.gateway.admin_bind.port(),
        https_allowed_origin_cidrs: deployment.config.gateway.trusted_proxies.clone(),
        ..NftablesPlanSpec::default()
    };
    let plan = FirewallPlanner::generate_nftables_plan(&spec)?;
    print!("{}", plan.apply_script);
    println!("\n{}", plan.rollback_script.trim_end());
    Ok(())
}

fn run_new(args: &[OsString]) -> CliResult<()> {
    if args.is_empty() {
        return Err(USAGE.into());
    }
    let dir = Path::new(&args[0]);
    let mut sdk_path: Option<PathBuf> = None;
    let mut template = ProjectTemplate::Minimal;

    let mut idx = 1usize;
    while idx < args.len() {
        let flag = args[idx].to_str().ok_or(USAGE)?;
        match flag {
            "--sdk-path" => {
                let val = args.get(idx + 1).ok_or(USAGE)?;
                sdk_path = Some(PathBuf::from(val));
                idx += 2;
            }
            "--template" => {
                let val = args.get(idx + 1).and_then(|s| s.to_str()).ok_or(USAGE)?;
                template = ProjectTemplate::parse(val)?;
                idx += 2;
            }
            _ => return Err(USAGE.into()),
        }
    }

    let sdk = sdk_path.ok_or(USAGE)?;
    scaffold(dir, &sdk, template)?;
    println!("Created {} (template: {:?})", dir.display(), template);
    Ok(())
}

fn scaffold(directory: &Path, sdk_root: &Path, template: ProjectTemplate) -> CliResult<()> {
    let name = directory
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("project directory must end in a UTF-8 package name")?;
    if name.len() > 64
        || !name.starts_with(|c: char| c.is_ascii_lowercase())
        || !name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
    {
        return Err("package name must start with a lowercase ASCII letter and use only lowercase ASCII letters, digits, hyphens, or underscores".into());
    }

    let facade = sdk_root.join("crates/comfort").canonicalize()?;
    let sdk_manifest: toml::Table =
        toml::from_str(&fs::read_to_string(facade.join("Cargo.toml"))?)?;
    if sdk_manifest
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
        != Some("comfort")
    {
        return Err("SDK path must point to the root of a Comfort workspace".into());
    }
    let facade_str = facade
        .to_str()
        .ok_or("Comfort SDK path must be valid UTF-8")?;
    let extra_deps = if template.needs_tokio_dep() {
        "tokio = { version = \"1.40\", features = [\"rt-multi-thread\", \"macros\", \"signal\"] }\n"
    } else {
        ""
    };
    let manifest = format!(
        "[package]\nname = {name:?}\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n\n[dependencies]\ncomfort = {{ path = {}, default-features = false, features = {} }}\n{extra_deps}",
        toml::Value::String(facade_str.into()),
        template.comfort_features(),
    );
    let config = format!(
        "server_name = {name:?}\n\n[resource_budget]\nmax_deployment_memory_mib = 1024\nmax_worlds = 64\nmax_players_per_world = 512\n"
    );

    fs::create_dir(directory)?;
    let source = directory.join("src");
    let files: [(PathBuf, &str); 4] = [
        (directory.join("Cargo.toml"), &manifest),
        (directory.join("comfort.toml"), &config),
        (directory.join(".gitignore"), "/target/\n"),
        (source.join("main.rs"), template.main_source()),
    ];

    fs::create_dir(&source)?;
    for (path, content) in files {
        use std::io::Write;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?
            .write_all(content.as_bytes())?;
    }
    Ok(())
}
