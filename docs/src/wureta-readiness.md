# Wureta Downstream Readiness Report

Status: **ready for a Wureta-class downstream migration at the contract level**, with
open release-gate evidence listed at the end. This report is a C7 follow-up to
[Downstream Compatibility Guide](compatibility.md): it checks every subsystem a
legacy 2D tile sandbox server needs against Comfort's public SDK, and shows the
integration shape. Wureta itself is a read-only reference; nothing in Comfort
depends on it, and no Wureta source, packet opcodes, or proprietary assets appear
in this repository.

## What a Wureta-class server needs, and where it lands

| Downstream need | Comfort public contract | Readiness |
|---|---|---|
| HTTPS login / meta bootstrap | `comfort::adapters::http::spawn_gateway` + `TlsCertManager` | Ready: TLS 1.3, body caps, CIDR proxy trust, Shield rate limits enforced by the gateway; downstream routes mount inside a `GatewayHandler` closure. |
| Reliable UDP (ENet-style) framing | `comfort::adapters::enet::EnetEndpoint`, `DeliveryMode` | Ready: reliable packets on channel 0 (`ReliableOrdered`), high-frequency movement on channel 1 (`UnreliableSequenced`); game opcodes decoded downstream in a `Module` or `set_frame_handler`. |
| World chunks and tile physics | `WorldInstance`, `TileCell`, `SpatialInterestGrid`, `Aabb2D` | Ready: block IDs map to `TileCell { fg_raw, bg_raw, flags }`; extended tile metadata lives in a downstream `TypedRegistry` resource or `KeyValueStore` namespace. |
| Player balances and market trades | `EconomyLedger` on `SqliteStorage` / `PostgresStorage` / `WalStorage` | Ready: every grant, purchase, and trade routes through `credit` / `debit` / `transfer` with a deterministic `IdempotencyKey` (`"trade:<match_id>:<seq>"`). Duplicate-application bugs are structurally eliminated, including the cache-eviction case covered by the N-01 regression. |
| Interactive forms and menus | `DialogSpec::builder(...)` + `validate_submission` | Ready: dialogs are declared server-side, rendered at the edge into the downstream wire format, and validated before state changes. |
| Quests, seasonal events, scripting | `QuestTracker`, `ScheduledActivity`, `ComfortScriptVm` / `LuauSandbox` | Ready with grants: events run inside the script VM with explicit `ScriptCapability` grants and `max_instructions` fuel budgets. |
| Anti-cheat input validation | `comfort::engine::integrity` guarded methods (`move_intent`, `Intent` sequences) | Ready: server-authoritative movement, per-entity monotonic sequences, collision corrections returned to the owner only. |

## Integration shape (no Comfort core modification)

A Wureta-class server is a downstream binary that depends on the `comfort` SDK
crate and implements its own modules. The mapping is one-directional: downstream
code holds a `ComfortEngine`, feeds untrusted input through guarded methods, and
persists through `EconomyLedger` and `KeyValueStore`. Comfort never learns
Wureta's opcodes, items, or business rules.

```rust
use comfort::prelude::*;
use comfort::adapters::enet::{DeliveryMode, EnetConfig, EnetEndpoint};
use comfort::storage::EconomyLedger as _;

// One engine instance per process. All untrusted movement enters here.
let mut engine = ComfortEngine::new(ComfortConfig::default())?;
let state = engine.state_mut();
let session = SessionId::new(1)?;
let world = WorldId::parse("WURETA_OVERWORLD")?;
let player = state.spawn_player(session, world, 4.0, 4.0)?;

// Movement: guarded, sequence-numbered, collision-corrected.
let (body, collided) = state.move_intent(session, player, 1, 0.25, 0.0)?;
assert_eq!((body.x, body.y), (4.25, 4.0));
assert!(!collided);
state.despawn_player(player);

// Economy: idempotent by key, so a client retry after a timeout replays the
// receipt instead of double-crediting. WAL storage is crash-recoverable.
let store = WalStorage::open_wal("wureta-economy.wal")?;
let seller = AccountId::new(1001)?;
let buyer = AccountId::new(1002)?;
let trade_key = IdempotencyKey::parse("trade:wureta:000042")?;
let receipt = store
    .transfer(
        StorageActor::System,
        buyer,
        seller,
        250,
        trade_key,
        "market purchase",
    )
    .await?;
assert!(receipt.replayed == false);

// Transport: reliable-ordered on channel 0, unreliable-sequenced on channel 1.
let mut endpoint = EnetEndpoint::with_secret(EnetConfig::default(), [0x77; 32]);
let _ = (endpoint, DeliveryMode::ReliableOrdered, DeliveryMode::UnreliableSequenced);
```

## What is verified vs. what is still open

Verified on this branch (local evidence):

- Full workspace test suite (`--all-features --locked`) is green, including the
  two-consumer proof: the 2D tile sandbox example and the round-based PvP arena
  matchmaker integration test over ENet and SQLite.
- N-01 (idempotency cache eviction double-credit) is fixed and regression-tested;
  evicted keys cannot re-execute.
- Storage, integrity, engine lifecycle, property, and failure-injection suites pass.

Open before Stable (not downstream-blocking for design, but blocking the release):

- NEON confirmation that N-01 is closed (verdict upgrade is NEON's call).
- 20K LoadLab split-process qualification on the isolated Linux ARM64 host
  (macOS results are screening only; public claim stays at 5,000 connections).
- 24h soak, cross-platform CI on this revision, `cargo deny`/`cargo audit` re-run,
  reproducible artifacts + SBOM + checksums, and owner approval for push/merge/tag.

## Migration posture

- Wureta stays untouched and read-only for the duration of the migration.
- The downstream server owns: its packet opcodes, item catalogs, tile metadata
  namespaces, account bootstrap routes, and any external service it chooses.
- Comfort owns: TLS, transport framing, rate limiting, world simulation primitives,
  integrity enforcement, and the double-entry economy ledger.
- If a downstream capability does not map onto a public contract, the answer is a
  downstream module, never a Comfort core change.
