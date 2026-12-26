# NEON Security Review — Comfort Framework 1.2.0 "HyperCore"

- **Auditor:** NEON (independent principal security auditor)
- **Reviewed revision:** `cf04754` on branch `perf/opus-reactor-engine` (HEAD at review time). Source under `crates/` and `adapters/` is byte-identical to `3f91e79` (`git diff 3f91e79..cf04754 -- crates/ adapters/` is empty); the delta is test/bench/fuzz-only.
- **Working tree:** contains uncommitted additive changes (loadlab driver, release-debug profile, fuzz-target fixes). None touch audited source paths.
- **Scope:** full source review of networking, Shield, auth, engine/anticheat, storage/economy, adapters, sandboxes, plugins, metrics, TLS, firewall, facade, examples.
- **Verification posture:** all claims below are backed by executed commands on this checkout; nothing was carried forward from historical audit docs without re-verification. Historical results (SECURITY_AUDIT.md S-01..S-12, v1.2-shield.md, RELEASE_QUALIFICATION.md) do NOT auto-qualify this revision.

---

## 1. Confirmed findings

### N-01 — WAL idempotency-cache eviction enables double-credit (P2, HIGH confidence)

| Field | Value |
|---|---|
| Severity | **P2** (economy integrity; bounded window; requires stale retry) |
| Confidence | HIGH — reproduced locally on this revision |
| Component | `comfort-storage` (embedded WAL economy ledger) |
| Commit | `cf04754` (predates branch; present since the cache was introduced, noted as A-05 in ARCHITECTURE_AUDIT.md) |
| Location | `crates/comfort-storage/src/lib.rs:289` (`MAX_CACHED_RECEIPTS = 32_768`), `:300` (`record_receipt`), `:911` / `:971` / `:1037` (idempotency lookups in credit/debit/transfer) |
| Status | **OPEN — release blocker for this audit** (see NEON_RELEASE_VERDICT.md) |

**Reproduction (executed):** `/tmp/repro_idem` release build, a 3-party ledger driver:

```
after eviction replay: replayed=false balance_before=32868 balance_after=32968
RESULT: DOUBLE-CREDIT confirmed
```

**Repro:** issue 32,768 distinct credits to evict a target receipt, then re-submit the original credit with its original idempotency key. The lookup `guard.receipts.get(&idempotency_key)` misses, the credit re-executes, and the account balance increases a second time while the receipt reports `replayed=false`.

**Expected:** a retried transaction with an already-used idempotency key replays the original receipt (`replayed=true`) and never moves balances twice.
**Actual:** after `MAX_CACHED_RECEIPTS` newer transactions, the evicted key re-executes, double-crediting (and symmetrically double-debiting) the ledger.

**Why it matters:** idempotency is the ledger's correctness contract for at-least-once callers (client retries, gateway re-delivery, replayed HTTP requests). The WAL *file* retains the historical transaction, so this is a replay-window defect, not lost data — but callers have no way to know their key has aged out.

**Remediation (owner: storage maintainers):**
1. Persist receipts durably (e.g. a receipts table mirroring the SQLite backend's approach) so lookups survive cache eviction; or
2. Bound the key lifetime explicitly: return a distinct error ("idempotency key expired, submit a new key") when the key is absent from the cache but present in the WAL history, and document the window; or
3. If accepted as-is: document the 32,768-transaction replay window as a known limit and make callers generate fresh keys per logical operation.

**Regression test:** port `/tmp/repro_idem/src/main.rs` to `crates/comfort-storage/tests/idempotency_eviction.rs`, asserting the post-eviction replay either replays (`replayed=true`) or errors deterministically — never re-executes.

---

### P3/P4 observations (not blockers)

| ID | Severity | Finding | Location |
|---|---|---|---|
| N-02 | P3 | `admitted_total` is incremented in both the pre-auth and the authenticated-session admission paths; gateway admission metrics double-count successful sessions. | `adapters/http/src/lib.rs` (metrics) |
| N-03 | P3 | ENet `drain_outbound_datagrams` resets `queued_challenges`, so the challenge budget is only enforced between drains; a caller that drains in a tight loop can exceed the intended challenge rate per window. | `crates/comfort-net` ENet endpoint |
| N-04 | P4 | `check_authenticated_session` ignores its `_source_ip` parameter: Shield session buckets are not IP-bound. Deliberate for mobile/NAT correctness, but the metric semantics should be documented. | `crates/comfort-security/src/shield.rs` |
| N-05 | P4 | TCP accept loop `continue`s on persistent accept errors; a persistently failing listener can tight-loop. Needs a backoff or error-count circuit. | `adapters/http` TCP accept loop |
| N-06 | P4 | web-sandbox example has no real auth on the WS handshake; session ids are self-assigned from an atomic counter. Example-only, never shipped as-is. | `examples/web-sandbox` |

`move_player` bypassing `Integrity::inspect` on the trusted path is **by design** (ADR 0007, server-authoritative movement), reviewed and correct — not a finding.

---

## 2. Component-by-component review

All verified by source read + targeted tests on `cf04754`.

| Component | Verdict | Notes |
|---|---|---|
| `comfort-storage` (embedded WAL) | **Finding N-01** | Bounded caches, checksummed WAL lines, torn-tail truncation on reopen, idempotency + conservation tests pass. Defect is the bounded replay cache. |
| `comfort-storage` (SQLite/Postgres adapters) | Pass | `ordered_lock_pair` prevents lock-order inversion; advisory lock per idempotency key; TLS enforced for remote Postgres; i64 bounds checked. No live DB in this environment (tests 3/0 skip-free pass against in-memory equivalents where applicable). |
| `comfort-security` (Shield) | Pass (N-04 note) | Admission limits, replay windows, session buckets bounded; dry-run firewall; no unbounded maps. |
| `comfort-net` (session/connection table) | Pass (N-03 note) | Debt-based frame rate limiting; connection table bounded; absolute TCP auth deadlines. |
| `comfort-engine` / anticheat (`integrity.rs`) | Pass | `ActionState`, `Integrity::inspect`, replay detection, throttling all bounded and deterministic. Trusted-path bypass documented in ADR 0007. |
| `comfort-net` (ENet) | Pass (N-03) | Anti-amplification assertion held under all 2 corpus datagrams; challenge budget reset-on-drain noted. |
| HTTP adapter / gateway | Pass (N-02, N-05) | Admission control, WS origin checks, admin plane separation. |
| TLS (`tls.rs`) | Pass | No early data; ACME stores bounded; secure client config defaults. |
| Metrics | Pass | Cardinality bounded by design. |
| Lua / WASM sandboxes | Pass | Capability deny-by-default; fuel and memory caps; host output budgets. |
| Plugin registry | Pass | Deny-by-default, bounded registry. |
| Firewall | Pass | Dry-run-only nftables generation; blocklist bounded. |
| Facade / examples | Pass (N-06) | `comfort` facade API surface clean; web-sandbox example auth is explicitly example-grade. |

---

## 3. Verification evidence (executed on this checkout)

| Gate | Command | Result |
|---|---|---|
| Format | `cargo fmt --check` | PASS |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` | PASS (38s) |
| Build | `cargo build --workspace` | PASS |
| Tests (default) | `cargo test --workspace` | 160 passed / 0 failed |
| Tests (extended) | `--features extended` | 161 / 0 |
| Minimal profile | minimal feature set | 77 / 0 |
| Luau feature | luau | 7 / 0 |
| WASM feature | wasm | 4 / 0 |
| Postgres adapter | postgres (no live DB) | 3 / 0 |
| SQLite adapter | sqlite | 3 / 0 |
| Storage | storage | 6 / 0 |
| Security+HTTP+ENet+testkit | combined | 41 / 0 |
| Engine+net+protocol | combined | 66 / 0 |
| CLI | cli | 1 / 0 |
| Advisory scan | `cargo audit` | PASS (1691 advisories db, no vulnerable deps) |
| Policy | `cargo deny check` | PASS (advisories/bans/licenses/sources) |
| Secrets | `tools/secret-scan.sh` | PASS |
| Property tests | `cargo test -p comfort-core --test config_properties` | 5 cases PASS |
| Fuzz corpus smoke | standalone harness `/tmp/fuzz_smoke` over all 39 `fuzz_frame_codec` + 2 `fuzz_enet_datagram` corpus inputs through real target logic | PASS |
| Full libFuzzer | `cargo fuzz build` | **NOT RUN** — nightly toolchain not installed (`rustup run nightly cargo fuzz` → toolchain missing). BLOCKED, not a pass. |

Test totals at HEAD are current-execution results, not inherited from any prior doc.

---

## 4. Historical documents not auto-qualified

- `docs/audits/SECURITY_AUDIT.md` (S-01..S-12), `v1.2-shield.md`: reviewed as references; claims re-verified against source where still relevant. None were treated as current evidence.
- `docs/audits/PERFORMANCE_BASELINE.md`: historical (commit `cf39f3d` / older); superseded for this review by `NEON_PERFORMANCE_VALIDATION.md`.
- `docs/audits/RELEASE_QUALIFICATION.md`: documents v1.2.0-rc.1 tag artifacts, 16 commits and 164 files behind HEAD. Not evidence for `cf04754`.
- `docs/roadmap/RELEASE_GATES.md` states "Independent release review remains open" and S-07 (branch protection) is BLOCKED. That state is unchanged by this review.

---

## 5. Summary

- **1 confirmed P2** (N-01, executed repro), **1 P3** metric defect, **1 P3** rate-limit edge, **3 P4** notes.
- No P0/P1 found. No unsafe code anywhere (`#![forbid(unsafe_code)]` workspace-wide); release profile uses `panic = "abort"`.
- All local quality gates green; full libFuzzer run remains blocked by missing nightly toolchain.
- Release disposition: see `NEON_RELEASE_VERDICT.md` (CHANGES REQUIRED, driven by N-01).
