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
