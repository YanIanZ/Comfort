//! Restore a verified snapshot into a fresh, private scratch directory.
#![forbid(unsafe_code)]
use comfort_storage::WalStorage;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

fn restore(
    source: &Path,
    destination: &Path,
    expected: &str,
    bytes: u64,
    keys: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let input = File::open(source)?;
    let meta = input.metadata()?;
    if !meta.is_file() || meta.len() > bytes || bytes < 512 || keys == 0 {
        return Err("invalid snapshot or recovery limits".into());
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options.open(destination)?;
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        if std::io::copy(&mut input.take(meta.len()), &mut out)? != meta.len() {
            return Err("short snapshot".into());
        }
        out.flush()?;
        out.sync_all()?;
        drop(out);
        let mut copy = File::open(destination)?.take(meta.len());
        let mut buffer = [0; 16384];
        let mut hash = Sha256::new();
        loop {
            let n = copy.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
        }
        let mut actual = String::with_capacity(64);
        for byte in hash.finalize() {
            use std::fmt::Write as _;
            write!(actual, "{byte:02x}")?;
        }
        if actual != expected || copy.limit() != 0 {
            return Err("snapshot digest mismatch".into());
        }
        drop(copy);
        let store = WalStorage::open_wal_with_limits(destination, Some(bytes), keys)?;
        if store.discarded_corrupt_tail() != 0 || store.wal_bytes() != meta.len() {
            return Err("snapshot required repair".into());
        }
        println!(
            "verified records={} bytes={} remaining_keys={}",
            store.recovered_records(),
            store.wal_bytes(),
            store.remaining_idempotency_keys()
        );
        Ok(())
    })();
    if result.is_err() {
        fs::remove_file(destination)?;
    }
    result
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().take(7).collect();
    if args.len() != 6 {
        return Err("usage: restore_wal BACKUP NEW_PATH TRUSTED_SHA256 MAX_BYTES MAX_KEYS".into());
    }
    restore(
        Path::new(&args[1]),
        Path::new(&args[2]),
        &args[3],
        args[4].parse()?,
        args[5].parse()?,
    )
}

#[tokio::test]
async fn restore_rejects_untrusted_or_oversized_copy_and_preserves_existing_target() {
    use comfort_core::{AccountId, IdempotencyKey};
    use comfort_storage::{EconomyLedger, StorageActor};
    let dir = tempfile::tempdir().unwrap();
    let store = WalStorage::open_wal(dir.path().join("live")).unwrap();
    let id = AccountId::new(1).unwrap();
    let key = IdempotencyKey::parse("deposit-1").unwrap();
    store
        .credit(StorageActor::System, id, 9, key.clone(), "fixture")
        .await
        .unwrap();
    let backup = dir.path().join("backup");
    let target = dir.path().join("restored");
    let digest = store.backup_verified(&backup).unwrap();
    assert!(restore(&backup, &target, "wrong", 8192, 1).is_err());
    assert!(!target.exists());
    assert!(restore(&backup, &target, &digest, 1, 1).is_err());
    restore(&backup, &target, &digest, 8192, 1).unwrap();
    assert!(restore(&backup, &target, &digest, 8192, 1).is_err());
    let copy = WalStorage::open_wal(&target).unwrap();
    assert!(
        copy.credit(StorageActor::System, id, 9, key, "fixture")
            .await
            .unwrap()
            .replayed
    );
    assert_eq!(copy.balance(id).await.unwrap(), 9);
}
