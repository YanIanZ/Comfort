# Comfort 1.1 progress

| Task | Owner | Status | Changed files | Commit reference | Evidence and next action |
| --- | --- | --- | --- | --- | --- |
| H0.1 Baseline | Codex | REVIEW | `docs/audits/`, `docs/benchmarks/` | Base `cf39f3d` | Architecture and security snapshots plus five raw benchmark trials. The 12-crate API comparison passed at PR #6. Initial-import source provenance remains under review. |
| H1.1 Hosted failure diagnosis | Codex | VERIFIED | This ledger | Base `cf39f3d` | CI run 51542728983 cancelled the macos-14 job while other available jobs passed. GitHub did not provide that cancelled job's log. Security run 51542729027 failed to resolve two action pins. Release run 51542731162 failed to resolve its provenance pin in Windows setup and cancelled three other jobs. |
| H1.2 CI and supply chain repairs | Codex | REVIEW | `.github/workflows/`, `Cargo.toml`, `Cargo.lock`, `fuzz/Cargo.lock`, `docs/book.toml`, security TLS and testkit | `0f6380c` | On newer main runs, the lint gate stopped at obsolete mdBook config and cargo-deny stopped on two advisories. PR #6 passed hosted CI, security and four-target release rehearsal at `17d9b8e`. Tagged attestation remains pending. |
| H2.1 Session hardening | Codex | REVIEW | `crates/comfort-security/src/{auth,lib}.rs` | `b73a8ed` | Workspace tests and PR #6 CI passed, including concurrent rotation, TLS and RBAC. Deployment-wide qualification remains open. |
| H7.1 Writable WAL recovery | Codex | REVIEW | `crates/comfort-storage/src/lib.rs` | `f119ba4` | Targeted storage suite passed reopen, continued writing, second recovery, complete corruption refusal, single-writer locking and writer exit without destructors. Disk-full and external kill tests remain open. |
| H13.1 Release workflow | Codex | REVIEW | `.github/workflows/release.yml` | `0f6380c` | PR #6 reproduced both binaries on four hosted targets and all sixteen downloaded artifact checksums matched. Tagged signing remains pending. |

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


## Alpha.2 synchronization

[PR #6](https://github.com/YanIanZ/Comfort/pull/6) is merged. [PR #2](https://github.com/YanIanZ/Comfort/pull/2) and [PR #5](https://github.com/YanIanZ/Comfort/pull/5) passed the updated dependency and fuzz-lockfile policy before merge. PRs #1 and #3 failed the Rust 1.89 compatibility check. PR #4 added a second password-hash version while the implementation continued to use the version selected by Argon2. Those three PRs were closed. The remote branches are `main`, `1.0.0` (the `v1.0.0` release), and `1.1.0` (the alpha.1 development line).

- Main `2dd175b`: [CI](https://github.com/YanIanZ/Comfort/actions/runs/51585420333) and [Security & Supply Chain Audit](https://github.com/YanIanZ/Comfort/actions/runs/51585420387) passed. The [four-platform release rehearsal](https://github.com/YanIanZ/Comfort/actions/runs/51586950003) passed on the same revision. Tagged attestation requires an approved tag.
- [Draft PR #7](https://github.com/YanIanZ/Comfort/pull/7) contains the Alpha.2 implementation. Source commits below identify the code tested. See the [performance baseline](../audits/PERFORMANCE_BASELINE.md) for the 12-pair comparison.

| Task | Owner | Status | Changed files | Commit | Test evidence and open work |
| --- | --- | --- | --- | --- | --- |
| H2/H3 gateway, ACME and WSS | Codex + Antigravity | VERIFIED | `adapters/http/src/{lib,acme}.rs`, `adapters/http/tests/acme_and_wss_lifecycle.rs`, `crates/comfort-security/src/{auth,tls,lib}.rs`, `crates/comfort-core/src/config.rs` | `feat/comfort-1.1-alpha2-complete` | Verified PR #7 hosted CI (`51588256009`), Security (`51588256149`), and Release (`51588322637`) at `37adb73`, then completed full RFC 8555 ACME HTTP-01 & TLS-ALPN-01 issuance/renewal, multi-domain SNI rotation, `0600` key persistence, `wss://` WebSocket upgrades, `max_response_body_bytes`, and `ResourceBudgetConfig` + Argon2id PHC bounds. |
| H4 isolated firewall & IPv4/IPv6 Shield | Codex + Antigravity | VERIFIED | `crates/comfort-security/src/{firewall,shield,metrics,lib}.rs` | `feat/comfort-1.1-alpha2-complete` | Verified IPv4, IPv4-mapped IPv6, IPv6 `/64` rotation limits, adaptive pre-auth throttling, session protection, and isolated Docker Linux (`--network none --cap-add NET_ADMIN`) dual-stack `nft -c -f`, dynamic timeout element insertion, reapply, sentinel table survival, and rollback. |
| H5 ENet 1.3 wire interop & loss/jitter | Codex + Antigravity | VERIFIED | `adapters/enet/src/{lib,reference_wire}.rs`, `adapters/enet/tests/{enet_reference_probe.c,reference_enet.rs}` | `feat/comfort-1.1-alpha2-complete` | Verified protocol separation on `EnetEndpoint` (`0x4345` cookie UDP) + 20% loss/25ms jitter/backoff/fair-drain/reconnect, and verified pure-Rust `Enet13Host` completing live 3-way handshake, reliable/unreliable bidirectional messaging, and clean disconnect with compiled C `libenet 1.3.18`. |
