//! N-01 regression: idempotency-cache eviction must not re-execute stale retries.
//!
//! The receipt cache is bounded (`MAX_CACHED_RECEIPTS`). Once a key rotates out
//! of the window, a retry must consult the durable WAL and replay the committed
//! receipt rather than re-execute (double-credit/debit/transfer). See
//! `docs/audits/NEON_STORAGE_INTEGRITY.md` and `NEON_RELEASE_VERDICT.md`.

use comfort_core::{AccountId, IdempotencyKey};
use comfort_storage::{EconomyLedger, StorageActor, WalStorage, MAX_CACHED_RECEIPTS};

fn alice() -> AccountId {
    AccountId::new(1).expect("valid account id")
}

fn bob() -> AccountId {
    AccountId::new(2).expect("valid account id")
}

async fn fill_cache(store: &WalStorage, account: AccountId, count: usize) {
    for i in 0..count {
        let key = IdempotencyKey::parse(format!("filler-{i}")).expect("key");
        store
            .credit(StorageActor::System, account, 1, key, "filler")
            .await
            .expect("filler credit");
    }
}

#[tokio::test]
async fn evicted_credit_replays_from_wal_instead_of_reexecuting() {
    let store = WalStorage::in_memory();
    let key = IdempotencyKey::parse("n01-evicted-credit").expect("key");
    store
        .credit(StorageActor::System, alice(), 100, key.clone(), "initial")
        .await
        .expect("initial credit");
    assert_eq!(store.balance(alice()).await.expect("balance"), 100);

    fill_cache(&store, alice(), MAX_CACHED_RECEIPTS).await;
    let balance_before = store.balance(alice()).await.expect("balance");

    // Retry after the key rotated out of the cache: must replay, not re-credit.
    let receipt = store
        .credit(StorageActor::System, alice(), 100, key.clone(), "initial retry")
        .await
        .expect("retry after eviction");
    let balance_after = store.balance(alice()).await.expect("balance");

    assert!(
        receipt.replayed,
        "stale retry must replay the committed receipt, not re-execute"
    );
    assert_eq!(
        balance_after, balance_before,
        "replay must not move the balance a second time"
    );
}

#[tokio::test]
async fn evicted_debit_replays_from_wal_instead_of_reexecuting() {
    let store = WalStorage::in_memory();
    let key = IdempotencyKey::parse("n01-evicted-debit").expect("key");
    store
        .credit(StorageActor::System, alice(), 100, key.clone(), "seed")
        .await
        .expect("seed credit");
    let debit_key = IdempotencyKey::parse("n01-evicted-debit-op").expect("key");
    store
        .debit(
            StorageActor::Player {
                account_id: alice(),
            },
            alice(),
            40,
            debit_key.clone(),
            "purchase",
        )
        .await
        .expect("debit");
    assert_eq!(store.balance(alice()).await.expect("balance"), 60);

    fill_cache(&store, alice(), MAX_CACHED_RECEIPTS).await;
    let balance_before = store.balance(alice()).await.expect("balance");

    let receipt = store
        .debit(
            StorageActor::Player {
                account_id: alice(),
            },
            alice(),
            40,
            debit_key,
            "purchase retry",
        )
        .await
        .expect("retry after eviction");

    assert!(receipt.replayed, "stale debit retry must replay");
    assert_eq!(
        store.balance(alice()).await.expect("balance"),
        balance_before,
        "replay must not debit a second time"
    );
}

#[tokio::test]
async fn evicted_transfer_replays_from_wal_instead_of_reexecuting() {
    let store = WalStorage::in_memory();
    let key = IdempotencyKey::parse("n01-evicted-transfer").expect("key");
    store
        .credit(StorageActor::System, alice(), 100, key.clone(), "seed")
        .await
        .expect("seed credit");
    let transfer_key = IdempotencyKey::parse("n01-evicted-transfer-op").expect("key");
    store
        .transfer(
            StorageActor::Player {
                account_id: alice(),
            },
            alice(),
            bob(),
            25,
            transfer_key.clone(),
            "payout",
        )
        .await
        .expect("transfer");
    assert_eq!(store.balance(alice()).await.expect("balance"), 75);
    assert_eq!(store.balance(bob()).await.expect("balance"), 25);

    fill_cache(&store, alice(), MAX_CACHED_RECEIPTS).await;
    let alice_before = store.balance(alice()).await.expect("balance");
    let bob_before = store.balance(bob()).await.expect("balance");

    let receipt = store
        .transfer(
            StorageActor::Player {
                account_id: alice(),
            },
            alice(),
            bob(),
            25,
            transfer_key,
            "payout retry",
        )
        .await
        .expect("retry after eviction");

    assert!(receipt.replayed, "stale transfer retry must replay");
    assert_eq!(
        store.balance(alice()).await.expect("balance"),
        alice_before,
        "replay must not debit the sender a second time"
    );
    assert_eq!(
        store.balance(bob()).await.expect("balance"),
        bob_before,
        "replay must not credit the recipient a second time"
    );
}

#[tokio::test]
async fn evicted_receipt_survives_compaction_and_process_reopen() {
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("eviction.wal");
    let key = IdempotencyKey::parse("n01-durable-credit").expect("key");
    {
        let store = WalStorage::open_wal(&path).expect("open");
        store
            .credit(StorageActor::System, alice(), 100, key.clone(), "seed")
            .await
            .expect("seed credit");
        fill_cache(&store, alice(), MAX_CACHED_RECEIPTS).await;
        store.compact().expect("compact");
    }

    // Fresh process: the evicted key is absent from the compacted snapshot's
    // replay window, so the retry must resolve through the reopened WAL.
    let store = WalStorage::open_wal(&path).expect("reopen");
    let balance_before = store.balance(alice()).await.expect("balance");
    let receipt = store
        .credit(StorageActor::System, alice(), 100, key, "seed retry")
        .await
        .expect("retry after reopen");
    assert!(
        receipt.replayed,
        "retry after compaction and reopen must replay from durable state"
    );
    assert_eq!(
        store.balance(alice()).await.expect("balance"),
        balance_before,
        "replay must not credit a second time"
    );
}
