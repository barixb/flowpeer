use burstpeer_contracts::*;
use std::{collections::BTreeMap, time::Duration};

/// Extensible descriptors do not imply that a control has been implemented.
/// Capability state and individual sample absence remain authoritative.
pub struct ResourceRegistry {
    entries: BTreeMap<String, ResourceDescriptor>,
    capacity: usize,
}

impl ResourceRegistry {
    pub fn new(capacity: usize) -> Result<Self> {
        if capacity == 0 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Resource registry capacity must be positive",
            ));
        }
        Ok(Self {
            entries: BTreeMap::new(),
            capacity,
        })
    }
    pub fn register(&mut self, descriptor: ResourceDescriptor) -> Result<()> {
        if descriptor.name.is_empty()
            || descriptor.name.len() > 128
            || !descriptor
                .name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
            || descriptor.owner.is_empty()
            || descriptor.owner.len() > 128
            || descriptor.metric_names.len() > 64
            || descriptor.metric_names.iter().any(|name| name.len() > 128)
            || descriptor.collection_cost.len() > 1024
            || descriptor
                .control_capability
                .as_ref()
                .is_some_and(|name| name.len() > 128)
            || descriptor.range.is_some_and(|(min, max)| min > max)
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Invalid or unbounded resource descriptor",
            ));
        }
        if self.entries.contains_key(&descriptor.name) {
            return Err(AppError::new(
                ErrorCode::RevisionConflict,
                "Resource name already registered",
            ));
        }
        if self.entries.len() >= self.capacity {
            return Err(AppError::new(
                ErrorCode::ResourceLimit,
                "Resource registry capacity reached",
            ));
        }
        self.entries.insert(descriptor.name.clone(), descriptor);
        Ok(())
    }
    pub fn get(&self, name: &str) -> Option<&ResourceDescriptor> {
        self.entries.get(name)
    }
    pub fn descriptors(&self) -> impl Iterator<Item = &ResourceDescriptor> {
        self.entries.values()
    }
}

/// These values require no window, elevated permission or external service.
/// Process CPU/RAM remain absent until a platform collector is wired in.
pub fn system_resource_samples(captured_at: UtcMillis) -> Vec<MetricSample> {
    let common = |name: &str, value, unit, quality, source: &str| MetricSample {
        name: name.into(),
        scope: Scope::Session,
        value,
        unit,
        captured_at,
        window: Duration::ZERO,
        quality,
        source: source.into(),
    };
    let parallelism = std::thread::available_parallelism()
        .map(|value| Presence::Present(MetricValue::Unsigned(value.get() as u64)))
        .unwrap_or(Presence::Absent(AbsenceReason::PermissionDenied));
    vec![
        common(
            "system.available_parallelism",
            parallelism,
            MetricUnit::Count,
            Quality::Reported,
            "rust.std",
        ),
        common(
            "process.cpu_time",
            Presence::Absent(AbsenceReason::Unsupported),
            MetricUnit::Seconds,
            Quality::Unknown,
            "platform.collector.missing",
        ),
        common(
            "process.working_set",
            Presence::Absent(AbsenceReason::Unsupported),
            MetricUnit::Bytes,
            Quality::Unknown,
            "platform.collector.missing",
        ),
    ]
}
