//! D2 property-based tests for inventory quantities, conservation, and
//! atomic all-or-nothing mutation semantics.

use comfort_engine::{Inventory, ItemDef, ItemRegistry};
use comfort_core::{ItemId, SlugId};

use proptest::prelude::*;

fn item_ids() -> impl Strategy<Value = ItemId> {
    (1u64..=1000).prop_map(|n| ItemId::from_raw_unchecked(n))
}

fn registries() -> impl Strategy<Value = (ItemRegistry, ItemId, u16)> {
    (1u16..=64).prop_map(|max_stack| {
        let mut registry = ItemRegistry::new();
        for i in 1u64..=3 {
            let id = ItemId::from_raw_unchecked(i);
            registry
                .register(ItemDef {
                    id,
                    slug: SlugId::parse(&format!("item-{i}")).expect("valid slug"),
                    display_name: format!("Item {i}"),
                    max_stack,
                    tradeable: true,
                    placeable_solid: false,
                })
                .expect("register");
        }
        (registry, ItemId::from_raw_unchecked(1), max_stack)
    })
}

fn quantities() -> impl Strategy<Value = u16> {
    prop_oneof![1 => Just(0u16), 4 => 1u16..=64u16, 1 => Just(u16::MAX)]
}

fn slot_counts() -> impl Strategy<Value = usize> {
    prop_oneof![1 => Just(1usize), 4 => 1usize..=16usize, 1 => Just(256usize)]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// try_add must be atomic: on failure the inventory is unchanged.
    #[test]
    fn add_atomicity(
        (registry, item, max_stack) in registries(),
        slots in slot_counts(),
        seed in 1u16..=32,
        extra in quantities(),
    ) {
        let mut inv = Inventory::new(slots).expect("slots");
        // Fill to a known state.
        let _ = inv.try_add(&registry, item, seed);
        let before = inv.count_of(item);
        // Add up to capacity, then attempt one more unit than fits.
        let capacity = slots as u32 * max_stack as u32;
        let _ = inv.try_add(&registry, item, u16::try_from(capacity).unwrap_or(u16::MAX));
        let full = inv.count_of(item);
        if full as usize >= capacity as usize {
            let result = inv.try_add(&registry, item, extra);
            if result.is_err() {
                prop_assert_eq!(inv.count_of(item), full, "failed add must not mutate");
            }
        }
        prop_assert!(inv.count_of(item) <= capacity as u32);
        prop_assert!(before <= full);
    }

    /// Total count across slots must equal the sum of requested additions
    /// minus successful removals (conservation).
    #[test]
    fn count_conservation(
        (registry, item, _max_stack) in registries(),
        slots in slot_counts(),
        adds in prop::collection::vec(1u16..=16, 0..8),
        removes in prop::collection::vec(1u16..=16, 0..8),
    ) {
        let mut inv = Inventory::new(slots).expect("slots");
        let mut expected: u64 = 0;
        for &q in &adds {
            if inv.try_add(&registry, item, q).is_ok() {
                expected += q as u64;
            }
        }
        for &q in &removes {
            if inv.try_remove(item, q).is_ok() {
                expected -= q as u64;
            }
        }
        prop_assert_eq!(inv.count_of(item) as u64, expected);
    }

    /// Zero-quantity adds and removes must always be rejected.
    #[test]
    fn zero_quantity_rejected(
        (registry, item, _max_stack) in registries(),
        slots in slot_counts(),
    ) {
        let mut inv = Inventory::new(slots).expect("slots");
        prop_assert!(inv.try_add(&registry, item, 0).is_err());
        prop_assert!(inv.try_remove(item, 0).is_err());
    }

    /// Slot count bounds are exactly 1..=256.
    #[test]
    fn slot_count_bounds(slots in 0usize..=300) {
        let ok = Inventory::new(slots).is_ok();
        prop_assert_eq!(ok, (1..=256).contains(&slots));
    }

    /// A failed transfer must conserve the total across both inventories.
    #[test]
    fn transfer_conserves_total(
        (registry, item, max_stack) in registries(),
        seed in 1u16..=16,
        transfer in quantities(),
    ) {
        let mut a = Inventory::new(8).expect("a");
        let mut b = Inventory::new(4).expect("b");
        let _ = a.try_add(&registry, item, seed);
        let total_before = a.count_of(item) as u64 + b.count_of(item) as u64;
        let _ = a.try_transfer_to(&mut b, &registry, item, transfer);
        let total_after = a.count_of(item) as u64 + b.count_of(item) as u64;
        prop_assert_eq!(total_before, total_after, "transfer must conserve items");
        // Capacity invariant: b never exceeds its slots * max_stack.
        prop_assert!((b.count_of(item) as usize) <= 4 * max_stack as usize);
    }
}

#[test]
fn remove_never_goes_negative() {
    let mut registry = ItemRegistry::new();
    let id = ItemId::from_raw_unchecked(1);
    registry
        .register(ItemDef {
            id,
            slug: SlugId::parse("x").expect("slug"),
            display_name: "X".into(),
            max_stack: 16,
            tradeable: true,
            placeable_solid: false,
        })
        .expect("register");
    let mut inv = Inventory::new(4).expect("slots");
    assert!(inv.try_add(&registry, id, 5).is_ok());
    assert!(inv.try_remove(id, 6).is_err());
    assert_eq!(inv.count_of(id), 5);
    assert!(inv.try_remove(id, 5).is_ok());
    assert_eq!(inv.count_of(id), 0);
}

#[test]
fn stacks_never_exceed_max_stack() {
    let mut registry = ItemRegistry::new();
    let id = ItemId::from_raw_unchecked(1);
    registry
        .register(ItemDef {
            id,
            slug: SlugId::parse("x").expect("slug"),
            display_name: "X".into(),
            max_stack: 8,
            tradeable: true,
            placeable_solid: false,
        })
        .expect("register");
    let mut inv = Inventory::new(4).expect("slots");
    inv.try_add(&registry, id, 32).expect("fill exactly 4 stacks of 8");
    for slot in inv.slots().iter().flatten() {
        assert!(slot.count <= 8);
        assert_eq!(slot.item_id, id);
    }
    assert_eq!(inv.count_of(id), 32);
}
