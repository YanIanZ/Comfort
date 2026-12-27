# M0 · 27 December 2026

**Verified** by remote ref, gh pr view 32 and Cargo.toml. Main is
1792ba9da7a2272ca5f1b455194c168d6529ed8c, the merged PR #32 candidate,
version 1.2.0-rc.1, MSRV 1.89. The local opus-tail-latency checkout and its
uncommitted soak material are outside this baseline. AGENTS.md governs,
with CONTRIBUTING.md, SECURITY.md and docs/development. No tracked CLAUDE.md.

**Verified** workspace inventory (21 members). Facade and core expose the
feature/config boundary. Engine, net, protocol, security, storage and testkit
cover simulation through persistence. ENet and HTTP handle transport, SQLite
and Postgres persistence, Lua and WASM scripting. CLI, LoadLab, minimal,
sandbox, HTTPS and web examples plus benches round out the workspace.
Fuzz is excluded. See docs/roadmap/{COMFORT_1.2_ROADMAP,RELEASE_GATES,PERFORMANCE_BUDGET}.md.

**Historical evidence** in docs/benchmarks/2026-12-27-*. The x86 VPS run
used a dirty 521fa44 derivative and changed client cadence at higher tiers.
The ARM backlog trials vary connection pacing. Integrity trials use synthetic
sessions. None qualifies this SHA. NEON_STORAGE_INTEGRITY describes the
pre-remediation eviction failure. PR #32 reports a durable index.

**Partially verified** by source inspection. ENet resets queued_challenges
on drain. Shield keys session buckets by SessionId. See the debt ledger.
**Not verified** at audit time are sustained capacity, current performance
budgets and independent WAL closure. **Blocked** hosted branch CI and
external review pending approved publication.
