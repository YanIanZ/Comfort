# Architecture & ADRs

Comfort strictly separates foundational types, transport framing, persistence, security, and simulation orchestration into an acyclic Cargo workspace:

```text
comfort (public SDK facade)
 ├── comfort-engine (tick runtime, world/chunk/AOI, inventory, commands, dialogs, quests)
 │    ├── comfort-net (BufferPool, FrameCodec, ConnectionTable, quantum fair scheduler, TCP/UDP)
 │    ├── comfort-storage (KeyValueStore, EconomyLedger, RBAC actors, SHA-256 WAL recovery)
 │    ├── comfort-security (rustls hot-reload, ACME, CIDR proxy sanitizer, Shield, nftables, Argon2id, Sentinel)
 │    └── comfort-core (typed IDs, validated config, structured errors, bounded logger, ModuleManager)
 ├── adapters/
 │    ├── comfort-adapter-enet     (stateless HMAC cookie anti-amplification + reliable/sequenced UDP)
 │    ├── comfort-adapter-http     (Hyper 1.x + rustls HTTPS/WS gateway + loopback admin server)
 │    ├── comfort-adapter-sqlite   (worker-isolated WAL SQLite persistence & atomic ledger)
 │    ├── comfort-adapter-postgres (async tokio-postgres with deterministic deadlock-free lock ordering)
 │    └── comfort-adapter-lua      (fuel/memory-capped ComfortScriptVm + optional sandboxed Roblox Luau)
 └── comfort-testkit (ManualClock, DeterministicRng, SimulatedNetwork, FaultInjector)
```

## Architecture Decision Records (`docs/adr/`)

1. **ADR-0001**: Workspace Architecture and Acyclic Dependency Layering
2. **ADR-0002**: Security, `rustls` Atomic Hot-Reload, ACME, and Admin Plane Isolation
3. **ADR-0003**: Transport Fairness, Stateless UDP Anti-Amplification Cookies, and Bounded Shield
4. **ADR-0004**: Lock-Free-Across-Await Storage, Idempotent Economy Conservation, and WAL Recovery
5. **ADR-0005**: Polyglot Optimization Rules and Capability-Sandboxed Scripting
