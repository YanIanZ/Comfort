# Comfort 1.1 roadmap

Development version: `1.1.0-alpha.2`. Qualification evidence belongs in the [progress ledger](PROGRESS.md). The stable release requires all mandatory gates and owner approval for public operations.

| Milestone | Status | Acceptance work |
| --- | --- | --- |
| H0 Repository audit | IN_PROGRESS | Review [architecture](../audits/ARCHITECTURE_AUDIT.md), [security](../audits/SECURITY_AUDIT.md) and [baseline](../audits/PERFORMANCE_BASELINE.md). Finish per-file provenance and SemVer checks. |
| H1 GitHub Actions | BLOCKED | Alpha.1 hosted workflow rehearsals passed. Alpha.2 hosted validation and tagged provenance are pending. |
| H2 Security | IN_PROGRESS | Remediate findings and verify workload-level resource limits, secret handling and provenance. |
| H3 TLS and HTTPS | IN_PROGRESS | Integrate full ACME lifecycle and test local issuance, fallback, renewal, expiry and certificate selection. |
| H4 Shield | IN_PROGRESS | Measure composed resource limits and validate dry-run, apply and rollback in an isolated Linux environment. |
| H5 Network | IN_PROGRESS | Qualify reference ENet compatibility separately from the existing Comfort reliable UDP wire protocol. |
| H6 Engine | TODO | Profile scheduler, world state, memory and network allocation costs with equivalence tests. |
| H7 Storage | IN_PROGRESS | Validate WAL continuation after recovery, real PostgreSQL, backups, reconnects and abrupt termination. |
| H8 Plugins | TODO | Specify capabilities and lifecycle, benchmark WASM engines and verify isolation before adding optional runtime. |
| H9 Platforms | TODO | Record native architecture, runtime tests and deployment status. Verify Windows ARM64 and Intel macOS availability. |
| H10 LoadLab | TODO | Exercise isolated socket workloads with explicit resource budgets and incremental concurrency. |
| H11 SDK and CLI | TODO | Add runnable onboarding, compatibility checks, commands and examples for independent developers. |
| H12 Docs | IN_PROGRESS | Correct capability descriptions, verify examples, build Rustdoc and prepare Pages. |
| H13 Distribution | IN_PROGRESS | Verify package contents/order, artifact hashes, SBOM and attestations. Owner approval gates publishing. |
| H14 Qualification | BLOCKED | Close security blockers, prove acceptance gates on the same source revision, and record known limits. |
