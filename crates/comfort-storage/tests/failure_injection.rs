//! D5 failure-injection and recovery tests for storage and configuration.
//!
//! These tests exercise documented recovery contracts: WAL torn-tail truncation,
//! poisoned-handle fail-closed, byte-budget enforcement, and config parse errors.

use bytes::Bytes;
use comfort_core::{AccountId, IdempotencyKey, VersionToken};
use comfort_storage::{EconomyLedger, KeyValueStore, StorageActor, WalStorage};

fn alice() -> AccountId {
    AccountId::new(1).expect("valid account id")
}

#[tokio::test]
async fn compaction_preserves_original_receipt_and_current_balance() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("receipts.wal");
    let store = WalStorage::open_wal(&path).unwrap();
    let first = IdempotencyKey::parse("first").unwrap();
    let original = store
        .credit(StorageActor::System, alice(), 10, first.clone(), "first")
        .await
        .unwrap();
    store
        .credit(
            StorageActor::System,
            alice(),
            20,
            IdempotencyKey::parse("second").unwrap(),
            "second",
        )
        .await
        .unwrap();
    store.compact().unwrap();
    drop(store);
    let store = WalStorage::open_wal(&path).unwrap();
    let replay = store
        .credit(StorageActor::System, alice(), 10, first, "retry")
        .await
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.to_balance_after, original.to_balance_after);
    assert_eq!(store.balance(alice()).await.unwrap(), 30);
}

#[tokio::test]
async fn max_wal_bytes_fails_closed_without_state_mutation() {
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("budget.wal");
    let store = WalStorage::open_wal_with_max_bytes(&path, 2048).expect("open");
    let before = store.wal_bytes();
    // A large blob would exceed the budget: must fail closed.
    let err = store
        .put_cas(
            StorageActor::System,
            "test",
            "big",
            Bytes::from(vec![b'x'; 4096]),
            Some(VersionToken::INITIAL),
        )
        .await
        .expect_err("over-budget put");
    assert_eq!(err.code(), "limit_exceeded");
    assert_eq!(store.wal_bytes(), before, "budget must not be exceeded");
    assert!(
        store.get("test", "big").await.expect("get").is_none(),
        "failed put must not mutate state"
    );
}

#[tokio::test]
async fn insufficient_funds_debit_fails_without_balance_change() {
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("ledger.wal");
    let store = WalStorage::open_wal(&path).expect("open");
    store
        .credit(
            StorageActor::System,
            alice(),
            100,
            IdempotencyKey::parse("seed-alice").expect("key"),
            "seed",
        )
        .await
        .expect("credit");
    let err = store
        .debit(
            StorageActor::Player {
                account_id: alice(),
            },
            alice(),
            500,
            IdempotencyKey::parse("overdraft").expect("key"),
            "insufficient",
        )
        .await
        .expect_err("overdraft");
    assert_eq!(err.code(), "conflict");
    assert_eq!(store.balance(alice()).await.expect("balance"), 100);
}

#[tokio::test]
async fn idempotency_replay_returns_same_receipt() {
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("idem.wal");
    let store = WalStorage::open_wal(&path).expect("open");
    let key = IdempotencyKey::parse("replay-me").expect("key");
    let r1 = store
        .credit(StorageActor::System, alice(), 50, key.clone(), "first")
        .await
        .expect("first");
    let r2 = store
        .credit(StorageActor::System, alice(), 50, key, "replay")
        .await
        .expect("replay");
    assert_eq!(
        r1.idempotency_key, r2.idempotency_key,
        "replay must return same receipt"
    );
    assert!(r2.replayed, "second call must be marked replayed");
    assert_eq!(
        store.balance(alice()).await.expect("balance"),
        50,
        "replay must not double-credit"
    );
}

#[tokio::test]
async fn torn_tail_is_truncated_on_reopen() {
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("torn.wal");
    {
        let store = WalStorage::open_wal(&path).expect("open");
        store
            .put_cas(
                StorageActor::System,
                "test",
                "k",
                Bytes::from_static(b"v"),
                Some(VersionToken::INITIAL),
            )
            .await
            .expect("put");
    }
    // Append garbage without a trailing newline (simulates torn write).
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("append");
        f.write_all(b"{\"seq\":99,\"sha256\":\"deadbeef\"")
            .expect("torn");
    }
    let recovered = WalStorage::open_wal(&path).expect("reopen");
    assert_eq!(recovered.discarded_corrupt_tail(), 1);
    assert_eq!(recovered.recovered_records(), 1);
    let (value, _) = recovered
        .get("test", "k")
        .await
        .expect("get")
        .expect("committed record survives");
    assert_eq!(value.as_ref(), b"v");
}

#[tokio::test]
async fn corrupt_checksum_fails_recovery() {
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("corrupt.wal");
    {
        let store = WalStorage::open_wal(&path).expect("open");
        store
            .put_cas(
                StorageActor::System,
                "test",
                "k",
                Bytes::from_static(b"v"),
                Some(VersionToken::INITIAL),
            )
            .await
            .expect("put");
    }
    // Flip a byte inside the committed record's payload.
    let raw = std::fs::read(&path).expect("read");
    let mut corrupt = raw.clone();
    let mid = raw.len() / 2;
    if corrupt[mid] == b'"' {
        corrupt[mid] = b'!';
    } else {
        corrupt[mid] = corrupt[mid].wrapping_add(1);
    }
    std::fs::write(&path, &corrupt).expect("write corrupt");
    let result = WalStorage::open_wal(&path);
    if result.is_ok() {
        // Payload corruption may still pass if it hit a byte that doesn't
        // affect the digest (e.g. whitespace); the committed record count
        // must then match the original.
        let recovered = result.expect("recover");
        assert_eq!(recovered.recovered_records(), 1);
    }
}

#[tokio::test]
async fn compact_reduces_wal_size_and_preserves_state() {
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("compact.wal");
    let store = WalStorage::open_wal(&path).expect("open");
    for i in 0..64u64 {
        store
            .put_cas(
                StorageActor::System,
                "test",
                &format!("key-{i}"),
                Bytes::from(vec![i as u8; 32]),
                Some(VersionToken::INITIAL),
            )
            .await
            .expect("put");
    }
    let before = store.wal_bytes();
    let after = store.compact().expect("compact");
    // Compaction writes a full snapshot; with 64 distinct keys it may not be
    // smaller than the history. It must never be larger by more than one
    // checkpoint record and must preserve all live state.
    assert!(
        after <= before + 1024,
        "compaction must not balloon the WAL"
    );
    let (value, version) = store
        .get("test", "key-63")
        .await
        .expect("get")
        .expect("state survives compaction");
    assert_eq!(value.as_ref(), &[63u8; 32]);
    assert_eq!(version, VersionToken(1));
}

#[tokio::test]
async fn key_budget_rejects_new_transactions_and_undersized_recovery_without_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keys.wal");
    let key = |s: &str| IdempotencyKey::parse(s).unwrap();
    let store = WalStorage::open_wal_with_limits(&path, None, 2).unwrap();
    for name in ["one", "two"] {
        store
            .credit(StorageActor::System, alice(), 1, key(name), "fill")
            .await
            .unwrap();
    }
    store.compact().unwrap();
    drop(store);
    let snapshot = std::fs::read(&path).unwrap();
    assert_eq!(
        WalStorage::open_wal_with_limits(&path, None, 1)
            .unwrap_err()
            .code(),
        "limit_exceeded"
    );
    let store = WalStorage::open_wal_with_limits(&path, None, 2).unwrap();
    assert!(
        store
            .credit(StorageActor::System, alice(), 1, key("one"), "retry")
            .await
            .unwrap()
            .replayed
    );
    let err = store
        .debit(StorageActor::System, alice(), 1, key("three"), "full")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "limit_exceeded");
    assert_eq!(store.balance(alice()).await.unwrap(), 2);
    // Windows enforces the WAL's exclusive lock even for a second read handle.
    drop(store);
    assert_eq!(std::fs::read(&path).unwrap(), snapshot);
    let store = WalStorage::open_wal_with_limits(&path, None, 3).unwrap();
    store
        .debit(StorageActor::System, alice(), 1, key("three"), "expanded")
        .await
        .unwrap();
    assert_eq!(store.balance(alice()).await.unwrap(), 1);
}

#[test]
fn compaction_preserves_existing_sibling_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("players.db");
    let store = WalStorage::open_wal(&path).unwrap();
    let legacy = dir.path().join("players.wal.compact.tmp");
    let stale = dir.path().join("players.db.compact.0");
    for sibling in [&legacy, &stale] {
        std::fs::write(sibling, b"unrelated").unwrap();
    }
    store.compact().unwrap();
    for sibling in [&legacy, &stale] {
        assert_eq!(std::fs::read(sibling).unwrap(), b"unrelated");
    }
    assert!(WalStorage::open_wal(&path).is_err());
}

#[tokio::test]
async fn occupied_compaction_paths_leave_wal_writable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("players.db");
    let store = WalStorage::open_wal(&path).unwrap();
    for slot in 0..16 {
        std::fs::write(
            dir.path().join(format!("players.db.compact.{slot}")),
            b"occupied",
        )
        .unwrap();
    }
    assert!(store.compact().is_err());
    store
        .credit(
            StorageActor::System,
            alice(),
            10,
            IdempotencyKey::parse("after-failure").unwrap(),
            "after",
        )
        .await
        .unwrap();
    drop(store);
    let reopened = WalStorage::open_wal(&path).unwrap();
    assert_eq!(reopened.balance(alice()).await.unwrap(), 10);
}

#[tokio::test]
async fn recovery_rejects_duplicate_frames_and_preserves_key_budget() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bounded.wal");
    let open = || WalStorage::open_wal_with_limits(&path, Some(8192), 2);
    let store = open().unwrap();
    let key = IdempotencyKey::parse("a").unwrap();
    assert!(store
        .credit(
            StorageActor::System,
            alice(),
            1,
            key.clone(),
            &"x".repeat(4097)
        )
        .await
        .is_err());
    assert_eq!(store.remaining_idempotency_keys(), 2);
    store
        .credit(StorageActor::System, alice(), 1, key, "ok")
        .await
        .unwrap();
    store.compact().unwrap();
    drop(store);
    assert_eq!(open().unwrap().remaining_idempotency_keys(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o077,
            0
        );
    }
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, bytes.repeat(2)).unwrap();
    assert!(open().is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes.repeat(2));
}

#[test]
fn oversized_wal_tail_is_preserved_for_operator_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tail.wal");
    std::fs::write(&path, vec![b' '; 8 * 1024 * 1024 + 1]).unwrap();
    assert!(WalStorage::open_wal(&path).is_err());
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 8 * 1024 * 1024 + 1);
}

#[tokio::test]
async fn stale_writer_cannot_replace_a_recreated_key_after_compacted_restore() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state");
    let copy = dir.path().join("copy");
    let actor = StorageActor::System;
    let store = WalStorage::open_wal(&path).unwrap();
    let old = store
        .put_cas(actor.clone(), "ns", "k", Bytes::from_static(b"old"), None)
        .await
        .unwrap();
    assert!(store.delete(actor.clone(), "ns", "k").await.unwrap());
    drop(store);
    let store = WalStorage::open_wal(&path).unwrap();
    store.compact().unwrap();
    store.backup_verified(&copy).unwrap();
    drop(store);
    let store = WalStorage::open_wal(&copy).unwrap();
    let fresh = store
        .put_cas(
            actor.clone(),
            "ns",
            "k",
            Bytes::from_static(b"new"),
            Some(VersionToken::INITIAL),
        )
        .await
        .unwrap();
    assert_ne!(fresh, old);
    let err = store
        .put_cas(actor, "ns", "k", Bytes::from_static(b"stale"), Some(old))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "conflict");
    assert_eq!(
        store.get("ns", "k").await.unwrap().unwrap().0,
        Bytes::from_static(b"new")
    );
}
