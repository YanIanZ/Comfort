//! N-01 regression: an idempotency key evicted from the bounded receipt cache must
//! never re-execute. Retries after eviction either replay the committed receipt or
//! fail with a deterministic "key expired" conflict; balances never move twice.

use comfort_core::{AccountId, IdempotencyKey};
use comfort_storage::{EconomyLedger, StorageActor, WalStorage, IDEMPOTENCY_KEY_EXPIRED};

fn key(raw: &str) -> IdempotencyKey {
    IdempotencyKey::parse(raw).expect("valid idempotency key")
}

#[tokio::test]
async fn evicted_key_cannot_double_credit() {
    let store = WalStorage::in_memory();
    let alice = AccountId::new(7).expect("account");

    store
        .credit(StorageActor::System, alice, 100, key("target-key"), "first")
        .await
        .expect("initial credit");
    assert_eq!(store.balance(alice).await.expect("balance"), 100);

    // Rotate the 32,768-receipt cache so `target-key` is evicted.
    for i in 0..32_768u64 {
        store
            .credit(
                StorageActor::System,
                alice,
                1,
                key(&format!("filler-{i}")),
                "fill",
            )
            .await
            // A filler credit failing for an unrelated reason would invalidate the
            // fixture; all amounts are 1 and balances are checked below.
            .expect("filler credit");
    }

    let replay = store
        .credit(
            StorageActor::System,
            alice,
            100,
            key("target-key"),
            "stale retry after eviction",
        )
        .await;
    match replay {
        Ok(receipt) => {
            assert!(
                receipt.replayed,
                "an evicted-key retry must never report a fresh execution"
            );
            assert_eq!(receipt.amount, 100);
        }
        Err(err) => {
            assert_eq!(err.code(), "conflict");
            assert!(
                err.message().contains("expired") || err.message().contains("evicted"),
                "unexpected stale-key error: {}",
                err.message()
            );
        }
    }
    // Exactly one 100-unit credit and 32,768 filler credits may have applied.
    let balance = store.balance(alice).await.expect("balance");
    assert!(
        balance == 100 + 32_768,
        "balance must show the filler credits plus exactly one target credit, got {balance}"
    );
}

#[tokio::test]
async fn evicted_key_cannot_double_transfer() {
    let store = WalStorage::in_memory();
    let alice = AccountId::new(8).expect("account");
    let bob = AccountId::new(9).expect("account");

    store
        .credit(
            StorageActor::System,
            alice,
            1_000_000,
            key("seed-a"),
            "seed",
        )
        .await
        .expect("seed alice");
    let transfer = store
        .transfer(
            StorageActor::Player { account_id: alice },
            alice,
            bob,
            50,
            key("transfer-key"),
            "first transfer",
        )
        .await
        .expect("first transfer");
    assert!(!transfer.replayed);

    for i in 0..32_768u64 {
        store
            .credit(
                StorageActor::System,
                alice,
                1,
                key(&format!("filler-{i}")),
                "fill",
            )
            .await
            .expect("filler credit");
    }

    let stale = store
        .transfer(
            StorageActor::Player { account_id: alice },
            alice,
            bob,
            50,
            key("transfer-key"),
            "stale transfer retry",
        )
        .await;
    match stale {
        Ok(ref receipt) => assert!(
            receipt.replayed,
            "stale transfer retry must replay, not re-execute"
        ),
        Err(ref err) => {
            assert_eq!(err.code(), "conflict");
            assert!(err.message().contains("expired") || err.message().contains("evicted"));
        }
    }
    let alice_balance = store.balance(alice).await.expect("alice");
    let bob_balance = store.balance(bob).await.expect("bob");
    assert_eq!(
        bob_balance, 50,
        "bob must hold exactly the committed transfer proceeds"
    );
    assert!(
        alice_balance + bob_balance == 1_000_000 + 32_768,
        "double-entry conservation must hold: {alice_balance}+{bob_balance}"
    );
}

#[tokio::test]
async fn key_expired_conflict_is_deterministic_and_documented() {
    let store = WalStorage::in_memory();
    let alice = AccountId::new(10).expect("account");
    store
        .credit(StorageActor::System, alice, 1, key("k"), "seed")
        .await
        .expect("seed");
    for i in 0..32_768u64 {
        store
            .credit(
                StorageActor::System,
                alice,
                1,
                key(&format!("f-{i}")),
                "fill",
            )
            .await
            .expect("filler");
    }
    let err = store
        .debit(
            StorageActor::Player { account_id: alice },
            alice,
            1,
            key("k"),
            "stale debit",
        )
        .await
        .expect_err("stale key must not re-execute");
    assert_eq!(err.code(), "conflict");
    assert!(
        err.message().contains("expired") || err.message().contains("evicted"),
        "documented deterministic window message expected, got: {}",
        err.message()
    );
    assert_eq!(err.message(), IDEMPOTENCY_KEY_EXPIRED);
    assert!(err.message().contains("Reconcile the original transaction"));
    assert!(err.message().contains("Do not retry under a different key"));
    assert_eq!(store.balance(alice).await.unwrap(), 32_769);
}

#[tokio::test]
async fn durable_index_survives_restart_and_compaction() {
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("n01.wal");
    let alice = AccountId::new(11).expect("account");

    let bob = AccountId::new(12).unwrap();
    let store = WalStorage::open_wal(&path).unwrap();
    store
        .credit(StorageActor::System, alice, 25, key("persisted"), "first")
        .await
        .unwrap();
    // Only ledger transactions rotate the receipt cache. Leave Alice with no
    // cached receipt so compaction must checkpoint her balance independently.
    for i in 0..32_768u64 {
        store
            .credit(StorageActor::System, bob, 1, key(&format!("f-{i}")), "fill")
            .await
            .unwrap();
    }

    async fn check(store: &WalStorage, alice: AccountId, bob: AccountId) {
        let err = store
            .credit(StorageActor::System, alice, 25, key("persisted"), "retry")
            .await
            .unwrap_err();
        assert_eq!(err.code(), "conflict");
        assert_eq!(err.message(), IDEMPOTENCY_KEY_EXPIRED);
        assert_eq!(store.balance(alice).await.unwrap(), 25);
        assert_eq!(store.balance(bob).await.unwrap(), 32_768);
        let oldest = store
            .credit(StorageActor::System, bob, 1, key("f-0"), "retry")
            .await
            .unwrap();
        assert!(oldest.replayed);
        assert_eq!(oldest.to_balance_after, Some(1));
    }

    check(&store, alice, bob).await;
    drop(store);
    let store = WalStorage::open_wal(&path).unwrap();
    check(&store, alice, bob).await;
    store.compact().unwrap();
    drop(store);
    let store = WalStorage::open_wal(&path).unwrap();
    check(&store, alice, bob).await;
    // Compact the recovered spent-key index again. A key with no cached
    // receipt must still occupy its slot in the lifetime admission budget.
    store.compact().unwrap();
    drop(store);
    assert_eq!(
        WalStorage::open_wal_with_limits(&path, None, 32_768)
            .unwrap_err()
            .code(),
        "limit_exceeded"
    );
    let store = WalStorage::open_wal_with_limits(&path, None, 32_769).unwrap();
    check(&store, alice, bob).await;
    let err = store
        .credit(StorageActor::System, alice, 1, key("fresh"), "at capacity")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "limit_exceeded");
    drop(store);
    let store = WalStorage::open_wal(&path).unwrap();
    check(&store, alice, bob).await;
    // A checkpoint must not consume a user key or evict a real receipt.
    let fresh = store
        .credit(
            StorageActor::System,
            alice,
            1,
            key("wal-checkpoint-11"),
            "fresh",
        )
        .await
        .unwrap();
    assert!(!fresh.replayed);
    assert_eq!(fresh.to_balance_after, Some(26));
}
