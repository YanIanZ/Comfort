# Fortress coverage matrix

Source baseline 48ce9ad plus c63b015. Integration update at 17faafc. IMPLEMENTED refers only to
the named control. Test targets are verification methods, not a pass ledger.

| Boundary | Owner | Status | Execution path and control | Verify | Remaining exposure |
|---|---|---|---|---|---|
| Operator config | comfort-core | IMPLEMENTED | Config validation checks resource ceilings and hysteresis | config tests | Embedders must validate before constructing components |
| Socket to engine | comfort-net, comfort-engine | PARTIAL | TCP admission callback, queue byte limits, fair polling and idle reap | transport and runtime tests | External adapters can bypass engine admission |
| Datagram to peer | comfort-net, adapter-enet | PARTIAL | UDP admission and ENet cookies, metered challenges | adapter tests | No confidentiality, upstream link exhaustion |
| Browser to gateway | adapter-http, comfort-security | PARTIAL | Pre-auth, duplicate header checks, trusted ingress, bounded WebSocket codec, TLS reload | HTTP/2 and proxy tests | Private mTLS listener available. Application RBAC still required |
| Credentials to principal | comfort-security auth | IMPLEMENTED | Argon2id, bounded vault, rotation, account logout and permission checks | vault tests | Process-local state, no cross-node invalidation |
| Principal to operations | adapter-http, engine gameplay | PARTIAL | Admin permissions and command context | integration tests | Applications construct gameplay contexts |
| Bytes to intent | comfort-protocol | PARTIAL | Header length, message flags and IDs checked in decoder | codec tests | Game payload schema and transport state remain caller-owned |
| Player to world | engine integrity, world | PARTIAL | Action history, ownership, movement credit, spatial interest queries | engine tests | Queries alone do not authorize replication, 3D physics external |
| Tick to workers | engine runtime | IMPLEMENTED | Bounded fair inbound batch, ordered world processing | serial/parallel tests | Tail latency under saturation unverified |
| Game to disk | comfort-storage | PARTIAL | WAL lock, CAS, receipt replay, compaction | loaded_restore, failure_injection | Finite key capacity, power loss and key custody |
| Game to SQL | adapter-sqlite, adapter-postgres | PARTIAL | Parameterized transactions, bounded worker or semaphore, ordered locks | SQLite tests and live Postgres CI | Local PostgreSQL 16.13 transaction test passed, production failover UNVERIFIED |
| Shared cache or lease | storage | MISSING | No distributed lease authority verified | Multi-node fencing required | Double ownership across processes |
| Guest to host | adapter-lua | PARTIAL | Interpreter quotas, optional Luau memory ceiling and interrupt hook | all-feature Lua tests | Native code needs process isolation |
| Metrics to operator | security metrics, HTTP admin | PARTIAL | Sentinel counters and protected management routes | RBAC and rendering tests | Retention and export permissions external |
| Demo to deployment | examples, comfort/tests | UNVERIFIED | Test fixtures exercise selected paths | workspace tests | Fortress in-process example passed. Other demo credentials and binds require deployment review |
| Release to operators | CI and qualification | BLOCKED | Audit, SBOM and build workflows exist | repeat on final revision | Independent review and paired 5K evidence pending |
| Ticket to session | security auth, engine example | IMPLEMENTED | One digest per parent and audience, atomic consumption, live grant check | scoped_atomic_and_revocable, fortress example | No remote redemption service |
| Host pressure to admission | engine runtime, Shield | PARTIAL | Engine samples queue and latency, monitor can set memory and health | recovery_requires_continuous_relief | Host must refresh memory input |
| Snapshot to world | engine world | IMPLEMENTED | Structural checks before restoring the spatial index | snapshots_validate_geometry_before_world_access | External provenance required |
| Detector to operator | engine integrity | IMPLEMENTED | Bounded versioned reviews separated from sanctions | guardian_signals_are_bounded_and_never_authorize_or_punish | Representative calibration pending |
| Plugin to interpreter | adapter-lua registry | PARTIAL | Manifest grants, revocation and failure quarantine on execute_script | manifest_controls_runtime_and_quarantine | Native hook and Luau lifecycle separate |
| Incident to reviewer | security metrics, HTTP | PARTIAL | Identity-free groups and fresh RBAC for history | bounded_evidence_requires_live_metrics_permission | Durable notifications outside process |
