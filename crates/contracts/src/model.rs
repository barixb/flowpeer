use crate::*;
use std::{
    net::{IpAddr, SocketAddr},
    num::NonZeroU64,
    path::PathBuf,
    time::Duration,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbsenceReason {
    NotCollected,
    NotAvailable,
    Unsupported,
    PermissionDenied,
    Pending,
    Stale,
    PrivateAddress,
    NonIpEndpoint,
    DatasetMissing,
    Redacted,
    BackendBlocked,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presence<T> {
    Present(T),
    Absent(AbsenceReason),
}

impl<T> Default for Presence<T> {
    fn default() -> Self {
        Self::Absent(AbsenceReason::NotCollected)
    }
}

impl<T> Presence<T> {
    pub fn as_ref(&self) -> Presence<&T> {
        match self {
            Self::Present(value) => Presence::Present(value),
            Self::Absent(reason) => Presence::Absent(reason.clone()),
        }
    }
    pub fn value(&self) -> Option<&T> {
        match self {
            Self::Present(value) => Some(value),
            Self::Absent(_) => None,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Exact,
    Measured,
    Estimated,
    Reported,
    #[default]
    Unknown,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    #[default]
    Session,
    Torrent(TorrentId),
    Group(GroupId),
    File(FileId),
    Peer(ConnectionId),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Direction {
    Download,
    Upload,
    #[default]
    Both,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum RateLimit {
    #[default]
    Unlimited,
    Blocked,
    Limited {
        bytes_per_second: NonZeroU64,
        burst_bytes: NonZeroU64,
    },
}

impl RateLimit {
    pub fn limited(bytes_per_second: u64, burst_bytes: u64) -> Result<Self> {
        Ok(Self::Limited {
            bytes_per_second: NonZeroU64::new(bytes_per_second).ok_or_else(|| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    "Finite rate must be positive; use Blocked",
                )
            })?,
            burst_bytes: NonZeroU64::new(burst_bytes).ok_or_else(|| {
                AppError::new(ErrorCode::InvalidInput, "Burst budget must be positive")
            })?,
        })
    }
    pub fn ceiling_bytes_per_second(self) -> Option<u64> {
        match self {
            Self::Unlimited => None,
            Self::Blocked => Some(0),
            Self::Limited {
                bytes_per_second, ..
            } => Some(bytes_per_second.get()),
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct EffectiveRate {
    pub requested: RateLimit,
    pub effective: RateLimit,
    pub revision: Revision,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PeerEndpoint {
    Ip(SocketAddr),
    I2p(String),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    #[default]
    Tcp,
    Utp,
    Tls,
    I2p,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum DiscoverySource {
    Tracker,
    Dht,
    Pex,
    Lsd,
    Manual,
    WebSeed,
    #[default]
    Unknown,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    Importing,
    FetchingMetadata,
    #[default]
    Ready,
    Checking,
    Active,
    Moving,
    Stopping,
    Stopped,
    RecoverableError,
    Removing,
    Removed,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Downloading,
    Seeding,
    WaitingPeers,
    WaitingBandwidth,
    WaitingStorage,
    WaitingQuota,
    NetworkConstrained,
    Queued,
    #[default]
    Idle,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum RunIntent {
    Running,
    #[default]
    Stopped,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    Skip,
    Low,
    #[default]
    Normal,
    High,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct TorrentSnapshot {
    pub id: TorrentId,
    pub revision: Revision,
    pub hashes: Option<TorrentHashes>,
    pub name: String,
    pub private: Presence<bool>,
    pub metadata_revision: Option<Revision>,
    pub lifecycle: Lifecycle,
    pub activity: Activity,
    pub intent: RunIntent,
    pub force_queue: bool,
    pub total_bytes: u64,
    pub selected_bytes: u64,
    pub verified_bytes: u64,
    pub selected_verified_bytes: u64,
    pub downloaded_bytes: u64,
    pub uploaded_bytes: u64,
    pub download_rate: Presence<u64>,
    pub upload_rate: Presence<u64>,
    pub download_limit: EffectiveRate,
    pub upload_limit: EffectiveRate,
    pub connected_peers: u32,
    pub download_dir: PathBuf,
    pub group_id: Option<GroupId>,
    pub error: Option<AppError>,
}

impl TorrentSnapshot {
    pub fn selected_complete(&self) -> bool {
        self.metadata_revision.is_some() && self.selected_verified_bytes == self.selected_bytes
    }
    pub fn full_seed(&self) -> bool {
        self.metadata_revision.is_some() && self.verified_bytes == self.total_bytes
    }
    pub fn validate(&self) -> Result<()> {
        if self.selected_bytes > self.total_bytes
            || self.verified_bytes > self.total_bytes
            || self.selected_verified_bytes > self.selected_bytes
            || self.selected_verified_bytes > self.verified_bytes
        {
            return Err(AppError::new(
                ErrorCode::Integrity,
                "Snapshot byte counters are inconsistent",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PeerSnapshot {
    pub connection_id: ConnectionId,
    pub torrent_id: TorrentId,
    pub session_generation: u64,
    pub revision: Revision,
    pub endpoint: PeerEndpoint,
    pub transport: Transport,
    pub source: DiscoverySource,
    pub client: Presence<String>,
    pub download_rate: Presence<u64>,
    pub upload_rate: Presence<u64>,
    pub downloaded_bytes: u64,
    pub uploaded_bytes: u64,
    pub am_choking: Presence<bool>,
    pub peer_choking: Presence<bool>,
    pub am_interested: Presence<bool>,
    pub peer_interested: Presence<bool>,
    pub pending_requests: Presence<u32>,
    pub queued_bytes: Presence<u64>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct SessionSnapshot {
    pub id: SessionId,
    pub generation: u64,
    pub revision: Revision,
    pub sequence: u64,
    pub captured_at: UtcMillis,
    pub lifecycle: Lifecycle,
    pub torrents: Vec<TorrentSnapshot>,
    pub peers: Vec<PeerSnapshot>,
    pub capabilities: Vec<Capability>,
    pub metrics: Vec<MetricSample>,
    pub downloaded_bytes: u64,
    pub uploaded_bytes: u64,
    pub download_rate: Presence<u64>,
    pub upload_rate: Presence<u64>,
    pub dropped_telemetry: u64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityState {
    Available,
    Experimental,
    #[default]
    Unsupported,
    Blocked,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ApplyMode {
    #[default]
    Live,
    RestartTorrent,
    RestartSession,
    ReadOnly,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Capability {
    pub name: String,
    pub version: u32,
    pub state: CapabilityState,
    pub scopes: Vec<Scope>,
    pub apply_mode: ApplyMode,
    pub limitations: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MetricValue {
    Unsigned(u64),
    Signed(i64),
    Float(f64),
    Boolean(bool),
    Text(String),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum MetricUnit {
    Bytes,
    BytesPerSecond,
    Count,
    Seconds,
    Milliseconds,
    Ratio,
    Percent,
    #[default]
    None,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct MetricSample {
    pub name: String,
    pub scope: Scope,
    pub value: Presence<MetricValue>,
    pub unit: MetricUnit,
    pub captured_at: UtcMillis,
    pub window: Duration,
    pub quality: Quality,
    pub source: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ResourceDescriptor {
    pub name: String,
    pub owner: String,
    pub metric_names: Vec<String>,
    pub control_capability: Option<String>,
    pub unit: MetricUnit,
    pub range: Option<(u64, u64)>,
    pub apply_mode: ApplyMode,
    pub collection_cost: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeoCoordinates {
    pub latitude: f64,
    pub longitude: f64,
}

impl GeoCoordinates {
    pub fn new(latitude: f64, longitude: f64) -> Result<Self> {
        if !latitude.is_finite()
            || !longitude.is_finite()
            || !(-90.0..=90.0).contains(&latitude)
            || !(-180.0..=180.0).contains(&longitude)
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Geographic coordinates out of range",
            ));
        }
        Ok(Self {
            latitude,
            longitude,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeoLevel {
    Country,
    Region,
    City,
    NetworkEstimate,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeoLocation {
    pub address: IpAddr,
    pub country_code: Presence<String>,
    pub region: Presence<String>,
    pub city: Presence<String>,
    pub coordinates: Presence<GeoCoordinates>,
    pub level: Presence<GeoLevel>,
    pub accuracy_radius_km: Presence<u32>,
    pub source: String,
    pub dataset_revision: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LocatedPeer {
    pub session_id: SessionId,
    pub session_generation: u64,
    pub snapshot_revision: Revision,
    pub connection_id: ConnectionId,
    pub torrent_id: TorrentId,
    pub location: Presence<GeoLocation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSnapshot {
    pub id: FileId,
    pub logical_path: PathBuf,
    pub effective_path: Presence<PathBuf>,
    pub length: u64,
    pub selected: bool,
    pub priority: Priority,
    pub received_bytes: u64,
    pub verified_bytes: u64,
    pub shared_piece_indices: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceSnapshot {
    pub id: PieceId,
    pub length: u64,
    pub verified: bool,
    pub present_bytes: u64,
    pub priority: Priority,
    pub deadline_after: Option<Duration>,
    pub observed_availability: Presence<u32>,
}
