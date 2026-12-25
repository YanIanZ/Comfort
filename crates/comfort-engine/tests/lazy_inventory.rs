//! A5 regression: player inventories stay unallocated until the first item deposit.

use comfort_core::ItemId;
use comfort_engine::{Inventory, ItemRegistry};


fn registry_with(apple: ItemId) -> ItemRegistry {
    let mut reg = ItemRegistry::new();
    reg.register(comfort_engine::ItemDef {
        id: apple,
        slug: comfort_core::SlugId::parse("apple").expect("slug"),
        display_name: "Apple".into(),
        max_stack: 10,
        tradeable: true,
        placeable_solid: false,
    })
    .expect("reg");
    reg
}

#[test]
fn inventory_stays_unallocated_until_first_deposit() {
    let apple = ItemId::from_raw_unchecked(1);
    let reg = registry_with(apple);
    let mut inv = Inventory::new(36).expect("inv");

    // Empty inventory: no backing allocation yet.
    assert_eq!(inv.slot_count(), 36);
    assert!(inv.slots().is_empty());
    assert_eq!(inv.count_of(apple), 0);

    // First deposit allocates the full slot array.
    inv.try_add(&reg, apple, 5).expect("add");
    assert_eq!(inv.slots().len(), 36);
    assert_eq!(inv.count_of(apple), 5);
}

#[test]
fn remove_on_unallocated_inventory_fails_cleanly() {
    let apple = ItemId::from_raw_unchecked(1);
    let reg = registry_with(apple);
    let mut inv = Inventory::new(8).expect("inv");

    // Remove from an unallocated inventory: count is 0, no allocation, clean error.
    assert!(inv.try_remove(apple, 1).is_err());
    assert!(inv.slots().is_empty());
    drop(reg);
}
