# Comfort 1.1 Native Platform & LoadLab Qualification (H9 + H10)

This report strictly separates **verified native runtime execution** on the current integrated stack (`1.1.0-beta.2` / `1.1.0-rc.1`) from **verified hosted GitHub Actions native execution** at earlier checkpoints and **unverified native targets**. Successful compilation or cross-checking is never recorded as verified native execution.

## 1. Native Platform Execution Matrix (H9)

| Target Triple | OS / Architecture | Candidate Native Execution (`1.1.0-beta.2`+) | Hosted GitHub Actions Native Execution | Qualification Scope & Evidence |
|---|---|---|---|---|
| `aarch64-apple-darwin` | macOS ARM64 (Apple M2, Darwin 27.0.1) | **VERIFIED LOCALLY** (`rustc 1.99.0` + `rustup 1.89.0` MSRV check) | **VERIFIED** (`main` `2dd175b` run `51585420333`; PR #7 `37adb73` runs `51588256009`, `51588322637`) | Full `--all-targets --all-features` unit/integration/doc suite, live C `libenet 1.3.18` wire probe, local ACME CA HTTP-01/TLS-ALPN-01 + `wss://` lifecycle, Luau + `wasmi` WASM + `SubprocessPluginSandbox`, 3 scaffolded `comfort-cli` project executions, live PostgreSQL `16.13` TLS + `pg_terminate_backend` reconnect, and `minimal-server` / `sandbox-game` / `https-gateway` smoke tests. |
| `aarch64-unknown-linux-gnu` | Linux ARM64 (Debian Bookworm / Ubuntu 24.04 ARM64) | **VERIFIED LOCALLY** (`rust:1.89-bookworm` & `debian:bookworm-slim`, `--network none`) | **VERIFIED** (`main` `2dd175b` run `51585420333`; PR #7 `37adb73` runs `51588256009`, `51588322637`) | Full `--all-features` workspace unit/integration/doc suite on exact MSRV `rustc 1.89.0`, Luau + `wasmi` WASM + `SubprocessPluginSandbox`, isolated kernel `nftables` dual-stack apply/timeout-set/reapply/rollback (`--cap-add NET_ADMIN --network none`), 6-tier LoadLab through `5,000` concurrent TCP sessions, and isolated Docker container smoke tests (`comfort-minimal` + `comfort-gateway` as non-root `UID 10001`). |
| `x86_64-unknown-linux-gnu` | Linux x86_64 (Ubuntu 24.04) | **PENDING HOSTED RUN** on final RC commit | **VERIFIED AT `2dd175b` & `37adb73`** (CI `51588256009`, Security `51588256149`, Release `51588322637`) | Native test suite, Luau VM, bounded ASan fuzz targets (`20,000` runs x 2 targets), live PostgreSQL 16 service container, and reproducible binary + CycloneDX SBOM build passed on hosted x86_64 Linux at `37adb73`. Final RC commit awaits owner push approval to execute on hosted runners. |
| `x86_64-pc-windows-msvc` | Windows Server 2025 x86_64 (MSVC) | **PENDING HOSTED RUN** on final RC commit | **VERIFIED AT `2dd175b` & `37adb73`** (CI `51588256009`, Release `51588322637`) | Native workspace tests, Luau VM, doctests, all 3 runnable server smoke tests, and `/Brepro` reproducible `.exe` + CycloneDX SBOM passed on hosted Windows x64 at `37adb73`. Final RC commit awaits owner push approval. |
| `x86_64-apple-darwin` | macOS Intel x86_64 | **UNVERIFIED (No Native Runner)** | **UNVERIFIED** | Not natively executed; excluded from verified runtime claims. |
| `aarch64-pc-windows-msvc` | Windows ARM64 (MSVC) | **UNVERIFIED (No Native Runner)** | **UNVERIFIED** | Not natively executed; excluded from verified runtime claims. |

### Platform-Specific Subsystem Notes
- **Kernel Firewall (`nftables`)**: Verified natively on Linux (`inet` family dual-stack IPv4/IPv6 with dynamic timeout sets and isolated rollback). On macOS, Windows, and unprivileged containers, `FirewallPlanner` remains dry-run-only and `AppFirewallFallback` enforces bounded in-process temporary IP blocks.
- **Exclusive WAL File Locking & Atomic Compaction**: `WalStorage` uses `std::fs::File::try_lock` (Rust 1.89 stabilized cross-platform advisory locking) and closes the destination handle before atomic rename under `#[cfg(windows)]` so Windows `MoveFileExW` semantics are respected; native Windows execution of the new `compact()` path remains gated on hosted `windows-latest` CI after owner push approval.

---

## 2. Comfort LoadLab Progressive Qualification (`1.1.0-beta.2`, H10)

Executed inside an isolated Linux ARM64 container (`--network none --cpus 4 --memory 768m --ulimit nofile=16384:16384`) built from `tools/loadlab/Dockerfile` on the integrated `1.1.0-beta.2` stack (`DeploymentConfig` + `ComfortEngine::from_deployment` + `TransportHub` shared frame-queue byte budget + `SqliteStorage` worker checkpoints).

Raw log: [2026-12-25-loadlab-beta2-linux-arm64.txt](../benchmarks/2026-12-25-loadlab-beta2-linux-arm64.txt).

| Concurrency Tier | Peak Active Sessions | Verified Replies | Errors / Drops / Rejections | Payload Throughput | Tick `p99` (`<= 40,000 µs` gate) | SQLite `p99` (`<= 40,000 µs` gate) | Peak Sampled RSS (`< 393,216 KiB` gate) | Peak Sampled CPU (`< 400%` gate) |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **100** | 100 | 4,998 | `0 / 0 / 0` | 23,521 B/s | **207 µs** | 725 µs | 6,028 KiB | 11.1% |
| **250** | 250 | 12,348 | `0 / 0 / 0` | 58,115 B/s | **443 µs** | 1,351 µs | 9,036 KiB | 17.0% |
| **500** | 500 | 24,395 | `0 / 0 / 0` | 114,799 B/s | **886 µs** | 1,474 µs | 13,404 KiB | 24.6% |
| **1,000** | 1,000 | 47,480 | `0 / 0 / 0` | 223,424 B/s | **2,786 µs** | 6,429 µs | 22,292 KiB | 36.8% |
| **2,500** | 2,500 | 119,334 | `0 / 0 / 0` | 561,842 B/s | **3,883 µs** | 1,288 µs | 48,124 KiB | 56.1% |
| **5,000** | 5,000 | 237,421 | `0 / 0 / 0` | 1,117,749 B/s | **5,821 µs** (5.82 ms) | 308 µs | **92,672 KiB** (~90.5 MiB) | **74.5%** |

### Scope Caveats
- Both the Comfort server and synthetic TCP clients execute in one isolated loopback container (`127.99.x.y`, `<= 8` clients per source IP to respect the default `max_connections_per_ip = 16` quota), so sampled RSS and CPU include all `5,000` client tasks alongside the server.
- Multi-host WAN latency/impairment, TLS handshake storms, and disk-backed database I/O require separate staging hardware before sizing internet-facing deployments.
