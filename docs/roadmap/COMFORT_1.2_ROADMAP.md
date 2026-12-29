# Comfort 1.2 HyperCore Roadmap

The Stable Foundation milestone targets 1.2.0 (HyperCore). Its priorities are bug fixes, security hardening and server-side anti-cheat.

## Connection targets

- **Measured in RC.1** — All three [Linux TCP loopback trials](../benchmarks/2026-12-26-rc1-loadlab-linux-x64.md) passed 5,000 concurrent connections for 10–30 seconds. Production player capacity remains unverified.
- **v1.2 qualification** — Freeze features and verify 5,000 authenticated TCP loopback connections for 24 continuous hours. Keep fixes, security reviews, tooling and evidence work in scope. See [ADR 0008](../adr/0008-qualification-scope.md).
- **v1.3–1.5 experiments** — Profile dense observer queries and replication at 10K, scheduling at 15K and networking at 20K on isolated Linux ARM64. Keep the same security checks and publish failed trials. None of these tiers blocks 1.2.

The [framework roadmap](../../README.md#roadmap) covers v1.2 through v2.5. The [release gates](RELEASE_GATES.md) track qualification separately.

## Milestones

| Milestone | Version | Codename | Scope |
|---|---|---|---|
| A1 | 1.2.0-alpha.1 | Comfort Reactor | Scheduler optimization: tick scheduling, dispatch, queues, timers, wake-ups, allocation reduction |
| A2 | 1.2.0-alpha.2 | Comfort Reactor | Multicore execution: world ownership, bounded worker pools, region processing, deterministic barriers |
| A3 | 1.2.0-alpha.3 | Comfort Nexus | Network acceleration: codec, buffer pool, batching, copy reduction, queue budgets |
| A4 | 1.2.0-alpha.4 | Comfort Bridge | Universal transport architecture: capability descriptions, versioned gameplay protocol, negotiation |
| A5 | 1.2.0-alpha.5 | Comfort Memory | Resource efficiency: allocation audit, data-oriented layouts, compact identifiers, bounded caches |
| B1 | 1.2.0-beta.1 | Comfort Web | Browser multiplayer preview: TypeScript SDK, web-sandbox example, native+browser interop |
| B2 | 1.2.0-beta.2 | LoadLab 2 | Concurrency qualification up to 10,000 sessions (experimental), mixed transports, soak prep |
| RC1 | 1.2.0-rc.1 | Qualification | Full audit, fuzz, cross-platform, browser matrix, 24h soak, release artifacts |
| Stable | 1.2.0 | HyperCore | Stable Foundation, subject to the release gates |

## Research objectives (not guarantees)

Against the verified 1.1.1 baseline (docs/benchmarks/2026-12-25-baseline-1.1.1.md):
- Comparable simulated tick latency: -25% to -35%.
- Memory per active session: -15% to -25%.
- Network throughput: +20% to +40%.
- Multicore scaling efficiency: measured on 1/2/4/8 cores.
- Idle resource consumption: no material regression.
- Minimal binary: near 487,856 B historical footprint.

Failed optimizations are documented and not merged. Cold and warm measurements stay separate. Simulated tick latency is never compared against full-socket gameplay latency.

## Gates per milestone

1. Baseline reproduced and recorded.
2. Focused change on a dedicated branch.
3. Tests added or updated; full workspace checks pass (fmt, clippy -D warnings, test, doc, benches).
4. Before/after profile comparison recorded in docs/benchmarks/.
5. Security review; no new critical findings; no weakened Shield protections.
6. Feature compatibility verified (minimal/standard/extended/experimental).
7. Docs, CHANGELOG, roadmap updated.
8. Version bump at milestone boundary only.
9. Focused PR, independent review, owner approval for merge.

## Non-goals for 1.2

- No WebTransport implementation (extension points only).
- No WebGPU rendering, game editor, or full browser game engine.
- Distributed simulation and multi-region scaling are outside the v1.2 scope.
- No placeholder features marked complete.
- No DDoS-proof or production capacity claims from local simulations.
