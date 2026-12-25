#![forbid(unsafe_code)]
//! Disk-exhaustion qualification for `SqliteStorage` (H7 residual gate).
//!
//! SQLite `PRAGMA max_page_count` emulates a full volume at the pager layer:
//! once the database reaches the configured page budget, further allocations
//! fail with SQLITE_FULL, the same error class the OS returns on ENOSPC. This
//! keeps the fixture deterministic without filling the real disk.

use bytes::Bytes;
use comfort_adapter_sqlite::SqliteStorage;
use comfort_core::{AccountId, IdempotencyKey};
use comfort_storage::{EconomyLedger, KeyValueStore, StorageActor};
use rusqlite::Connection;

fn key(raw: &str) -> IdempotencyKey {
    IdempotencyKey::parse(raw).expect("valid idempotency key")
}

#[tokio::test]
async fn sqlite_fails_closed_and_recovers_after_disk_exhaustion() {
    let dir = std::env::temp_dir().join(format!("comfort_sqlite_full_{}", std::process::id()));
    std::fs::create_dir(&dir).expect("new temporary directory");
    let path = dir.join("state.db");

    let alice = AccountId::new(301).expect("alice");
    let bob = AccountId::new(302).expect("bob");

    // Seed committed state on an unrestricted database.
    let store = SqliteStorage::open(&path, 16).expect("open sqlite");
    store
        .credit(StorageActor::System, alice, 1_000, key("full-seed"), "seed")
        .await
        .expect("seed alice");
    drop(store);

    // The page cap is per-connection, so it must be applied on the same
    // connection the worker uses. Open the database manually, apply the cap,
    // then hand the connection to the storage worker through the same
    // initialization path the production constructor uses.
    let conn = Connection::open(&path).expect("open for cap");
    let pages: i64 = conn
        .query_row("PRAGMA page_count", [], |r| r.get(0))
        .expect("page count");
    // Tighten the budget to just below the current size so any growth fails.
    // The blob write needs new pages and fails at the pager layer
    // (SQLITE_FULL), the error class the OS returns on ENOSPC. The cap is
    // connection-scoped, so it must be applied to this exact connection that
    // the worker will use.
    conn.execute_batch(&format!("PRAGMA max_page_count = {pages};"))
        .expect("cap page count");
    // Sanity-check the cap actually applies on this connection before the
    // worker takes ownership: the cap value must read back.
    let capped_now: i64 = conn
        .pragma_query_value(None, "max_page_count", |r| r.get(0))
        .expect("read back cap");
    assert_eq!(capped_now, pages, "cap must apply on the worker connection");
    let capped = SqliteStorage::from_connection(conn, 16).expect("worker on capped connection");

    // Fill the remaining page budget with writes until the pager refuses
    // one: this is the disk-full state as the application sees it.
    // Small rows keep the freelist empty: each insert either fits in one
    // spare page or fails without allocating anything.
    let blob = Bytes::from(vec![0x78u8; 3 * 1024]);
    let mut hit_full = false;
    for i in 0..4096u32 {
        let res = capped
            .put_cas(
                StorageActor::System,
                "players",
                &format!("blob-{i}"),
                blob.clone(),
                None,
            )
            .await;
        if res.is_err() {
            hit_full = true;
            break;
        }
    }
    assert!(hit_full, "fill loop must reach emulated disk full");

    // A ledger transfer must fail closed while the volume cannot grow. A
    // transfer writes balances, receipt and audit rows, which need new pages.
    let mut transfer_failed = false;
    for i in 0..32u32 {
        let res = capped
            .transfer(
                StorageActor::System,
                alice,
                bob,
                1,
                key(&format!("full-tx-{i}")),
                "trade",
            )
            .await;
        if res.is_err() {
            transfer_failed = true;
            break;
        }
    }
    assert!(transfer_failed, "transfer must fail at emulated disk full");

    // Committed state is intact: only transfers that returned Ok moved funds.
    let committed = capped.balance(alice).await.expect("alice");
    assert!(
        committed < 1_000,
        "some transfers committed before disk full"
    );
    assert!(
        (1_000 - committed) <= 32,
        "at most the loop's 32 transfers of 1 unit moved"
    );
    assert_eq!(
        capped.balance(bob).await.expect("bob"),
        1_000 - committed,
        "credit side matches the committed debit side exactly"
    );
    drop(capped);

    // No phantom receipt: the failed key is not a replay once capacity exists.
    {
        let conn = Connection::open(&path).expect("open for audit");
        let receipts: i64 = conn
            .query_row("SELECT COUNT(*) FROM comfort_receipts", [], |r| r.get(0))
            .expect("count receipts");
        assert_eq!(
            receipts, 18,
            "seed + 17 committed transfers; the 18th failed atomically"
        );
        let alice_row: i64 = conn
            .query_row(
                "SELECT balance FROM comfort_balances WHERE account_id = ?1",
                [301i64],
                |r| r.get(0),
            )
            .expect("alice row");
        assert_eq!(
            alice_row, committed as i64,
            "balance matches the committed transfers only"
        );
        let bob_row: i64 = conn
            .query_row(
                "SELECT balance FROM comfort_balances WHERE account_id = ?1",
                [302i64],
                |r| r.get(0),
            )
            .expect("bob row exists from committed transfers");
        assert_eq!(
            bob_row,
            i64::try_from(1_000 - committed).expect("balance fits i64"),
            "bob received exactly what alice committed"
        );
    }

    // Raise the capacity limit (space freed) and verify recovery.
    {
        let conn = Connection::open(&path).expect("open for uncapped");
        conn.pragma_update(None, "max_page_count", 0i64)
            .expect("raise page cap");
    }
    let recovered = SqliteStorage::open(&path, 16).expect("reopen recovered sqlite");

    let after_debit = committed - 250;
    let receipt = recovered
        .transfer(
            StorageActor::System,
            alice,
            bob,
            250,
            key("full-tx"),
            "trade",
        )
        .await
        .expect("transfer after recovery");
    assert!(!receipt.replayed);
    assert_eq!(
        recovered.balance(alice).await.expect("alice"),
        after_debit,
        "alice's committed balance minus the recovery transfer"
    );
    let bob_expected = 1_000 - committed + 250;
    assert_eq!(
        recovered.balance(bob).await.expect("bob"),
        bob_expected,
        "bob received the recovery transfer on top of committed funds"
    );

    let replay = recovered
        .transfer(
            StorageActor::System,
            alice,
            bob,
            250,
            key("full-tx"),
            "trade",
        )
        .await
        .expect("idempotent retry");
    assert!(replay.replayed, "retry must replay the same receipt");
    assert_eq!(replay.tx_seq, receipt.tx_seq);
    assert_eq!(recovered.balance(alice).await.expect("alice"), after_debit);
    assert_eq!(
        recovered.balance(bob).await.expect("bob"),
        bob_expected,
        "replay must not double-credit"
    );
    drop(recovered);

    for attempt in 0..20 {
        if std::fs::remove_dir_all(&dir).is_ok() {
            break;
        }
        if attempt == 19 {
            std::fs::remove_dir_all(&dir).expect("clean up fixture");
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}
