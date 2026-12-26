# Comfort 1.1 distribution qualification

## Registry preparation

The crates.io API returned HTTP 404 for each of the 12 publishable names on 2026-12-24. This is a point-in-time availability check. Registry verification at publish time can still reject a name.

Candidate dependency order follows the direct internal runtime edges:

1. `comfort-core`
2. `comfort-testkit`
3. `comfort-net`, `comfort-storage`, `comfort-security`
4. `comfort-engine`, `comfort-adapter-enet`, `comfort-adapter-http`, `comfort-adapter-postgres`, `comfort-adapter-sqlite`
5. `comfort-adapter-lua`
6. `comfort-adapter-wasm`
7. `comfort`

`cargo publish -p comfort-core --dry-run --locked --allow-dirty` succeeded locally and stopped before upload. The examples, benchmark binary and fuzz workspace are marked private. The facade package list contains the library, package metadata and lockfile. It excludes the integration source and fixture located outside the crate root. Resolve packaged test coverage and include the required license and attribution files for source distribution before the public publish sequence.

## Release artifacts

The release workflow performs two clean builds per runner using the same paths, compares complete binaries, produces CycloneDX SBOMs from Cargo's compiled dependency graph and verifies SHA-256 checksums. A separate job signs provenance only on authorized release tags. Pull request rehearsals run with read permissions.

A macOS experiment using different output paths produced different Mach-O UUIDs even though the minimal binary's extracted dependency lists matched. Qualification currently tests determinism for two clean builds with the same compiler, runner and filesystem layout. Independent machines and toolchain or runner-image changes require separate evidence.

Local macOS ARM64 qualification passed the two clean builds, exact binary comparison, and verification of all four checksums. The minimal SBOM contained 100 components and excluded SQLite, while the gateway SBOM included bundled SQLite and contained 138 components. Both resulting binaries passed smoke tests. The local Docker image also built for Linux ARM64, and both binaries passed loopback smoke tests with the container network isolated. The Docker Compose deployment configuration and production ingress require separate qualification.

The first hosted rehearsal passed both Linux targets but found different Windows PE headers in two builds. The Windows release script now passes MSVC `/Brepro` while keeping the full-binary comparison. [Hosted failure log](https://github.com/YanIanZ/Comfort/actions/runs/51581801275/job/159425413803).

## Focused release preparation

On `fix/comfort-1.1-package-qualification` (`c8a6208`), Cargo staged and verified
all 12 local crates in dependency order. The facade integration source and JSON fixture
now live under the packaged crate. The working-tree facade integration suite passed.
All 12 final archive layouts were checked for the Apache-2.0 license text, and the facade
archive contains both test files. `tools/build-pages.sh` built mdBook and Rustdoc into
the local `dist/pages` upload directory.

The PR #7 rehearsal at `37adb73` produced four downloadable platform archives. SHA-256
verification passed for all 16 binary and SBOM files. The eight CycloneDX documents parsed successfully, and the four minimal inventories excluded SQLite and Luau. The downloaded macOS ARM64 and
Linux ARM64 binaries passed their runtime smoke tests at this revision. The Linux
tests ran in a network-disabled Ubuntu 24.04 ARM64 container. The final integrated
candidate and signed release tag require separate qualification.

## Release Candidate (`1.1.0-rc.1`) Packaging, Pages, SBOM & Container Verification

On `feat/comfort-1.1-rc1-release-candidate`:
1. **13-Crate Staged Packaging**: `cargo package --workspace --locked` packaged and compiled all 13 publishable crates (`comfort-core` through `comfort-adapter-wasm` and `comfort`) in Cargo's local staging registry. Every `.crate` archive contains `LICENSE` and `Cargo.toml`, and `comfort-1.1.0-rc.1.crate` includes `tests/integration.rs` and `tests/fixtures/spawn_world.json`.
2. **Documentation & Pages Bundle**: `python3 tools/docs-check.sh` (`41` Markdown files, `22` mdBook chapters, `4` Mermaid diagrams) and `RUSTDOCFLAGS="-D warnings" bash tools/build-pages.sh` succeeded with zero warnings, generating `dist/pages/index.html`, `dist/pages/api/comfort/index.html`, `dist/pages/api/comfort_adapter_wasm/index.html`, and `.nojekyll`. Added `.github/workflows/pages.yml` with pinned action SHAs.
3. **Reproducible Release Binaries, CycloneDX SBOMs & SHA-256 (`aarch64-apple-darwin`, `nightly-2026-12-20`)**:
   - `tools/build-release.sh aarch64-apple-darwin` executed two clean builds (`cargo-auditable 0.7.8` + `auditable2cdx 0.1.2`) and passed byte-for-byte `cmp` and `shasum -a 256 -c SHA256SUMS.txt`:
     - `2feccdf72ec0ccd3cc5ac35ab6f47ee966737e7c5bcbe009ca3299f2ced8cc75  comfort-minimal-aarch64-apple-darwin`
     - `2d7b2a503fa3fba9451a49647c657dae73068ddfc6c69f4c8a2533757a18456e  comfort-minimal-aarch64-apple-darwin.cdx.json` (`97` components; excludes `rusqlite`, `mlua`, and `wasmi`)
     - `e113e6b7fc6bdf5f2cb491e20af9880def246aa7c6faa62ac01e9908396179a3  comfort-gateway-aarch64-apple-darwin`
     - `a51505ecea432779f61e4b16392466bc8f4b6cdbadda9b262e015d653cc7e5f0  comfort-gateway-aarch64-apple-darwin.cdx.json` (`138` components)
   - Both binaries passed `--smoke-test`.
4. **Isolated Linux ARM64 Docker Container (`deploy/docker/Dockerfile`)**: Built `comfort-rc1-qualification:local` (`rust:1.89-bookworm` -> `debian:bookworm-slim`, `UID 10001:10001`) and verified `--network none` smoke tests for both `/usr/local/bin/comfort-minimal --smoke-test` (`9 µs`) and `/usr/local/bin/comfort-gateway --smoke-test`.
5. **Owner-Gated External Release Steps**: Hosted 4-platform `release.yml` execution on the final RC commit, signed `v1.1.0` tag SLSA provenance attestation, GitHub Pages publication, and `crates.io` publication remain gated on explicit owner approval.

## Comfort 1.2.0-rc.1 release artifact verification (2026-12-26)

Tag `v1.2.0-rc.1` (commit `4b08cda`, signed tag). Hosted [Reproducible Release & SBOM
run 51856667449](https://github.com/YanIanZ/Comfort/actions/runs/51856667449) passed on
all four targets (linux x64/arm64, macOS arm64, windows x64) with build-provenance
attestation. Downloaded artifacts verified:

- All 16 files (4 binaries + 4 SBOMs + 4 SHA256SUMS per-target) matched their SHA-256
  digests locally (recomputed, 16/16 OK).
- macOS ARM64 runtime smoke: minimal-server `--smoke-test` PASSED (1 frame in 8 us),
  gateway `--smoke-test` PASSED (TLS 1.3 + Argon2id + HSTS + Admin /readyz).
- CycloneDX SBOMs parse: 104-105 components (minimal) and 145-147 components (gateway)
  per target; 1001 components total.

[Release Packages run 51856667502](https://github.com/YanIanZ/Comfort/actions/runs/51856667502)
published `@yanianz/comfort-client@1.2.0-rc.1` to the GitHub npm registry (verified via
registry metadata: dist-tags.latest = 1.2.0-rc.1) and the multi-arch container image
`ghcr.io/yanianz/comfort:1.2.0-rc.1` (linux/amd64 + linux/arm64 manifest verified;
image pulled and both binaries smoke-tested inside the container).

Note: the release workflow attests artifacts but does not create a GitHub Release object;
artifacts remain attached to the workflow run.

## Comfort 1.2.0-rc.1 public API compatibility (2026-12-26)

Compared every `pub` item across all crate `src/lib.rs` roots between `v1.1.0-rc.1` and
`v1.2.0-rc.1` (git show + regex extraction, additive check):

- SDK facade (`comfort`): 0 removed, +1 added (`comfort::protocol`, new A4 crate).
- comfort-core, comfort-engine, comfort-net, comfort-security, comfort-storage,
  comfort-adapter-{http,enet,sqlite,postgres}: 0 removed items.
- No crate `src/lib.rs` file was removed between the tags.

Limitation: this root-module symbol scan did not cover public struct field layouts. RC.1 added `ws_allowed_origins` directly to `GatewayConfig`, which breaks downstream exhaustive struct literals despite leaving the type name in place. The follow-up restores the old layout and exposes origins through `DeploymentConfig` and an additive gateway constructor. Full downstream compatibility, browser/device and new-artifact tests remain pending; do not treat this historical scan as proof of compatibility.

