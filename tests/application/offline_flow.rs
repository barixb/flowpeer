//! End-to-end application checks through real disk records and the explicitly offline engine.
//! These tests do not represent network transfer or proof of engine interoperability.
use burstpeer_application::Application;
use burstpeer_contracts::{Command, CommandOrigin, ErrorCode, Lifecycle, Presence};
use burstpeer_storage::Store;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static COUNTER: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "burstpeer-app-flow-{}-{}-{}",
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
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../research/backend-qualification/fixtures/v1.torrent")
}
const MAGNET: &str = "magnet:?xt=urn:btih:e9a423d90b254c944f312c6ebe28443a6974ddd2";

#[test]
fn explicit_import_destination_is_durable_and_does_not_change_default() {
    let temp = Temp::new();
    let chosen = temp.path().join("chosen");
    fs::create_dir(&chosen).unwrap();
    let mut app = Application::open_offline(temp.path()).unwrap();
    let previous_default = app
        .settings
        .get("storage.download_directory")
        .unwrap()
        .to_owned();
    let id = app
        .add_file(&fixture(), Some(chosen.clone()))
        .unwrap()
        .torrent_id
        .unwrap();
    assert_eq!(app.snapshot().unwrap().torrents[0].download_dir, chosen);
    assert_eq!(
        app.settings.get("storage.download_directory"),
        Some(previous_default.as_str())
    );
    assert!(
        app.add_magnet(MAGNET, Some(temp.path().join("other")))
            .is_err()
    );
    assert_eq!(app.snapshot().unwrap().torrents[0].download_dir, chosen);
    app.shutdown().unwrap();
    drop(app);
    let app = Application::open_offline(temp.path()).unwrap();
    let snapshot = app.snapshot().unwrap();
    assert_eq!(snapshot.torrents[0].id, id);
    assert_eq!(snapshot.torrents[0].download_dir, chosen);
}

#[test]
fn import_restart_preserves_identity_metadata_and_zero_unverified_bytes() {
    let temp = Temp::new();
    let mut app = Application::open_offline(temp.path()).unwrap();
    let imported = app.add_file(&fixture(), None).unwrap();
    let id = imported.torrent_id.unwrap();
    let snapshot = app.snapshot().unwrap();
    assert_eq!(snapshot.torrents.len(), 1);
    assert_eq!(snapshot.torrents[0].id, id);
    assert_eq!(snapshot.torrents[0].total_bytes, 8 * 1024 * 1024);
    assert_eq!(snapshot.torrents[0].verified_bytes, 0);
    assert!(matches!(
        snapshot.torrents[0].download_rate,
        Presence::Absent(_)
    ));
    assert!(app.metadata_for(id).unwrap().is_some());
    app.shutdown().unwrap();
    drop(app);
    let app = Application::open_offline(temp.path()).unwrap();
    let restored = app.snapshot().unwrap();
    assert_eq!(restored.torrents.len(), 1);
    assert_eq!(restored.torrents[0].id, id);
    assert!(app.metadata_for(id).unwrap().is_some());
}

#[test]
fn duplicate_magnet_never_downgrades_saved_metadata() {
    let temp = Temp::new();
    let mut app = Application::open_offline(temp.path()).unwrap();
    let id = app.add_file(&fixture(), None).unwrap().torrent_id.unwrap();
    assert_eq!(app.add_magnet(MAGNET, None).unwrap().torrent_id, Some(id));
    assert_eq!(app.snapshot().unwrap().torrents.len(), 1);
    assert!(
        app.metadata_for(id).unwrap().is_some(),
        "duplicate magnet overwrote durable .torrent metadata"
    );
    app.shutdown().unwrap();
    drop(app);
    let app = Application::open_offline(temp.path()).unwrap();
    assert_eq!(app.snapshot().unwrap().torrents[0].id, id);
    assert!(app.metadata_for(id).unwrap().is_some());
}

#[test]
fn magnet_upgrade_to_metadata_survives_restart() {
    let temp = Temp::new();
    let mut app = Application::open_offline(temp.path()).unwrap();
    let id = app.add_magnet(MAGNET, None).unwrap().torrent_id.unwrap();
    assert!(app.metadata_for(id).unwrap().is_none());
    assert_eq!(app.add_file(&fixture(), None).unwrap().torrent_id, Some(id));
    assert!(app.metadata_for(id).unwrap().is_some());
    app.shutdown().unwrap();
    drop(app);
    let app = Application::open_offline(temp.path()).unwrap();
    assert_eq!(app.snapshot().unwrap().torrents.len(), 1);
    assert_eq!(app.snapshot().unwrap().torrents[0].id, id);
    assert!(app.metadata_for(id).unwrap().is_some());
}

#[test]
fn requested_settings_and_profiles_persist_without_claiming_transfer_effect() {
    let temp = Temp::new();
    let mut app = Application::open_offline(temp.path()).unwrap();
    app.set_setting("transfer.upload_mode", "blocked", Some(0))
        .unwrap();
    app.save_profile("Casa").unwrap();
    app.set_setting("transfer.upload_mode", "limited", None)
        .unwrap();
    app.set_setting("transfer.upload_bps", "2048", None)
        .unwrap();
    app.activate_profile("Casa").unwrap();
    assert_eq!(app.settings.get("transfer.upload_mode"), Some("blocked"));
    let revision = app.settings.revision;
    app.shutdown().unwrap();
    drop(app);
    let app = Application::open_offline(temp.path()).unwrap();
    assert_eq!(app.settings.revision, revision);
    assert_eq!(app.selected_profile.as_deref(), Some("Casa"));
    assert_eq!(app.profiles().unwrap(), vec!["Casa"]);
    assert_eq!(app.settings.get("transfer.upload_mode"), Some("blocked"));
    assert!(app.information()["release_status"].contains("BLOCKED"));
}

#[test]
fn stop_remove_restart_does_not_resurrect_torrent_or_touch_user_content() {
    let temp = Temp::new();
    let download = temp.path().join("downloads");
    fs::create_dir(&download).unwrap();
    fs::write(download.join("sentinel"), b"user owned").unwrap();
    let mut app = Application::open_offline(temp.path()).unwrap();
    let id = app
        .add_file(&fixture(), Some(download.clone()))
        .unwrap()
        .torrent_id
        .unwrap();
    app.execute(Command::Stop { torrent_id: id }, CommandOrigin::Cli)
        .unwrap();
    assert_eq!(
        app.snapshot().unwrap().torrents[0].lifecycle,
        Lifecycle::Stopped
    );
    app.execute(
        Command::Remove {
            torrent_id: id,
            delete_data: false,
        },
        CommandOrigin::Cli,
    )
    .unwrap();
    assert!(app.snapshot().unwrap().torrents.is_empty());
    app.shutdown().unwrap();
    drop(app);
    let app = Application::open_offline(temp.path()).unwrap();
    assert!(app.snapshot().unwrap().torrents.is_empty());
    assert_eq!(fs::read(download.join("sentinel")).unwrap(), b"user owned");
}

#[test]
fn unavailable_start_is_a_typed_error_and_does_not_invent_payload_progress() {
    let temp = Temp::new();
    let mut app = Application::open_offline(temp.path()).unwrap();
    let id = app.add_file(&fixture(), None).unwrap().torrent_id.unwrap();
    let error = app
        .execute(Command::Start { torrent_id: id }, CommandOrigin::Cli)
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::UnsupportedCapability);
    let snapshot = app.snapshot().unwrap();
    assert_eq!(snapshot.torrents[0].downloaded_bytes, 0);
    assert_eq!(snapshot.torrents[0].uploaded_bytes, 0);
    assert_eq!(snapshot.torrents[0].verified_bytes, 0);
}

#[test]
fn stale_configuration_revision_is_distinct_from_invalid_input() {
    let temp = Temp::new();
    let mut app = Application::open_offline(temp.path()).unwrap();
    app.set_setting("ui.theme", "dark", Some(0)).unwrap();
    let error = app.set_setting("ui.theme", "light", Some(0)).unwrap_err();
    assert_eq!(error.code, ErrorCode::RevisionConflict);
    assert_eq!(app.settings.get("ui.theme"), Some("dark"));
}

#[test]
fn invalid_catalog_record_fails_closed_instead_of_silently_discarding_history() {
    let temp = Temp::new();
    let app = Application::open_offline(temp.path()).unwrap();
    app.shutdown().unwrap();
    drop(app);
    let mut store = Store::open(temp.path().join("state")).unwrap();
    let mut tx = store.begin();
    tx.put(
        "torrent/00000000000000000000000000000001",
        b"not a catalog".to_vec(),
    )
    .unwrap();
    store.commit(tx).unwrap();
    drop(store);
    let error = match Application::open_offline(temp.path()) {
        Ok(_) => panic!("corrupt catalog silently accepted"),
        Err(error) => error,
    };
    assert_eq!(error.code, ErrorCode::CorruptStorage);
}

#[test]
fn archive_capacity_failure_does_not_leave_an_import_visible_only_until_restart() {
    let temp = Temp::new();
    let mut bytes = b"d7:comment8388608:".to_vec();
    bytes.resize(bytes.len() + 8 * 1024 * 1024, b'x');
    bytes.extend_from_slice(&fs::read(fixture()).unwrap()[1..]);
    let large = temp.path().join("oversized-record.torrent");
    fs::write(&large, bytes).unwrap();
    let mut app = Application::open_offline(temp.path()).unwrap();
    assert!(app.add_file(&large, None).is_err());
    assert!(
        app.snapshot().unwrap().torrents.is_empty(),
        "rejected archive write left an in-memory torrent"
    );
    app.shutdown().unwrap();
    drop(app);
    assert!(
        Application::open_offline(temp.path())
            .unwrap()
            .snapshot()
            .unwrap()
            .torrents
            .is_empty()
    );
}

#[test]
fn v2_magnet_then_hybrid_preserves_the_original_application_id_on_restart() {
    let temp = Temp::new();
    let hybrid = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/protocol-v2/fixtures/independent-hybrid.torrent");
    let metadata = burstpeer_protocol_v2::parse_torrent(&fs::read(&hybrid).unwrap()).unwrap();
    let hash = metadata
        .info_hash_v2
        .unwrap()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let magnet = format!("magnet:?xt=urn:btmh:1220{hash}");
    let mut app = Application::open_offline(temp.path()).unwrap();
    let original = app.add_magnet(&magnet, None).unwrap().torrent_id.unwrap();
    assert_eq!(
        app.add_file(&hybrid, None).unwrap().torrent_id,
        Some(original)
    );
    app.shutdown().unwrap();
    drop(app);
    let app = Application::open_offline(temp.path()).unwrap();
    assert_eq!(app.snapshot().unwrap().torrents[0].id, original);
    assert!(app.metadata_for(original).unwrap().is_some());
}

#[test]
fn background_aggregates_continue_without_open_views_and_trace_is_bounded() {
    use burstpeer_contracts::{Scope, TraceRequest};
    use std::time::{Duration, Instant};
    let temp = Temp::new();
    let mut app = Application::open_offline(temp.path()).unwrap();
    app.set_setting("stats.aggregate_ms", "100", None).unwrap();
    app.shutdown().unwrap();
    drop(app);
    let app = Application::open_offline(temp.path()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.runtime.aggregates().unwrap().len() < 3 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.runtime.aggregates().unwrap().len() >= 3);
    let trace = app
        .runtime
        .start_trace(TraceRequest {
            scope: Scope::Session,
            duration: Duration::from_secs(1),
            max_bytes: 2048,
            metric_names: Vec::new(),
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(220));
    app.runtime.stop_traces(Scope::Session).unwrap();
    let bytes = fs::read(trace.path).unwrap();
    assert!(!bytes.is_empty() && bytes.len() <= 2048);
    assert!(String::from_utf8_lossy(&bytes).contains("BackendBlocked"));
    app.shutdown().unwrap();
}
