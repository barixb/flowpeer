use burstpeer_storage::{
    Durability, OperationRecord, OperationState, PayloadFile, PayloadStore, StorageError, Store,
    StoreOptions, validate_layout_paths, validate_relative_path,
};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

static COUNTER: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "burstpeer-storage-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn commit_restart_and_rollback_are_distinct() {
    let temp = Temp::new();
    let mut store = Store::open(temp.path()).unwrap();
    let mut rolled_back = store.begin();
    rolled_back.put("torrent/1", b"discard".to_vec()).unwrap();
    drop(rolled_back);
    assert!(store.get("torrent/1").is_none());
    let mut tx = store.begin();
    tx.put("torrent/1", b"durable".to_vec()).unwrap();
    let receipt = store.commit(tx).unwrap();
    assert_eq!(receipt.revision, 1);
    drop(store);
    let reopened = Store::open(temp.path()).unwrap();
    assert_eq!(reopened.revision(), 1);
    assert_eq!(reopened.get("torrent/1"), Some(b"durable".as_slice()));
}

#[test]
fn lost_updates_and_second_writer_are_rejected() {
    let temp = Temp::new();
    let mut store = Store::open(temp.path()).unwrap();
    assert!(matches!(
        Store::open(temp.path()),
        Err(StorageError::Locked)
    ));
    let mut first = store.begin();
    let second = store.begin();
    first.put("key", vec![1]).unwrap();
    store.commit(first).unwrap();
    assert!(matches!(
        store.commit(second),
        Err(StorageError::Conflict {
            expected: 0,
            actual: 1
        })
    ));
    assert!(matches!(
        store.scan("", None, 10, Some(0)),
        Err(StorageError::Conflict { .. })
    ));
}

#[test]
fn transaction_cannot_be_committed_to_another_archive() {
    let temp = Temp::new();
    let first = Store::open(temp.path().join("first")).unwrap();
    let mut second = Store::open(temp.path().join("second")).unwrap();
    assert!(matches!(
        second.commit(first.begin()),
        Err(StorageError::InvalidInput(_))
    ));
}

#[test]
fn interrupted_unpublished_generation_is_not_committed() {
    let temp = Temp::new();
    let mut store = Store::open(temp.path()).unwrap();
    let mut tx = store.begin();
    tx.put("key", vec![9]).unwrap();
    store.commit(tx).unwrap();
    drop(store);
    fs::write(
        temp.path().join(".pending-999-00000000000000000002"),
        b"half a snapshot",
    )
    .unwrap();
    let reopened = Store::open(temp.path()).unwrap();
    assert_eq!(reopened.revision(), 1);
    assert_eq!(reopened.get("key"), Some([9].as_slice()));
    assert!(
        !temp
            .path()
            .join(".pending-999-00000000000000000002")
            .exists()
    );
}

#[test]
fn acknowledged_generation_corruption_fails_closed_instead_of_resetting_quota() {
    let temp = Temp::new();
    let mut store = Store::open(temp.path()).unwrap();
    for (period, id) in [(1, "a"), (1, "b")] {
        let mut tx = store.begin();
        tx.reserve_quota("upload", period, 100, 40, id).unwrap();
        store.commit(tx).unwrap();
    }
    drop(store);
    let latest = temp.path().join("state-00000000000000000002.bps");
    let mut bytes = fs::read(&latest).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x80;
    fs::write(&latest, bytes).unwrap();
    assert!(matches!(
        Store::open(temp.path()),
        Err(StorageError::Integrity(_))
    ));
    // The older generation exists, but is deliberately not silently accepted.
    assert!(temp.path().join("state-00000000000000000001.bps").exists());
}

#[test]
fn truncated_committed_file_is_not_accepted() {
    let temp = Temp::new();
    let mut store = Store::open(temp.path()).unwrap();
    let mut tx = store.begin();
    tx.put("key", vec![1; 100]).unwrap();
    store.commit(tx).unwrap();
    drop(store);
    fs::OpenOptions::new()
        .write(true)
        .open(temp.path().join("state-00000000000000000001.bps"))
        .unwrap()
        .set_len(37)
        .unwrap();
    assert!(matches!(
        Store::open(temp.path()),
        Err(StorageError::Integrity(_))
    ));
}

#[test]
fn schema_upgrade_requires_explicit_migration() {
    let temp = Temp::new();
    let mut store = Store::open(temp.path()).unwrap();
    store.commit(store.begin()).unwrap();
    drop(store);
    let path = temp.path().join("state-00000000000000000001.bps");
    let mut bytes = fs::read(&path).unwrap();
    bytes[8..12].copy_from_slice(&2u32.to_le_bytes());
    fs::write(path, bytes).unwrap();
    assert!(matches!(
        Store::open(temp.path()),
        Err(StorageError::UnsupportedSchema(2))
    ));
}

#[test]
fn conservative_quota_survives_reopen_and_duplicate_ids() {
    let temp = Temp::new();
    let mut store = Store::open(temp.path()).unwrap();
    let mut tx = store.begin();
    tx.reserve_quota("download", 9, 100, 80, "reservation1")
        .unwrap();
    store.commit(tx).unwrap();
    drop(store);
    let mut store = Store::open(temp.path()).unwrap();
    let mut tx = store.begin();
    assert_eq!(
        tx.reserve_quota("download", 9, 100, 80, "reservation1")
            .unwrap()
            .reserved,
        80
    );
    assert!(
        tx.reserve_quota("download", 9, 100, 1, "reservation1")
            .is_err()
    );
    assert!(matches!(
        tx.reserve_quota("download", 9, 100, 21, "reservation2"),
        Err(StorageError::QuotaExceeded {
            remaining: 20,
            requested: 21
        })
    ));
    assert!(tx.reserve_quota("download", 8, 100, 1, "oldclock").is_err());
    tx.reserve_quota("download", 10, 100, 10, "nextperiod")
        .unwrap();
    store.commit(tx).unwrap();
    assert_eq!(store.quota("download").unwrap().unwrap().reserved, 10);
    let mut tx = store.begin();
    assert!(
        tx.reserve_quota("download", 9, 100, 80, "reservation1")
            .is_err()
    );
}

#[test]
fn quota_refunds_only_unused_reservation_and_settlement_is_idempotent() {
    let temp = Temp::new();
    let mut store = Store::open(temp.path()).unwrap();
    let mut tx = store.begin();
    tx.reserve_quota("upload", 1, 100, 80, "a").unwrap();
    store.commit(tx).unwrap();
    let mut tx = store.begin();
    assert_eq!(
        tx.settle_quota_reservation("upload", 1, "a", 30)
            .unwrap()
            .reserved,
        30
    );
    store.commit(tx).unwrap();
    drop(store);
    let store = Store::open(temp.path()).unwrap();
    let mut tx = store.begin();
    assert_eq!(
        tx.settle_quota_reservation("upload", 1, "a", 30)
            .unwrap()
            .reserved,
        30
    );
    assert!(tx.settle_quota_reservation("upload", 1, "a", 29).is_err());
    assert!(tx.reserve_quota("upload", 1, 100, 80, "a").is_err());
}

#[test]
fn crash_writer_child() {
    let Some(path) = std::env::var_os("BURSTPEER_STORAGE_CRASH_CHILD") else {
        return;
    };
    use std::io::Write;
    let mut store = Store::open(PathBuf::from(path)).unwrap();
    let mut tx = store.begin();
    tx.reserve_quota("upload", 1, 100, 80, "beforecrash")
        .unwrap();
    store.commit(tx).unwrap();
    println!("CRASH_READY");
    std::io::stdout().flush().unwrap();
    loop {
        std::thread::park();
    }
}

#[test]
fn process_crash_releases_writer_lock_without_refunding_quota() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        sync::mpsc,
        time::Duration,
    };
    let temp = Temp::new();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "crash_writer_child", "--nocapture"])
        .env("BURSTPEER_STORAGE_CRASH_CHILD", temp.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line.unwrap_or_default().contains("CRASH_READY") {
                let _ = sender.send(());
                return;
            }
        }
    });
    let acknowledged = receiver.recv_timeout(Duration::from_secs(10));
    let _ = child.kill();
    let output = child.wait_with_output().unwrap();
    reader.join().unwrap();
    assert!(
        acknowledged.is_ok(),
        "child failed before commit: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let store = Store::open(temp.path()).unwrap();
    assert_eq!(store.quota("upload").unwrap().unwrap().reserved, 80);
    let mut tx = store.begin();
    assert!(matches!(
        tx.reserve_quota("upload", 1, 100, 21, "aftercrash"),
        Err(StorageError::QuotaExceeded { .. })
    ));
}

#[test]
fn journal_and_mutation_share_one_atomic_generation() {
    let temp = Temp::new();
    let mut store = Store::open(temp.path()).unwrap();
    let operation = OperationRecord {
        id: "op1".into(),
        kind: "move".into(),
        target_id: "torrent1".into(),
        state: OperationState::Started,
        updated_unix_ms: 100,
    };
    let mut tx = store.begin();
    tx.put("torrent/1", b"old".to_vec()).unwrap();
    tx.record_operation(&operation).unwrap();
    store.commit(tx).unwrap();
    let mut complete = operation.clone();
    complete.state = OperationState::Completed;
    complete.updated_unix_ms = 101;
    let mut tx = store.begin();
    tx.put("torrent/1", b"new".to_vec()).unwrap();
    tx.record_operation(&complete).unwrap();
    store.commit(tx).unwrap();
    drop(store);
    let store = Store::open(temp.path()).unwrap();
    assert_eq!(store.get("torrent/1"), Some(b"new".as_slice()));
    assert_eq!(store.operation("op1").unwrap().unwrap(), complete);
    let mut tx = store.begin();
    assert!(tx.record_operation(&operation).is_err());
}

#[test]
fn backup_is_verified_standalone_and_does_not_overwrite() {
    let temp = Temp::new();
    let mut store = Store::open(temp.path().join("store")).unwrap();
    let mut tx = store.begin();
    tx.put("profile/default", b"manual".to_vec()).unwrap();
    store.commit(tx).unwrap();
    let backup = temp.path().join("backup.bps");
    store.backup_to(&backup).unwrap();
    let (revision, records) = Store::inspect_backup(&backup, &StoreOptions::default()).unwrap();
    assert_eq!(revision, 1);
    assert_eq!(records[0].value, b"manual");
    assert!(store.backup_to(&backup).is_err());
}

#[test]
fn pagination_and_retention_are_bounded() {
    let temp = Temp::new();
    let mut store = Store::open(temp.path()).unwrap();
    for i in 0..8 {
        let mut tx = store.begin();
        tx.put(format!("torrent/{i}"), vec![i]).unwrap();
        store.commit(tx).unwrap();
    }
    let first = store.scan("torrent/", None, 3, Some(8)).unwrap();
    assert_eq!(first.records.len(), 3);
    assert_eq!(first.next_after.as_deref(), Some("torrent/2"));
    let second = store
        .scan("torrent/", first.next_after.as_deref(), 10, Some(8))
        .unwrap();
    assert_eq!(second.records.len(), 5);
    assert!(second.next_after.is_none());
    assert_eq!(
        fs::read_dir(temp.path())
            .unwrap()
            .filter_map(|v| v.ok())
            .filter(|v| v.path().extension().is_some_and(|s| s == "bps"))
            .count(),
        3
    );
}

#[test]
fn malicious_paths_and_aliases_are_rejected_before_io() {
    for path in [
        "../escape",
        "a/../b",
        "C:\\escape",
        "\\\\server\\share",
        "a:b",
        "a//b",
        "a/./b",
        "NUL.txt",
        "com1.bin",
        "LPT¹",
        "dir/trailing.",
        "dir/trailing ",
        "x\0y",
        "a/e\u{301}.txt",
    ] {
        assert!(validate_relative_path(path).is_err(), "accepted {path:?}");
    }
    assert!(validate_relative_path("documenti/caffè.txt").is_ok());
    assert!(validate_layout_paths(["a/FILE", "A/file"]).is_err());
    assert!(validate_layout_paths(["a", "a/b"]).is_err());
    assert!(validate_layout_paths(["a/b", "a"]).is_err());
}

#[test]
fn payload_mapping_write_and_flush_do_not_claim_hash_verification() {
    let temp = Temp::new();
    let payload = PayloadStore::open(
        temp.path(),
        vec![
            PayloadFile {
                relative_path: "empty".into(),
                length: 0,
            },
            PayloadFile {
                relative_path: "a/data".into(),
                length: 4,
            },
            PayloadFile {
                relative_path: "b".into(),
                length: 3,
            },
        ],
    )
    .unwrap();
    payload.prepare().unwrap();
    let ranges = payload.map_range(2, 4).unwrap();
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].file_index, 1);
    assert_eq!(ranges[0].file_offset, 2);
    assert_eq!(ranges[1].length, 2);
    let receipt = payload.write_range(1, 0, b"test").unwrap();
    assert_eq!(receipt.durability, Durability::WrittenNotFlushed);
    assert_eq!(payload.read_range(1, 1, 2).unwrap(), b"es");
    assert_eq!(payload.flush().unwrap(), Durability::FlushedToOs);
    assert!(payload.write_range(1, 3, b"no").is_err());
    assert!(payload.map_range(u64::MAX, 1).is_err());
}

#[test]
fn existing_payload_is_never_silently_truncated() {
    let temp = Temp::new();
    fs::write(temp.path().join("data"), b"user data").unwrap();
    let payload = PayloadStore::open(
        temp.path(),
        vec![PayloadFile {
            relative_path: "data".into(),
            length: 1,
        }],
    )
    .unwrap();
    assert!(payload.prepare().is_err());
    assert_eq!(fs::read(temp.path().join("data")).unwrap(), b"user data");
}

#[cfg(windows)]
#[test]
fn oversized_multifile_payload_is_rejected_before_creating_payload_files() {
    let temp = Temp::new();
    let payload = PayloadStore::open(
        temp.path(),
        vec![
            PayloadFile {
                relative_path: "nested/tiny.bin".into(),
                length: 1,
            },
            PayloadFile {
                relative_path: "nested/enormous.bin".into(),
                length: 1 << 60,
            },
        ],
    )
    .unwrap();
    let error = payload.prepare().unwrap_err();
    assert!(matches!(error, StorageError::DiskFull { required, .. } if required == (1 << 60) + 1));
    assert!(
        !temp.path().join("nested").exists(),
        "capacity rejection must happen before payload creation"
    );
}

#[cfg(windows)]
#[test]
fn payload_hardlink_cannot_escape_authorized_root() {
    let temp = Temp::new();
    let outside = temp.path().join("outside");
    fs::write(&outside, b"secret").unwrap();
    fs::create_dir(temp.path().join("root")).unwrap();
    fs::hard_link(&outside, temp.path().join("root/alias")).unwrap();
    let payload = PayloadStore::open(
        temp.path().join("root"),
        vec![PayloadFile {
            relative_path: "alias".into(),
            length: 6,
        }],
    )
    .unwrap();
    assert!(payload.prepare().is_err());
    assert!(payload.write_range(0, 0, b"change").is_err());
    assert_eq!(fs::read(outside).unwrap(), b"secret");
}

#[test]
fn bounded_archive_rejects_oversized_value_before_commit() {
    let temp = Temp::new();
    let options = StoreOptions {
        max_snapshot_bytes: 512,
        max_value_bytes: 16,
        max_records: 2,
        retained_generations: 2,
    };
    let store = Store::open_with_options(temp.path(), options).unwrap();
    let mut tx = store.begin();
    assert!(tx.put("key", vec![0; 17]).is_err());
    tx.put("one", vec![1]).unwrap();
    tx.put("two", vec![2]).unwrap();
    assert!(tx.put("three", vec![3]).is_err());
}
