# Comfort 1.1 progress

| Task | Owner | Status | Changed files | Commit reference | Evidence and next action |
| --- | --- | --- | --- | --- | --- |
| H0.1 Baseline | Codex | REVIEW | `docs/audits/`, `docs/benchmarks/` | Base `cf39f3d` | Architecture and security snapshots plus five raw benchmark trials. Review per-file provenance and API compatibility. |
| H1.1 Hosted failure diagnosis | Codex | VERIFIED | This ledger | Base `cf39f3d` | CI run 51542728983 cancelled the macos-14 job while other available jobs passed. GitHub did not provide that cancelled job's log. Security run 51542729027 failed to resolve two action pins. Release run 51542731162 failed to resolve its provenance pin in Windows setup and cancelled three other jobs. |
| H1.2 CI and supply chain repairs | Codex | REVIEW | `.github/workflows/`, `Cargo.toml`, `Cargo.lock`, `fuzz/Cargo.lock`, `docs/book.toml`, security TLS and testkit | `0f6380c` | On newer main runs, the lint gate stopped at obsolete mdBook config and cargo-deny stopped on two advisories. Four platform and live PostgreSQL jobs passed on that earlier revision. Candidate requires hosted runs. |
| H2.1 Session hardening | Codex | REVIEW | `crates/comfort-security/src/{auth,lib}.rs` | `b73a8ed` | Workspace all-feature suite passed locally, including concurrent rotation, TLS and RBAC. Hosted CI pending. |
| H7.1 Writable WAL recovery | Codex | REVIEW | `crates/comfort-storage/src/lib.rs` | `f119ba4` | Targeted storage suite passed reopen, continued writing, second recovery, complete corruption refusal, single-writer locking and writer exit without destructors. Disk-full and external kill tests remain open. |
| H13.1 Release workflow | Codex | REVIEW | `.github/workflows/release.yml` | `0f6380c` | Validate locked same-runner rebuild equality, SBOM, checksums and tag-only attestations on hosted matrix. |

Hosted runs: [initial CI](https://github.com/YanIanZ/Comfort/actions/runs/51542728983), [initial security](https://github.com/YanIanZ/Comfort/actions/runs/51542729027), [initial release](https://github.com/YanIanZ/Comfort/actions/runs/51542731162), [latest baseline CI](https://github.com/YanIanZ/Comfort/actions/runs/51544303833), [latest baseline security](https://github.com/YanIanZ/Comfort/actions/runs/51544303864).


## Local verification

- Strict workspace Clippy, workspace tests and doc tests, and Rustdoc were run with all Cargo features on Apple Silicon. All four facade profiles built. The minimal TCP, sandbox game and TLS 1.3 gateway examples passed their smoke checks.
- `rustup run 1.89.0 cargo check --workspace --all-features --locked` passed on Apple Silicon.
- Live PostgreSQL 16.13 passed migration, CAS and idempotent transfer on a fresh loopback cluster.
- Both parser fuzz targets completed 20,000 address-sanitized inputs each. No crash was observed within those budgets.
- cargo-deny and both cargo-audit runs passed. Gitleaks found no matches in the five baseline commits. That result covers the scanner's detection rules.
- mdBook, Markdown link checks and actionlint passed locally. Candidate hosted results are tracked separately.

## Draft PR qualification

[Draft PR #6](https://github.com/YanIanZ/Comfort/pull/6) opened with owner approval. Run [51581801286](https://github.com/YanIanZ/Comfort/actions/runs/51581801286) passed the full Cargo audit and history secret scan. Its dependency-diff job failed because the GitHub dependency-review endpoint returned HTTP 403. The repair reports package additions and removals from both committed Cargo lockfiles and applies the advisory, license, bans and registry policy to both resulting graphs. The fuzz-only libFuzzer dependency includes an NCSA-licensed LLVM component, allowed for that exact version.

Local release and container results are recorded in the [distribution audit](../audits/RELEASE_QUALIFICATION.md). Tagged attestation is still pending owner authorization for a release tag.
