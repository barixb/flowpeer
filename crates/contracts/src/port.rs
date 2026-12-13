use crate::*;
use std::{path::Path, time::Duration};

/// Fast submission boundary. Real work belongs to a bounded worker, and accepted
/// operations require a reliable terminal Event::OperationChanged.
pub trait EnginePort: Send + Sync {
    fn submit(&self, command: CommandEnvelope) -> Result<CommandReceipt>;
    fn snapshot(&self) -> Result<SessionSnapshot>;
    fn poll_events(&self, max_events: usize) -> Result<Vec<EventEnvelope>>;
    fn operation(&self, operation_id: OperationId) -> Result<OperationSnapshot>;
    /// Returns only after workers are joined or a typed timeout is reported.
    fn shutdown(&self, timeout: Duration) -> Result<()>;
}

pub trait PayloadStorage: Send + Sync {
    fn read_range(&self, file: FileId, offset: u64, length: usize) -> Result<Vec<u8>>;
    fn write_range(&self, file: FileId, offset: u64, bytes: &[u8]) -> Result<()>;
    fn flush(&self, torrent: TorrentId) -> Result<()>;
    fn authorize_root(&self, root: &Path) -> Result<()>;
}

pub trait GeoProvider: Send + Sync {
    /// Async implementations enqueue outside transfer locks; consumers must reject
    /// replies for expired connection IDs/session generations.
    fn lookup(&self, address: std::net::IpAddr) -> Result<Presence<GeoLocation>>;
    fn dataset_revision(&self) -> &str;
}

/// A persistent quota adapter must atomically reserve before it authorizes bytes.
/// On crash unreconciled reservations stay spent, rather than resetting quota.
pub trait QuotaStore: Send + Sync {
    fn reserve(
        &self,
        scope: &Scope,
        direction: Direction,
        period_id: &str,
        bytes: u64,
    ) -> Result<()>;
    fn refund(
        &self,
        scope: &Scope,
        direction: Direction,
        period_id: &str,
        bytes: u64,
    ) -> Result<()>;
    fn spent(&self, scope: &Scope, direction: Direction, period_id: &str) -> Result<u64>;
}
