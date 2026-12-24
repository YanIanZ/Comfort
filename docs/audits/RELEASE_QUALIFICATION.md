# Comfort 1.1 distribution qualification

## Registry preparation

The crates.io API returned HTTP 404 for each of the 12 publishable names on 2026-12-24. This is a point-in-time availability check. Registry verification at publish time can still reject a name.

Candidate dependency order follows the direct internal runtime edges:

1. `comfort-core`
2. `comfort-testkit`
3. `comfort-net`, `comfort-storage`, `comfort-security`
4. `comfort-engine`, `comfort-adapter-enet`, `comfort-adapter-http`, `comfort-adapter-postgres`, `comfort-adapter-sqlite`
5. `comfort-adapter-lua`
6. `comfort`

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
