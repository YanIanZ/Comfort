#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{env, fs, process::ExitCode};

use comfort_core::ComfortConfig;

const USAGE: &str = "Usage:
  comfort config check <comfort.toml>
  comfort new <directory> --sdk-path <Comfort checkout>";

type CliResult<T> = Result<T, Box<dyn std::error::Error>>;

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
            // TOML parser errors may echo source lines containing credentials.
            ComfortConfig::load_from_path(path)
                .map_err(|err| format!("Configuration validation failed ({:?})", err.kind()))?;
            println!("Configuration is valid.");
        }
        [new, dir, opt, sdk] if new == "new" && opt == "--sdk-path" => {
            scaffold(Path::new(dir), Path::new(sdk))?;
            println!("Created {}", Path::new(dir).display());
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn scaffold(directory: &Path, sdk_root: &Path) -> CliResult<()> {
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
    let facade = facade
        .to_str()
        .ok_or("Comfort SDK path must be valid UTF-8")?;
    let manifest = format!(
        "[package]\nname = {name:?}\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n\n[dependencies]\ncomfort = {{ path = {}, default-features = false, features = [\"minimal\"] }}\n",
        toml::Value::String(facade.into())
    );
    let config = format!("server_name = {name:?}\n");

    fs::create_dir(directory)?;
    let source = directory.join("src");
    let files: [(PathBuf, &str); 4] = [
        (directory.join("Cargo.toml"), &manifest),
        (directory.join("comfort.toml"), &config),
        (directory.join(".gitignore"), "/target/\n"),
        (source.join("main.rs"), include_str!("../templates/main.rs")),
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
