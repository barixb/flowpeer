use crate::*;
use std::{path::PathBuf, time::Duration};

/// Does not implement Debug to avoid accidental logging of magnet tracker URLs,
/// passkeys or raw metadata. Explicit redaction belongs at the presentation edge.
#[derive(Clone, PartialEq, Eq)]
pub enum TorrentSource {
    File(PathBuf),
    Bytes(Vec<u8>),
    Magnet(String),
    Url(String),
}

impl std::fmt::Debug for TorrentSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::File(_) => "File(<redacted>)",
            Self::Bytes(_) => "Bytes(<redacted>)",
            Self::Magnet(_) => "Magnet(<redacted>)",
            Self::Url(_) => "Url(<redacted>)",
        })
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum CommandOrigin {
    Desktop,
    Cli,
    Api,
    Automation(RuleId),
    Extension(String),
    #[default]
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSelection {
    pub index: u32,
    pub selected: bool,
    pub priority: Priority,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PieceStrategy {
    RarestFirst,
    Sequential,
    Deadlines,
    Custom(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceRequest {
    pub scope: Scope,
    pub duration: Duration,
    pub max_bytes: u64,
    pub metric_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    AddTorrent {
        source: TorrentSource,
        download_dir: PathBuf,
        start: bool,
    },
    Start {
        torrent_id: TorrentId,
    },
    Stop {
        torrent_id: TorrentId,
    },
    Reannounce {
        torrent_id: TorrentId,
    },
    Recheck {
        torrent_id: TorrentId,
    },
    Remove {
        torrent_id: TorrentId,
        delete_data: bool,
    },
    ForceQueue {
        torrent_id: TorrentId,
        force: bool,
    },
    SetRateLimits {
        scope: Scope,
        download: RateLimit,
        upload: RateLimit,
    },
    SetFileSelection {
        torrent_id: TorrentId,
        metadata_revision: Revision,
        files: Vec<FileSelection>,
    },
    SetPieceStrategy {
        torrent_id: TorrentId,
        strategy: PieceStrategy,
    },
    SetPieceDeadline {
        piece_id: PieceId,
        after: Option<Duration>,
    },
    AddPeer {
        torrent_id: TorrentId,
        endpoint: PeerEndpoint,
    },
    DisconnectPeer {
        connection_id: ConnectionId,
    },
    MoveContent {
        torrent_id: TorrentId,
        destination: PathBuf,
    },
    RenameFile {
        file_id: FileId,
        new_logical_path: PathBuf,
    },
    StartTrace(TraceRequest),
    StopTrace {
        trace_id: TraceId,
    },
    CancelOperation {
        operation_id: OperationId,
    },
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandEnvelope {
    pub request_id: RequestId,
    pub origin: CommandOrigin,
    pub created_at: UtcMillis,
    pub expected_revision: Option<Revision>,
    pub command: Command,
}

impl CommandEnvelope {
    pub fn new(request_id: RequestId, command: Command) -> Result<Self> {
        Ok(Self {
            request_id,
            origin: CommandOrigin::Internal,
            created_at: UtcMillis::now()?,
            expected_revision: None,
            command,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperationState {
    Accepted,
    Running,
    Succeeded,
    Failed(AppError),
    Cancelled,
}

impl OperationState {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed(_) | Self::Cancelled)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationSnapshot {
    pub id: OperationId,
    pub request_id: RequestId,
    pub torrent_id: Option<TorrentId>,
    pub state: OperationState,
    pub applied_revision: Option<Revision>,
    pub completed_units: u64,
    pub total_units: Option<u64>,
    pub cancellable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandReceipt {
    Accepted {
        operation_id: OperationId,
    },
    Completed {
        operation_id: OperationId,
        applied_revision: Option<Revision>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    OperationChanged(OperationSnapshot),
    TorrentChanged(TorrentSnapshot),
    PeerConnected(PeerSnapshot),
    PeerDisconnected {
        connection_id: ConnectionId,
    },
    Metrics(Vec<MetricSample>),
    TelemetryGap {
        dropped: u64,
        from_sequence: u64,
        to_sequence: u64,
    },
    SnapshotInvalidated,
    SessionStopped,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventEnvelope {
    pub schema_version: u32,
    pub session_id: SessionId,
    pub generation: u64,
    pub sequence: u64,
    pub revision: Revision,
    pub request_id: Option<RequestId>,
    pub operation_id: Option<OperationId>,
    pub created_at: UtcMillis,
    pub event: Event,
}

/// Rejects a missing/out-of-order delta rather than applying it to the wrong view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventCursor {
    pub session_id: SessionId,
    pub generation: u64,
    pub next_sequence: u64,
}

impl EventCursor {
    pub fn after_snapshot(snapshot: &SessionSnapshot) -> Result<Self> {
        let next_sequence = snapshot
            .sequence
            .checked_add(1)
            .ok_or_else(|| AppError::new(ErrorCode::ResourceLimit, "Event sequence exhausted"))?;
        Ok(Self {
            session_id: snapshot.id,
            generation: snapshot.generation,
            next_sequence,
        })
    }
    pub fn accept(&mut self, event: &EventEnvelope) -> Result<()> {
        if event.schema_version != SCHEMA_VERSION
            || event.session_id != self.session_id
            || event.generation != self.generation
            || event.sequence != self.next_sequence
        {
            return Err(AppError::new(
                ErrorCode::RevisionConflict,
                "Event gap or generation mismatch; acquire a new snapshot",
            ));
        }
        self.next_sequence = self
            .next_sequence
            .checked_add(1)
            .ok_or_else(|| AppError::new(ErrorCode::ResourceLimit, "Event sequence exhausted"))?;
        Ok(())
    }
}
