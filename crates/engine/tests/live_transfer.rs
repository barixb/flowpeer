//! Controlled loopback payload test; no public swarm or GUI is opened.
use burstpeer_contracts::*;
use burstpeer_engine::{LiveEngine, LiveOptions};
use burstpeer_protocol_v2::hash::sha256;
use std::{
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

fn execute(engine: &LiveEngine, command: Command) -> OperationSnapshot {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let receipt = engine
        .submit(
            CommandEnvelope::new(
                RequestId(NEXT.fetch_add(1, Ordering::Relaxed) as u128),
                command,
            )
            .unwrap(),
        )
        .unwrap();
    let id = match receipt {
        CommandReceipt::Accepted { operation_id }
        | CommandReceipt::Completed { operation_id, .. } => operation_id,
    };
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let op = engine.operation(id).unwrap();
        if op.state.is_terminal() {
            assert_eq!(op.state, OperationState::Succeeded, "operation failed");
            let _ = engine.poll_events(1024);
            return op;
        }
        assert!(Instant::now() < until, "operation did not finish");
        thread::sleep(Duration::from_millis(10));
    }
}
fn add(engine: &LiveEngine, dir: &Path) -> TorrentId {
    execute(
        engine,
        Command::AddTorrent {
            source: TorrentSource::Bytes(
                include_bytes!("../../../research/backend-qualification/fixtures/v1.torrent")
                    .to_vec(),
            ),
            download_dir: dir.into(),
            start: false,
        },
    )
    .torrent_id
    .unwrap()
}
fn wait(
    engine: &LiveEngine,
    id: TorrentId,
    predicate: impl Fn(&TorrentSnapshot) -> bool,
) -> TorrentSnapshot {
    let until = Instant::now() + Duration::from_secs(90);
    loop {
        let snapshot = engine.snapshot().unwrap();
        let torrent = snapshot.torrents.iter().find(|t| t.id == id).unwrap();
        assert!(
            torrent.error.is_none(),
            "transfer error: {:?}",
            torrent.error
        );
        if predicate(torrent) {
            return torrent.clone();
        }
        assert!(
            Instant::now() < until,
            "transfer timed out at {} bytes",
            torrent.verified_bytes
        );
        thread::sleep(Duration::from_millis(20));
    }
}
#[test]
fn v1_payload_upload_download_stop_resume_and_recheck() {
    // Fail explicitly at the environment boundary rather than turning a denied
    // TCP connect into a misleading 90-second torrent timeout.
    let probe = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .expect("loopback bind must be permitted for payload qualification");
    std::net::TcpStream::connect_timeout(&probe.local_addr().unwrap(), Duration::from_secs(2)).unwrap_or_else(|error| panic!("NetworkConstraint: real loopback payload qualification requires TCP connect permission: {error}"));
    drop(probe);
    let root = std::env::current_dir()
        .unwrap()
        .join("../../target/live-engine-tests")
        .join(format!(
            "run-{}-{}",
            std::process::id(),
            UtcMillis::now().unwrap().0
        ));
    let seed_dir = root.join("seed");
    let download_dir = root.join("download");
    std::fs::create_dir_all(&seed_dir).unwrap();
    let fixture = include_bytes!("../../../research/backend-qualification/fixtures/payload.bin");
    std::fs::write(seed_dir.join("payload.bin"), fixture).unwrap();
    let seed = LiveEngine::new_with_options(
        Default::default(),
        &root.join("seed-profile"),
        LiveOptions::isolated(),
    )
    .unwrap();
    let seed_id = add(&seed, &seed_dir);
    execute(
        &seed,
        Command::Start {
            torrent_id: seed_id,
        },
    );
    wait(&seed, seed_id, |t| t.full_seed());
    let leech = LiveEngine::new_with_options(
        Default::default(),
        &root.join("leech-profile"),
        LiveOptions::isolated(),
    )
    .unwrap();
    let id = add(&leech, &download_dir);
    execute(
        &leech,
        Command::SetRateLimits {
            scope: Scope::Session,
            download: RateLimit::limited(524288, 524288).unwrap(),
            upload: RateLimit::Unlimited,
        },
    );
    execute(
        &leech,
        Command::AddPeer {
            torrent_id: id,
            endpoint: PeerEndpoint::Ip(seed.listen_addr().unwrap()),
        },
    );
    execute(&leech, Command::Start { torrent_id: id });
    wait(&leech, id, |t| {
        t.verified_bytes >= 1024 * 1024 && !t.full_seed()
    });
    execute(&leech, Command::Stop { torrent_id: id });
    let stopped = leech.snapshot().unwrap().torrents[0].clone();
    assert_eq!(stopped.intent, RunIntent::Stopped);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        leech.snapshot().unwrap().torrents[0].verified_bytes,
        stopped.verified_bytes
    );
    assert_eq!(
        leech.snapshot().unwrap().torrents[0].uploaded_bytes,
        stopped.uploaded_bytes
    );
    execute(&leech, Command::Start { torrent_id: id });
    let complete = wait(&leech, id, |t| t.full_seed());
    assert!(complete.downloaded_bytes >= fixture.len() as u64);
    execute(&leech, Command::Stop { torrent_id: id });
    execute(&leech, Command::Recheck { torrent_id: id });
    assert!(leech.snapshot().unwrap().torrents[0].full_seed());
    assert_eq!(
        sha256(&std::fs::read(download_dir.join("payload.bin")).unwrap()),
        sha256(fixture)
    );
    let upload = seed.snapshot().unwrap().torrents[0].uploaded_bytes;
    assert!(
        upload >= fixture.len() as u64,
        "seed did not account payload upload"
    );
    leech.shutdown(Duration::from_secs(5)).unwrap();
    seed.shutdown(Duration::from_secs(5)).unwrap();
}

#[test]
fn unsupported_limits_fail_before_changing_effective_state() {
    let root = std::env::current_dir()
        .unwrap()
        .join("../../target/live-engine-tests")
        .join(format!(
            "limits-{}-{}",
            std::process::id(),
            UtcMillis::now().unwrap().0
        ));
    let engine =
        LiveEngine::new_with_options(Default::default(), &root, LiveOptions::isolated()).unwrap();
    for download in [RateLimit::Blocked, RateLimit::limited(1024, 1024).unwrap()] {
        let error = engine
            .submit(
                CommandEnvelope::new(
                    RequestId(1),
                    Command::SetRateLimits {
                        scope: Scope::Session,
                        download,
                        upload: RateLimit::Unlimited,
                    },
                )
                .unwrap(),
            )
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::UnsupportedCapability);
    }
    engine.shutdown(Duration::from_secs(5)).unwrap();
}
