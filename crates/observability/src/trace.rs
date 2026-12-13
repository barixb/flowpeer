use crate::snapshot_samples;
use burstpeer_contracts::*;
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

const HEADER: &str = "utc_ms\tscope\tmetric\tvalue\tunit\tquality\tsource\n";

#[derive(Debug, Clone)]
pub struct TraceConfig {
    pub directory: PathBuf,
    pub max_total_bytes: u64,
    pub max_active: usize,
    pub retention: Duration,
    pub max_metrics_per_snapshot: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraceState {
    Recording,
    Stopped,
    DurationLimit,
    ByteLimit,
    GlobalLimit,
    IoFailure,
}

#[derive(Debug, Clone)]
pub struct TraceStatus {
    pub id: TraceId,
    pub scope: Scope,
    pub path: PathBuf,
    pub bytes: u64,
    pub state: TraceState,
}

struct Record {
    status: TraceStatus,
    file: Option<File>,
    deadline: Instant,
    completed_at: Option<Instant>,
    max_bytes: u64,
    metric_names: Vec<String>,
}

pub struct TraceManager {
    config: TraceConfig,
    records: BTreeMap<TraceId, Record>,
    existing_bytes: u64,
    next_id: u128,
}

impl TraceManager {
    pub fn new(config: TraceConfig) -> Result<Self> {
        if config.max_total_bytes < HEADER.len() as u64
            || config.max_active == 0
            || config.max_metrics_per_snapshot == 0
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Trace bounds must be positive and fit the header",
            ));
        }
        fs::create_dir_all(&config.directory)?;
        if fs::symlink_metadata(&config.directory)?
            .file_type()
            .is_symlink()
        {
            return Err(AppError::new(
                ErrorCode::AccessDenied,
                "Trace directory cannot be a symbolic link",
            ));
        }
        let mut existing_bytes = 0_u64;
        for item in fs::read_dir(&config.directory)? {
            let item = item?;
            let metadata = fs::symlink_metadata(item.path())?;
            // Count all existing files conservatively. Never delete unrecognized
            // files or stale records from a different process automatically.
            if metadata.is_file() {
                existing_bytes = existing_bytes.checked_add(metadata.len()).ok_or_else(|| {
                    AppError::new(ErrorCode::ResourceLimit, "Trace directory size overflow")
                })?;
            }
        }
        let next_id = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        Ok(Self {
            config,
            records: BTreeMap::new(),
            existing_bytes,
            next_id,
        })
    }

    pub fn start(&mut self, request: TraceRequest, now: Instant) -> Result<TraceStatus> {
        self.maintain(now)?;
        if request.duration.is_zero()
            || request.max_bytes < HEADER.len() as u64
            || request.max_bytes > self.config.max_total_bytes
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Trace duration or byte budget is invalid",
            ));
        }
        if self
            .records
            .values()
            .filter(|record| record.file.is_some())
            .count()
            >= self.config.max_active
        {
            return Err(AppError::new(
                ErrorCode::ResourceLimit,
                "Active trace limit reached",
            ));
        }
        let total = self.total_bytes();
        if total.saturating_add(HEADER.len() as u64) > self.config.max_total_bytes {
            return Err(AppError::new(
                ErrorCode::ResourceLimit,
                "Trace directory byte budget exhausted",
            ));
        }
        let deadline = now.checked_add(request.duration).ok_or_else(|| {
            AppError::new(
                ErrorCode::InvalidInput,
                "Trace duration exceeds clock range",
            )
        })?;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| AppError::new(ErrorCode::ResourceLimit, "Trace IDs exhausted"))?;
        let id = TraceId(self.next_id);
        let path = self.config.directory.join(format!("trace-{id}.tsv"));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)?;
        if file.write_all(HEADER.as_bytes()).is_err() {
            self.existing_bytes = self.existing_bytes.saturating_add(
                file.metadata()
                    .map(|m| m.len())
                    .unwrap_or(HEADER.len() as u64),
            );
            return Err(AppError::new(ErrorCode::Io, "Trace header write failed"));
        }
        let status = TraceStatus {
            id,
            scope: request.scope,
            path,
            bytes: HEADER.len() as u64,
            state: TraceState::Recording,
        };
        self.records.insert(
            id,
            Record {
                status: status.clone(),
                file: Some(file),
                deadline,
                completed_at: None,
                max_bytes: request.max_bytes,
                metric_names: request.metric_names,
            },
        );
        Ok(status)
    }

    pub fn record_snapshot(&mut self, snapshot: &SessionSnapshot, now: Instant) -> Result<()> {
        self.maintain(now)?;
        let mut total = self.total_bytes();
        for record in self
            .records
            .values_mut()
            .filter(|record| record.file.is_some())
        {
            let samples = snapshot_samples(
                snapshot,
                &record.status.scope,
                self.config.max_metrics_per_snapshot,
            );
            for sample in samples {
                if !record.metric_names.is_empty() && !record.metric_names.contains(&sample.name) {
                    continue;
                }
                let line = format_sample(&sample);
                let length = line.len() as u64;
                if record.status.bytes.saturating_add(length) > record.max_bytes {
                    finish(record, TraceState::ByteLimit, now)?;
                    break;
                }
                if total.saturating_add(length) > self.config.max_total_bytes {
                    finish(record, TraceState::GlobalLimit, now)?;
                    break;
                }
                let Some(file) = &mut record.file else {
                    break;
                };
                if file.write_all(line.as_bytes()).is_err() {
                    // A partially written row still occupies disk and counts.
                    record.status.bytes = file
                        .metadata()
                        .map(|m| m.len())
                        .unwrap_or(record.status.bytes.saturating_add(length));
                    let _ = finish(record, TraceState::IoFailure, now);
                    return Err(AppError::new(ErrorCode::Io, "Trace write failed"));
                }
                record.status.bytes += length;
                total += length;
            }
        }
        Ok(())
    }

    pub fn stop(&mut self, id: TraceId, now: Instant) -> Result<TraceStatus> {
        let record = self
            .records
            .get_mut(&id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Trace not found"))?;
        if record.file.is_some() {
            finish(record, TraceState::Stopped, now)?;
        }
        Ok(record.status.clone())
    }

    pub fn stop_all(&mut self, now: Instant) -> Result<()> {
        for record in self.records.values_mut() {
            if record.file.is_some() {
                finish(record, TraceState::Stopped, now)?;
            }
        }
        Ok(())
    }

    pub fn maintain(&mut self, now: Instant) -> Result<()> {
        for record in self.records.values_mut() {
            if record.file.is_some() && now >= record.deadline {
                finish(record, TraceState::DurationLimit, now)?;
            }
        }
        let expired: Vec<_> = self
            .records
            .iter()
            .filter(|(_, record)| {
                record
                    .completed_at
                    .is_some_and(|at| now.saturating_duration_since(at) >= self.config.retention)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            if let Some(record) = self.records.get(&id) {
                // Only exact, locally-created files are removed. A replacement
                // symlink is rejected instead of following it.
                let metadata = fs::symlink_metadata(&record.status.path)?;
                if !metadata.is_file() || metadata.file_type().is_symlink() {
                    return Err(AppError::new(
                        ErrorCode::AccessDenied,
                        "Trace path changed type",
                    ));
                }
                fs::remove_file(&record.status.path)?;
            }
            self.records.remove(&id);
        }
        Ok(())
    }

    pub fn statuses(&self) -> Vec<TraceStatus> {
        self.records
            .values()
            .map(|record| record.status.clone())
            .collect()
    }
    pub fn status(&self, id: TraceId) -> Option<TraceStatus> {
        self.records.get(&id).map(|record| record.status.clone())
    }
    pub fn total_bytes(&self) -> u64 {
        self.records
            .values()
            .fold(self.existing_bytes, |total, record| {
                total.saturating_add(record.status.bytes)
            })
    }
    pub fn directory(&self) -> &Path {
        &self.config.directory
    }
}

fn finish(record: &mut Record, state: TraceState, now: Instant) -> Result<()> {
    let flush_failed = record
        .file
        .take()
        .is_some_and(|mut file| file.flush().and_then(|_| file.sync_all()).is_err());
    if flush_failed {
        record.status.state = TraceState::IoFailure;
        record.completed_at = Some(now);
        return Err(AppError::new(ErrorCode::Io, "Trace flush failed"));
    }
    record.status.state = state;
    record.completed_at = Some(now);
    Ok(())
}

fn token(value: &str) -> String {
    if value.len() > 128
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        "redacted".into()
    } else {
        value.into()
    }
}

fn format_sample(sample: &MetricSample) -> String {
    let value = match &sample.value {
        Presence::Present(MetricValue::Unsigned(v)) => v.to_string(),
        Presence::Present(MetricValue::Signed(v)) => v.to_string(),
        Presence::Present(MetricValue::Float(v)) if v.is_finite() => v.to_string(),
        Presence::Present(MetricValue::Boolean(v)) => v.to_string(),
        Presence::Present(MetricValue::Text(_)) => "redacted".into(),
        Presence::Present(MetricValue::Float(_)) => "absent:invalid_number".into(),
        Presence::Absent(AbsenceReason::Other(_)) => "absent:other".into(),
        Presence::Absent(reason) => format!("absent:{reason:?}"),
    };
    format!(
        "{}\t{:?}\t{}\t{}\t{:?}\t{:?}\t{}\n",
        sample.captured_at.0,
        sample.scope,
        token(&sample.name),
        value,
        sample.unit,
        sample.quality,
        token(&sample.source)
    )
}
