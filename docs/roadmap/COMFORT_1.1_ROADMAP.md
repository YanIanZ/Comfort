# Comfort 1.1 roadmap

Local development candidate: `1.1.0-alpha.3`. Hosted `main` remains on Alpha.1 and draft PR #7 contains the earlier Alpha.2 candidate. Qualification evidence belongs in the [progress ledger](PROGRESS.md). The stable release requires all mandatory gates and owner approval for public operations.

| Milestone | Status | Acceptance work |
| --- | --- | --- |
| H0 Repository audit | REVIEW | Reviewed PR #6 and reconciled all Dependabot branches. The prior Alpha.1 audit records a 12-crate SemVer check. The three reported public struct shapes match v1.0.0 on the local stack. Independent initial-import provenance and full candidate SemVer checks remain open. |
| H1 GitHub Actions | VERIFIED | CI, Security Audit, and four-target release rehearsal passed on `main` (`2dd175b`) and draft PR #7 (`37adb73`). The later local candidates need hosted runs. |
| H2 Security | REVIEW | Local bound and authentication tests passed. The shared transport frame queues now enforce their estimated allowance. Whole-deployment exhaustion tests and owner branch rules remain open. |
| H3 TLS and HTTPS | VERIFIED LOCALLY | At `134464d`, the local ACME CA exercised HTTP-01/TLS-ALPN-01, multi-domain SNI rotation and renewal, HTTPS, HTTP/2 and WSS. Staging provider and hosted candidate checks are pending. |
| H4 Shield | REVIEW | Admission, shedding, IPv4/IPv6 limits and the previously recorded isolated Linux firewall exercise passed. Concurrent socket load and evidenced deployment-wide limits remain open. |
| H5 Network | VERIFIED LOCALLY | At `134464d`, verified bidirectional reference libenet 1.3.18 session and distinct Comfort UDP loss, jitter, fairness and reconnect behavior. The reference probe covers the documented subset. |
| H6 Engine | VERIFIED LOCALLY | Integrated candidate df1f7d5: all engine perf work (buffer reuse, step_worlds_parallel, SpatialInterestGrid fast path) passes 66/66 tests; local benchmarks tick p99 5.04-6.83 us, Shield 37.1M-44.7M checks/s across 4 warm trials. Hosted runs and socket-load profiling remain open. |
| H7 Storage | IN_PROGRESS | Embedded WAL and SQLite process-kill recovery and PostgreSQL 16 TLS, concurrency and reconnect passed in local fixtures. PostgreSQL immediate restart and both SQL backup/restore fixtures passed. Disk exhaustion and production acceptance remain open. |
| H8 Plugins | IN_PROGRESS | Added the measured WASM runtime decision (ADR 0006, wasmi default) and a bounded deny-by-default PluginRegistry (manifest capability checks, hook budgets, dispatch output caps, lifecycle). Remaining: process-level isolation proof and Comfort-specific WASM integration tests. |
| H9 Platforms | IN_PROGRESS | Hosted native runtime smoke passed on Linux x64/ARM64, Apple Silicon and Windows x64 at `37adb73`. Current candidate and other requested native targets remain unverified. |
| H10 LoadLab | VERIFIED LOCALLY | LoadLab integrated at df1f7d5 and builds against DeploymentConfig/ComfortEngine::from_deployment so resource budgets apply. Linux ARM64 six-tier runs through 5,000 clients passed (587195f). Integrated-stack hosted re-run pending. |
| H11 SDK and CLI | VERIFIED LOCALLY | CLI scaffolding, config check, ADR 0006 and scripting docs merged into the integrated candidate at df1f7d5. Hosted verification pending. |
| H12 Docs | VERIFIED LOCALLY | mdBook, Rustdoc and Pages bundle build on the integrated candidate at df1f7d5. Hosted Pages verification pending. |
| H13 Distribution | IN_PROGRESS | Verified 12 local crate archives, 16 hosted artifact checksums, and macOS/Linux ARM64 release smoke. Package qualification branch merged into the integrated candidate at df1f7d5; re-packaging on the integrated stack and approved tag provenance remain open. |
| H14 Qualification | BLOCKED | Close security blockers, prove acceptance gates on the same source revision, and record known limits. |
