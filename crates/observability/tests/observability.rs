use burstpeer_contracts::*;
use burstpeer_observability::*;
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

fn snapshot() -> SessionSnapshot {
    SessionSnapshot {
        id: SessionId(1),
        generation: 1,
        captured_at: UtcMillis(1234),
        downloaded_bytes: 4096,
        upload_rate: Presence::Absent(AbsenceReason::BackendBlocked),
        ..Default::default()
    }
}

struct TempDirectory(PathBuf);
impl TempDirectory {
    fn new() -> Self {
        let parent = std::env::temp_dir();
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = parent.join(format!("burstpeer-a07-{}-{unique}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for TempDirectory {
    fn drop(&mut self) {
        if let (Ok(path), Ok(parent)) = (self.0.canonicalize(), std::env::temp_dir().canonicalize())
        {
            if path.parent() == Some(parent.as_path())
                && path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("burstpeer-a07-")
            {
                let _ = fs::remove_dir_all(path);
            }
        }
    }
}

fn manager(directory: &TempDirectory, bytes: u64, retention: Duration) -> TraceManager {
    TraceManager::new(TraceConfig {
        directory: directory.0.clone(),
        max_total_bytes: bytes,
        max_active: 4,
        retention,
        max_metrics_per_snapshot: 32,
    })
    .unwrap()
}

fn request(bytes: u64) -> TraceRequest {
    TraceRequest {
        scope: Scope::Session,
        duration: Duration::from_secs(60),
        max_bytes: bytes,
        metric_names: Vec::new(),
    }
}

#[test]
fn aggregates_are_always_collected_and_bounded_without_detail_views() {
    let mut hub = TelemetryHub::new(TelemetryConfig {
        aggregate_capacity: 2,
        ..Default::default()
    })
    .unwrap();
    let now = Instant::now();
    for _ in 0..3 {
        hub.capture(&snapshot(), now).unwrap();
    }
    assert_eq!(hub.aggregates().len(), 2);
    assert_eq!(hub.active_leases(), 0);
    assert_eq!(hub.aggregates().back().unwrap().uploaded_bytes, 0);
    assert_eq!(
        hub.aggregates().back().unwrap().upload_rate,
        Presence::Absent(AbsenceReason::BackendBlocked)
    );
}

#[test]
fn detail_collection_has_lease_expiry_and_explicit_sample_loss() {
    let mut hub = TelemetryHub::new(TelemetryConfig {
        detail_capacity: 2,
        max_leases: 1,
        ..Default::default()
    })
    .unwrap();
    let now = Instant::now();
    let id = hub
        .open_detail(Scope::Session, Duration::from_secs(1), now)
        .unwrap();
    assert!(
        hub.open_detail(Scope::Session, Duration::from_secs(1), now)
            .is_err()
    );
    hub.capture(&snapshot(), now).unwrap();
    assert_eq!(hub.detail_samples(id, now).unwrap().len(), 2);
    assert!(hub.dropped_detail_samples() > 0);
    let later = now + Duration::from_secs(2);
    assert!(hub.detail_samples(id, later).is_err());
    hub.capture(&snapshot(), later).unwrap();
    assert_eq!(hub.active_leases(), 0);
    assert_eq!(hub.aggregates().len(), 2);
}

#[test]
fn trace_stops_before_byte_budget_and_retention_only_deletes_owned_files() {
    let directory = TempDirectory::new();
    let unrelated = directory.0.join("user-file.txt");
    fs::write(&unrelated, b"keep me").unwrap();
    let mut manager = manager(&directory, 4096, Duration::from_secs(1));
    let now = Instant::now();
    let trace = manager.start(request(180), now).unwrap();
    manager.record_snapshot(&snapshot(), now).unwrap();
    let status = manager.status(trace.id).unwrap();
    assert_eq!(status.state, TraceState::ByteLimit);
    assert!(fs::metadata(&status.path).unwrap().len() <= 180);
    manager.maintain(now + Duration::from_secs(2)).unwrap();
    assert!(!status.path.exists());
    assert!(unrelated.exists());
}

#[test]
fn trace_duration_uses_monotonic_time_and_stop_flushes() {
    let directory = TempDirectory::new();
    let mut manager = manager(&directory, 4096, Duration::from_secs(60));
    let now = Instant::now();
    let mut req = request(4096);
    req.duration = Duration::from_millis(10);
    let trace = manager.start(req, now).unwrap();
    manager.record_snapshot(&snapshot(), now).unwrap();
    manager.maintain(now + Duration::from_millis(11)).unwrap();
    assert_eq!(
        manager.status(trace.id).unwrap().state,
        TraceState::DurationLimit
    );
    assert!(
        fs::read_to_string(&trace.path)
            .unwrap()
            .contains("transfer.downloaded")
    );
    manager.stop_all(now + Duration::from_millis(20)).unwrap();
}

#[test]
fn global_disk_budget_counts_preexisting_data_and_all_traces() {
    let directory = TempDirectory::new();
    fs::write(directory.0.join("existing.tsv"), vec![b'x'; 200]).unwrap();
    let mut manager = manager(&directory, 700, Duration::from_secs(60));
    let now = Instant::now();
    manager.start(request(500), now).unwrap();
    manager.start(request(500), now).unwrap();
    manager.record_snapshot(&snapshot(), now).unwrap();
    manager.stop_all(now).unwrap();
    let actual: u64 = fs::read_dir(&directory.0)
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum();
    assert!(actual <= 700);
    assert_eq!(actual, manager.total_bytes());
    assert!(manager.statuses().iter().any(|status| matches!(
        status.state,
        TraceState::GlobalLimit | TraceState::ByteLimit
    )));
}

#[test]
fn trace_filter_and_redaction_do_not_log_free_form_text_or_urls() {
    let directory = TempDirectory::new();
    let mut manager = manager(&directory, 8192, Duration::from_secs(60));
    let now = Instant::now();
    let mut snapshot = snapshot();
    snapshot.metrics.push(MetricSample {
        name: "custom.label".into(),
        scope: Scope::Session,
        value: Presence::Present(MetricValue::Text("secret-passkey-and-cookie".into())),
        source: "https://user:password@tracker/passkey".into(),
        ..Default::default()
    });
    let mut req = request(4096);
    req.metric_names = vec!["custom.label".into()];
    let trace = manager.start(req, now).unwrap();
    manager.record_snapshot(&snapshot, now).unwrap();
    manager.stop(trace.id, now).unwrap();
    let text = fs::read_to_string(&trace.path).unwrap();
    assert!(text.contains("custom.label"));
    assert!(text.contains("redacted"));
    assert!(!text.contains("secret"));
    assert!(!text.contains("password"));
    assert!(!text.contains("transfer.downloaded"));
}

#[test]
fn missing_trace_scope_produces_no_fabricated_samples() {
    let samples = snapshot_samples(&snapshot(), &Scope::Peer(ConnectionId(999)), 100);
    assert!(samples.is_empty());
}

#[test]
fn resource_registry_is_extensible_bounded_and_rejects_bad_ranges() {
    let mut registry = ResourceRegistry::new(1).unwrap();
    let descriptor = ResourceDescriptor {
        name: "engine.upload_queue".into(),
        owner: "engine".into(),
        metric_names: vec!["engine.upload_queue.bytes".into()],
        range: Some((0, 1000)),
        unit: MetricUnit::Bytes,
        collection_cost: "snapshot only".into(),
        ..Default::default()
    };
    registry.register(descriptor.clone()).unwrap();
    assert_eq!(
        registry.register(descriptor.clone()).unwrap_err().code,
        ErrorCode::RevisionConflict
    );
    let mut other = descriptor;
    other.name = "other".into();
    other.range = Some((10, 1));
    assert_eq!(
        registry.register(other.clone()).unwrap_err().code,
        ErrorCode::InvalidInput
    );
    other.range = None;
    assert_eq!(
        registry.register(other).unwrap_err().code,
        ErrorCode::ResourceLimit
    );
    assert!(registry.get("engine.upload_queue").is_some());
}

#[test]
fn os_metrics_do_not_invent_cpu_time_or_memory() {
    let values = system_resource_samples(UtcMillis(1));
    assert_eq!(values.len(), 3);
    assert!(matches!(
        values[1].value,
        Presence::Absent(AbsenceReason::Unsupported)
    ));
    assert!(matches!(
        values[2].value,
        Presence::Absent(AbsenceReason::Unsupported)
    ));
}
