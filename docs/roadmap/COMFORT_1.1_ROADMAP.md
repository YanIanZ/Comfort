# Comfort 1.1 roadmap

Development version: `1.1.0-alpha.2`. Qualification evidence belongs in the [progress ledger](PROGRESS.md). The stable release requires all mandatory gates and owner approval for public operations.

| Milestone | Status | Acceptance work |
| --- | --- | --- |
| H0 Repository audit | VERIFIED | Architecture, security, 12-crate SemVer check against `v1.0.0`, and per-file `Apache-2.0` provenance audit completed. |
| H1 GitHub Actions | VERIFIED | CI, Security Audit, and 4-target Reproducible Release workflows passed on `main` (`2dd175b`) and draft PR #7 (`37adb73`). Tag provenance awaits owner release tag. |
| H2 Security | VERIFIED | Closed S-01..S-05, S-08, S-10..S-12; enforced deployment-wide `ResourceBudgetConfig`, Argon2id PHC/concurrency bounds, and deduplicated lockfiles (`S-06` tracked in H7; `S-07` owner GitHub policy). |
| H3 TLS and HTTPS | VERIFIED | Complete RFC 8555 `AcmeClient` (HTTP-01 & TLS-ALPN-01), multi-domain SNI rotation/expiry monitoring, HTTP/2, and RFC 6455 `wss://` verified against local ACME CA. |
| H4 Shield | VERIFIED | Connection admission, adaptive shedding, session protection, IPv4/IPv6 `/64` limits, and isolated Linux `nftables` dual-stack apply/reapply/rollback verified. |
| H5 Network | VERIFIED | Verified `Enet13Host` live against C `libenet 1.3.18` separately from Comfort cookie UDP (`EnetEndpoint`), plus 20%-loss/jitter, backoff, fair drain, and reconnect tests. |
| H6 Engine | TODO | Profile scheduler, world state, memory and network allocation costs with equivalence tests. |
| H7 Storage | IN_PROGRESS | Validate WAL continuation after recovery, real PostgreSQL, backups, reconnects and abrupt termination. |
| H8 Plugins | TODO | Specify capabilities and lifecycle, benchmark WASM engines and verify isolation before adding optional runtime. |
| H9 Platforms | TODO | Record native architecture, runtime tests and deployment status. Verify Windows ARM64 and Intel macOS availability. |
| H10 LoadLab | TODO | Exercise isolated socket workloads with explicit resource budgets and incremental concurrency. |
| H11 SDK and CLI | TODO | Add runnable onboarding, compatibility checks, commands and examples for independent developers. |
| H12 Docs | IN_PROGRESS | Correct capability descriptions, verify examples, build Rustdoc and prepare Pages. |
| H13 Distribution | IN_PROGRESS | Verify package contents/order, artifact hashes, SBOM and attestations. Owner approval gates publishing. |
| H14 Qualification | BLOCKED | Close security blockers, prove acceptance gates on the same source revision, and record known limits. |
