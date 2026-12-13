//! Offline metadata/catalogue adapter with truthful capabilities.
//!
//! The pinned librqbit candidate cannot currently be resolved in this build
//! environment. This adapter does not transfer payload or simulate connected
//! peers. Network commands fail explicitly while metadata work is real.
#![forbid(unsafe_code)]

mod live;
mod live_storage;
pub use live::{LiveEngine, LiveOptions};

use burstpeer_contracts::*;
use burstpeer_protocol_v2::{Limits, Metainfo, hash::sha256, parse_magnet, parse_metainfo};
use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::Read;
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const CANDIDATE_COMMIT: &str = "f23bacdddcc5318caa813418b8eb1b1d7307faaa";
pub const BACKEND_BLOCK_REASON: &str = "Torrent transfer backend is not integrated: pinned Rust engine/dependencies could not be resolved and socket tests are blocked";

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub session_id: SessionId,
    pub generation: u64,
    pub command_capacity: usize,
    pub event_capacity: usize,
    pub history_capacity: usize,
    pub max_torrents: usize,
    /// Bounds raw metadata retained in the catalogue, not total process RSS.
    pub max_metadata_bytes: usize,
    pub command_bytes_capacity: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(1);
        Self {
            session_id: SessionId(nanos ^ (u128::from(std::process::id()) << 64)),
            generation: 1,
            command_capacity: 64,
            event_capacity: 1024,
            history_capacity: 2048,
            max_torrents: 10_000,
            max_metadata_bytes: 256 * 1024 * 1024,
            command_bytes_capacity: 64 * 1024 * 1024,
        }
    }
}

struct Entry {
    snapshot: TorrentSnapshot,
    metadata: Option<Arc<Metainfo>>,
}
struct Remembered {
    fingerprint: [u8; 32],
    expected_revision: Option<Revision>,
    operation_id: OperationId,
}
struct State {
    config: EngineConfig,
    revision: Revision,
    sequence: u64,
    next_operation: u128,
    torrents: BTreeMap<TorrentId, Entry>,
    operations: BTreeMap<OperationId, OperationSnapshot>,
    requests: BTreeMap<RequestId, Remembered>,
    request_order: VecDeque<RequestId>,
    events: VecDeque<EventEnvelope>,
    reserved_events: usize,
    queued_bytes: usize,
    metadata_bytes: usize,
    closed: bool,
}

enum Work {
    Command(OperationId, Box<CommandEnvelope>),
    PreviewMagnet(
        String,
        mpsc::SyncSender<Result<(Vec<u8>, Vec<std::net::SocketAddr>)>>,
    ),
    Shutdown,
}

pub struct OfflineEngine {
    state: Arc<Mutex<State>>,
    sender: mpsc::SyncSender<Work>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl OfflineEngine {
    pub fn new(config: EngineConfig) -> Result<Self> {
        if config.command_capacity == 0
            || config.event_capacity < 2
            || config.history_capacity < config.command_capacity
            || config.max_torrents == 0
            || config.generation == 0
            || config.max_metadata_bytes == 0
            || config.command_bytes_capacity == 0
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Invalid engine queue, history, generation or torrent limits",
            ));
        }
        let (sender, receiver) = mpsc::sync_channel(config.command_capacity);
        let state = Arc::new(Mutex::new(State {
            config,
            revision: Revision(0),
            sequence: 0,
            next_operation: 1,
            torrents: BTreeMap::new(),
            operations: BTreeMap::new(),
            requests: BTreeMap::new(),
            request_order: VecDeque::new(),
            events: VecDeque::new(),
            reserved_events: 0,
            queued_bytes: 0,
            metadata_bytes: 0,
            closed: false,
        }));
        let shared = Arc::clone(&state);
        let worker = thread::Builder::new()
            .name("burstpeer-metadata".into())
            .spawn(move || {
                while let Ok(work) = receiver.recv() {
                    match work {
                        Work::Shutdown => break,
                        Work::PreviewMagnet(_, reply) => {
                            let _ = reply.send(Err(unsupported()));
                        }
                        Work::Command(id, envelope) => run_command(&shared, id, *envelope),
                    }
                }
            })?;
        Ok(Self {
            state,
            sender,
            worker: Mutex::new(Some(worker)),
        })
    }

    /// Validated immutable metadata for an imported file. A magnet without a
    /// backend has no metadata and returns MetadataMissing.
    pub fn metadata(&self, id: TorrentId) -> Result<Arc<Metainfo>> {
        let state = lock(&self.state)?;
        state
            .torrents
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

    /// Restore a persisted application ID before the first submitted command.
    /// Full hash aliases are revalidated from actual metadata; neither hash
    /// truncation nor a new primary identity can silently rename an entry.
    pub fn restore_entry(
        &self,
        id: TorrentId,
        source: TorrentSource,
        download_dir: std::path::PathBuf,
    ) -> Result<()> {
        let mut prepared = prepare_torrent(&source, &download_dir)?.ok_or_else(|| {
            AppError::new(ErrorCode::Internal, "Prepared restore metadata is missing")
        })?;
        prepared.snapshot.id = id;
        let mut state = lock(&self.state)?;
        if state.closed || !state.operations.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidState,
                "Restore is allowed only before the first submitted command",
            ));
        }
        let hashes = prepared.snapshot.hashes.expect("prepared identity");
        if state.torrents.iter().any(|(existing_id, entry)| {
            *existing_id != id
                && entry
                    .snapshot
                    .hashes
                    .is_some_and(|h| h.shares_alias(hashes))
        }) {
            return Err(AppError::new(
                ErrorCode::Integrity,
                "Persisted torrent ID conflicts with an existing full hash alias",
            ));
        }
        let envelope = CommandEnvelope::new(
            RequestId(0),
            Command::AddTorrent {
                source,
                download_dir,
                start: false,
            },
        )?;
        apply(&mut state, &envelope, Some(prepared))?;
        Ok(())
    }

    pub fn capabilities() -> Vec<Capability> {
        let mut result = Vec::new();
        for name in [
            "metadata.inspect.v1",
            "metadata.inspect.v2",
            "metadata.inspect.hybrid",
            "magnet.parse",
            "catalogue.add",
            "catalogue.remove",
            "catalogue.stop",
            "events.operations.bounded",
        ] {
            result.push(Capability {
                name: name.into(),
                version: 1,
                state: CapabilityState::Available,
                scopes: vec![Scope::Session],
                apply_mode: ApplyMode::Live,
                limitations: if name.starts_with("metadata") {
                    vec!["Metadata validation does not imply network transfer support".into()]
                } else {
                    Vec::new()
                },
            });
        }
        for name in [
            "torrent.download",
            "torrent.upload",
            "torrent.resume",
            "torrent.recheck",
            "discovery.dht",
            "discovery.pex",
            "discovery.lsd",
            "tracker.client",
            "torrent.i2p",
            "torrent.ssl",
            "tracker.server",
            "peer.telemetry.live",
            "payload.rate_limits",
        ] {
            result.push(Capability {
                name: name.into(),
                version: 1,
                state: CapabilityState::Blocked,
                scopes: vec![Scope::Session],
                apply_mode: ApplyMode::RestartSession,
                limitations: vec![BACKEND_BLOCK_REASON.into()],
            });
        }
        result
    }
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>> {
    mutex
        .lock()
        .map_err(|_| AppError::new(ErrorCode::Internal, "Engine state lock was poisoned"))
}
fn not_found() -> AppError {
    AppError::new(ErrorCode::NotFound, "Torrent or operation not found")
}
fn unsupported() -> AppError {
    AppError::new(ErrorCode::UnsupportedCapability, BACKEND_BLOCK_REASON)
}

fn command_torrent(command: &Command) -> Option<TorrentId> {
    match command {
        Command::Start { torrent_id }
        | Command::Stop { torrent_id }
        | Command::Reannounce { torrent_id }
        | Command::Recheck { torrent_id }
        | Command::Remove { torrent_id, .. }
        | Command::ForceQueue { torrent_id, .. }
        | Command::SetFileSelection { torrent_id, .. }
        | Command::SetPieceStrategy { torrent_id, .. }
        | Command::AddPeer { torrent_id, .. }
        | Command::MoveContent { torrent_id, .. } => Some(*torrent_id),
        Command::SetPieceDeadline { piece_id, .. } => Some(piece_id.torrent_id),
        Command::RenameFile { file_id, .. } => Some(file_id.torrent_id),
        _ => None,
    }
}

fn command_bytes(command: &Command) -> usize {
    match command {
        Command::AddTorrent {
            source: TorrentSource::Bytes(bytes),
            ..
        } => bytes.len().saturating_add(1024),
        Command::AddTorrent {
            source: TorrentSource::Magnet(url) | TorrentSource::Url(url),
            ..
        } => url.len().saturating_add(1024),
        _ => 1024,
    }
}

/// Keep a bounded identity digest, not a second retained copy of every metadata
/// blob, in the idempotence window. SHA-256 is only used for request identity.
fn command_fingerprint(command: &Command) -> Result<[u8; 32]> {
    fn field(out: &mut Vec<u8>, bytes: &[u8]) {
        out.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
        out.extend_from_slice(bytes);
    }
    let mut bytes = Vec::new();
    match command {
        Command::AddTorrent {
            source,
            download_dir,
            start,
        } => {
            bytes.extend_from_slice(&[0, u8::from(*start)]);
            field(&mut bytes, download_dir.as_os_str().as_encoded_bytes());
            match source {
                TorrentSource::File(path) => {
                    bytes.push(0);
                    field(&mut bytes, path.as_os_str().as_encoded_bytes());
                }
                TorrentSource::Bytes(metadata) => {
                    if metadata.len() > Limits::default().max_bytes {
                        return Err(AppError::new(
                            ErrorCode::ResourceLimit,
                            "Metadata exceeds parser byte limit",
                        ));
                    }
                    bytes.push(1);
                    field(&mut bytes, &sha256(metadata));
                }
                TorrentSource::Magnet(uri) => {
                    if uri.len() > 64 * 1024 {
                        return Err(AppError::new(
                            ErrorCode::ResourceLimit,
                            "Magnet exceeds parser byte limit",
                        ));
                    }
                    bytes.push(2);
                    field(&mut bytes, uri.as_bytes());
                }
                TorrentSource::Url(_) => return Err(unsupported()),
            }
        }
        Command::Stop { torrent_id } => {
            bytes.push(1);
            bytes.extend_from_slice(&torrent_id.0.to_be_bytes());
        }
        Command::Remove {
            torrent_id,
            delete_data,
        } => {
            bytes.extend_from_slice(&[2, u8::from(*delete_data)]);
            bytes.extend_from_slice(&torrent_id.0.to_be_bytes());
        }
        _ => return Err(unsupported()),
    }
    Ok(sha256(&bytes))
}

impl EnginePort for OfflineEngine {
    fn submit(&self, envelope: CommandEnvelope) -> Result<CommandReceipt> {
        let fingerprint = command_fingerprint(&envelope.command)?;
        let queued_bytes = command_bytes(&envelope.command);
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
                "Engine has been shut down",
            ));
        }
        match &envelope.command {
            Command::AddTorrent { start: false, .. }
            | Command::Stop { .. }
            | Command::Remove {
                delete_data: false, ..
            } => (),
            Command::Shutdown => {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "Use EnginePort::shutdown to join workers",
                ));
            }
            _ => return Err(unsupported()),
        }
        if state
            .events
            .len()
            .saturating_add(state.reserved_events)
            .saturating_add(2)
            > state.config.event_capacity
        {
            return Err(AppError::new(
                ErrorCode::ResourceLimit,
                "Operation event queue is full; poll events before retrying",
            ));
        }
        if state.queued_bytes.saturating_add(queued_bytes) > state.config.command_bytes_capacity {
            return Err(AppError::new(
                ErrorCode::ResourceLimit,
                "Metadata command byte budget exhausted",
            ));
        }
        while state.requests.len() >= state.config.history_capacity {
            let expired = state.request_order.iter().position(|request| {
                state
                    .requests
                    .get(request)
                    .and_then(|r| state.operations.get(&r.operation_id))
                    .is_some_and(|o| o.state.is_terminal())
            });
            let Some(index) = expired else {
                return Err(AppError::new(
                    ErrorCode::ResourceLimit,
                    "Operation history is occupied by pending requests",
                ));
            };
            let request = state.request_order.remove(index).expect("located request");
            if let Some(remembered) = state.requests.remove(&request) {
                state.operations.remove(&remembered.operation_id);
            }
        }
        let id = OperationId(state.next_operation);
        let next_operation = state
            .next_operation
            .checked_add(1)
            .ok_or_else(|| AppError::new(ErrorCode::ResourceLimit, "Operation ID exhausted"))?;
        let operation = OperationSnapshot {
            id,
            request_id: envelope.request_id,
            torrent_id: command_torrent(&envelope.command),
            state: OperationState::Accepted,
            applied_revision: None,
            completed_units: 0,
            total_units: None,
            cancellable: false,
        };
        // Hold state while enqueueing so the worker cannot observe a command
        // before its durable-in-session operation record and event reservation.
        self.sender
            .try_send(Work::Command(id, Box::new(envelope.clone())))
            .map_err(|error| match error {
                mpsc::TrySendError::Full(_) => {
                    AppError::new(ErrorCode::ResourceLimit, "Engine command queue is full")
                }
                mpsc::TrySendError::Disconnected(_) => {
                    AppError::new(ErrorCode::InvalidState, "Engine worker has stopped")
                }
            })?;
        state.next_operation = next_operation;
        state.reserved_events += 2;
        state.queued_bytes += queued_bytes;
        state.operations.insert(id, operation);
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
        let state = lock(&self.state)?;
        Ok(SessionSnapshot {
            id: state.config.session_id,
            generation: state.config.generation,
            revision: state.revision,
            sequence: state.sequence,
            captured_at: UtcMillis::now()?,
            lifecycle: if state.closed {
                Lifecycle::Stopped
            } else {
                Lifecycle::Ready
            },
            torrents: state
                .torrents
                .values()
                .map(|t| t.snapshot.clone())
                .collect(),
            peers: Vec::new(),
            capabilities: Self::capabilities(),
            download_rate: Presence::Absent(AbsenceReason::BackendBlocked),
            upload_rate: Presence::Absent(AbsenceReason::BackendBlocked),
            ..Default::default()
        })
    }

    fn poll_events(&self, max_events: usize) -> Result<Vec<EventEnvelope>> {
        let mut state = lock(&self.state)?;
        let take = max_events.min(state.events.len());
        Ok(state.events.drain(..take).collect())
    }

    fn operation(&self, operation_id: OperationId) -> Result<OperationSnapshot> {
        lock(&self.state)?
            .operations
            .get(&operation_id)
            .cloned()
            .ok_or_else(not_found)
    }

    fn shutdown(&self, timeout: Duration) -> Result<()> {
        let start = Instant::now();
        {
            let mut state = lock(&self.state)?;
            state.closed = true;
        }
        let mut worker = lock(&self.worker)?;
        if worker.is_none() {
            return Ok(());
        }
        loop {
            match self.sender.try_send(Work::Shutdown) {
                Ok(()) | Err(mpsc::TrySendError::Disconnected(_)) => break,
                Err(mpsc::TrySendError::Full(_)) if start.elapsed() < timeout => {
                    thread::sleep(Duration::from_millis(2))
                }
                Err(_) => {
                    return Err(AppError::new(
                        ErrorCode::Timeout,
                        "Timed out draining engine command queue",
                    ));
                }
            }
        }
        while !worker.as_ref().expect("worker checked").is_finished() {
            if start.elapsed() >= timeout {
                return Err(AppError::new(
                    ErrorCode::Timeout,
                    "Timed out joining metadata worker",
                ));
            }
            thread::sleep(Duration::from_millis(2));
        }
        worker
            .take()
            .expect("worker checked")
            .join()
            .map_err(|_| AppError::new(ErrorCode::Internal, "Metadata worker panicked"))
    }
}

fn run_command(shared: &Mutex<State>, operation_id: OperationId, envelope: CommandEnvelope) {
    let prepared = match &envelope.command {
        Command::AddTorrent {
            source,
            download_dir,
            ..
        } => prepare_torrent(source, download_dir),
        _ => Ok(None),
    };
    let Ok(mut state) = shared.lock() else {
        return;
    };
    state.queued_bytes = state
        .queued_bytes
        .saturating_sub(command_bytes(&envelope.command));
    let result = prepared.and_then(|prepared| apply(&mut state, &envelope, prepared));
    let (torrent_id, changed, applied_revision, failure) = match result {
        Ok((torrent_id, changed)) => (torrent_id, changed, Some(state.revision), None),
        Err(error) => (command_torrent(&envelope.command), None, None, Some(error)),
    };
    let Some(operation) = state.operations.get_mut(&operation_id) else {
        return;
    };
    operation.torrent_id = torrent_id;
    operation.state = failure
        .map(OperationState::Failed)
        .unwrap_or(OperationState::Succeeded);
    operation.applied_revision = applied_revision;
    operation.completed_units = u64::from(operation.state == OperationState::Succeeded);
    operation.total_units = Some(1);
    let operation = operation.clone();
    state.reserved_events = state.reserved_events.saturating_sub(2);
    if let Some(snapshot) = changed {
        emit(
            &mut state,
            envelope.request_id,
            operation_id,
            Event::TorrentChanged(snapshot),
        );
    }
    emit(
        &mut state,
        envelope.request_id,
        operation_id,
        Event::OperationChanged(operation),
    );
}

struct Prepared {
    snapshot: TorrentSnapshot,
    metadata: Option<Arc<Metainfo>>,
}

fn prepare_torrent(
    source: &TorrentSource,
    download_dir: &std::path::Path,
) -> Result<Option<Prepared>> {
    if !download_dir.is_absolute() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Download directory must be absolute",
        ));
    }
    let limits = Limits::default();
    let (hashes, name, private, total_bytes, metadata) = match source {
        TorrentSource::File(path) => {
            let mut bytes = Vec::new();
            File::open(path)?
                .take(limits.max_bytes as u64 + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() > limits.max_bytes {
                return Err(AppError::new(
                    ErrorCode::ResourceLimit,
                    "Torrent metadata exceeds parser byte limit",
                ));
            }
            prepare_bytes(&bytes, limits)?
        }
        TorrentSource::Bytes(bytes) => prepare_bytes(bytes, limits)?,
        TorrentSource::Magnet(url) => {
            let magnet = parse_magnet(url).map_err(|_| {
                AppError::new(ErrorCode::InvalidInput, "Invalid or unsupported magnet URI")
            })?;
            let hashes = convert_hashes(magnet.info_hash_v1, magnet.info_hash_v2)?;
            (
                hashes,
                magnet
                    .display_name
                    .unwrap_or_else(|| "Magnet — metadata unavailable".into()),
                Presence::Absent(AbsenceReason::Pending),
                0,
                None,
            )
        }
        TorrentSource::Url(_) => return Err(unsupported()),
    };
    let id = stable_id(hashes);
    let revision = Revision(1);
    let snapshot = TorrentSnapshot {
        id,
        revision,
        hashes: Some(hashes),
        name,
        private,
        metadata_revision: metadata.as_ref().map(|_| revision),
        lifecycle: Lifecycle::Stopped,
        activity: Activity::Idle,
        total_bytes,
        selected_bytes: total_bytes,
        download_dir: download_dir.to_path_buf(),
        download_rate: Presence::Absent(AbsenceReason::BackendBlocked),
        upload_rate: Presence::Absent(AbsenceReason::BackendBlocked),
        ..Default::default()
    };
    Ok(Some(Prepared { snapshot, metadata }))
}

type PreparedMetadata = (
    TorrentHashes,
    String,
    Presence<bool>,
    u64,
    Option<Arc<Metainfo>>,
);
fn prepare_bytes(bytes: &[u8], limits: Limits) -> Result<PreparedMetadata> {
    let metadata = Arc::new(parse_metainfo(bytes, limits).map_err(|error| {
        let code = match error {
            burstpeer_protocol_v2::Error::Limit(_) => ErrorCode::ResourceLimit,
            _ => ErrorCode::InvalidInput,
        };
        AppError::new(code, "Invalid, unsafe or unsupported torrent metadata")
    })?);
    Ok((
        convert_hashes(metadata.info_hash_v1, metadata.info_hash_v2)?,
        metadata.name.clone(),
        Presence::Present(metadata.private),
        metadata.total_length,
        Some(metadata),
    ))
}

fn convert_hashes(v1: Option<[u8; 20]>, v2: Option<[u8; 32]>) -> Result<TorrentHashes> {
    match (v1, v2) {
        (Some(v1), Some(v2)) => Ok(TorrentHashes::Hybrid {
            v1: Hash20(v1),
            v2: Hash32(v2),
        }),
        (Some(v1), None) => Ok(TorrentHashes::V1(Hash20(v1))),
        (None, Some(v2)) => Ok(TorrentHashes::V2(Hash32(v2))),
        _ => Err(AppError::new(
            ErrorCode::InvalidInput,
            "Torrent identity is missing",
        )),
    }
}

fn stable_id(hashes: TorrentHashes) -> TorrentId {
    let mut bytes = [0; 16];
    if let Some(v1) = hashes.v1() {
        bytes.copy_from_slice(&v1.0[..16]);
    } else if let Some(v2) = hashes.v2() {
        bytes.copy_from_slice(&v2.0[..16]);
    }
    TorrentId(u128::from_be_bytes(bytes))
}

fn apply(
    state: &mut State,
    envelope: &CommandEnvelope,
    prepared: Option<Prepared>,
) -> Result<(Option<TorrentId>, Option<TorrentSnapshot>)> {
    let current_revision = command_torrent(&envelope.command)
        .and_then(|id| state.torrents.get(&id).map(|e| e.snapshot.revision))
        .unwrap_or(state.revision);
    if envelope
        .expected_revision
        .is_some_and(|expected| expected != current_revision)
    {
        return Err(AppError::new(
            ErrorCode::RevisionConflict,
            "Expected entity revision no longer matches",
        ));
    }
    match &envelope.command {
        Command::AddTorrent { .. } => {
            let prepared = prepared.ok_or_else(|| {
                AppError::new(ErrorCode::Internal, "Prepared metadata is missing")
            })?;
            let incoming_hashes = prepared.snapshot.hashes.expect("prepared hash");
            let metadata_bytes = prepared.metadata.as_ref().map_or(0, |m| m.raw.len());
            let aliases: Vec<_> = state
                .torrents
                .values()
                .filter_map(|e| e.snapshot.hashes)
                .filter(|h| h.shares_alias(incoming_hashes))
                .collect();
            if aliases.len() > 1
                || aliases.iter().any(|existing| {
                    existing
                        .v1()
                        .zip(incoming_hashes.v1())
                        .is_some_and(|(a, b)| a != b)
                        || existing
                            .v2()
                            .zip(incoming_hashes.v2())
                            .is_some_and(|(a, b)| a != b)
                })
            {
                return Err(AppError::new(
                    ErrorCode::Integrity,
                    "Torrent hash aliases conflict with the catalogue",
                ));
            }
            if let Some((id, existing)) = state.torrents.iter().find(|(_, e)| {
                e.snapshot
                    .hashes
                    .is_some_and(|h| h.shares_alias(incoming_hashes))
            }) {
                let id = *id;
                if existing.snapshot.download_dir != prepared.snapshot.download_dir {
                    return Err(AppError::new(
                        ErrorCode::PathConflict,
                        "Torrent already exists with a different download directory",
                    ));
                }
                // Upgrade an unresolved magnet to real metadata without changing
                // its stable application ID or inventing downloaded bytes.
                if existing.metadata.is_none() && prepared.metadata.is_some() {
                    if state.metadata_bytes.saturating_add(metadata_bytes)
                        > state.config.max_metadata_bytes
                    {
                        return Err(AppError::new(
                            ErrorCode::ResourceLimit,
                            "Catalogue encoded metadata byte budget exhausted",
                        ));
                    }
                    let mut upgraded = prepared.snapshot;
                    upgraded.id = id;
                    upgraded.revision = existing.snapshot.revision.next()?;
                    state.revision = state.revision.next()?;
                    state.metadata_bytes += metadata_bytes;
                    let changed = upgraded.clone();
                    state.torrents.insert(
                        id,
                        Entry {
                            snapshot: upgraded,
                            metadata: prepared.metadata,
                        },
                    );
                    return Ok((Some(id), Some(changed)));
                }
                return Ok((Some(id), None));
            }
            if state.torrents.contains_key(&prepared.snapshot.id) {
                return Err(AppError::new(
                    ErrorCode::Integrity,
                    "Stable torrent ID collision between different full hashes",
                ));
            }
            if state.torrents.len() >= state.config.max_torrents {
                return Err(AppError::new(
                    ErrorCode::ResourceLimit,
                    "Torrent catalogue limit reached",
                ));
            }
            if state.metadata_bytes.saturating_add(metadata_bytes) > state.config.max_metadata_bytes
            {
                return Err(AppError::new(
                    ErrorCode::ResourceLimit,
                    "Catalogue encoded metadata byte budget exhausted",
                ));
            }
            state.revision = state.revision.next()?;
            state.metadata_bytes += metadata_bytes;
            let snapshot = prepared.snapshot;
            let id = snapshot.id;
            state.torrents.insert(
                id,
                Entry {
                    snapshot: snapshot.clone(),
                    metadata: prepared.metadata,
                },
            );
            Ok((Some(id), Some(snapshot)))
        }
        Command::Stop { torrent_id } => {
            let entry = state.torrents.get_mut(torrent_id).ok_or_else(not_found)?;
            entry.snapshot.revision = entry.snapshot.revision.next()?;
            entry.snapshot.intent = RunIntent::Stopped;
            entry.snapshot.lifecycle = Lifecycle::Stopped;
            entry.snapshot.activity = Activity::Idle;
            let changed = entry.snapshot.clone();
            state.revision = state.revision.next()?;
            Ok((Some(*torrent_id), Some(changed)))
        }
        Command::Remove {
            torrent_id,
            delete_data: false,
        } => {
            let entry = state.torrents.remove(torrent_id).ok_or_else(not_found)?;
            state.metadata_bytes = state
                .metadata_bytes
                .saturating_sub(entry.metadata.as_ref().map_or(0, |m| m.raw.len()));
            let mut removed = entry.snapshot;
            removed.lifecycle = Lifecycle::Removed;
            removed.revision = removed.revision.next()?;
            state.revision = state.revision.next()?;
            Ok((Some(*torrent_id), Some(removed)))
        }
        _ => Err(unsupported()),
    }
}

fn emit(state: &mut State, request_id: RequestId, operation_id: OperationId, event: Event) {
    // Two event slots were reserved before acceptance. No telemetry shares this
    // queue, so terminal operation events cannot be silently dropped.
    state.sequence += 1;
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

impl Drop for OfflineEngine {
    fn drop(&mut self) {
        let _ = self.shutdown(Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(engine: &OfflineEngine, request: u128, source: TorrentSource) -> OperationSnapshot {
        let command = Command::AddTorrent {
            source,
            download_dir: std::env::temp_dir(),
            start: false,
        };
        let receipt = engine
            .submit(CommandEnvelope::new(RequestId(request), command).unwrap())
            .unwrap();
        let id = match receipt {
            CommandReceipt::Accepted { operation_id }
            | CommandReceipt::Completed { operation_id, .. } => operation_id,
        };
        terminal(engine, id)
    }
    fn terminal(engine: &OfflineEngine, id: OperationId) -> OperationSnapshot {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            let operation = engine.operation(id).unwrap();
            if operation.state.is_terminal() {
                return operation;
            }
            assert!(
                Instant::now() < until,
                "metadata worker did not finish in time"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }
    fn fixture() -> TorrentSource {
        TorrentSource::Bytes(
            include_bytes!("../../../research/backend-qualification/fixtures/v1.torrent").to_vec(),
        )
    }
    #[test]
    fn imports_real_fixture_without_claiming_transfer() {
        let engine = OfflineEngine::new(Default::default()).unwrap();
        let operation = add(&engine, 1, fixture());
        assert_eq!(operation.state, OperationState::Succeeded);
        let snapshot = engine.snapshot().unwrap();
        assert_eq!(snapshot.torrents.len(), 1);
        let torrent = &snapshot.torrents[0];
        assert_eq!(torrent.name, "payload.bin");
        assert_eq!(torrent.total_bytes, 8_388_608);
        assert_eq!(torrent.verified_bytes, 0);
        assert_eq!(torrent.downloaded_bytes, 0);
        assert_eq!(
            torrent.download_rate,
            Presence::Absent(AbsenceReason::BackendBlocked)
        );
        assert_eq!(
            torrent.hashes.unwrap().v1().unwrap().to_string(),
            "e9a423d90b254c944f312c6ebe28443a6974ddd2"
        );
        assert!(snapshot.peers.is_empty());
        assert!(
            snapshot
                .capabilities
                .iter()
                .any(|c| c.name == "torrent.download" && c.state == CapabilityState::Blocked)
        );
        assert_eq!(engine.metadata(torrent.id).unwrap().files.len(), 1);
        engine.shutdown(Duration::from_secs(1)).unwrap();
    }
    #[test]
    fn identities_are_stable_across_sessions_and_duplicates() {
        let first = OfflineEngine::new(Default::default()).unwrap();
        let first_id = add(&first, 1, fixture()).torrent_id;
        assert_eq!(add(&first, 2, fixture()).torrent_id, first_id);
        assert_eq!(first.snapshot().unwrap().torrents.len(), 1);
        let second = OfflineEngine::new(Default::default()).unwrap();
        assert_eq!(add(&second, 1, fixture()).torrent_id, first_id);
    }
    #[test]
    fn request_id_is_idempotent_and_conflicts_are_explicit() {
        let engine = OfflineEngine::new(Default::default()).unwrap();
        let command = Command::AddTorrent {
            source: fixture(),
            download_dir: std::env::temp_dir(),
            start: false,
        };
        let envelope = CommandEnvelope::new(RequestId(1), command.clone()).unwrap();
        let receipt = engine.submit(envelope.clone()).unwrap();
        assert_eq!(engine.submit(envelope).unwrap(), receipt);
        let command = Command::AddTorrent {
            source: TorrentSource::Magnet(format!("magnet:?xt=urn:btih:{}", "11".repeat(20))),
            download_dir: std::env::temp_dir(),
            start: false,
        };
        assert_eq!(
            engine
                .submit(CommandEnvelope::new(RequestId(1), command).unwrap())
                .unwrap_err()
                .code,
            ErrorCode::RevisionConflict
        );
    }
    #[test]
    fn invalid_metadata_fails_operation_without_mutating_catalogue() {
        let engine = OfflineEngine::new(Default::default()).unwrap();
        let operation = add(&engine, 1, TorrentSource::Bytes(b"not-bencode".to_vec()));
        assert!(matches!(
            operation.state,
            OperationState::Failed(AppError {
                code: ErrorCode::InvalidInput,
                ..
            })
        ));
        assert!(engine.snapshot().unwrap().torrents.is_empty());
        assert!(engine.poll_events(100).unwrap().iter().any(|event| matches!(&event.event, Event::OperationChanged(op) if op.id == operation.id && op.state.is_terminal())));
    }
    #[test]
    fn blocked_commands_never_report_success() {
        let engine = OfflineEngine::new(Default::default()).unwrap();
        for command in [
            Command::Start {
                torrent_id: TorrentId(1),
            },
            Command::Recheck {
                torrent_id: TorrentId(1),
            },
            Command::Remove {
                torrent_id: TorrentId(1),
                delete_data: true,
            },
        ] {
            let error = engine
                .submit(CommandEnvelope::new(RequestId(1), command).unwrap())
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::UnsupportedCapability);
        }
        assert!(engine.snapshot().unwrap().torrents.is_empty());
    }
    #[test]
    fn magnet_stays_unresolved_and_upgrades_with_verified_metadata_identity() {
        let engine = OfflineEngine::new(Default::default()).unwrap();
        let magnet = TorrentSource::Magnet(
            "magnet:?xt=urn:btih:e9a423d90b254c944f312c6ebe28443a6974ddd2&dn=Unresolved".into(),
        );
        let id = add(&engine, 1, magnet).torrent_id.unwrap();
        assert_eq!(
            engine.metadata(id).unwrap_err().code,
            ErrorCode::MetadataMissing
        );
        assert_eq!(
            engine.snapshot().unwrap().torrents[0].metadata_revision,
            None
        );
        assert_eq!(add(&engine, 2, fixture()).torrent_id, Some(id));
        assert!(engine.metadata(id).is_ok());
        assert_eq!(engine.snapshot().unwrap().torrents[0].name, "payload.bin");
    }
    #[test]
    fn event_backpressure_rejects_before_acceptance_and_polling_recovers() {
        let engine = OfflineEngine::new(EngineConfig {
            event_capacity: 2,
            ..Default::default()
        })
        .unwrap();
        add(&engine, 1, fixture());
        let cmd = CommandEnvelope::new(
            RequestId(2),
            Command::Stop {
                torrent_id: engine.snapshot().unwrap().torrents[0].id,
            },
        )
        .unwrap();
        assert_eq!(
            engine.submit(cmd.clone()).unwrap_err().code,
            ErrorCode::ResourceLimit
        );
        let events = engine.poll_events(10).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].sequence + 1, events[1].sequence);
        let receipt = engine.submit(cmd).unwrap();
        if let CommandReceipt::Accepted { operation_id } = receipt {
            assert_eq!(
                terminal(&engine, operation_id).state,
                OperationState::Succeeded
            );
        }
    }
    #[test]
    fn expected_revision_and_remove_list_semantics_are_observed() {
        let engine = OfflineEngine::new(Default::default()).unwrap();
        let id = add(&engine, 1, fixture()).torrent_id.unwrap();
        let mut stop =
            CommandEnvelope::new(RequestId(2), Command::Stop { torrent_id: id }).unwrap();
        stop.expected_revision = Some(Revision(99));
        let receipt = engine.submit(stop).unwrap();
        let operation_id = match receipt {
            CommandReceipt::Accepted { operation_id }
            | CommandReceipt::Completed { operation_id, .. } => operation_id,
        };
        assert!(matches!(
            terminal(&engine, operation_id).state,
            OperationState::Failed(AppError {
                code: ErrorCode::RevisionConflict,
                ..
            })
        ));
        let receipt = engine
            .submit(
                CommandEnvelope::new(
                    RequestId(3),
                    Command::Remove {
                        torrent_id: id,
                        delete_data: false,
                    },
                )
                .unwrap(),
            )
            .unwrap();
        let operation_id = match receipt {
            CommandReceipt::Accepted { operation_id }
            | CommandReceipt::Completed { operation_id, .. } => operation_id,
        };
        assert_eq!(
            terminal(&engine, operation_id).state,
            OperationState::Succeeded
        );
        assert!(engine.snapshot().unwrap().torrents.is_empty());
    }
}
