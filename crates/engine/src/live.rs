//! First V1 transfer adapter. All protocol and payload I/O is performed by librqbit.
//! The application owns the durable catalogue; existing payload is rechecked on open.
use super::*;
use librqbit::storage::StorageFactoryExt;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ListenerMode,
    ListenerOptions, ManagedTorrent, Session, SessionOptions, TorrentStatsState,
    limits::LimitsConfig,
};
use std::{
    net::SocketAddr,
    num::NonZeroU32,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct LiveOptions {
    pub listen_addr: Option<SocketAddr>,
    pub enable_dht: bool,
    pub enable_trackers: bool,
    pub enable_lsd: bool,
    /// Validate starts and keep the handle paused when only saving a CLI intent.
    pub defer_payload_start: bool,
}
impl Default for LiveOptions {
    fn default() -> Self {
        Self {
            listen_addr: Some(SocketAddr::from(([0, 0, 0, 0], 0))),
            enable_dht: false,
            enable_trackers: true,
            enable_lsd: false,
            defer_payload_start: false,
        }
    }
}
impl LiveOptions {
    /// No tracker, DHT, multicast or automatic port mapping in local fixtures.
    pub fn isolated() -> Self {
        Self {
            listen_addr: Some(SocketAddr::from(([127, 0, 0, 1], 0))),
            enable_dht: false,
            enable_trackers: false,
            enable_lsd: false,
            defer_payload_start: false,
        }
    }
}

#[derive(Clone)]
struct LiveEntry {
    snapshot: TorrentSnapshot,
    metadata: Option<Arc<Metainfo>>,
    source: TorrentSource,
    handle: Option<Arc<ManagedTorrent>>,
    peers: Vec<SocketAddr>,
    limits: LimitsConfig,
    selected_files: Option<Vec<bool>>,
    fetched_before: u64,
    uploaded_before: u64,
    storage_fault: Arc<Mutex<Option<AppError>>>,
}
struct LiveState {
    config: EngineConfig,
    revision: Revision,
    sequence: u64,
    next_operation: u128,
    entries: BTreeMap<TorrentId, LiveEntry>,
    operations: BTreeMap<OperationId, OperationSnapshot>,
    requests: BTreeMap<RequestId, Remembered>,
    request_order: VecDeque<RequestId>,
    cancelled: std::collections::BTreeSet<OperationId>,
    events: VecDeque<EventEnvelope>,
    reserved_events: usize,
    queued_bytes: usize,
    metadata_bytes: usize,
    closed: bool,
    terminated: bool,
    session_download: RateLimit,
    session_upload: RateLimit,
    peer_samples: BTreeMap<(TorrentId, SocketAddr), PeerSample>,
    next_connection: u128,
}

struct PeerSample {
    id: ConnectionId,
    connection_count: (u32, u32),
    at: Instant,
    downloaded: u64,
    uploaded: u64,
    download_rate: Presence<u64>,
    upload_rate: Presence<u64>,
}

struct RawPeer {
    torrent_id: TorrentId,
    endpoint: SocketAddr,
    connection_count: (u32, u32),
    client: Option<String>,
    downloaded: u64,
    uploaded: u64,
    transport: Transport,
    source: DiscoverySource,
}

pub struct LiveEngine {
    state: Arc<Mutex<LiveState>>,
    sender: mpsc::SyncSender<Work>,
    worker: Mutex<Option<JoinHandle<()>>>,
    listen_addr: Option<SocketAddr>,
    options: LiveOptions,
    stop: tokio::sync::watch::Sender<bool>,
}

impl LiveEngine {
    pub fn new(config: EngineConfig, profile_dir: &Path) -> Result<Self> {
        Self::new_with_options(config, profile_dir, LiveOptions::default())
    }
    pub fn new_with_options(
        config: EngineConfig,
        profile_dir: &Path,
        options: LiveOptions,
    ) -> Result<Self> {
        if config.command_capacity == 0
            || config.event_capacity < 2
            || config.history_capacity < config.command_capacity
            || config.max_torrents == 0
            || config.max_metadata_bytes == 0
            || config.command_bytes_capacity == 0
            || config.generation == 0
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Invalid engine capacities",
            ));
        }
        if !profile_dir.is_absolute() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Profile path must be absolute",
            ));
        }
        let state = Arc::new(Mutex::new(LiveState {
            config: config.clone(),
            revision: Revision(0),
            sequence: 0,
            next_operation: 1,
            entries: BTreeMap::new(),
            operations: BTreeMap::new(),
            requests: BTreeMap::new(),
            request_order: VecDeque::new(),
            cancelled: Default::default(),
            events: VecDeque::new(),
            reserved_events: 0,
            queued_bytes: 0,
            metadata_bytes: 0,
            closed: false,
            terminated: false,
            session_download: RateLimit::Unlimited,
            session_upload: RateLimit::Unlimited,
            peer_samples: BTreeMap::new(),
            next_connection: 1,
        }));
        let (sender, receiver) = mpsc::sync_channel(config.command_capacity);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (stop, mut stop_rx) = tokio::sync::watch::channel(false);
        let shared = state.clone();
        let worker_options = options.clone();
        let default_path = profile_dir.join("downloads");
        let worker = thread::Builder::new().name("burstpeer-transfer".into()).spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).max_blocking_threads(2).enable_all().build() {
                Ok(r) => r, Err(_) => { let _ = ready_tx.send(Err(AppError::new(ErrorCode::Internal,"Cannot create transfer runtime"))); return; }
            };
            let session = runtime.block_on(Session::new_with_opts(default_path, SessionOptions {
                dht: worker_options.enable_dht.then_some(DhtSessionConfig { persistence: None, ..Default::default() }),
                disable_trackers: !worker_options.enable_trackers,
                disable_local_service_discovery: !worker_options.enable_lsd,
                persistence: None, fastresume: false, runtime_worker_threads: Some(2), concurrent_init_limit: Some(1),
                listen: worker_options.listen_addr.map(|addr| ListenerOptions { mode: ListenerMode::TcpOnly,
                    listen_addr: addr, enable_upnp_port_forwarding: false, ipv4_only: addr.is_ipv4(), ..Default::default() }),
                ipv4_only: worker_options.listen_addr.is_some_and(|a| a.is_ipv4()),
                client_name_and_version: Some("flowpeer 0.1.0 (librqbit 9.1.0)".into()), ..Default::default()
            }));
            let session = match session { Ok(s) => s, Err(_) => { let _ = ready_tx.send(Err(AppError::new(ErrorCode::NetworkConstraint,"Cannot initialize torrent session/listener"))); return; } };
            if ready_tx.send(Ok(session.listen_addr())).is_err() { runtime.block_on(session.stop()); return; }
            loop {
                match receiver.recv_timeout(Duration::from_millis(100)) {
                    Ok(Work::Command(id, envelope)) => {
                        let cancelled = match shared.lock() {
                            Ok(mut state) => if state.cancelled.remove(&id) { true } else { match state.operations.get_mut(&id) {
                                Some(op) => { op.state = OperationState::Running; op.cancellable = false; false },
                                None => true,
                            } },
                            Err(_) => true,
                        };
                        let result = if cancelled || *stop_rx.borrow() { Err(AppError::new(ErrorCode::Cancelled,"Operation cancelled before execution or engine is shutting down")) } else {
                            runtime.block_on(async {
                                tokio::select! { biased;
                                    _ = stop_rx.changed() => Err(AppError::new(ErrorCode::Cancelled,"Engine is shutting down")),
                                    result = run_live_command(&shared, &session, &worker_options, &envelope) => result,
                                }
                            })
                        };
                        finish(&shared, id, *envelope, result);
                    }
                    Ok(Work::PreviewMagnet(uri, reply)) => {
                        let result = runtime.block_on(async {
                            tokio::select! { biased;
                                _ = stop_rx.changed() => Err(AppError::new(ErrorCode::Cancelled, "Chiusura in corso")),
                                result = tokio::time::timeout(Duration::from_secs(25), session.add_torrent(AddTorrent::from_url(uri), Some(AddTorrentOptions { list_only: true, disable_trackers: !worker_options.enable_trackers, ..Default::default() }))) => {
                                    match result {
                                        Ok(Ok(AddTorrentResponse::ListOnly(metadata))) => Ok((metadata.torrent_bytes.to_vec(), metadata.seen_peers)),
                                        Ok(Err(error)) => Err(backend_error(error)),
                                        Ok(Ok(_)) => Err(AppError::new(ErrorCode::InvalidState, "Torrent già presente: selezionalo nella lista")),
                                        Err(_) => Err(AppError::new(ErrorCode::Timeout, "Metadati magnet non disponibili: riprova quando ci sono peer raggiungibili")),
                                    }
                                }
                            }
                        });
                        let _ = reply.send(result);
                    }
                    Ok(Work::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
            runtime.block_on(session.stop());
            // Stopping the owned runtime cancels/joins its asynchronous workers.
            drop(session);
            runtime.shutdown_timeout(Duration::from_secs(2));
            if let Ok(mut state) = shared.lock() {
                for entry in state.entries.values_mut() {
                    refresh_entry(entry);
                    entry.handle = None;
                    entry.snapshot.lifecycle = Lifecycle::Stopped;
                    entry.snapshot.activity = Activity::Idle;
                    entry.snapshot.connected_peers = 0;
                    entry.snapshot.download_rate = Presence::Present(0);
                    entry.snapshot.upload_rate = Presence::Present(0);
                }
                state.terminated = true;
            }
        })?;
        let listen_addr = ready_rx
            .recv_timeout(Duration::from_secs(20))
            .map_err(|_| {
                AppError::new(ErrorCode::Timeout, "Transfer initialization timed out")
            })??;
        Ok(Self {
            state,
            sender,
            worker: Mutex::new(Some(worker)),
            listen_addr,
            options,
            stop,
        })
    }
    pub fn listen_addr(&self) -> Option<SocketAddr> {
        self.listen_addr
    }
    /// Selection actually applied to this catalogue entry, including before start.
    pub fn file_selection(&self, id: TorrentId) -> Result<Vec<bool>> {
        let state = lock(&self.state)?;
        let entry = state.entries.get(&id).ok_or_else(not_found)?;
        let metadata = entry.metadata.as_ref().ok_or_else(|| {
            AppError::new(
                ErrorCode::MetadataMissing,
                "Resolve metadata before selecting files",
            )
        })?;
        Ok(metadata
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| {
                !file.padding
                    && entry
                        .selected_files
                        .as_ref()
                        .is_none_or(|files| files[index])
            })
            .collect())
    }
    pub fn metadata(&self, id: TorrentId) -> Result<Arc<Metainfo>> {
        lock(&self.state)?
            .entries
            .get(&id)
            .ok_or_else(not_found)?
            .metadata
            .clone()
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::MetadataMissing,
                    "Magnet metadata has not been resolved",
                )
            })
    }
    /// Per-file bytes verified by the engine. Uninitialized data is absent.
    pub fn file_progress(&self, id: TorrentId) -> Result<Vec<Option<u64>>> {
        let state = lock(&self.state)?;
        let entry = state.entries.get(&id).ok_or_else(not_found)?;
        let metadata = entry
            .metadata
            .as_ref()
            .ok_or_else(|| AppError::new(ErrorCode::MetadataMissing, "Metadata unavailable"))?;
        let stats = entry.handle.as_ref().map(|handle| handle.stats());
        Ok(metadata
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| {
                stats
                    .as_ref()
                    .filter(|stats| {
                        !matches!(
                            stats.state,
                            TorrentStatsState::Initializing { .. } | TorrentStatsState::Error
                        )
                    })
                    .and_then(|stats| stats.file_progress.get(index).copied())
                    .map(|value| value.min(file.length))
            })
            .collect())
    }
    /// Metadata-only preflight: creates no payload storage and adds no catalogue entry.
    pub fn preview_magnet(&self, uri: &str) -> Result<(Vec<u8>, Vec<SocketAddr>)> {
        if uri.len() > 65536 {
            return Err(AppError::new(
                ErrorCode::ResourceLimit,
                "Magnet troppo lungo",
            ));
        }
        let (reply, result) = mpsc::sync_channel(1);
        self.sender
            .try_send(Work::PreviewMagnet(uri.into(), reply))
            .map_err(|_| AppError::new(ErrorCode::ResourceLimit, "Motore occupato"))?;
        result
            .recv_timeout(Duration::from_secs(28))
            .map_err(|_| AppError::new(ErrorCode::Timeout, "Anteprima magnet scaduta"))?
    }
    pub fn restore_entry(
        &self,
        id: TorrentId,
        source: TorrentSource,
        download_dir: PathBuf,
    ) -> Result<()> {
        let prepared = prepare_torrent(&source, &download_dir)?.ok_or_else(not_found)?;
        let mut state = lock(&self.state)?;
        if state.closed || !state.operations.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidState,
                "Restore must precede commands",
            ));
        }
        insert_prepared(&mut state, prepared, source, Some(id))?;
        Ok(())
    }
    pub fn capabilities(&self) -> Vec<Capability> {
        let mut caps = OfflineEngine::capabilities();
        for cap in &mut caps {
            if cap.name == "peer.telemetry.live" {
                cap.state = CapabilityState::Available;
                cap.apply_mode = ApplyMode::Live;
                cap.limitations = vec!["Active peer endpoints, client labels and cumulative payload counters; interval-derived rates. Wire flags and request queues are not exposed by this adapter. Snapshot bounded to 4096 active peers.".into()];
                continue;
            }
            if [
                "torrent.download",
                "torrent.upload",
                "torrent.resume",
                "torrent.recheck",
                "payload.rate_limits",
            ]
            .contains(&cap.name.as_str())
            {
                cap.state = CapabilityState::Available;
                cap.apply_mode = ApplyMode::Live;
                cap.limitations = vec!["V1 only; provisional librqbit 9.1.0 integration. Full A00 and final interoperability qualification remain open.".into()];
                if cap.name == "payload.rate_limits" {
                    cap.scopes = vec![Scope::Session];
                    cap.limitations.push("Positive limits 16384..=u32::MAX byte/s or unlimited; one-second burst. Torrent changes restart and recheck. Blocked and custom bursts unsupported.".into());
                }
            } else if cap.state == CapabilityState::Blocked {
                cap.state = CapabilityState::Unsupported;
                cap.limitations =
                    vec!["Not integrated or qualified in this first V1 milestone".into()];
            }
            if cap.name == "discovery.pex"
                || cap.name == "tracker.client" && self.options.enable_trackers
                || cap.name == "discovery.dht" && self.options.enable_dht
                || cap.name == "discovery.lsd" && self.options.enable_lsd
            {
                cap.state = CapabilityState::Experimental;
                cap.limitations = vec![
                    "Enabled upstream transport; controlled interoperability qualification pending. Public torrent PEX is automatic and has no independent control in this adapter. Private torrents are rejected."
                        .into(),
                ];
            }
        }
        caps.push(Capability {
            name: "torrent.file_selection".into(), version: 1,
            state: CapabilityState::Available, scopes: vec![Scope::Session],
            apply_mode: ApplyMode::Live,
            limitations: vec!["Per-torrent file selection with Normal/Skip priorities; selection changes restart and recheck payload. Low/High priorities unsupported.".into()],
        });
        caps.push(Capability {
            name: "operations.cancel".into(), version: 1,
            state: CapabilityState::Available, scopes: vec![Scope::Session],
            apply_mode: ApplyMode::Live,
            limitations: vec!["Queued operations only. Running operations cannot be cancelled individually; engine shutdown interrupts in-flight waits.".into()],
        });
        caps
    }
}

fn live_fingerprint(command: &Command) -> Result<[u8; 32]> {
    match command {
        Command::AddTorrent { .. } | Command::Stop { .. } | Command::Remove { .. } => {
            if let Command::AddTorrent {
                start: true,
                source,
                download_dir,
            } = command
            {
                command_fingerprint(&Command::AddTorrent {
                    source: source.clone(),
                    download_dir: download_dir.clone(),
                    start: true,
                })
            } else {
                command_fingerprint(command)
            }
        }
        _ => Ok(sha256(format!("{command:?}").as_bytes())),
    }
}
impl EnginePort for LiveEngine {
    fn submit(&self, envelope: CommandEnvelope) -> Result<CommandReceipt> {
        match &envelope.command {
            Command::AddTorrent { .. }
            | Command::Start { .. }
            | Command::Stop { .. }
            | Command::Recheck { .. }
            | Command::Reannounce { .. }
            | Command::Remove {
                delete_data: false, ..
            }
            | Command::AddPeer {
                endpoint: PeerEndpoint::Ip(_),
                ..
            } => {}
            Command::SetRateLimits {
                scope: Scope::Session | Scope::Torrent(_),
                download,
                upload,
            } => {
                limit_config(*download, *upload)?;
            }
            Command::SetFileSelection { files, .. } => {
                if files
                    .iter()
                    .any(|f| f.priority != Priority::Normal && f.priority != Priority::Skip)
                {
                    return Err(AppError::new(
                        ErrorCode::UnsupportedCapability,
                        "V1 supports file selection with Normal/Skip priority only",
                    ));
                }
            }
            Command::CancelOperation { .. } => {}
            _ => {
                return Err(AppError::new(
                    ErrorCode::UnsupportedCapability,
                    "Control is not integrated in the V1 engine",
                ));
            }
        }
        let fingerprint = live_fingerprint(&envelope.command)?;
        let bytes = command_bytes(&envelope.command);
        let mut state = lock(&self.state)?;
        if let Some(known) = state.requests.get(&envelope.request_id) {
            if known.fingerprint != fingerprint
                || known.expected_revision != envelope.expected_revision
            {
                return Err(AppError::new(
                    ErrorCode::RevisionConflict,
                    "Request ID reused with different content",
                ));
            }
            return Ok(CommandReceipt::Accepted {
                operation_id: known.operation_id,
            });
        }
        if state.closed {
            return Err(AppError::new(
                ErrorCode::InvalidState,
                "Engine has shut down",
            ));
        }
        if let Command::CancelOperation { operation_id } = &envelope.command {
            let target = state.operations.get(operation_id).ok_or_else(not_found)?;
            if target.state != OperationState::Accepted || !target.cancellable {
                return Err(AppError::new(
                    ErrorCode::InvalidState,
                    "Only queued operations can be cancelled; a running engine operation must finish",
                ));
            }
        }
        if state
            .events
            .len()
            .saturating_add(state.reserved_events)
            .saturating_add(2)
            > state.config.event_capacity
            || state.queued_bytes.saturating_add(bytes) > state.config.command_bytes_capacity
        {
            return Err(AppError::new(
                ErrorCode::ResourceLimit,
                "Transfer command/event budget exhausted; poll events",
            ));
        }
        while state.requests.len() >= state.config.history_capacity {
            let expired = state.request_order.iter().position(|r| {
                state
                    .requests
                    .get(r)
                    .and_then(|r| state.operations.get(&r.operation_id))
                    .is_some_and(|o| o.state.is_terminal())
            });
            let Some(index) = expired else {
                return Err(AppError::new(
                    ErrorCode::ResourceLimit,
                    "Pending operation history full",
                ));
            };
            let request = state.request_order.remove(index).expect("located request");
            if let Some(old) = state.requests.remove(&request) {
                state.operations.remove(&old.operation_id);
            }
        }
        let id = OperationId(state.next_operation);
        let next = state
            .next_operation
            .checked_add(1)
            .ok_or_else(|| AppError::new(ErrorCode::ResourceLimit, "Operation IDs exhausted"))?;
        self.sender
            .try_send(Work::Command(id, Box::new(envelope.clone())))
            .map_err(|_| {
                AppError::new(
                    ErrorCode::ResourceLimit,
                    "Transfer command queue unavailable",
                )
            })?;
        state.next_operation = next;
        if let Command::CancelOperation { operation_id } = &envelope.command {
            let target = state
                .operations
                .get_mut(operation_id)
                .expect("validated queued operation");
            target.cancellable = false;
            state.cancelled.insert(*operation_id);
        }
        state.reserved_events += 2;
        state.queued_bytes += bytes;
        state.operations.insert(
            id,
            OperationSnapshot {
                id,
                request_id: envelope.request_id,
                torrent_id: command_torrent(&envelope.command),
                state: OperationState::Accepted,
                applied_revision: None,
                completed_units: 0,
                total_units: Some(1),
                cancellable: !matches!(envelope.command, Command::CancelOperation { .. }),
            },
        );
        state.request_order.push_back(envelope.request_id);
        state.requests.insert(
            envelope.request_id,
            Remembered {
                fingerprint,
                expected_revision: envelope.expected_revision,
                operation_id: id,
            },
        );
        Ok(CommandReceipt::Accepted { operation_id: id })
    }
    fn snapshot(&self) -> Result<SessionSnapshot> {
        let mut state = lock(&self.state)?;
        for entry in state.entries.values_mut() {
            refresh_entry(entry);
        }
        let peers = snapshot_live_peers(&mut state, Instant::now());
        let torrents: Vec<_> = state.entries.values().map(|e| e.snapshot.clone()).collect();
        let down = torrents
            .iter()
            .filter_map(|t| t.download_rate.value())
            .copied()
            .sum();
        let up = torrents
            .iter()
            .filter_map(|t| t.upload_rate.value())
            .copied()
            .sum();
        Ok(SessionSnapshot {
            id: state.config.session_id,
            generation: state.config.generation,
            revision: state.revision,
            sequence: state.sequence,
            captured_at: UtcMillis::now()?,
            lifecycle: if state.terminated {
                Lifecycle::Stopped
            } else if state.closed {
                Lifecycle::Stopping
            } else {
                Lifecycle::Ready
            },
            downloaded_bytes: torrents.iter().map(|t| t.downloaded_bytes).sum(),
            uploaded_bytes: torrents.iter().map(|t| t.uploaded_bytes).sum(),
            torrents,
            peers,
            capabilities: self.capabilities(),
            download_rate: Presence::Present(down),
            upload_rate: Presence::Present(up),
            ..Default::default()
        })
    }
    fn poll_events(&self, max_events: usize) -> Result<Vec<EventEnvelope>> {
        let mut s = lock(&self.state)?;
        let take = max_events.min(s.events.len());
        Ok(s.events.drain(..take).collect())
    }
    fn operation(&self, id: OperationId) -> Result<OperationSnapshot> {
        lock(&self.state)?
            .operations
            .get(&id)
            .cloned()
            .ok_or_else(not_found)
    }
    fn shutdown(&self, timeout: Duration) -> Result<()> {
        let start = Instant::now();
        let mut worker = lock(&self.worker)?;
        if worker.is_none() {
            return Ok(());
        }
        lock(&self.state)?.closed = true;
        let _ = self.stop.send(true);
        loop {
            match self.sender.try_send(Work::Shutdown) {
                Ok(()) | Err(mpsc::TrySendError::Disconnected(_)) => break,
                Err(mpsc::TrySendError::Full(_)) => {
                    if start.elapsed() >= timeout {
                        return Err(AppError::new(
                            ErrorCode::Timeout,
                            "Transfer drain timed out",
                        ));
                    }
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }
        while !worker.as_ref().expect("worker").is_finished() {
            if start.elapsed() >= timeout {
                return Err(AppError::new(
                    ErrorCode::Timeout,
                    "Transfer shutdown timed out",
                ));
            }
            thread::sleep(Duration::from_millis(5));
        }
        worker
            .take()
            .expect("worker")
            .join()
            .map_err(|_| AppError::new(ErrorCode::Internal, "Transfer worker panicked"))
    }
}
impl Drop for LiveEngine {
    fn drop(&mut self) {
        let _ = self.shutdown(Duration::from_secs(5));
    }
}

fn limit_config(download: RateLimit, upload: RateLimit) -> Result<LimitsConfig> {
    fn rate(limit: RateLimit) -> Result<Option<NonZeroU32>> {
        match limit {
            RateLimit::Unlimited => Ok(None),
            RateLimit::Limited {
                bytes_per_second,
                burst_bytes,
            } if (16384..=u32::MAX as u64).contains(&bytes_per_second.get())
                && burst_bytes == bytes_per_second =>
            {
                Ok(NonZeroU32::new(bytes_per_second.get() as u32))
            }
            _ => Err(AppError::new(
                ErrorCode::UnsupportedCapability,
                "V1 limiter supports unlimited or 16384..=4294967295 byte/s with a one-second burst; blocked, smaller ceilings and custom bursts are not supported",
            )),
        }
    }
    Ok(LimitsConfig {
        download_bps: rate(download)?,
        upload_bps: rate(upload)?,
    })
}
fn effective_limit(requested: RateLimit, session: RateLimit, revision: Revision) -> EffectiveRate {
    let bps = match (
        requested.ceiling_bytes_per_second(),
        session.ceiling_bytes_per_second(),
    ) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    EffectiveRate {
        requested,
        effective: bps
            .map(|v| RateLimit::limited(v, v).expect("validated positive rate"))
            .unwrap_or_default(),
        revision,
        reasons: vec![
            "Upstream token bucket capacity is one second; session and torrent ceilings both apply"
                .into(),
        ],
    }
}
fn insert_prepared(
    state: &mut LiveState,
    mut prepared: Prepared,
    source: TorrentSource,
    forced: Option<TorrentId>,
) -> Result<TorrentId> {
    if prepared
        .metadata
        .as_ref()
        .is_some_and(|metadata| metadata.private)
    {
        return Err(AppError::new(
            ErrorCode::UnsupportedCapability,
            "Private torrent transfer is unavailable until tracker-authorized peer admission is integrated",
        ));
    }
    let hashes = prepared.snapshot.hashes.expect("prepared hash");
    let existing = state
        .entries
        .iter()
        .find(|(_, e)| e.snapshot.hashes.is_some_and(|h| h.shares_alias(hashes)))
        .map(|(id, _)| *id);
    if let Some(id) = existing {
        if forced.is_some_and(|f| f != id) {
            return Err(AppError::new(
                ErrorCode::Integrity,
                "Conflicting persisted torrent aliases",
            ));
        }
        if let Some(metadata) = prepared.metadata {
            let entry = state.entries.get_mut(&id).expect("existing");
            if entry.metadata.is_none() {
                if state.metadata_bytes.saturating_add(metadata.raw.len())
                    > state.config.max_metadata_bytes
                {
                    return Err(AppError::new(
                        ErrorCode::ResourceLimit,
                        "Metadata budget exhausted",
                    ));
                }
                state.metadata_bytes += metadata.raw.len();
                prepared.snapshot.id = id;
                entry.snapshot = prepared.snapshot;
                entry.metadata = Some(metadata);
                entry.source = source;
            }
        }
        return Ok(id);
    }
    let id = forced.unwrap_or(prepared.snapshot.id);
    if state.entries.contains_key(&id) {
        return Err(AppError::new(ErrorCode::Integrity, "Torrent ID collision"));
    }
    let bytes = prepared.metadata.as_ref().map_or(0, |m| m.raw.len());
    if state.entries.len() >= state.config.max_torrents
        || state.metadata_bytes.saturating_add(bytes) > state.config.max_metadata_bytes
    {
        return Err(AppError::new(
            ErrorCode::ResourceLimit,
            "Torrent catalogue budget exhausted",
        ));
    }
    prepared.snapshot.id = id;
    state.revision = state.revision.next()?;
    prepared.snapshot.revision = state.revision;
    prepared.snapshot.download_rate = Presence::Present(0);
    prepared.snapshot.upload_rate = Presence::Present(0);
    prepared.snapshot.download_limit =
        effective_limit(RateLimit::Unlimited, state.session_download, state.revision);
    prepared.snapshot.upload_limit =
        effective_limit(RateLimit::Unlimited, state.session_upload, state.revision);
    state.metadata_bytes += bytes;
    state.entries.insert(
        id,
        LiveEntry {
            snapshot: prepared.snapshot,
            metadata: prepared.metadata,
            source,
            handle: None,
            peers: Vec::new(),
            limits: LimitsConfig::default(),
            selected_files: None,
            fetched_before: 0,
            uploaded_before: 0,
            storage_fault: Arc::new(Mutex::new(None)),
        },
    );
    Ok(id)
}
fn backend_error(error: anyhow::Error) -> AppError {
    backend_error_ref(&error)
}

pub(crate) fn backend_error_ref(error: &anyhow::Error) -> AppError {
    // Keep typed causes while refusing to forward arbitrary anyhow context:
    // upstream context can contain a tracker passkey, magnet or private path.
    for cause in error.chain() {
        if let Some(error) = cause.downcast_ref::<burstpeer_storage::StorageError>() {
            use burstpeer_storage::StorageError;
            return match error {
                StorageError::DiskFull {
                    available,
                    required,
                } => AppError::new(
                    ErrorCode::DiskFull,
                    format!(
                        "Destination has insufficient free space: {required} bytes required for new files, {available} bytes available. Choose another destination or free disk space."
                    ),
                ),
                StorageError::Io(error) => backend_io_error(error),
                StorageError::UnsafePath(_) => AppError::new(
                    ErrorCode::AccessDenied,
                    "Payload path was rejected: check reserved filenames, case collisions, links or reparse points; choose an ordinary destination folder.",
                ),
                StorageError::InvalidInput(_) => AppError::new(
                    ErrorCode::PathConflict,
                    "Existing payload layout or file length conflicts with this torrent. Existing files were not truncated; choose a different destination or inspect the existing files.",
                ),
                StorageError::Integrity(_) => AppError::new(
                    ErrorCode::Integrity,
                    "Payload file identity or length changed during access. Stop other programs modifying the destination and verify again.",
                ),
                StorageError::ResourceLimit(_) | StorageError::QuotaExceeded { .. } => {
                    AppError::new(
                        ErrorCode::ResourceLimit,
                        "Payload storage resource limit was exceeded.",
                    )
                }
                StorageError::Locked => AppError::new(
                    ErrorCode::PathConflict,
                    "Destination state is already in use by another process.",
                ),
                _ => AppError::new(
                    ErrorCode::CorruptStorage,
                    "Payload storage schema or revision conflict.",
                ),
            };
        }
        if let Some(error) = cause.downcast_ref::<std::io::Error>() {
            return backend_io_error(error);
        }
        if let Some(error) = cause.downcast_ref::<AppError>() {
            return error.clone();
        }
    }
    AppError::new(
        ErrorCode::Io,
        "Torrent engine operation failed without a typed operating-system cause. Check the destination and metadata; this error is not proof of a tracker or network failure.",
    )
}

fn backend_io_error(error: &std::io::Error) -> AppError {
    let os = error.raw_os_error();
    let (code, message) = match os {
        Some(39 | 112) if cfg!(windows) => (
            ErrorCode::DiskFull,
            "Destination disk is full. Free disk space or select another destination.",
        ),
        Some(32 | 33) if cfg!(windows) => (
            ErrorCode::PathConflict,
            "A destination file is locked by another process. Close the other program and retry.",
        ),
        Some(206) if cfg!(windows) => (
            ErrorCode::InvalidInput,
            "Destination path is too long. Select a shorter destination folder.",
        ),
        Some(223) if cfg!(windows) => (
            ErrorCode::InvalidInput,
            "A payload file exceeds the destination filesystem's file-size limit. Select a compatible filesystem.",
        ),
        Some(10013) if cfg!(windows) => (
            ErrorCode::NetworkConstraint,
            "The operating system denied the network operation. Check the application's network permissions.",
        ),
        _ => match error.kind() {
            std::io::ErrorKind::StorageFull => (
                ErrorCode::DiskFull,
                "Destination disk is full. Free disk space or select another destination.",
            ),
            std::io::ErrorKind::PermissionDenied => (
                ErrorCode::AccessDenied,
                "Access to the destination was denied. Check folder permissions or choose another destination.",
            ),
            std::io::ErrorKind::NotFound => (
                ErrorCode::NotFound,
                "A required destination file or folder was not found. Check that the selected drive is connected.",
            ),
            std::io::ErrorKind::AlreadyExists => (
                ErrorCode::PathConflict,
                "The destination already contains a conflicting file or folder.",
            ),
            std::io::ErrorKind::TimedOut => (
                ErrorCode::Timeout,
                "The engine I/O operation timed out. Check destination availability and network connectivity.",
            ),
            std::io::ErrorKind::InvalidInput | std::io::ErrorKind::InvalidData => (
                ErrorCode::InvalidInput,
                "The operating system rejected a file, path or I/O parameter. Check the destination filesystem and torrent filenames.",
            ),
            _ => (
                ErrorCode::Io,
                "Torrent engine I/O operation failed. Check destination availability and filesystem support.",
            ),
        },
    };
    AppError::new(
        code,
        match os {
            Some(number) => format!("{message} (OS error {number})"),
            None => message.to_owned(),
        },
    )
}

async fn recreate(
    shared: &Mutex<LiveState>,
    session: &Arc<Session>,
    options: &LiveOptions,
    entry: &mut LiveEntry,
    paused: bool,
) -> Result<()> {
    if let Ok(mut fault) = entry.storage_fault.lock() {
        *fault = None;
    }
    if entry
        .metadata
        .as_ref()
        .is_some_and(|metadata| metadata.ssl_certificate.is_some())
    {
        return Err(AppError::new(
            ErrorCode::UnsupportedCapability,
            "SSL torrent transfer is not integrated in this V1 engine",
        ));
    }
    if entry.snapshot.hashes.is_none_or(|h| h.v1().is_none()) {
        return Err(AppError::new(
            ErrorCode::UnsupportedCapability,
            "V2-only transfer is not integrated",
        ));
    }
    if let Some(handle) = entry.handle.take() {
        refresh_from_handle(entry, &handle);
        entry.fetched_before = entry.snapshot.downloaded_bytes;
        entry.uploaded_before = entry.snapshot.uploaded_bytes;
        session
            .delete(handle.id().into(), false)
            .await
            .map_err(backend_error)?;
    }
    // Resolve magnet metadata without constructing storage, then validate paths
    // before allowing the upstream engine to open/create any payload files.
    if let TorrentSource::Magnet(magnet) = &entry.source {
        let response = session
            .add_torrent(
                AddTorrent::from_url(magnet.clone()),
                Some(AddTorrentOptions {
                    list_only: true,
                    disable_trackers: !options.enable_trackers,
                    initial_peers: Some(entry.peers.clone()),
                    ..Default::default()
                }),
            )
            .await
            .map_err(|error| {
                if entry.peers.is_empty() && !options.enable_trackers && !options.enable_dht && !options.enable_lsd {
                    AppError::new(ErrorCode::InvalidState, "Magnet metadata unavailable with discovery disabled. Add a reachable peer or enable discovery, then retry.")
                } else {
                    backend_error(error)
                }
            })?;
        let AddTorrentResponse::ListOnly(resolved) = response else {
            return Err(AppError::new(
                ErrorCode::Internal,
                "Magnet preflight returned a managed torrent",
            ));
        };
        let parsed = Arc::new(
            parse_metainfo(&resolved.torrent_bytes, Limits::default()).map_err(|_| {
                AppError::new(
                    ErrorCode::Integrity,
                    "Resolved torrent metadata failed validation",
                )
            })?,
        );
        if parsed.private {
            return Err(AppError::new(
                ErrorCode::UnsupportedCapability,
                "Private torrent transfer requires tracker-authorized peer admission",
            ));
        }
        if parsed.ssl_certificate.is_some() {
            return Err(AppError::new(
                ErrorCode::UnsupportedCapability,
                "SSL torrent transfer is not integrated in this V1 engine",
            ));
        }
        {
            let state = lock(shared)?;
            let previous = entry.metadata.as_ref().map_or(0, |m| m.raw.len());
            if state
                .metadata_bytes
                .saturating_sub(previous)
                .saturating_add(parsed.raw.len())
                > state.config.max_metadata_bytes
            {
                return Err(AppError::new(
                    ErrorCode::ResourceLimit,
                    "Resolved magnet exceeds the catalogue metadata budget",
                ));
            }
        }
        if !entry
            .snapshot
            .hashes
            .is_some_and(|h| h.v1().map(|h| h.0) == parsed.info_hash_v1)
        {
            return Err(AppError::new(
                ErrorCode::Integrity,
                "Resolved magnet identity mismatch",
            ));
        }
        for peer in resolved.seen_peers {
            if entry.peers.len() < 1000 && !entry.peers.contains(&peer) {
                entry.peers.push(peer);
            }
        }
        entry.source = TorrentSource::Bytes(parsed.raw.clone());
        entry.metadata = Some(parsed);
    }
    // Use the immutable bytes validated on import, even if a source file changes.
    let source = if let Some(metadata) = &entry.metadata {
        AddTorrent::from_bytes(metadata.raw.clone())
    } else {
        match &entry.source {
            TorrentSource::Bytes(b) => AddTorrent::from_bytes(b.clone()),
            TorrentSource::Magnet(_) => unreachable!("resolved preflight"),
            TorrentSource::File(path) => AddTorrent::from_bytes(std::fs::read(path)?),
            TorrentSource::Url(_) => return Err(unsupported()),
        }
    };
    let handle = session
        .add_torrent(
            source,
            Some(AddTorrentOptions {
                paused,
                overwrite: true,
                output_folder: Some(
                    entry
                        .snapshot
                        .download_dir
                        .to_str()
                        .ok_or_else(|| {
                            AppError::new(ErrorCode::InvalidInput, "Download path is not Unicode")
                        })?
                        .into(),
                ),
                disable_trackers: !options.enable_trackers,
                initial_peers: Some(entry.peers.clone()),
                ratelimits: entry.limits,
                storage_factory: Some(
                    crate::live_storage::CheckedStorageFactory(
                        entry.snapshot.download_dir.clone(),
                        entry.storage_fault.clone(),
                    )
                    .boxed(),
                ),
                only_files: entry.selected_files.as_ref().map(|files| {
                    files
                        .iter()
                        .enumerate()
                        .filter_map(|(i, selected)| selected.then_some(i))
                        .collect()
                }),
                ..Default::default()
            }),
        )
        .await
        .map_err(backend_error)?
        .into_handle()
        .ok_or_else(not_found)?;
    if let Some(metadata) = handle.metadata.load_full() {
        // Validate resolved magnet paths with the application's Windows metadata validator.
        let parsed = Arc::new(
            parse_metainfo(&metadata.torrent_bytes, Limits::default()).map_err(|_| {
                AppError::new(
                    ErrorCode::Integrity,
                    "Resolved torrent metadata failed validation",
                )
            })?,
        );
        entry.source = TorrentSource::Bytes(parsed.raw.clone());
        entry.snapshot.name = parsed.name.clone();
        entry.snapshot.total_bytes = parsed.total_length;
        entry.snapshot.selected_bytes = parsed
            .files
            .iter()
            .enumerate()
            .filter(|(i, f)| !f.padding && entry.selected_files.as_ref().is_none_or(|s| s[*i]))
            .map(|(_, f)| f.length)
            .sum();
        entry.snapshot.metadata_revision = Some(Revision(1));
        entry.snapshot.private = Presence::Present(parsed.private);
        entry.metadata = Some(parsed);
    }
    entry.handle = Some(handle);
    entry.snapshot.lifecycle = Lifecycle::Checking;
    entry.snapshot.verified_bytes = 0;
    entry.snapshot.selected_verified_bytes = 0;
    Ok(())
}

async fn run_live_command(
    shared: &Mutex<LiveState>,
    session: &Arc<Session>,
    options: &LiveOptions,
    envelope: &CommandEnvelope,
) -> Result<Option<TorrentId>> {
    {
        let state = lock(shared)?;
        if envelope
            .expected_revision
            .is_some_and(|r| r != state.revision)
        {
            return Err(AppError::new(
                ErrorCode::RevisionConflict,
                "Engine revision changed",
            ));
        }
    }
    if matches!(envelope.command, Command::CancelOperation { .. }) {
        return Ok(None);
    }
    if let Command::AddTorrent {
        source,
        download_dir,
        start,
    } = &envelope.command
    {
        let prepared = prepare_torrent(source, download_dir)?.ok_or_else(not_found)?;
        let id = {
            let mut state = lock(shared)?;
            insert_prepared(&mut state, prepared, source.clone(), None)?
        };
        if !start {
            return Ok(Some(id));
        }
        let mut entry = lock(shared)?
            .entries
            .get(&id)
            .cloned()
            .ok_or_else(not_found)?;
        if let Err(error) = run_entry_command(
            shared,
            session,
            options,
            id,
            &mut entry,
            &Command::Start { torrent_id: id },
        )
        .await
        {
            entry.snapshot.error = Some(error.clone());
            entry.snapshot.lifecycle = Lifecycle::RecoverableError;
            lock(shared)?.entries.insert(id, entry);
            return Err(error);
        }
        entry.snapshot.intent = RunIntent::Running;
        let mut state = lock(shared)?;
        let previous_bytes = state
            .entries
            .get(&id)
            .and_then(|e| e.metadata.as_ref())
            .map_or(0, |m| m.raw.len());
        let updated_bytes = entry.metadata.as_ref().map_or(0, |m| m.raw.len());
        state.metadata_bytes = state
            .metadata_bytes
            .saturating_sub(previous_bytes)
            .saturating_add(updated_bytes);
        state.revision = state.revision.next()?;
        entry.snapshot.revision = state.revision;
        state.entries.insert(id, entry);
        return Ok(Some(id));
    }
    if let Command::SetRateLimits {
        scope: Scope::Session,
        download,
        upload,
    } = &envelope.command
    {
        let limits = limit_config(*download, *upload)?;
        session.ratelimits.set_download_bps(limits.download_bps);
        session.ratelimits.set_upload_bps(limits.upload_bps);
        let mut state = lock(shared)?;
        state.session_download = *download;
        state.session_upload = *upload;
        state.revision = state.revision.next()?;
        let revision = state.revision;
        for entry in state.entries.values_mut() {
            entry.snapshot.revision = revision;
            entry.snapshot.download_limit =
                effective_limit(entry.snapshot.download_limit.requested, *download, revision);
            entry.snapshot.upload_limit =
                effective_limit(entry.snapshot.upload_limit.requested, *upload, revision);
        }
        return Ok(None);
    }
    let id = match &envelope.command {
        Command::SetRateLimits {
            scope: Scope::Torrent(id),
            ..
        } => *id,
        _ => command_torrent(&envelope.command).ok_or_else(not_found)?,
    };
    let mut entry = lock(shared)?
        .entries
        .get(&id)
        .cloned()
        .ok_or_else(not_found)?;
    let result =
        run_entry_command(shared, session, options, id, &mut entry, &envelope.command).await;
    if matches!(result, Ok(true)) {
        let mut state = lock(shared)?;
        state.entries.remove(&id);
        state.metadata_bytes = state
            .metadata_bytes
            .saturating_sub(entry.metadata.as_ref().map_or(0, |m| m.raw.len()));
        state.revision = state.revision.next()?;
        return Ok(Some(id));
    }
    refresh_entry(&mut entry);
    if let Err(error) = &result {
        if matches!(
            error.code,
            ErrorCode::Io | ErrorCode::Integrity | ErrorCode::NetworkConstraint
        ) {
            entry.snapshot.error = Some(error.clone());
            entry.snapshot.lifecycle = Lifecycle::RecoverableError;
        }
    }
    let mut state = lock(shared)?;
    state.revision = state.revision.next()?;
    entry.snapshot.revision = state.revision;
    entry.snapshot.download_limit.revision = state.revision;
    entry.snapshot.upload_limit.revision = state.revision;
    let metadata_bytes = entry.metadata.as_ref().map_or(0, |m| m.raw.len());
    let old_metadata_bytes = state
        .entries
        .get(&id)
        .and_then(|e| e.metadata.as_ref())
        .map_or(0, |m| m.raw.len());
    state.metadata_bytes = state
        .metadata_bytes
        .saturating_sub(old_metadata_bytes)
        .saturating_add(metadata_bytes);
    state.entries.insert(id, entry);
    result.map(|_| Some(id))
}
async fn run_entry_command(
    shared: &Mutex<LiveState>,
    session: &Arc<Session>,
    options: &LiveOptions,
    id: TorrentId,
    entry: &mut LiveEntry,
    command: &Command,
) -> Result<bool> {
    match command {
        Command::Start { .. } => {
            refresh_entry(entry);
            if options.defer_payload_start {
                recreate(shared, session, options, entry, true).await?;
            } else if let Some(handle) = &entry.handle {
                if handle.is_paused() {
                    entry.fetched_before = entry.snapshot.downloaded_bytes;
                    entry.uploaded_before = entry.snapshot.uploaded_bytes;
                    session.unpause(handle).await.map_err(backend_error)?;
                } else if matches!(handle.stats().state, TorrentStatsState::Error) {
                    recreate(shared, session, options, entry, false).await?;
                }
            } else {
                recreate(shared, session, options, entry, false).await?;
            }
            entry.snapshot.intent = RunIntent::Running;
        }
        Command::Stop { .. } => {
            refresh_entry(entry);
            if let Some(h) = &entry.handle {
                if !h.is_paused() {
                    session.pause(h).await.map_err(backend_error)?;
                }
                // Initialization can still be checking files after pause was requested.
                // Do not report Stop completed until that work has settled.
                h.wait_until_initialized().await.map_err(backend_error)?;
            }
            entry.snapshot.intent = RunIntent::Stopped;
            entry.snapshot.lifecycle = Lifecycle::Stopped;
            entry.snapshot.activity = Activity::Idle;
        }
        Command::Reannounce { .. } => {
            if !options.enable_trackers
                || entry
                    .metadata
                    .as_ref()
                    .is_none_or(|m| m.trackers.is_empty())
            {
                return Err(AppError::new(
                    ErrorCode::InvalidState,
                    "Nessun tracker abilitato per questo torrent",
                ));
            }
            let handle = entry.handle.as_ref().ok_or_else(|| {
                AppError::new(
                    ErrorCode::InvalidState,
                    "Avvia il torrent prima di riannunciarlo",
                )
            })?;
            if handle.is_paused() || entry.snapshot.intent != RunIntent::Running {
                return Err(AppError::new(
                    ErrorCode::InvalidState,
                    "Riannuncio disponibile per torrent avviati",
                ));
            }
            // librqbit recreates its tracker stream on unpause and announces immediately.
            // This preserves storage/verified pieces but reconnects the active peers.
            refresh_from_handle(entry, &handle.clone());
            entry.fetched_before = entry.snapshot.downloaded_bytes;
            entry.uploaded_before = entry.snapshot.uploaded_bytes;
            let handle = entry.handle.as_ref().expect("existing handle");
            session.pause(handle).await.map_err(backend_error)?;
            session.unpause(handle).await.map_err(backend_error)?;
        }
        Command::Recheck { .. } => {
            let running = entry.snapshot.intent == RunIntent::Running;
            recreate(shared, session, options, entry, true).await?;
            // Publish checking state and retain the handle while verification runs.
            lock(shared)?.entries.insert(id, entry.clone());
            let handle = entry.handle.as_ref().expect("recreated");
            handle
                .wait_until_initialized()
                .await
                .map_err(backend_error)?;
            if running {
                session.unpause(handle).await.map_err(backend_error)?;
            }
        }
        Command::Remove {
            delete_data: false, ..
        } => {
            if let Some(handle) = &entry.handle {
                session
                    .delete(handle.id().into(), false)
                    .await
                    .map_err(backend_error)?;
            }
            return Ok(true);
        }
        Command::AddPeer {
            endpoint: PeerEndpoint::Ip(peer),
            ..
        } => {
            if !entry.peers.contains(peer) {
                if entry.peers.len() >= 1000 {
                    return Err(AppError::new(
                        ErrorCode::ResourceLimit,
                        "Explicit peer list full",
                    ));
                }
                entry.peers.push(*peer);
            }
            if entry.snapshot.intent == RunIntent::Running {
                recreate(shared, session, options, entry, false).await?;
            }
        }
        Command::SetRateLimits {
            download, upload, ..
        } => {
            entry.limits = limit_config(*download, *upload)?;
            {
                let state = lock(shared)?;
                entry.snapshot.download_limit =
                    effective_limit(*download, state.session_download, state.revision);
                entry.snapshot.upload_limit =
                    effective_limit(*upload, state.session_upload, state.revision);
            }
            if entry.handle.is_some() {
                let paused = entry.snapshot.intent == RunIntent::Stopped;
                recreate(shared, session, options, entry, paused).await?;
            }
        }
        Command::SetFileSelection {
            metadata_revision,
            files,
            ..
        } => {
            let metadata = entry.metadata.as_ref().ok_or_else(|| {
                AppError::new(
                    ErrorCode::MetadataMissing,
                    "Resolve metadata before selecting files",
                )
            })?;
            if entry.snapshot.metadata_revision != Some(*metadata_revision) {
                return Err(AppError::new(
                    ErrorCode::RevisionConflict,
                    "File selection metadata revision changed",
                ));
            }
            let mut selected = entry
                .selected_files
                .clone()
                .unwrap_or_else(|| vec![true; metadata.files.len()]);
            let mut seen = std::collections::BTreeSet::new();
            for file in files {
                let index = file.index as usize;
                if index >= selected.len() || !seen.insert(index) {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "Invalid or repeated file selection index",
                    ));
                }
                selected[index] = file.selected && file.priority != Priority::Skip;
            }
            entry.snapshot.selected_bytes = metadata
                .files
                .iter()
                .enumerate()
                .filter(|(i, f)| selected[*i] && !f.padding)
                .map(|(_, f)| f.length)
                .sum();
            entry.selected_files = Some(selected);
            if entry.handle.is_some() {
                recreate(
                    shared,
                    session,
                    options,
                    entry,
                    entry.snapshot.intent == RunIntent::Stopped,
                )
                .await?;
            }
        }
        _ => return Err(unsupported()),
    }
    Ok(false)
}

/// Upstream exposes endpoints and cumulative payload counters only for live peers.
/// Missing wire flags remain absent; they must never be rendered as false.
fn snapshot_live_peers(state: &mut LiveState, now: Instant) -> Vec<PeerSnapshot> {
    const MAX_PEERS: usize = 4096;
    let mut raw = Vec::new();
    for (torrent_id, entry) in &state.entries {
        let Some(live) = entry.handle.as_ref().and_then(|handle| handle.live()) else {
            continue;
        };
        for (endpoint, stats) in live.per_peer_stats_snapshot(Default::default()).peers {
            let Ok(endpoint) = endpoint.parse::<SocketAddr>() else {
                continue;
            };
            if raw.len() == MAX_PEERS {
                break;
            }
            raw.push(RawPeer {
                torrent_id: *torrent_id,
                endpoint,
                connection_count: (
                    stats.counters.incoming_connections,
                    stats.counters.connections,
                ),
                client: stats.client_name,
                downloaded: stats.counters.fetched_bytes,
                uploaded: stats.counters.uploaded_bytes,
                transport: if stats
                    .conn_kind
                    .is_some_and(|kind| kind.to_string() == "uTP")
                {
                    Transport::Utp
                } else {
                    Transport::Tcp
                },
                // The upstream snapshot does not report discovery provenance;
                // entry.peers can also contain peers learned during metadata fetch.
                source: DiscoverySource::Unknown,
            });
        }
        if raw.len() == MAX_PEERS {
            break;
        }
    }
    record_peer_samples(state, raw, now)
}

fn record_peer_samples(
    state: &mut LiveState,
    raw: Vec<RawPeer>,
    now: Instant,
) -> Vec<PeerSnapshot> {
    let connected: std::collections::BTreeSet<_> =
        raw.iter().map(|p| (p.torrent_id, p.endpoint)).collect();
    state.peer_samples.retain(|key, _| connected.contains(key));
    raw.into_iter()
        .map(|peer| {
            let key = (peer.torrent_id, peer.endpoint);
            if state
                .peer_samples
                .get(&key)
                .is_some_and(|previous| previous.connection_count != peer.connection_count)
            {
                state.peer_samples.remove(&key);
            }
            let sample = state.peer_samples.entry(key).or_insert_with(|| {
                let id = ConnectionId(state.next_connection);
                state.next_connection = state.next_connection.saturating_add(1);
                PeerSample {
                    id,
                    connection_count: peer.connection_count,
                    at: now,
                    downloaded: peer.downloaded,
                    uploaded: peer.uploaded,
                    download_rate: Presence::Absent(AbsenceReason::Pending),
                    upload_rate: Presence::Absent(AbsenceReason::Pending),
                }
            });
            let elapsed = now.saturating_duration_since(sample.at);
            // Multiple desktop/detail reads in one sampling interval reuse the last
            // measured rate instead of producing unstable near-zero-time estimates.
            if elapsed >= Duration::from_millis(250) {
                sample.download_rate = Presence::Present(
                    (peer.downloaded.saturating_sub(sample.downloaded) as f64
                        / elapsed.as_secs_f64()) as u64,
                );
                sample.upload_rate = Presence::Present(
                    (peer.uploaded.saturating_sub(sample.uploaded) as f64 / elapsed.as_secs_f64())
                        as u64,
                );
                sample.downloaded = peer.downloaded;
                sample.uploaded = peer.uploaded;
                sample.at = now;
            }
            PeerSnapshot {
                connection_id: sample.id,
                torrent_id: peer.torrent_id,
                session_generation: state.config.generation,
                revision: state.revision,
                endpoint: PeerEndpoint::Ip(peer.endpoint),
                transport: peer.transport,
                source: peer.source,
                client: peer
                    .client
                    .map(Presence::Present)
                    .unwrap_or(Presence::Absent(AbsenceReason::NotAvailable)),
                download_rate: sample.download_rate.clone(),
                upload_rate: sample.upload_rate.clone(),
                downloaded_bytes: peer.downloaded,
                uploaded_bytes: peer.uploaded,
                am_choking: Presence::Absent(AbsenceReason::NotCollected),
                peer_choking: Presence::Absent(AbsenceReason::NotCollected),
                am_interested: Presence::Absent(AbsenceReason::NotCollected),
                peer_interested: Presence::Absent(AbsenceReason::NotCollected),
                pending_requests: Presence::Absent(AbsenceReason::NotCollected),
                queued_bytes: Presence::Absent(AbsenceReason::NotCollected),
            }
        })
        .collect()
}

fn refresh_entry(entry: &mut LiveEntry) {
    if let Some(handle) = entry.handle.clone() {
        refresh_from_handle(entry, &handle);
    }
}
fn refresh_from_handle(entry: &mut LiveEntry, handle: &ManagedTorrent) {
    let stats = handle.stats();
    let verified = if matches!(
        stats.state,
        TorrentStatsState::Initializing { .. } | TorrentStatsState::Error
    ) {
        0
    } else {
        stats.progress_bytes
    };
    entry.snapshot.verified_bytes = entry.metadata.as_ref().map_or(verified, |metadata| {
        metadata
            .files
            .iter()
            .enumerate()
            .filter(|(_, file)| !file.padding)
            .map(|(i, file)| {
                stats
                    .file_progress
                    .get(i)
                    .copied()
                    .unwrap_or(0)
                    .min(file.length)
            })
            .sum()
    });
    entry.snapshot.selected_verified_bytes = entry.metadata.as_ref().map_or(verified, |metadata| {
        metadata
            .files
            .iter()
            .enumerate()
            .filter(|(i, file)| {
                !file.padding && entry.selected_files.as_ref().is_none_or(|s| s[*i])
            })
            .map(|(i, file)| {
                stats
                    .file_progress
                    .get(i)
                    .copied()
                    .unwrap_or(0)
                    .min(file.length)
            })
            .sum()
    });
    entry.snapshot.uploaded_bytes = entry
        .snapshot
        .uploaded_bytes
        .max(entry.uploaded_before.saturating_add(stats.uploaded_bytes));
    entry.snapshot.error = stats.error.map(|_| {
        entry.storage_fault.lock().ok().and_then(|fault| fault.clone()).unwrap_or_else(|| AppError::new(
            ErrorCode::Io,
            "Torrent engine reported an I/O or protocol error without a typed storage cause",
        ))
    });
    match stats.state {
        TorrentStatsState::Initializing { .. } => {
            entry.snapshot.lifecycle = Lifecycle::Checking;
            entry.snapshot.activity = Activity::Idle;
        }
        TorrentStatsState::Paused => {
            entry.snapshot.lifecycle = Lifecycle::Stopped;
            entry.snapshot.activity = Activity::Idle;
        }
        TorrentStatsState::Error => {
            entry.snapshot.lifecycle = Lifecycle::RecoverableError;
            entry.snapshot.activity = Activity::Idle;
        }
        TorrentStatsState::Live => {
            entry.snapshot.lifecycle = Lifecycle::Active;
            entry.snapshot.activity = if stats.finished {
                Activity::Seeding
            } else {
                Activity::Downloading
            };
        }
    }
    if let Some(live) = stats.live {
        entry.snapshot.downloaded_bytes = entry.snapshot.downloaded_bytes.max(
            entry
                .fetched_before
                .saturating_add(live.snapshot.fetched_bytes),
        );
        entry.snapshot.connected_peers = live.snapshot.peer_stats.live;
        entry.snapshot.download_rate = Presence::Present(live.download_speed.as_bytes());
        entry.snapshot.upload_rate = Presence::Present(live.upload_speed.as_bytes());
    } else {
        entry.snapshot.connected_peers = 0;
        entry.snapshot.download_rate = Presence::Present(0);
        entry.snapshot.upload_rate = Presence::Present(0);
    }
}
fn finish(
    shared: &Mutex<LiveState>,
    id: OperationId,
    envelope: CommandEnvelope,
    result: Result<Option<TorrentId>>,
) {
    let Ok(mut state) = shared.lock() else { return };
    state.queued_bytes = state
        .queued_bytes
        .saturating_sub(command_bytes(&envelope.command));
    state.reserved_events = state.reserved_events.saturating_sub(2);
    let revision = state.revision;
    let Some(operation) = state.operations.get_mut(&id) else {
        return;
    };
    operation.torrent_id = result
        .as_ref()
        .ok()
        .copied()
        .flatten()
        .or(operation.torrent_id);
    operation.state = match result {
        Ok(_) => OperationState::Succeeded,
        Err(e) if e.code == ErrorCode::Cancelled => OperationState::Cancelled,
        Err(e) => OperationState::Failed(e),
    };
    operation.cancellable = false;
    operation.completed_units = u64::from(operation.state == OperationState::Succeeded);
    operation.applied_revision = Some(revision);
    let operation = operation.clone();
    if let Some(torrent) = operation
        .torrent_id
        .and_then(|id| state.entries.get(&id).map(|e| e.snapshot.clone()))
    {
        emit_live(
            &mut state,
            envelope.request_id,
            id,
            Event::TorrentChanged(torrent),
        );
    } else {
        emit_live(
            &mut state,
            envelope.request_id,
            id,
            Event::SnapshotInvalidated,
        );
    }
    emit_live(
        &mut state,
        envelope.request_id,
        id,
        Event::OperationChanged(operation),
    );
}
fn emit_live(
    state: &mut LiveState,
    request_id: RequestId,
    operation_id: OperationId,
    event: Event,
) {
    state.sequence = state.sequence.saturating_add(1);
    state.events.push_back(EventEnvelope {
        schema_version: SCHEMA_VERSION,
        session_id: state.config.session_id,
        generation: state.config.generation,
        sequence: state.sequence,
        revision: state.revision,
        request_id: Some(request_id),
        operation_id: Some(operation_id),
        created_at: UtcMillis::now().unwrap_or_default(),
        event,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_samples_keep_connection_identity_rates_and_remove_stale_endpoints() {
        let mut state = LiveState {
            config: EngineConfig::default(),
            revision: Revision(0),
            sequence: 0,
            next_operation: 1,
            entries: BTreeMap::new(),
            operations: BTreeMap::new(),
            requests: BTreeMap::new(),
            request_order: VecDeque::new(),
            cancelled: Default::default(),
            events: VecDeque::new(),
            reserved_events: 0,
            queued_bytes: 0,
            metadata_bytes: 0,
            closed: false,
            terminated: false,
            session_download: RateLimit::Unlimited,
            session_upload: RateLimit::Unlimited,
            peer_samples: BTreeMap::new(),
            next_connection: 1,
        };
        let raw = |downloaded, connections| RawPeer {
            torrent_id: TorrentId(7),
            endpoint: "127.0.0.1:12345".parse().unwrap(),
            connection_count: (0, connections),
            client: Some("fixture-peer".into()),
            downloaded,
            uploaded: 100,
            transport: Transport::Tcp,
            source: DiscoverySource::Manual,
        };
        let now = Instant::now();
        let first = record_peer_samples(&mut state, vec![raw(100, 1)], now).remove(0);
        assert_eq!(
            first.download_rate,
            Presence::Absent(AbsenceReason::Pending)
        );
        let second =
            record_peer_samples(&mut state, vec![raw(1100, 1)], now + Duration::from_secs(2))
                .remove(0);
        assert_eq!(first.connection_id, second.connection_id);
        assert_eq!(second.download_rate, Presence::Present(500));
        assert_eq!(
            second.peer_choking,
            Presence::Absent(AbsenceReason::NotCollected)
        );
        let reconnected =
            record_peer_samples(&mut state, vec![raw(1100, 2)], now + Duration::from_secs(3))
                .remove(0);
        assert_ne!(second.connection_id, reconnected.connection_id);
        assert!(record_peer_samples(&mut state, vec![], now + Duration::from_secs(4)).is_empty());
        assert!(state.peer_samples.is_empty());
        let after_gap =
            record_peer_samples(&mut state, vec![raw(0, 2)], now + Duration::from_secs(5))
                .remove(0);
        assert_ne!(reconnected.connection_id, after_gap.connection_id);
    }

    #[test]
    #[cfg(windows)]
    fn typed_errors_keep_actionable_cause_without_tracker_secrets() {
        use anyhow::Context;
        let error = Err::<(), _>(std::io::Error::from_raw_os_error(112))
            .context("https://tracker.invalid/secret-passkey/announce?token=private")
            .unwrap_err();
        let diagnostic = backend_error(error);
        assert_eq!(diagnostic.code, ErrorCode::DiskFull);
        assert!(diagnostic.message.contains("OS error 112"));
        assert!(!diagnostic.message.contains("secret"));
        assert!(!diagnostic.message.contains("tracker.invalid"));
        let diagnostic = backend_error(
            anyhow::Error::new(burstpeer_storage::StorageError::DiskFull {
                available: 10,
                required: 100,
            })
            .context("private local path"),
        );
        assert_eq!(diagnostic.code, ErrorCode::DiskFull);
        assert!(diagnostic.message.contains("100 bytes required"));
        assert!(diagnostic.message.contains("10 bytes available"));
        assert!(!diagnostic.message.contains("private"));
        let diagnostic = backend_error(anyhow::Error::new(burstpeer_storage::StorageError::Io(
            std::io::Error::from_raw_os_error(5),
        )));
        assert_eq!(diagnostic.code, ErrorCode::AccessDenied);
        let diagnostic =
            backend_error(anyhow::anyhow!("Unknown at https://tracker.invalid/secret"));
        assert!(!diagnostic.message.contains("tracker.invalid"));
    }

    #[test]
    fn limiter_matches_upstream_block_and_bucket_constraints() {
        for rate in [16_384, 524_288, u32::MAX as u64] {
            let config = limit_config(
                RateLimit::limited(rate, rate).unwrap(),
                RateLimit::Unlimited,
            )
            .unwrap();
            assert_eq!(config.download_bps.unwrap().get() as u64, rate);
            assert_eq!(config.upload_bps, None);
        }
        for rate in [
            RateLimit::Blocked,
            RateLimit::limited(1024, 1024).unwrap(),
            RateLimit::limited(524_288, 262_144).unwrap(),
            RateLimit::limited(u32::MAX as u64 + 1, u32::MAX as u64 + 1).unwrap(),
        ] {
            assert_eq!(
                limit_config(rate, RateLimit::Unlimited).unwrap_err().code,
                ErrorCode::UnsupportedCapability
            );
        }
    }

    #[test]
    fn effective_rate_reports_the_tighter_session_or_torrent_ceiling() {
        let session = RateLimit::limited(524_288, 524_288).unwrap();
        let torrent = RateLimit::limited(262_144, 262_144).unwrap();
        assert_eq!(
            effective_limit(torrent, session, Revision(8)).effective,
            torrent
        );
        assert_eq!(
            effective_limit(RateLimit::Unlimited, session, Revision(8)).effective,
            session
        );
        assert_eq!(
            effective_limit(session, torrent, Revision(8)).effective,
            torrent
        );
    }
}
