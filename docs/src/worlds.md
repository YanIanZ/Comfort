# Worlds, Spatial Interest, Inventory & Collision

## Chunked World & Snapshot Persistence (`WorldInstance`)

Worlds are partitioned into fixed `chunk_size x chunk_size` `Chunk` grids of compact 8-byte `TileCell` entries (`fg_raw`, `bg_raw`, `TileFlags::SOLID | PLATFORM | INTERACTABLE | PROTECTED`), each tracking a monotonic chunk `revision` counter for delta replication.

- `world.set_tile(tx, ty, TileCell::solid(item_id))` mutates terrain within bounds.
- `world.to_snapshot_bytes()` and `WorldInstance::from_snapshot_bytes(&bytes, radius)` serialize and restore worlds deterministically.

## Swept AABB Collision (`Aabb2D`)

`world.move_and_collide(body, dx, dy)` enforces a sanity speed bound (`<= 16.0` tiles/tick, rejecting `NaN`/`Inf` coordinates) and sweeps `body` in `<= 0.25`-tile sub-steps along X and Y independently so fast entities cannot tunnel through 1-tile walls.

## Spatial Interest Management (`SpatialInterestGrid` & SoA Kernel)

- `SpatialInterestGrid` indexes players into chunk buckets backed by stack-allocated `SmallVec<[PlayerId; 8]>`, providing O(1) cell updates on movement and localized `query_observers(x, y)` lookups within `interest_radius_chunks`.
- For dense radial Area-of-Interest filtering across thousands of dynamic entities, `comfort::engine::filter_entities_within_radius_soa(&xs, &ys, ox, oy, radius)` processes Structure-of-Arrays coordinates in 4-wide vectorizable lanes in 100% safe Rust.

## Atomic Inventory & Item Catalog (`ItemRegistry`, `Inventory`)

- Register items once in `ItemRegistry` with `max_stack`, `tradeable`, and `placeable_solid`.
- `inventory.try_add(&registry, item_id, qty)` performs a read-only capacity pass before mutating any slot—if an inventory lacks space for all `qty` units, zero slots are modified.
- `sender_inv.try_transfer_to(&mut receiver_inv, &registry, item_id, qty)` enforces `def.tradeable` and preserves exact item conservation on both success and error paths.

## Lazy inventory backing storage (1.2 Alpha.5)

Empty inventories allocate no slot backing storage until the first deposit. Removal from an unallocated inventory fails without allocation. Existing atomic add, remove and transfer contracts remain unchanged.
