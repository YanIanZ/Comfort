# Architecture & ADRs

See the [Software Design Document](SDD.md) for runtime ownership, wire formats, failure handling and acceptance tests.

Comfort strictly separates foundational types, transport framing, persistence, security, and simulation orchestration into an acyclic Cargo workspace:

```mermaid
flowchart TD
    Facade["comfort (Public SDK Facade)"] --> Engine["comfort-engine"]
    Facade --> Net["comfort-net"]
    Facade --> Protocol["comfort-protocol"]
    Facade --> Storage["comfort-storage"]
    Facade --> Security["comfort-security"]
    Facade -.-> Enet["comfort-adapter-enet"]
    Facade -.-> Http["comfort-adapter-http"]
    Facade -.-> Sqlite["comfort-adapter-sqlite"]
    Facade -.-> Postgres["comfort-adapter-postgres"]
    Facade -.-> Lua["comfort-adapter-lua"]
    Facade -.-> Testkit["comfort-testkit"]

    Enet --> Net
    Http --> Security
    Http --> Net
    Sqlite --> Storage
    Postgres --> Storage
    Lua --> Engine

    Engine --> Net
    Engine --> Storage
    Engine --> Security

    Net --> Core["comfort-core"]
    Storage --> Core
    Security --> Core
    Engine --> Core
    Testkit --> Core
```

## Architecture Decision Records (`docs/adr/`)

1. **ADR-0001**: Workspace Architecture and Acyclic Dependency Layering
2. **ADR-0002**: Security, `rustls` Atomic Hot-Reload, ACME, and Admin Plane Isolation
3. **ADR-0003**: Transport Fairness, Stateless UDP Anti-Amplification Cookies, and Bounded Shield
4. **ADR-0004**: Lock-Free-Across-Await Storage, Idempotent Economy Conservation, and WAL Recovery
5. **ADR-0005**: Polyglot Optimization Rules and Capability-Sandboxed Scripting

## HyperCore boundaries

The gameplay protocol is separate from the existing transport frame codec. Browser clients use the HTTP/WebSocket adapter and the shared gameplay framing. Native/browser codec compatibility is tested; full shared-world interoperability remains a qualification task. See [Web development](web.md).
