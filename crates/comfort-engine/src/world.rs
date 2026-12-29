//! Chunked 2D/grid world model, spatial hash interest manager, axis-swept AABB tile collision,
//! deterministic snapshot serialization, and Structure-of-Arrays (SoA) batch AOI kernel.

use std::collections::HashMap;

use comfort_core::{
    ComfortError, ComfortResult, ItemId, PlayerId, VersionToken, WorldConfig, WorldId,
};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

/// Bitflags describing physical and interactive properties of a [`TileCell`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(transparent)]
pub struct TileFlags(pub u16);

impl TileFlags {
    /// Empty / air passable flag set.
    pub const NONE: Self = Self(0);
    /// Blocks player movement AABB.
    pub const SOLID: Self = Self(1 << 0);
    /// One-way top platform.
    pub const PLATFORM: Self = Self(1 << 1);
    /// Triggers interaction event on punch/activate.
    pub const INTERACTABLE: Self = Self(1 << 2);
    /// Protected by world/area lock.
    pub const PROTECTED: Self = Self(1 << 3);

    /// Checks whether all bits in `other` are set.
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }
}

/// Compact 8-byte authoritative world tile cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileCell {
    /// Foreground block item ID (`0` = empty air).
    pub fg_raw: u32,
    /// Background wall item ID (`0` = none).
    pub bg_raw: u16,
    /// Collision and protection flags.
    pub flags: TileFlags,
}

impl TileCell {
    /// Empty air tile.
    pub const AIR: Self = Self {
        fg_raw: 0,
        bg_raw: 0,
        flags: TileFlags::NONE,
    };

    /// Constructs a solid foreground tile for `item`.
    pub const fn solid(item: ItemId) -> Self {
        Self {
            fg_raw: item.get() as u32,
            bg_raw: 0,
            flags: TileFlags::SOLID,
        }
    }

    /// Returns `true` if the tile blocks solid AABB collision.
    pub const fn is_solid(self) -> bool {
        self.flags.contains(TileFlags::SOLID)
    }
}

/// Square chunk of tiles (`chunk_size * chunk_size`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chunk {
    /// Chunk X coordinate.
    pub cx: u16,
    /// Chunk Y coordinate.
    pub cy: u16,
    /// Edge dimension in tiles.
    pub size: u16,
    /// Monotonic dirty counter incremented on tile mutation for delta replication.
    pub revision: u64,
    tiles: Vec<TileCell>,
}

impl Chunk {
    /// Allocates a new air-filled chunk.
    pub fn new(cx: u16, cy: u16, size: u16) -> Self {
        let len = usize::from(size) * usize::from(size);
        Self {
            cx,
            cy,
            size,
            revision: 1,
            tiles: vec![TileCell::AIR; len],
        }
    }

    /// Reads local tile `(lx, ly)` within `0..size`.
    pub fn get(&self, lx: u16, ly: u16) -> Option<TileCell> {
        if lx >= self.size || ly >= self.size {
            return None;
        }
        let idx = usize::from(ly) * usize::from(self.size) + usize::from(lx);
        self.tiles.get(idx).copied()
    }

    /// Mutates local tile `(lx, ly)` and bumps `revision`.
    pub fn set(&mut self, lx: u16, ly: u16, cell: TileCell) -> ComfortResult<()> {
        if lx >= self.size || ly >= self.size {
            return Err(ComfortError::validation("local chunk tile out of bounds"));
        }
        let idx = usize::from(ly) * usize::from(self.size) + usize::from(lx);
        let tile = self
            .tiles
            .get_mut(idx)
            .ok_or_else(|| ComfortError::storage("missing tile"))?;
        let revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| ComfortError::storage("chunk revision exhausted"))?;
        *tile = cell;
        self.revision = revision;
        Ok(())
    }
}

/// Axis-aligned 2D bounding box in world tile coordinates (`1.0` = one tile width).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Aabb2D {
    /// Left X coordinate.
    pub x: f32,
    /// Top Y coordinate.
    pub y: f32,
    /// Box width (`> 0`).
    pub width: f32,
    /// Box height (`> 0`).
    pub height: f32,
}

impl Aabb2D {
    /// Creates a validated player/entity bounding box.
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> ComfortResult<Self> {
        if !x.is_finite()
            || !y.is_finite()
            || !width.is_finite()
            || !height.is_finite()
            || width <= 0.0
            || height <= 0.0
        {
            return Err(ComfortError::validation("invalid non-finite or zero AABB"));
        }
        Ok(Self {
            x,
            y,
            width,
            height,
        })
    }
}

/// Chunk-bucketed spatial interest manager storing `SmallVec<[PlayerId; 8]>` per active chunk cell.
#[derive(Clone, Debug, Default)]
pub struct SpatialInterestGrid {
    chunk_size: u16,
    radius_chunks: i32,
    cells: HashMap<(i32, i32), SmallVec<[PlayerId; 8]>>,
    player_cell: HashMap<PlayerId, (i32, i32)>,
}

impl SpatialInterestGrid {
    /// Creates a spatial interest index for `chunk_size` and `interest_radius_chunks`.
    pub fn new(chunk_size: u16, interest_radius_chunks: u16) -> Self {
        Self {
            chunk_size: chunk_size.max(1),
            radius_chunks: i32::from(interest_radius_chunks),
            cells: HashMap::new(),
            player_cell: HashMap::new(),
        }
    }

    fn tile_to_cell(&self, tile_x: f32, tile_y: f32) -> (i32, i32) {
        let cs = f32::from(self.chunk_size);
        ((tile_x / cs).floor() as i32, (tile_y / cs).floor() as i32)
    }

    /// Updates a player's position in O(1) within a cell, or linear time in the affected buckets.
    pub fn upsert_player(&mut self, player_id: PlayerId, tile_x: f32, tile_y: f32) {
        let new_cell = self.tile_to_cell(tile_x, tile_y);
        if let Some(&old_cell) = self.player_cell.get(&player_id) {
            if old_cell == new_cell {
                return;
            }
            self.remove_from_cell(old_cell, player_id);
        }
        self.player_cell.insert(player_id, new_cell);
        // A player belongs to one cell. Maintain sorted runs for observer queries.
        let bucket = self.cells.entry(new_cell).or_default();
        let pos = bucket.partition_point(|&id| id < player_id);
        bucket.insert(pos, player_id);
    }

    /// Removes a player from the spatial grid.
    pub fn remove_player(&mut self, player_id: PlayerId) {
        if let Some(old_cell) = self.player_cell.remove(&player_id) {
            self.remove_from_cell(old_cell, player_id);
        }
    }

    fn remove_from_cell(&mut self, cell: (i32, i32), player_id: PlayerId) {
        if let Some(bucket) = self.cells.get_mut(&cell) {
            if let Ok(pos) = bucket.binary_search(&player_id) {
                bucket.remove(pos);
            }
            if bucket.is_empty() {
                self.cells.remove(&cell);
            }
        }
    }

    /// Queries all players within `interest_radius_chunks` of `(tile_x, tile_y)` into `out`
    /// without allocating a new vector when `out` has capacity.
    ///
    /// Output is in ascending [`PlayerId`] order. Merge small neighborhoods
    /// directly and fall back to one sort to bound work on fragmented grids.
    pub fn query_observers_into(&self, tile_x: f32, tile_y: f32, out: &mut Vec<PlayerId>) {
        const MAX_MERGED_BUCKETS: usize = 9;
        out.clear();
        let (cx, cy) = self.tile_to_cell(tile_x, tile_y);
        let r = self.radius_chunks;
        if r > 64 {
            for (&(x, y), bucket) in &self.cells {
                if x.abs_diff(cx) <= r as u32 && y.abs_diff(cy) <= r as u32 {
                    out.extend_from_slice(bucket);
                }
            }
            out.sort_unstable();
            return;
        }
        let mut runs = 0;
        for dy in -r..=r {
            for dx in -r..=r {
                let Some(cell) = cx.checked_add(dx).zip(cy.checked_add(dy)) else {
                    continue;
                };
                let Some(bucket) = self.cells.get(&cell) else {
                    continue;
                };
                runs += 1;
                let mut left = out.len();
                out.extend_from_slice(bucket);
                if runs > MAX_MERGED_BUCKETS || left == 0 || out[left - 1] <= bucket[0] {
                    continue;
                }
                // Read the right run from its original bucket. Writing a larger
                // left ID can overwrite the copy of an unread right ID in out.
                let mut right = bucket.len();
                while right > 0 {
                    let dest = left + right - 1;
                    if left > 0 && out[left - 1] > bucket[right - 1] {
                        left -= 1;
                        out[dest] = out[left];
                    } else {
                        right -= 1;
                        out[dest] = bucket[right];
                    }
                }
            }
        }
        if runs > MAX_MERGED_BUCKETS {
            out.sort_unstable();
        }
    }

    /// Queries all players within `interest_radius_chunks` of `(tile_x, tile_y)` in deterministic ascending ID order.
    pub fn query_observers(&self, tile_x: f32, tile_y: f32) -> Vec<PlayerId> {
        let mut out = Vec::with_capacity(16);
        self.query_observers_into(tile_x, tile_y, &mut out);
        out
    }
}

/// Authoritative chunked world instance with collision solver, spatial interest, and snapshot persistence.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(try_from = "WorldSnapshot")]
pub struct WorldInstance {
    /// Normalized world ID.
    pub id: WorldId,
    /// Chunk dimension in tiles.
    pub chunk_size: u16,
    /// Width in chunks.
    pub width_chunks: u16,
    /// Height in chunks.
    pub height_chunks: u16,
    /// Optimistic persistence version token.
    pub version: VersionToken,
    chunks: Vec<Chunk>,
    #[serde(skip)]
    interest: SpatialInterestGrid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorldSnapshot {
    id: WorldId,
    chunk_size: u16,
    width_chunks: u16,
    height_chunks: u16,
    version: VersionToken,
    chunks: Vec<Chunk>,
}

impl TryFrom<WorldSnapshot> for WorldInstance {
    type Error = ComfortError;
    fn try_from(data: WorldSnapshot) -> ComfortResult<Self> {
        let world = Self {
            id: data.id,
            chunk_size: data.chunk_size,
            width_chunks: data.width_chunks,
            height_chunks: data.height_chunks,
            version: data.version,
            chunks: data.chunks,
            interest: SpatialInterestGrid::new(data.chunk_size, 0),
        };
        world.validate_snapshot()?;
        Ok(world)
    }
}

impl WorldInstance {
    /// Builds a new world from [`WorldConfig`] with a solid bedrock floor row at the bottom.
    pub fn new(id: WorldId, cfg: &WorldConfig) -> Self {
        let cs = cfg.chunk_size.max(1);
        let wc = cfg.default_width_chunks.max(1);
        let hc = cfg.default_height_chunks.max(1);
        let mut chunks = Vec::with_capacity(usize::from(wc) * usize::from(hc));
        for cy in 0..hc {
            for cx in 0..wc {
                chunks.push(Chunk::new(cx, cy, cs));
            }
        }
        let mut world = Self {
            id,
            chunk_size: cs,
            width_chunks: wc,
            height_chunks: hc,
            version: VersionToken(1),
            chunks,
            interest: SpatialInterestGrid::new(cs, cfg.interest_radius_chunks),
        };
        // Populate bottom floor row with solid bedrock (ItemId 1):
        let bedrock = TileCell::solid(ItemId::from_raw_unchecked(1));
        let floor_y = world.height_tiles().saturating_sub(1);
        for x in 0..world.width_tiles() {
            let _ = world.set_tile(x, floor_y, bedrock);
        }
        world
    }

    /// Rebuilds transient spatial interest parameters after deserializing a snapshot.
    pub fn rebuild_interest_config(&mut self, interest_radius_chunks: u16) {
        self.interest = SpatialInterestGrid::new(self.chunk_size, interest_radius_chunks);
    }

    /// Total world width in tiles.
    pub const fn width_tiles(&self) -> u32 {
        (self.width_chunks as u32) * (self.chunk_size as u32)
    }

    /// Total world height in tiles.
    pub const fn height_tiles(&self) -> u32 {
        (self.height_chunks as u32) * (self.chunk_size as u32)
    }

    /// Reads tile `(tx, ty)`. Out-of-bounds coordinates return `None`.
    pub fn get_tile(&self, tx: u32, ty: u32) -> Option<TileCell> {
        if tx >= self.width_tiles() || ty >= self.height_tiles() {
            return None;
        }
        let cs = u32::from(self.chunk_size);
        let cx = (tx / cs) as usize;
        let cy = (ty / cs) as usize;
        let lx = (tx % cs) as u16;
        let ly = (ty % cs) as u16;
        let idx = cy * usize::from(self.width_chunks) + cx;
        self.chunks.get(idx)?.get(lx, ly)
    }

    /// Writes tile `(tx, ty)`.
    pub fn set_tile(&mut self, tx: u32, ty: u32, cell: TileCell) -> ComfortResult<()> {
        if tx >= self.width_tiles() || ty >= self.height_tiles() {
            return Err(ComfortError::validation(
                "tile coordinates outside world bounds",
            ));
        }
        let cs = u32::from(self.chunk_size);
        let cx = (tx / cs) as usize;
        let cy = (ty / cs) as usize;
        let lx = (tx % cs) as u16;
        let ly = (ty % cs) as u16;
        let idx = cy * usize::from(self.width_chunks) + cx;
        self.chunks
            .get_mut(idx)
            .ok_or_else(|| ComfortError::storage("missing chunk"))?
            .set(lx, ly, cell)
    }

    /// Mutable borrow of the world's [`SpatialInterestGrid`].
    pub fn interest_mut(&mut self) -> &mut SpatialInterestGrid {
        &mut self.interest
    }

    /// Immutable borrow of the world's [`SpatialInterestGrid`].
    pub fn interest(&self) -> &SpatialInterestGrid {
        &self.interest
    }

    /// Checks whether `box_aabb` overlaps any solid tile or world boundary.
    pub fn intersects_solid(&self, box_aabb: Aabb2D) -> bool {
        if box_aabb.x < 0.0
            || box_aabb.y < 0.0
            || (box_aabb.x + box_aabb.width) > self.width_tiles() as f32
            || (box_aabb.y + box_aabb.height) > self.height_tiles() as f32
        {
            return true;
        }
        let min_tx = box_aabb.x.floor() as u32;
        let max_tx = ((box_aabb.x + box_aabb.width - 0.0001).max(0.0)).floor() as u32;
        let min_ty = box_aabb.y.floor() as u32;
        let max_ty = ((box_aabb.y + box_aabb.height - 0.0001).max(0.0)).floor() as u32;

        for ty in min_ty..=max_ty {
            for tx in min_tx..=max_tx {
                if self
                    .get_tile(tx, ty)
                    .map(TileCell::is_solid)
                    .unwrap_or(true)
                {
                    return true;
                }
            }
        }
        false
    }

    /// Sweeps `body` by `(dx, dy)` in bounded sub-steps (`<= 0.25` tiles/step) along X then Y,
    /// clamping velocity limits and resolving solid tile collisions deterministically.
    pub fn move_and_collide(
        &self,
        mut body: Aabb2D,
        dx: f32,
        dy: f32,
    ) -> ComfortResult<(Aabb2D, bool)> {
        if !dx.is_finite() || !dy.is_finite() || dx.abs() > 16.0 || dy.abs() > 16.0 {
            return Err(ComfortError::validation(
                "movement delta exceeds per-tick speed sanity bound (16 tiles)",
            ));
        }
        let mut collided = false;
        // Small authoritative moves already fit a single sweep. They still
        // check both axes against the same terrain in the same order.
        let extent = dx.abs().max(dy.abs());
        let (steps, step_x, step_y) = if extent <= 0.25 {
            (1, dx, dy)
        } else {
            let steps = (extent * 4.).ceil() as usize;
            (steps, dx / steps as f32, dy / steps as f32)
        };

        for _ in 0..steps {
            if step_x != 0.0 {
                let candidate_x = Aabb2D {
                    x: body.x + step_x,
                    ..body
                };
                if self.intersects_solid(candidate_x) {
                    collided = true;
                } else {
                    body = candidate_x;
                }
            }
            if step_y != 0.0 {
                let candidate_y = Aabb2D {
                    y: body.y + step_y,
                    ..body
                };
                if self.intersects_solid(candidate_y) {
                    collided = true;
                } else {
                    body = candidate_y;
                }
            }
        }
        Ok((body, collided))
    }

    fn validate_snapshot(&self) -> ComfortResult<()> {
        WorldConfig {
            chunk_size: self.chunk_size,
            default_width_chunks: self.width_chunks,
            default_height_chunks: self.height_chunks,
            ..WorldConfig::default()
        }
        .validate_geometry()?;
        let width = usize::from(self.width_chunks);
        if self.chunks.len() != width * usize::from(self.height_chunks)
            || self.chunks.iter().enumerate().any(|(i, c)| {
                usize::from(c.cx) != i % width
                    || usize::from(c.cy) != i / width
                    || c.size != self.chunk_size
                    || c.tiles.len() != usize::from(self.chunk_size).pow(2)
                    || c.revision == 0
            })
        {
            return Err(ComfortError::storage(
                "invalid snapshot geometry or revision",
            ));
        }
        Ok(())
    }

    /// Serializes the entire world deterministically to JSON snapshot bytes.
    pub fn to_snapshot_bytes(&self) -> ComfortResult<Vec<u8>> {
        self.validate_snapshot()?;
        serde_json::to_vec(self)
            .map_err(|e| ComfortError::storage(format!("world snapshot encode failed: {e}")))
    }

    /// Restores a world instance from snapshot bytes.
    pub fn from_snapshot_bytes(bytes: &[u8], interest_radius_chunks: u16) -> ComfortResult<Self> {
        if bytes.len() > 64 * 1024 * 1024 || interest_radius_chunks > 64 {
            return Err(ComfortError::limit_exceeded(
                "snapshot byte or radius limit exceeded",
            ));
        }
        let mut world: Self = serde_json::from_slice(bytes).map_err(|e| {
            ComfortError::storage(format!(
                "world snapshot decode failed at {}:{}",
                e.line(),
                e.column()
            ))
        })?;
        world.rebuild_interest_config(interest_radius_chunks);
        Ok(world)
    }
}

/// Structure-of-Arrays (SoA) batch radial distance filter (P2/P4 vectorizable hotspot kernel with
/// guaranteed bit-exact scalar reference implementation).
pub fn filter_entities_within_radius_soa(
    xs: &[f32],
    ys: &[f32],
    origin_x: f32,
    origin_y: f32,
    radius: f32,
) -> Vec<usize> {
    let mut matches = Vec::new();
    filter_entities_within_radius_soa_into(xs, ys, origin_x, origin_y, radius, &mut matches);
    matches
}

/// Structure-of-Arrays (SoA) batch radial distance filter writing matched indices into `matches`
/// with zero steady-state allocations.
pub fn filter_entities_within_radius_soa_into(
    xs: &[f32],
    ys: &[f32],
    origin_x: f32,
    origin_y: f32,
    radius: f32,
    matches: &mut Vec<usize>,
) {
    matches.clear();
    let n = xs.len().min(ys.len());
    let r2 = radius * radius;
    let xs = &xs[..n];
    let ys = &ys[..n];

    let chunks4 = n / 4;
    for c in 0..chunks4 {
        let base = c * 4;
        let dx0 = xs[base] - origin_x;
        let dy0 = ys[base] - origin_y;
        let dx1 = xs[base + 1] - origin_x;
        let dy1 = ys[base + 1] - origin_y;
        let dx2 = xs[base + 2] - origin_x;
        let dy2 = ys[base + 2] - origin_y;
        let dx3 = xs[base + 3] - origin_x;
        let dy3 = ys[base + 3] - origin_y;

        let d0 = dx0 * dx0 + dy0 * dy0;
        let d1 = dx1 * dx1 + dy1 * dy1;
        let d2 = dx2 * dx2 + dy2 * dy2;
        let d3 = dx3 * dx3 + dy3 * dy3;

        if d0 <= r2 {
            matches.push(base);
        }
        if d1 <= r2 {
            matches.push(base + 1);
        }
        if d2 <= r2 {
            matches.push(base + 2);
        }
        if d3 <= r2 {
            matches.push(base + 3);
        }
    }
    for i in (chunks4 * 4)..n {
        let dx = xs[i] - origin_x;
        let dy = ys[i] - origin_y;
        if dx * dx + dy * dy <= r2 {
            matches.push(i);
        }
    }
}

#[test]
fn snapshots_validate_geometry_before_world_access() {
    let cfg = WorldConfig {
        chunk_size: 2,
        default_width_chunks: 2,
        default_height_chunks: 1,
        ..Default::default()
    };
    let world = WorldInstance::new(WorldId::parse("SAFE").unwrap(), &cfg);
    let clean = serde_json::to_value(&world).unwrap();
    for (path, value) in [
        ("/width_chunks", serde_json::json!(0)),
        ("/chunks/1/cx", serde_json::json!(0)),
        ("/chunks/0/tiles", serde_json::json!([])),
        ("/chunks/0/revision", serde_json::json!(0)),
    ] {
        let mut bad = clean.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(WorldInstance::from_snapshot_bytes(&serde_json::to_vec(&bad).unwrap(), 1).is_err());
        assert!(serde_json::from_value::<WorldInstance>(bad).is_err());
    }
    let mut chunk = Chunk::new(0, 0, 1);
    chunk.revision = u64::MAX;
    assert!(chunk
        .set(0, 0, TileCell::solid(ItemId::new(1).unwrap()))
        .is_err());
    assert_eq!(chunk.get(0, 0), Some(TileCell::AIR));
    let huge = WorldConfig {
        default_width_chunks: u16::MAX,
        default_height_chunks: u16::MAX,
        ..Default::default()
    };
    assert!(huge.validate_geometry().is_err());
}
