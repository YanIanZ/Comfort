# Comfort 1.3 dependency review · 2026-12-28

All ten proposals target main at 1792ba9. Counts below are GitHub check
results for the individual heads, including aggregate checks. They do not
validate a combined update or the WAL follow-up. No dependency bumps applied.

| PR | Head | Passing | Decision and verification needed |
|---|---|---:|---|
| [33](https://github.com/YanIanZ/Comfort/pull/33) | e3bb8b7 | 17/17 | Docker metadata v6.2.0. SHA pinned. Compare generated tags and labels before a release. |
| [34](https://github.com/YanIanZ/Comfort/pull/34) | 5315f59 | 17/17 | Docker build-push v7.4.0. SHA pinned. Verify multi-platform build without publishing and check provenance. |
| [35](https://github.com/YanIanZ/Comfort/pull/35) | f10f657 | 17/17 | Docker login v4.8.0. SHA pinned. Review registry credential scope and logout on the release runner. |
| [36](https://github.com/YanIanZ/Comfort/pull/36) | f2f86e2 | 2/17 | Hold. Argon2 0.6 changes the root manifest but only updates the fuzz lock. Coordinate with #40. |
| [37](https://github.com/YanIanZ/Comfort/pull/37) | 20fb5e0 | 15/17 | Hold for SDK fix and CI rerun. TypeScript 7.1.2 rejects the widened WebSocket buffer type (TS2345). |
| [38](https://github.com/YanIanZ/Comfort/pull/38) | 6fe23ae | 17/17 | setup-node v7.2.0. SHA pinned across CI, security and packaging. Verify cache and permissions in privileged jobs. |
| [39](https://github.com/YanIanZ/Comfort/pull/39) | fe3bbb2 | 2/17 | Hold. rand 0.10 changes the workspace requirement, leaves the root lock stale and needs an API migration review. |
| [40](https://github.com/YanIanZ/Comfort/pull/40) | 2d41cf6 | 2/17 | Hold. Argon2 0.6 fails on rand_core, SaltString and method arity. Require legacy hash verification and new hash round trips before adoption. |
| [41](https://github.com/YanIanZ/Comfort/pull/41) | 283eebc | 3/17 | Hold. password-hash 0.6 leaves the root lock stale. Review feature compatibility alongside Argon2. |
| [42](https://github.com/YanIanZ/Comfort/pull/42) | 030df4d | 17/17 | Docker setup-buildx v4.4.1. SHA pinned. Verify builder setup, supported architectures and teardown. |

The release workflow pins in #33–35 and #42 change individually. Green
PR checks do not exercise a credentialed publication. Keep publication
owner-controlled. For Rust upgrades, regenerate both lockfiles together
and check MSRV, strict lint, both dependency policy scans and fuzz targets.
Do not relax locked CI. For #37 retain the public Uint8Array signature and
let TypeScript infer the private encoder's freshly allocated ArrayBuffer.
This avoids a type assertion or second payload copy.
