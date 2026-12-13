use burstpeer_contracts::*;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
};

#[derive(Debug, Clone)]
pub struct GeoRequest {
    pub session_id: SessionId,
    pub session_generation: u64,
    pub snapshot_revision: Revision,
    pub connection_id: ConnectionId,
    pub torrent_id: TorrentId,
    pub endpoint: PeerEndpoint,
}

impl GeoRequest {
    pub fn from_peer(snapshot: &SessionSnapshot, peer: &PeerSnapshot) -> Self {
        Self {
            session_id: snapshot.id,
            session_generation: snapshot.generation,
            snapshot_revision: snapshot.revision,
            connection_id: peer.connection_id,
            torrent_id: peer.torrent_id,
            endpoint: peer.endpoint.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct GeoReply {
    pub request: GeoRequest,
    pub location: Presence<GeoLocation>,
}

pub struct AsyncGeoWorker {
    sender: Option<SyncSender<GeoRequest>>,
    receiver: Mutex<Receiver<GeoReply>>,
    worker: Option<JoinHandle<()>>,
    dropped_replies: Arc<AtomicU64>,
}

impl AsyncGeoWorker {
    pub fn new(provider: Arc<dyn GeoProvider>, queue_capacity: usize) -> Result<Self> {
        if queue_capacity == 0 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Geo queue capacity must be positive",
            ));
        }
        let (request_tx, request_rx) = mpsc::sync_channel::<GeoRequest>(queue_capacity);
        let (reply_tx, reply_rx) = mpsc::sync_channel::<GeoReply>(queue_capacity);
        let dropped = Arc::new(AtomicU64::new(0));
        let dropped_worker = dropped.clone();
        let worker = thread::Builder::new()
            .name("burstpeer-geo".into())
            .spawn(move || {
                while let Ok(request) = request_rx.recv() {
                    let location = match &request.endpoint {
                        PeerEndpoint::Ip(endpoint) => provider.lookup(endpoint.ip()).unwrap_or(
                            Presence::Absent(AbsenceReason::Other("lookup_failed".into())),
                        ),
                        PeerEndpoint::I2p(_) => Presence::Absent(AbsenceReason::NonIpEndpoint),
                    };
                    if reply_tx.try_send(GeoReply { request, location }).is_err() {
                        dropped_worker.fetch_add(1, Ordering::Relaxed);
                    }
                }
            })?;
        Ok(Self {
            sender: Some(request_tx),
            receiver: Mutex::new(reply_rx),
            worker: Some(worker),
            dropped_replies: dropped,
        })
    }

    /// Never blocks the caller on an occupied worker queue.
    pub fn try_request(&self, request: GeoRequest) -> Result<()> {
        if matches!(&request.endpoint, PeerEndpoint::I2p(destination) if destination.is_empty() || destination.len() > 1024)
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "I2P endpoint must be present and bounded",
            ));
        }
        let Some(sender) = &self.sender else {
            return Err(AppError::new(ErrorCode::InvalidState, "Geo worker stopped"));
        };
        sender.try_send(request).map_err(|error| match error {
            TrySendError::Full(_) => {
                AppError::new(ErrorCode::ResourceLimit, "Geo request queue is full").retryable(true)
            }
            TrySendError::Disconnected(_) => {
                AppError::new(ErrorCode::InvalidState, "Geo worker stopped")
            }
        })
    }

    pub fn drain(&self, max_replies: usize) -> Result<Vec<GeoReply>> {
        let receiver = self
            .receiver
            .lock()
            .map_err(|_| AppError::new(ErrorCode::Internal, "Geo receiver lock failed"))?;
        Ok(receiver.try_iter().take(max_replies).collect())
    }
    pub fn dropped_replies(&self) -> u64 {
        self.dropped_replies.load(Ordering::Relaxed)
    }
    pub fn shutdown(&mut self) -> Result<()> {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| AppError::new(ErrorCode::Internal, "Geo worker panicked"))?;
        }
        Ok(())
    }
}

impl Drop for AsyncGeoWorker {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

/// Remove disconnected peers first; late responses cannot resurrect a removed
/// peer or cross a session generation. Endpoint equality protects stale bindings.
pub fn apply_geo_replies(
    snapshot: &SessionSnapshot,
    locations: &mut HashMap<ConnectionId, LocatedPeer>,
    replies: impl IntoIterator<Item = GeoReply>,
) {
    let connected: HashMap<_, _> = snapshot
        .peers
        .iter()
        .map(|peer| (peer.connection_id, peer))
        .collect();
    locations.retain(|id, value| {
        connected.get(id).is_some_and(|peer| {
            peer.torrent_id == value.torrent_id && peer.session_generation == snapshot.generation
        }) && value.session_id == snapshot.id
            && value.session_generation == snapshot.generation
            && value.snapshot_revision <= snapshot.revision
    });
    for reply in replies {
        let request = &reply.request;
        if request.session_id != snapshot.id
            || request.session_generation != snapshot.generation
            || request.snapshot_revision > snapshot.revision
        {
            continue;
        }
        let matching = connected.get(&request.connection_id).is_some_and(|peer| {
            peer.torrent_id == request.torrent_id
                && peer.session_generation == snapshot.generation
                && peer.endpoint == request.endpoint
        });
        if matching {
            locations.insert(
                request.connection_id,
                LocatedPeer {
                    session_id: snapshot.id,
                    session_generation: snapshot.generation,
                    snapshot_revision: snapshot.revision,
                    connection_id: request.connection_id,
                    torrent_id: request.torrent_id,
                    location: reply.location,
                },
            );
        }
    }
}
