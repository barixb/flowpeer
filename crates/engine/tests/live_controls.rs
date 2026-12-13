//! State/control coverage without opening a network listener or contacting peers.
use burstpeer_contracts::*;
use burstpeer_engine::{LiveEngine, LiveOptions};
use std::{
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

fn engine(root: &std::path::Path) -> LiveEngine {
    LiveEngine::new_with_options(
        Default::default(),
        root,
        LiveOptions {
            listen_addr: None,
            ..LiveOptions::isolated()
        },
    )
    .unwrap()
}
fn execute(engine: &LiveEngine, request: u128, command: Command) -> OperationSnapshot {
    let receipt = engine
        .submit(CommandEnvelope::new(RequestId(request), command).unwrap())
        .unwrap();
    let id = match receipt {
        CommandReceipt::Accepted { operation_id }
        | CommandReceipt::Completed { operation_id, .. } => operation_id,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let op = engine.operation(id).unwrap();
        if op.state.is_terminal() {
            engine.poll_events(1024).unwrap();
            return op;
        }
        assert!(Instant::now() < deadline, "control command timed out");
        thread::sleep(Duration::from_millis(5));
    }
}
fn root(name: &str) -> PathBuf {
    std::env::current_dir()
        .unwrap()
        .join("../../target/live-controls")
        .join(format!(
            "{name}-{}-{}",
            std::process::id(),
            UtcMillis::now().unwrap().0
        ))
}

#[test]
fn session_and_torrent_limits_selection_and_restore_keep_truthful_state() {
    let root = root("controls");
    let first = engine(&root.join("profile"));
    let session_limit = RateLimit::limited(524_288, 524_288).unwrap();
    assert_eq!(
        execute(
            &first,
            1,
            Command::SetRateLimits {
                scope: Scope::Session,
                download: session_limit,
                upload: RateLimit::Unlimited
            }
        )
        .state,
        OperationState::Succeeded
    );
    let bytes =
        include_bytes!("../../../research/backend-qualification/fixtures/v1.torrent").to_vec();
    let mut private = bytes.clone();
    private.splice(
        private.len() - 2..private.len() - 2,
        b"7:privatei1e".iter().copied(),
    );
    let rejected = execute(
        &first,
        100,
        Command::AddTorrent {
            source: TorrentSource::Bytes(private),
            download_dir: root.join("private-payload"),
            start: false,
        },
    );
    assert!(matches!(
        rejected.state,
        OperationState::Failed(AppError {
            code: ErrorCode::UnsupportedCapability,
            ..
        })
    ));
    assert!(first.snapshot().unwrap().torrents.is_empty());
    assert!(!root.join("private-payload").exists());
    let added = execute(
        &first,
        2,
        Command::AddTorrent {
            source: TorrentSource::Bytes(bytes.clone()),
            download_dir: root.join("payload"),
            start: false,
        },
    );
    assert_eq!(added.state, OperationState::Succeeded);
    let id = added.torrent_id.unwrap();
    let snapshot = first.snapshot().unwrap().torrents[0].clone();
    assert_eq!(snapshot.download_limit.effective, session_limit);
    let torrent_limit = RateLimit::limited(262_144, 262_144).unwrap();
    assert_eq!(
        execute(
            &first,
            3,
            Command::SetRateLimits {
                scope: Scope::Torrent(id),
                download: torrent_limit,
                upload: RateLimit::Unlimited
            }
        )
        .state,
        OperationState::Succeeded
    );
    assert_eq!(
        first.snapshot().unwrap().torrents[0]
            .download_limit
            .effective,
        torrent_limit
    );
    assert_eq!(
        execute(
            &first,
            4,
            Command::SetFileSelection {
                torrent_id: id,
                metadata_revision: snapshot.metadata_revision.unwrap(),
                files: vec![FileSelection {
                    index: 0,
                    selected: false,
                    priority: Priority::Skip
                }]
            }
        )
        .state,
        OperationState::Succeeded
    );
    let selected = first.snapshot().unwrap().torrents[0].clone();
    assert_eq!(selected.selected_bytes, 0);
    selected.validate().unwrap();
    assert!(matches!(
        execute(
            &first,
            5,
            Command::SetFileSelection {
                torrent_id: id,
                metadata_revision: Revision(999),
                files: vec![]
            }
        )
        .state,
        OperationState::Failed(AppError {
            code: ErrorCode::RevisionConflict,
            ..
        })
    ));
    assert!(first.snapshot().unwrap().torrents[0].error.is_none());
    first.shutdown(Duration::from_secs(5)).unwrap();
    let restored = engine(&root.join("restored-profile"));
    restored
        .restore_entry(id, TorrentSource::Bytes(bytes), root.join("payload"))
        .unwrap();
    assert_eq!(restored.snapshot().unwrap().torrents[0].id, id);
    assert_eq!(
        restored.metadata(id).unwrap().raw,
        first.metadata(id).unwrap().raw
    );
    restored.shutdown(Duration::from_secs(5)).unwrap();
}

#[test]
fn existing_payload_is_really_hashed_without_sockets_or_network() {
    let root = root("recheck");
    let payload = root.join("payload");
    std::fs::create_dir_all(&payload).unwrap();
    let fixture = include_bytes!("../../../research/backend-qualification/fixtures/payload.bin");
    let filename = payload.join("payload.bin");
    std::fs::write(&filename, fixture).unwrap();
    let engine = engine(&root.join("profile"));
    let added = execute(
        &engine,
        200,
        Command::AddTorrent {
            source: TorrentSource::Bytes(
                include_bytes!("../../../research/backend-qualification/fixtures/v1.torrent")
                    .to_vec(),
            ),
            download_dir: payload,
            start: true,
        },
    );
    assert_eq!(added.state, OperationState::Succeeded);
    let id = added.torrent_id.unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let torrent = engine.snapshot().unwrap().torrents[0].clone();
        assert!(
            torrent.error.is_none(),
            "payload initialization failed: {:?}",
            torrent.error
        );
        if torrent.full_seed() {
            break;
        }
        assert!(Instant::now() < deadline, "seed verification timed out");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        execute(&engine, 201, Command::Stop { torrent_id: id }).state,
        OperationState::Succeeded
    );
    let mut corrupted = fixture.to_vec();
    corrupted[0] ^= 0x80;
    std::fs::write(&filename, corrupted).unwrap();
    assert_eq!(
        execute(&engine, 202, Command::Recheck { torrent_id: id }).state,
        OperationState::Succeeded
    );
    let checked = engine.snapshot().unwrap().torrents[0].clone();
    assert!(
        !checked.full_seed(),
        "corrupted bytes were reported as verified"
    );
    assert_eq!(checked.verified_bytes, fixture.len() as u64 - 65_536);
    assert_eq!(checked.intent, RunIntent::Stopped);
    assert_eq!(checked.downloaded_bytes, 0);
    std::fs::write(&filename, fixture).unwrap();
    assert_eq!(
        execute(&engine, 203, Command::Recheck { torrent_id: id }).state,
        OperationState::Succeeded
    );
    assert!(engine.snapshot().unwrap().torrents[0].full_seed());
    engine.shutdown(Duration::from_secs(5)).unwrap();
    assert_eq!(engine.snapshot().unwrap().lifecycle, Lifecycle::Stopped);
}

#[cfg(windows)]
#[test]
#[ignore = "Requires hard-link creation permission; managed environment denies it with Windows error 5. Run --ignored outside that environment."]
fn linked_payload_is_rejected_before_backend_can_write_it() {
    let root = root("hardlink");
    let payload = root.join("payload");
    std::fs::create_dir_all(&payload).unwrap();
    let fixture = include_bytes!("../../../research/backend-qualification/fixtures/payload.bin");
    let external = root.join("external.bin");
    std::fs::write(&external, fixture).unwrap();
    std::fs::hard_link(&external, payload.join("payload.bin")).unwrap();
    let engine = engine(&root.join("profile"));
    let added = execute(
        &engine,
        300,
        Command::AddTorrent {
            source: TorrentSource::Bytes(
                include_bytes!("../../../research/backend-qualification/fixtures/v1.torrent")
                    .to_vec(),
            ),
            download_dir: payload,
            start: true,
        },
    );
    assert!(
        matches!(added.state, OperationState::Failed(_)),
        "backend accepted a hard-linked payload"
    );
    assert_eq!(std::fs::read(&external).unwrap(), fixture);
    engine.shutdown(Duration::from_secs(5)).unwrap();
}

#[test]
fn mismatched_existing_payload_is_rejected_without_truncation() {
    let root = root("length");
    let payload = root.join("payload");
    std::fs::create_dir_all(&payload).unwrap();
    let filename = payload.join("payload.bin");
    let original = b"existing content that must survive";
    std::fs::write(&filename, original).unwrap();
    let engine = engine(&root.join("profile"));
    let added = execute(
        &engine,
        400,
        Command::AddTorrent {
            source: TorrentSource::Bytes(
                include_bytes!("../../../research/backend-qualification/fixtures/v1.torrent")
                    .to_vec(),
            ),
            download_dir: payload,
            start: true,
        },
    );
    assert!(
        matches!(added.state, OperationState::Failed(_)),
        "backend accepted mismatched existing content"
    );
    assert_eq!(std::fs::read(&filename).unwrap(), original);
    engine.shutdown(Duration::from_secs(5)).unwrap();
}
