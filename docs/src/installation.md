# Installation & Prerequisites

## Toolchain Prerequisites

- **Rust**: `1.89` or newer (`stable` selected via `rust-toolchain.toml`, including `rustfmt` and `clippy`).
- **Native toolchain**: Install your platform C compiler and linker for `ring`. Bundled SQLite also uses C, and optional Luau uses C++. TLS uses the rustls ring backend.
- **Documentation Site** (*optional*): [`mdBook`](https://rust-lang.github.io/mdBook/) (`cargo install mdbook`) to render `docs/` as static HTML.

## Supported Platforms

| OS | Architecture | Verification Status |
|---|---|---|
| macOS 14+ | `aarch64-apple-darwin` (Apple Silicon) | **Verified locally** + GitHub Actions CI |
| Linux (glibc) | `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` | Automated in `.github/workflows/ci.yml` *(untested on local macOS host)* |
| Windows | `x86_64-pc-windows-msvc` | Automated in `.github/workflows/ci.yml` *(untested on local macOS host)* |

## Adding Comfort to a New Game Project

Add the `comfort` facade crate to your `Cargo.toml`:

```toml
[dependencies]
comfort = { git = "https://github.com/YanIanZ/Comfort.git", tag = "v1.0.0" }
tokio = { version = "1.40", features = ["rt-multi-thread", "macros"] }
```

To build a minimal binary without SQLite, HTTP, or scripting adapters:

```toml
[dependencies]
comfort = { git = "https://github.com/YanIanZ/Comfort.git", tag = "v1.0.0", default-features = false, features = ["minimal"] }
```

## Building and Verifying From Source

```bash
git clone https://github.com/YanIanZ/Comfort.git
cd Comfort

# Run all workspace unit, integration, security, and property tests
cargo test --workspace --all-targets

# Verify Runnable Examples
cargo run -p comfort-example-minimal-server -- --smoke-test
cargo run -p comfort-example-sandbox-game
cargo run -p comfort-example-https-gateway -- --smoke-test

# Generate Rust API documentation locally
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
```
