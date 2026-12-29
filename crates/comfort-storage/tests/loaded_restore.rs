//! Verify recovery after killing only the test's own bounded transfer writer.
//! The cut point varies. Every recovered prefix must satisfy the same invariants.

use comfort_core::{AccountId, IdempotencyKey};
use comfort_storage::{EconomyLedger, LedgerReceipt, StorageActor, WalStorage};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TRANSFERS: u64 = 5_000;
const CHILD: &str = "COMFORT_LOADED_RESTORE_CHILD";

fn open(path: &Path) -> WalStorage {
    WalStorage::open_wal_with_limits(path, Some(16 << 20), TRANSFERS as usize + 1).unwrap()
}

async fn transfer(store: &WalStorage, index: u64) -> LedgerReceipt {
    store
        .transfer(
            StorageActor::System,
            AccountId::new(1).unwrap(),
            AccountId::new(2).unwrap(),
            1,
            IdempotencyKey::parse(format!("trade-{index}")).unwrap(),
            "recovery drill",
        )
        .await
        .unwrap()
}

async fn check_balances(store: &WalStorage, count: u64) {
    assert_eq!(
        store.balance(AccountId::new(1).unwrap()).await.unwrap(),
        TRANSFERS - count
    );
    assert_eq!(
        store.balance(AccountId::new(2).unwrap()).await.unwrap(),
        count
    );
}

async fn seed(path: &Path) {
    let store = open(path);
    store
        .credit(
            StorageActor::System,
            AccountId::new(1).unwrap(),
            TRANSFERS,
            IdempotencyKey::parse("seed").unwrap(),
            "seed",
        )
        .await
        .unwrap();
    drop(store);
}

#[tokio::test]
async fn loaded_restore() {
    if let Some(dir) = std::env::var_os(CHILD) {
        let path = Path::new(&dir).join("ledger.wal");
        assert!(path.is_absolute());
        // Refuse to open an existing ledger even if the child variable was inherited.
        drop(std::fs::File::create_new(&path).unwrap());
        seed(&path).await;
        let store = open(&path);
        for index in 1..=256 {
            assert!(!transfer(&store, index).await.replayed);
            if index == 128 {
                drop(std::fs::File::create_new(path.with_extension("ready")).unwrap());
            }
        }
        // Keep the writer alive even if the parent is descheduled during the burst.
        std::thread::sleep(Duration::from_secs(60));
        panic!("parent did not terminate writer");
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ledger.wal");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "loaded_restore"])
        .env(CHILD, dir.path().canonicalize().unwrap())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let ready = path.with_extension("ready");
    let start = Instant::now();
    while !ready.exists() && start.elapsed() < Duration::from_secs(30) {
        if let Some(status) = child.try_wait().unwrap() {
            panic!("writer exited before checkpoint: {status}");
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let killed = child.kill();
    let status = child.wait().unwrap();
    killed.unwrap();
    assert!(ready.exists() && !status.success());

    let recovered = open(&path);
    let prefix = recovered.recovered_records() as u64 - 1;
    assert!((128..=256).contains(&prefix));
    check_balances(&recovered, prefix).await;
    for index in 1..=TRANSFERS {
        let receipt = transfer(&recovered, index).await;
        assert_eq!(receipt.replayed, index <= prefix);
        assert_eq!(receipt.tx_seq, index + 1);
        assert_eq!(receipt.from_balance_after, Some(TRANSFERS - index));
        assert_eq!(receipt.to_balance_after, Some(index));
    }
    check_balances(&recovered, TRANSFERS).await;
    let bytes = recovered.compact().unwrap();
    drop(recovered);

    // Restore from an offline copy, never the original path.
    let backup = dir.path().join("snapshot.wal");
    assert_eq!(std::fs::copy(&path, &backup).unwrap(), bytes);
    let restored = open(&backup);
    check_balances(&restored, TRANSFERS).await;
    for index in 1..=TRANSFERS {
        let receipt = transfer(&restored, index).await;
        assert!(receipt.replayed);
        assert_eq!(receipt.tx_seq, index + 1);
        assert_eq!(receipt.from_balance_after, Some(TRANSFERS - index));
        assert_eq!(receipt.to_balance_after, Some(index));
    }
    check_balances(&restored, TRANSFERS).await;
    assert_eq!(restored.wal_bytes(), bytes);
    eprintln!("recovered={prefix} transfers={TRANSFERS} snapshot_bytes={bytes}");
}
