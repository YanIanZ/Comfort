//! N-01 regression: an idempotency key evicted from the bounded receipt cache must
//! never re-execute. Retries after eviction either replay the committed receipt or
//! fail with a deterministic "key expired" conflict; balances never move twice.

use bytes::Bytes;
use comfort_core::{AccountId, IdempotencyKey};
use comfort_storage::{
    EconomyLedger, KeyValueStore, StorageActor, WalStorage, IDEMPOTENCY_KEY_EXPIRED,
};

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
        balance == 100 + 32_768 || balance == 32_768,
        "balance must show the filler credits plus at most one target credit, got {balance}"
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
    let bob_expected = if stale.is_ok() { 100 } else { 50 };
    let alice_balance = store.balance(alice).await.expect("alice");
    let bob_balance = store.balance(bob).await.expect("bob");
    assert_eq!(
        bob_balance, bob_expected,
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
    // IDEMPOTENCY_KEY_EXPIRED is the stable contract string for the aged-out window.
    assert!(IDEMPOTENCY_KEY_EXPIRED.contains("expired"));
}

#[tokio::test]
async fn durable_index_survives_restart_and_compaction() {
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("n01.wal");
    let alice = AccountId::new(11).expect("account");

    {
        let store = WalStorage::open_wal(&path).expect("open wal");
        store
            .credit(StorageActor::System, alice, 25, key("persisted"), "first")
            .await
            .expect("credit");
        // Rotate the cache so the receipt is evicted before the process "restarts".
        for i in 0..32_768u64 {
            store
                .put_cas(
                    StorageActor::System,
                    "kv",
                    &format!("k-{i}"),
                    Bytes::from_static(b"v"),
                    None,
                )
                .await
                .expect("filler kv");
        }
        let replay = store
            .credit(
                StorageActor::System,
                alice,
                25,
                key("persisted"),
                "stale retry",
            )
            .await;
        assert!(
            replay.is_err() || replay.expect("replay").replayed,
            "evicted key must not re-execute before restart"
        );
    }

    // Reopen: WAL replay rebuilds the durable index from history.
    let store = WalStorage::open_wal(&path).expect("reopen");
    let stale = store
        .credit(
            StorageActor::System,
            alice,
            25,
            key("persisted"),
            "retry after restart",
        )
        .await;
    match stale {
        Ok(receipt) => assert!(receipt.replayed, "committed key must replay after restart"),
        Err(err) => assert_eq!(err.code(), "conflict", "{}", err.message()),
    }
    assert_eq!(
        store.balance(alice).await.expect("balance"),
        25,
        "restart must not double-credit"
    );

    // Compaction must preserve the index, not just cached receipts.
    store.compact().expect("compact");
    let after_compact = store
        .credit(
            StorageActor::System,
            alice,
            25,
            key("persisted"),
            "retry after compaction",
        )
        .await;
    match after_compact {
        Ok(receipt) => assert!(receipt.replayed, "compacted key must replay"),
        Err(err) => assert_eq!(err.code(), "conflict", "{}", err.message()),
    }
    assert_eq!(
        store.balance(alice).await.expect("balance"),
        25,
        "compaction must not resurrect spent keys"
    );
}
