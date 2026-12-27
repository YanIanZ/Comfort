//! Item catalog registry and conservation-safe player inventory transactions.

use std::collections::HashMap;

use comfort_core::{ComfortError, ComfortResult, ItemId, SlugId};
use serde::{Deserialize, Serialize};

/// Immutable definition of a game item registered in [`ItemRegistry`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemDef {
    /// Unique numeric item ID.
    pub id: ItemId,
    /// Stable slug (`"dirt_block"`, `"iron_pickaxe"`).
    pub slug: SlugId,
    /// Human-readable display name.
    pub display_name: String,
    /// Maximum units per inventory slot (`1..=9999`).
    pub max_stack: u16,
    /// Whether players may transfer/trade this item.
    pub tradeable: bool,
    /// Whether placing this item creates a solid world tile.
    pub placeable_solid: bool,
}

/// Validated catalog of all registered [`ItemDef`] definitions.
#[derive(Clone, Debug, Default)]
pub struct ItemRegistry {
    by_id: HashMap<ItemId, ItemDef>,
    by_slug: HashMap<String, ItemId>,
}

impl ItemRegistry {
    /// Creates an empty item catalog.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an item definition, rejecting zero max_stack or duplicate IDs/slugs.
    pub fn register(&mut self, def: ItemDef) -> ComfortResult<()> {
        if def.max_stack == 0 || def.max_stack > 9999 {
            return Err(ComfortError::validation("item max_stack must be 1..=9999"));
        }
        if self.by_id.contains_key(&def.id) {
            return Err(ComfortError::conflict(format!(
                "duplicate ItemId {}",
                def.id
            )));
        }
        if self.by_slug.contains_key(def.slug.as_str()) {
            return Err(ComfortError::conflict(format!(
                "duplicate item slug '{}'",
                def.slug
            )));
        }
        self.by_slug.insert(def.slug.as_str().to_owned(), def.id);
        self.by_id.insert(def.id, def);
        Ok(())
    }

    /// Looks up an item definition by [`ItemId`].
    pub fn get(&self, id: ItemId) -> Option<&ItemDef> {
        self.by_id.get(&id)
    }

    /// Looks up an item definition by slug.
    pub fn get_by_slug(&self, slug: &str) -> Option<&ItemDef> {
        let id = self.by_slug.get(slug)?;
        self.by_id.get(id)
    }

    /// Total registered item definitions.
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    /// True if catalog is empty.
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }
}

/// Non-empty stack of items inside a single inventory slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemStack {
    /// Item type ID.
    pub item_id: ItemId,
    /// Quantity (`1..=max_stack`).
    pub count: u16,
}

/// Bounded slot-based player inventory guaranteeing atomic all-or-nothing additions, removals, and trades.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    /// Lazy-allocated slots (A5): empty until the first item deposit.
    slots: Vec<Option<ItemStack>>,
    /// Fixed slot capacity (1..=256).
    slot_count: u16,
}

impl Inventory {
    /// Allocates an empty inventory with `slot_count` (`1..=256`) slots.
    pub fn new(slot_count: usize) -> ComfortResult<Self> {
        if slot_count == 0 || slot_count > 256 {
            return Err(ComfortError::validation(
                "inventory slot_count must be 1..=256",
            ));
        }
        Ok(Self {
            slots: Vec::new(),
            slot_count: slot_count as u16,
        })
    }

    /// Total count of `item_id` across all slots.
    pub fn count_of(&self, item_id: ItemId) -> u32 {
        self.slots
            .iter()
            .flatten()
            .filter(|s| s.item_id == item_id)
            .map(|s| u32::from(s.count))
            .sum()
    }

    /// Immutable view of all slots.
    pub fn slots(&self) -> &[Option<ItemStack>] {
        &self.slots
    }

    /// Fixed slot capacity.
    pub fn slot_count(&self) -> usize {
        usize::from(self.slot_count)
    }

    /// Ensures the backing storage is allocated with `slot_count` empty slots.
    fn ensure_allocated(&mut self) {
        if self.slots.is_empty() {
            self.slots = vec![None; usize::from(self.slot_count)];
        }
    }

    /// Atomically adds `quantity` of `item_id` if full capacity exists; mutates nothing on overflow.
    pub fn try_add(
        &mut self,
        registry: &ItemRegistry,
        item_id: ItemId,
        quantity: u16,
    ) -> ComfortResult<()> {
        if quantity == 0 {
            return Err(ComfortError::validation("item quantity must be > 0"));
        }
        let def = registry
            .get(item_id)
            .ok_or_else(|| ComfortError::not_found(format!("unregistered item {item_id}")))?;

        if self.slots.is_empty()
            && usize::from(quantity) > self.slot_count() * usize::from(def.max_stack)
        {
            return Err(ComfortError::limit_exceeded("inventory full"));
        }
        self.ensure_allocated();
        // Pass 1: Verify exact available space without mutating slots!
        let mut remaining = u32::from(quantity);
        for slot in &self.slots {
            match slot {
                Some(stack) if stack.item_id == item_id && stack.count < def.max_stack => {
                    remaining = remaining.saturating_sub(u32::from(def.max_stack - stack.count));
                }
                None => {
                    remaining = remaining.saturating_sub(u32::from(def.max_stack));
                }
                _ => {}
            }
            if remaining == 0 {
                break;
            }
        }
        if remaining > 0 {
            return Err(ComfortError::limit_exceeded("inventory full"));
        }

        // Pass 2: Apply stack merges first, then fill empty slots.
        let mut to_place = quantity;
        for slot in &mut self.slots {
            if to_place == 0 {
                break;
            }
            if let Some(stack) = slot {
                if stack.item_id == item_id && stack.count < def.max_stack {
                    let add = to_place.min(def.max_stack - stack.count);
                    stack.count += add;
                    to_place -= add;
                }
            }
        }
        for slot in &mut self.slots {
            if to_place == 0 {
                break;
            }
            if slot.is_none() {
                let add = to_place.min(def.max_stack);
                *slot = Some(ItemStack {
                    item_id,
                    count: add,
                });
                to_place -= add;
            }
        }
        debug_assert_eq!(to_place, 0);
        Ok(())
    }

    /// Atomically removes `quantity` of `item_id` if present; mutates nothing if insufficient.
    pub fn try_remove(&mut self, item_id: ItemId, quantity: u16) -> ComfortResult<()> {
        if quantity == 0 {
            return Err(ComfortError::validation("remove quantity must be > 0"));
        }
        if self.count_of(item_id) < u32::from(quantity) {
            return Err(ComfortError::conflict("insufficient item quantity"));
        }
        let mut to_take = quantity;
        for slot in self.slots.iter_mut().rev() {
            if to_take == 0 {
                break;
            }
            if let Some(stack) = slot {
                if stack.item_id == item_id {
                    let take = to_take.min(stack.count);
                    stack.count -= take;
                    to_take -= take;
                    if stack.count == 0 {
                        *slot = None;
                    }
                }
            }
        }
        debug_assert_eq!(to_take, 0);
        Ok(())
    }

    /// Atomically transfers `quantity` of a tradeable `item_id` from `self` into `target`,
    /// preserving exact item conservation (`before_total == after_total`) even on failure.
    pub fn try_transfer_to(
        &mut self,
        target: &mut Self,
        registry: &ItemRegistry,
        item_id: ItemId,
        quantity: u16,
    ) -> ComfortResult<()> {
        let def = registry
            .get(item_id)
            .ok_or_else(|| ComfortError::not_found("unregistered item"))?;
        if !def.tradeable {
            return Err(ComfortError::forbidden("item is non-tradeable"));
        }
        if self.count_of(item_id) < u32::from(quantity) {
            return Err(ComfortError::conflict("sender lacks item quantity"));
        }
        // Try adding to target FIRST; if target is full, sender is untouched!
        target.try_add(registry, item_id, quantity)?;
        // Self count was already verified >= quantity, so try_remove is guaranteed to succeed:
        self.try_remove(item_id, quantity)
    }
}
