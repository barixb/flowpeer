use burstpeer_contracts::*;
use std::{
    collections::{BTreeMap, VecDeque},
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct TelemetryConfig {
    pub aggregate_capacity: usize,
    pub detail_capacity: usize,
    pub max_leases: usize,
    pub max_metrics_per_snapshot: usize,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            aggregate_capacity: 3600,
            detail_capacity: 1024,
            max_leases: 32,
            max_metrics_per_snapshot: 4096,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AggregateSample {
    pub captured_at: UtcMillis,
    pub session_id: SessionId,
    pub generation: u64,
    pub revision: Revision,
    pub torrent_count: usize,
    pub connected_peers: usize,
    pub downloaded_bytes: u64,
    pub uploaded_bytes: u64,
    pub download_rate: Presence<u64>,
    pub upload_rate: Presence<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DetailLeaseId(pub u64);

struct DetailLease {
    scope: Scope,
    expires: Instant,
    samples: VecDeque<MetricSample>,
}

pub struct TelemetryHub {
    config: TelemetryConfig,
    aggregates: VecDeque<AggregateSample>,
    leases: BTreeMap<DetailLeaseId, DetailLease>,
    next_lease: u64,
    dropped_detail_samples: u64,
}

impl TelemetryHub {
    pub fn new(config: TelemetryConfig) -> Result<Self> {
        if config.aggregate_capacity == 0
            || config.detail_capacity == 0
            || config.max_leases == 0
            || config.max_metrics_per_snapshot == 0
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Telemetry bounds must be positive",
            ));
        }
        Ok(Self {
            config,
            aggregates: VecDeque::new(),
            leases: BTreeMap::new(),
            next_lease: 0,
            dropped_detail_samples: 0,
        })
    }

    pub fn capture(&mut self, snapshot: &SessionSnapshot, now: Instant) -> Result<()> {
        self.expire(now);
        if self.aggregates.len() >= self.config.aggregate_capacity {
            self.aggregates.pop_front();
        }
        self.aggregates.push_back(AggregateSample {
            captured_at: snapshot.captured_at,
            session_id: snapshot.id,
            generation: snapshot.generation,
            revision: snapshot.revision,
            torrent_count: snapshot.torrents.len(),
            connected_peers: snapshot.peers.len(),
            downloaded_bytes: snapshot.downloaded_bytes,
            uploaded_bytes: snapshot.uploaded_bytes,
            download_rate: snapshot.download_rate.clone(),
            upload_rate: snapshot.upload_rate.clone(),
        });
        for lease in self.leases.values_mut() {
            let samples =
                snapshot_samples(snapshot, &lease.scope, self.config.max_metrics_per_snapshot);
            for sample in samples {
                if lease.samples.len() >= self.config.detail_capacity {
                    lease.samples.pop_front();
                    self.dropped_detail_samples = self.dropped_detail_samples.saturating_add(1);
                }
                lease.samples.push_back(sample);
            }
        }
        Ok(())
    }

    pub fn open_detail(
        &mut self,
        scope: Scope,
        ttl: Duration,
        now: Instant,
    ) -> Result<DetailLeaseId> {
        self.expire(now);
        if ttl.is_zero() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Detail lease duration must be positive",
            ));
        }
        if self.leases.len() >= self.config.max_leases {
            return Err(AppError::new(
                ErrorCode::ResourceLimit,
                "Detail lease limit reached",
            ));
        }
        let expires = now.checked_add(ttl).ok_or_else(|| {
            AppError::new(
                ErrorCode::InvalidInput,
                "Detail lease duration exceeds clock range",
            )
        })?;
        self.next_lease = self
            .next_lease
            .checked_add(1)
            .ok_or_else(|| AppError::new(ErrorCode::ResourceLimit, "Detail lease IDs exhausted"))?;
        let id = DetailLeaseId(self.next_lease);
        self.leases.insert(
            id,
            DetailLease {
                scope,
                expires,
                samples: VecDeque::new(),
            },
        );
        Ok(id)
    }

    pub fn renew_detail(&mut self, id: DetailLeaseId, ttl: Duration, now: Instant) -> Result<()> {
        self.expire(now);
        if ttl.is_zero() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Detail lease duration must be positive",
            ));
        }
        let expires = now.checked_add(ttl).ok_or_else(|| {
            AppError::new(
                ErrorCode::InvalidInput,
                "Detail lease duration exceeds clock range",
            )
        })?;
        self.leases
            .get_mut(&id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Detail lease expired or missing"))?
            .expires = expires;
        Ok(())
    }

    pub fn close_detail(&mut self, id: DetailLeaseId) {
        self.leases.remove(&id);
    }
    pub fn expire(&mut self, now: Instant) {
        self.leases.retain(|_, lease| lease.expires > now);
    }
    pub fn detail_samples(
        &self,
        id: DetailLeaseId,
        now: Instant,
    ) -> Result<&VecDeque<MetricSample>> {
        self.leases
            .get(&id)
            .filter(|lease| lease.expires > now)
            .map(|lease| &lease.samples)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Detail lease expired or missing"))
    }
    pub fn aggregates(&self) -> &VecDeque<AggregateSample> {
        &self.aggregates
    }
    pub fn active_leases(&self) -> usize {
        self.leases.len()
    }
    pub fn dropped_detail_samples(&self) -> u64 {
        self.dropped_detail_samples
    }
}

/// Extracts already-available snapshot values only for an explicitly requested
/// scope. It does not collect every peer/piece at each aggregate refresh.
pub fn snapshot_samples(
    snapshot: &SessionSnapshot,
    scope: &Scope,
    limit: usize,
) -> Vec<MetricSample> {
    let mut samples = Vec::new();
    let mut append = |name: &str, value: Presence<u64>, unit: MetricUnit, quality: Quality| {
        if samples.len() < limit {
            samples.push(MetricSample {
                name: name.into(),
                scope: scope.clone(),
                value: match value {
                    Presence::Present(value) => Presence::Present(MetricValue::Unsigned(value)),
                    Presence::Absent(reason) => Presence::Absent(reason),
                },
                unit,
                captured_at: snapshot.captured_at,
                window: Duration::ZERO,
                quality,
                source: "application.snapshot".into(),
            });
        }
    };
    match scope {
        Scope::Session => {
            append(
                "transfer.downloaded",
                Presence::Present(snapshot.downloaded_bytes),
                MetricUnit::Bytes,
                Quality::Exact,
            );
            append(
                "transfer.uploaded",
                Presence::Present(snapshot.uploaded_bytes),
                MetricUnit::Bytes,
                Quality::Exact,
            );
            append(
                "transfer.download_rate",
                snapshot.download_rate.clone(),
                MetricUnit::BytesPerSecond,
                Quality::Reported,
            );
            append(
                "transfer.upload_rate",
                snapshot.upload_rate.clone(),
                MetricUnit::BytesPerSecond,
                Quality::Reported,
            );
            append(
                "session.torrents",
                Presence::Present(snapshot.torrents.len() as u64),
                MetricUnit::Count,
                Quality::Exact,
            );
            append(
                "session.connected_peers",
                Presence::Present(snapshot.peers.len() as u64),
                MetricUnit::Count,
                Quality::Exact,
            );
        }
        Scope::Torrent(id) => {
            if let Some(torrent) = snapshot.torrents.iter().find(|torrent| torrent.id == *id) {
                append(
                    "transfer.downloaded",
                    Presence::Present(torrent.downloaded_bytes),
                    MetricUnit::Bytes,
                    Quality::Exact,
                );
                append(
                    "transfer.uploaded",
                    Presence::Present(torrent.uploaded_bytes),
                    MetricUnit::Bytes,
                    Quality::Exact,
                );
                append(
                    "content.verified",
                    Presence::Present(torrent.verified_bytes),
                    MetricUnit::Bytes,
                    Quality::Exact,
                );
                append(
                    "transfer.download_rate",
                    torrent.download_rate.clone(),
                    MetricUnit::BytesPerSecond,
                    Quality::Reported,
                );
                append(
                    "transfer.upload_rate",
                    torrent.upload_rate.clone(),
                    MetricUnit::BytesPerSecond,
                    Quality::Reported,
                );
            }
        }
        Scope::Peer(id) => {
            if let Some(peer) = snapshot.peers.iter().find(|peer| peer.connection_id == *id) {
                append(
                    "transfer.downloaded",
                    Presence::Present(peer.downloaded_bytes),
                    MetricUnit::Bytes,
                    Quality::Exact,
                );
                append(
                    "transfer.uploaded",
                    Presence::Present(peer.uploaded_bytes),
                    MetricUnit::Bytes,
                    Quality::Exact,
                );
                append(
                    "transfer.download_rate",
                    peer.download_rate.clone(),
                    MetricUnit::BytesPerSecond,
                    Quality::Reported,
                );
                append(
                    "transfer.upload_rate",
                    peer.upload_rate.clone(),
                    MetricUnit::BytesPerSecond,
                    Quality::Reported,
                );
                append(
                    "peer.pending_requests",
                    match &peer.pending_requests {
                        Presence::Present(v) => Presence::Present(u64::from(*v)),
                        Presence::Absent(reason) => Presence::Absent(reason.clone()),
                    },
                    MetricUnit::Count,
                    Quality::Reported,
                );
                append(
                    "peer.queued_bytes",
                    peer.queued_bytes.clone(),
                    MetricUnit::Bytes,
                    Quality::Reported,
                );
            }
        }
        _ => {}
    }
    for metric in snapshot
        .metrics
        .iter()
        .filter(|metric| &metric.scope == scope)
    {
        if samples.len() >= limit {
            break;
        }
        samples.push(metric.clone());
    }
    samples
}
