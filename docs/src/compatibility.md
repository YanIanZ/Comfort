# Downstream Compatibility Guide (C7)

Comfort Framework is strictly game-agnostic and contains zero proprietary packet opcodes, item catalogs, or downstream business logic. This guide documents how downstream multiplayer servers (including future optional migration of legacy sandbox servers such as Wureta) map onto Comfort's public SDK contracts **without modifying Comfort core**.

## Extension Contract Mapping

| Downstream Subsystem | Comfort Public SDK Contract | Migration Pattern |
|---|---|---|
| HTTPS Login / Meta Bootstrap | `comfort::adapters::http::spawn_gateway` + `TlsCertManager` | Mount custom routes (`/v1/session/login`, `/server_data`) inside a `GatewayHandler` closure; let Comfort enforce TLS 1.3, body caps, CIDR proxy trust, and Shield rate limits. |
| ENet / Reliable UDP Framing | `comfort::adapters::enet::EnetEndpoint` | Map downstream reliable packets to `DeliveryMode::ReliableOrdered` (channel `0`) and high-frequency movement packets to `DeliveryMode::UnreliableSequenced` (channel `1`). Decode game-specific opcodes inside your downstream `Module` or `set_frame_handler`. |
| World Chunks & Tile Physics | `WorldInstance`, `TileCell`, `SpatialInterestGrid`, `Aabb2D` | Map custom foreground/background block IDs to `TileCell { fg_raw, bg_raw, flags }` and store extended tile metadata (signs, chests, locks) in a downstream `TypedRegistry` resource or `KeyValueStore` namespace (`"world_meta"`). |
| Player Balances & Market Trades | `comfort::storage::EconomyLedger` (`SqliteStorage` / `PostgresStorage`) | Route every currency grant, shop buy, and player trade through `EconomyLedger::credit` / `debit` / `transfer` with deterministic `IdempotencyKey` strings (`"trade:<match_id>:<seq>"`) to eliminate balance duplication bugs. |
| Interactive Forms & Menus | `comfort::engine::DialogSpec` | Build dialogs via `DialogSpec::builder(...)`, render `DialogSpec` into the downstream client's wire format at the edge adapter, and call `dialog.validate_submission(action, &inputs)` before executing state changes. |
| Quests, Events & Scripting | `QuestTracker`, `ScheduledActivity`, `ComfortScriptVm` / `LuauSandbox` | Run seasonal events and quest bonus calculations inside `ComfortScriptVm` or `--features luau` with explicit `ScriptCapability` grants and `max_instructions` fuel budgets. |

## Verified Multi-Consumer Proof

Comfort's public SDK surface is verified in automated CI across two independent game genres with zero internal crate coupling:
1. **2D Tile Sandbox Game** (`examples/sandbox-game`): World building, swept collision, spatial interest, quests, sandboxed scripts, dialog stall validation, and SQLite trading.
2. **Round-Based PvP Arena Matchmaker** (`crates/comfort/tests/integration.rs` — `c7_second_consumer_arena_matchmaker_over_enet_and_sqlite`): Custom `ArenaMatchModule` state in `TypedRegistry`, match buy-in escrow & prize settlement via SQLite `EconomyLedger`, and dual-channel reliable/unreliable combat framing over `EnetEndpoint`.
