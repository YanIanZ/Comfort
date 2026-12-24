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
| H6 Engine | IN_PROGRESS | Alpha.3 reuses tick buffers and tests deterministic batched movement across worlds. Scheduler and memory profiling under socket load are open. |
| H7 Storage | IN_PROGRESS | Embedded WAL and SQLite process-kill recovery and PostgreSQL 16 TLS, concurrency and reconnect passed in local fixtures. PostgreSQL immediate restart and both SQL backup/restore fixtures passed. Disk exhaustion and production acceptance remain open. |
| H8 Plugins | IN_PROGRESS | Bounded Luau host output and compared wasmi with Wasmtime. A unified plugin lifecycle, Lua runtime integration, WASM measurements and full isolation remain open. |
| H9 Platforms | IN_PROGRESS | Hosted native runtime smoke passed on Linux x64/ARM64, Apple Silicon and Windows x64 at `37adb73`. Current candidate and other requested native targets remain unverified. |
| H10 LoadLab | IN_PROGRESS | Implemented paced TCP clients, resource thresholds and staged concurrency. Native soak and representative gateway/database workloads remain open. |
| H11 SDK and CLI | IN_PROGRESS | Verified native minimal project scaffolding, config checking and a standalone SDK build. Keep API and template proofs tied to the integrated candidate. |
| H12 Docs | IN_PROGRESS | Built mdBook, Rustdoc and a local Pages bundle. Retest documentation and deployment on the integrated candidate. |
| H13 Distribution | IN_PROGRESS | Verified 12 local crate archives, 16 hosted artifact checksums, and macOS/Linux ARM64 release smoke. Integrated candidate packaging and approved tag provenance remain open. |
| H14 Qualification | BLOCKED | Close security blockers, prove acceptance gates on the same source revision, and record known limits. |
