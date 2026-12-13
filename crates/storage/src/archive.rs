use crate::{Result, SafeRoot, StorageError, checksum::crc64};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const MAGIC: &[u8; 8] = b"BPSNAP01";
const SCHEMA: u32 = 1;
const HEADER: usize = 40;
const MAX_KEY: usize = 512;
const QUOTA_PREFIX: &str = "@quota/";
const RESERVED_PREFIX: &str = "@reserved/";
const OP_PREFIX: &str = "@operation/";
static INSTANCE: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub struct StoreOptions {
    pub max_snapshot_bytes: u64,
    pub max_value_bytes: usize,
    pub max_records: usize,
    /// Old immutable generations retained after each commit (at least two).
    pub retained_generations: usize,
}
impl Default for StoreOptions {
    fn default() -> Self {
        Self {
            max_snapshot_bytes: 64 * 1024 * 1024,
            max_value_bytes: 8 * 1024 * 1024,
            max_records: 100_000,
            retained_generations: 3,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Record {
    pub key: String,
    pub value: Vec<u8>,
}
#[derive(Clone, Debug)]
pub struct ScanPage {
    pub revision: u64,
    pub records: Vec<Record>,
    pub next_after: Option<String>,
}
#[derive(Clone, Debug)]
pub struct CommitReceipt {
    pub revision: u64,
    /// A failed old-generation cleanup does not undo a successful commit.
    pub cleanup_failures: usize,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QuotaStatus {
    pub period: u64,
    pub limit: u64,
    pub reserved: u64,
}
impl QuotaStatus {
    pub fn remaining(self) -> u64 {
        self.limit.saturating_sub(self.reserved)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OperationState {
    Started,
    DestinationVerified,
    Completed,
    Cancelled,
    Failed,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OperationRecord {
    pub id: String,
    pub kind: String,
    pub target_id: String,
    pub state: OperationState,
    pub updated_unix_ms: u64,
}

/// A detached optimistic transaction. Dropping it is an explicit rollback.
#[derive(Clone)]
pub struct Transaction {
    instance_id: u64,
    base_revision: u64,
    records: BTreeMap<String, Vec<u8>>,
    encoded_bytes: u64,
    options: StoreOptions,
}

pub struct Store {
    instance_id: u64,
    root: SafeRoot,
    _lock: File,
    revision: u64,
    records: BTreeMap<String, Vec<u8>>,
    options: StoreOptions,
    #[cfg(not(windows))]
    lock_path: PathBuf,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_options(path, StoreOptions::default())
    }

    pub fn open_with_options(path: impl AsRef<Path>, options: StoreOptions) -> Result<Self> {
        if options.max_snapshot_bytes < HEADER as u64
            || options.max_snapshot_bytes > usize::MAX as u64 - 1
            || options.max_value_bytes == 0
            || options.max_records == 0
            || options.retained_generations < 2
        {
            return Err(StorageError::InvalidInput("invalid archive limits".into()));
        }
        let root = SafeRoot::create(path)?;
        let lock_path = root.path().join("writer.lock");
        let lock = writer_lock(&lock_path)?;
        let result = (|| {
            let generations = generations(root.path())?;
            let (revision, records) = if let Some((revision, path)) = generations.last() {
                let (decoded_revision, records) = read_snapshot(path, &options)?;
                if *revision != decoded_revision {
                    return Err(StorageError::Integrity(
                        "generation filename/header mismatch".into(),
                    ));
                }
                (decoded_revision, records)
            } else {
                (0, BTreeMap::new())
            };
            // Only the exclusive writer may remove unpublished leftovers. They never become state.
            for entry in fs::read_dir(root.path())? {
                let entry = entry?;
                if entry.file_name().to_str().is_some_and(|n| {
                    n.starts_with(".pending-")
                        && n[9..].bytes().all(|b| b.is_ascii_digit() || b == b'-')
                }) {
                    fs::remove_file(entry.path())?;
                }
            }
            Ok(Self {
                instance_id: INSTANCE.fetch_add(1, Ordering::Relaxed),
                root,
                _lock: lock,
                revision,
                records,
                options,
                #[cfg(not(windows))]
                lock_path: lock_path.clone(),
            })
        })();
        #[cfg(not(windows))]
        if result.is_err() {
            let _ = fs::remove_file(lock_path);
        }
        result
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn root(&self) -> &Path {
        self.root.path()
    }
    pub fn get(&self, key: &str) -> Option<&[u8]> {
        self.records.get(key).map(Vec::as_slice)
    }
    pub fn begin(&self) -> Transaction {
        Transaction {
            instance_id: self.instance_id,
            base_revision: self.revision,
            records: self.records.clone(),
            encoded_bytes: HEADER as u64
                + self
                    .records
                    .iter()
                    .map(|(key, value)| record_bytes(key, value))
                    .sum::<u64>(),
            options: self.options.clone(),
        }
    }

    pub fn scan(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: usize,
        expected_revision: Option<u64>,
    ) -> Result<ScanPage> {
        if let Some(expected) = expected_revision.filter(|expected| *expected != self.revision) {
            return Err(StorageError::Conflict {
                expected,
                actual: self.revision,
            });
        }
        if limit == 0 || limit > 1000 {
            return Err(StorageError::InvalidInput(
                "page limit must be 1..=1000".into(),
            ));
        }
        let mut iter = self
            .records
            .iter()
            .filter(|(k, _)| k.starts_with(prefix) && after.is_none_or(|a| k.as_str() > a));
        let records: Vec<_> = iter
            .by_ref()
            .take(limit)
            .map(|(key, value)| Record {
                key: key.clone(),
                value: value.clone(),
            })
            .collect();
        let next_after = if iter.next().is_some() {
            records.last().map(|r| r.key.clone())
        } else {
            None
        };
        Ok(ScanPage {
            revision: self.revision,
            records,
            next_after,
        })
    }

    /// A commit is visible only after a complete fsynced generation is published.
    /// Crash recovery ignores pending files; committed corruption fails closed.
    pub fn commit(&mut self, transaction: Transaction) -> Result<CommitReceipt> {
        if transaction.instance_id != self.instance_id {
            return Err(StorageError::InvalidInput(
                "transaction belongs to another archive instance".into(),
            ));
        }
        if transaction.base_revision != self.revision {
            return Err(StorageError::Conflict {
                expected: transaction.base_revision,
                actual: self.revision,
            });
        }
        let revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| StorageError::ResourceLimit("revision exhausted".into()))?;
        let encoded = encode_snapshot(revision, &transaction.records, &self.options)?;
        let pending = self
            .root
            .path()
            .join(format!(".pending-{}-{revision:020}", std::process::id()));
        let destination = self.root.path().join(generation_name(revision));
        // A leftover pending file is never accepted as state; use create_new to avoid overwriting it.
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&pending)?;
        if let Err(error) = file.write_all(&encoded).and_then(|()| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(&pending);
            return Err(error.into());
        }
        drop(file);
        if let Err(error) = publish_new_file(&pending, &destination) {
            let _ = fs::remove_file(&pending);
            return Err(error);
        }
        self.records = transaction.records;
        self.revision = revision;
        let mut cleanup_failures = 0;
        match generations(self.root.path()) {
            Ok(versions) => {
                let remove_count = versions
                    .len()
                    .saturating_sub(self.options.retained_generations);
                for (_, path) in versions.into_iter().take(remove_count) {
                    if fs::remove_file(path).is_err() {
                        cleanup_failures += 1;
                    }
                }
            }
            Err(_) => cleanup_failures += 1,
        }
        Ok(CommitReceipt {
            revision,
            cleanup_failures,
        })
    }

    /// Produces a standalone, verified snapshot. Destination must not already exist.
    pub fn backup_to(&self, destination: impl AsRef<Path>) -> Result<()> {
        let destination = destination.as_ref();
        let parent = destination
            .parent()
            .ok_or_else(|| StorageError::UnsafePath("backup needs a parent directory".into()))?;
        let safe_parent = SafeRoot::create(parent)?;
        let name = destination
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| StorageError::UnsafePath("backup filename is not Unicode".into()))?;
        crate::validate_relative_path(name)?;
        let destination = safe_parent.path().join(name);
        let encoded = encode_snapshot(self.revision, &self.records, &self.options)?;
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&destination)?;
        file.write_all(&encoded)?;
        file.sync_all()?;
        drop(file);
        let (revision, records) = read_snapshot(&destination, &self.options)?;
        if revision != self.revision || records != self.records {
            return Err(StorageError::Integrity("backup verification failed".into()));
        }
        Ok(())
    }

    /// Read a backup without acquiring it as a live archive.
    pub fn inspect_backup(
        path: impl AsRef<Path>,
        options: &StoreOptions,
    ) -> Result<(u64, Vec<Record>)> {
        let (revision, records) = read_snapshot(path.as_ref(), options)?;
        Ok((
            revision,
            records
                .into_iter()
                .map(|(key, value)| Record { key, value })
                .collect(),
        ))
    }

    pub fn quota(&self, id: &str) -> Result<Option<QuotaStatus>> {
        valid_id(id)?;
        self.get(&format!("{QUOTA_PREFIX}{id}"))
            .map(decode_quota)
            .transpose()
    }

    pub fn operation(&self, id: &str) -> Result<Option<OperationRecord>> {
        valid_id(id)?;
        self.get(&format!("{OP_PREFIX}{id}"))
            .map(|bytes| decode_operation(id, bytes))
            .transpose()
    }
}

#[cfg(not(windows))]
impl Drop for Store {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.lock_path);
    }
}

impl Transaction {
    pub fn base_revision(&self) -> u64 {
        self.base_revision
    }
    pub fn get(&self, key: &str) -> Option<&[u8]> {
        self.records.get(key).map(Vec::as_slice)
    }
    pub fn put(&mut self, key: impl Into<String>, value: impl Into<Vec<u8>>) -> Result<()> {
        let key = key.into();
        if key.starts_with('@') {
            return Err(StorageError::InvalidInput(
                "reserved record namespace".into(),
            ));
        }
        self.put_internal(key, value.into())
    }
    fn put_internal(&mut self, key: String, value: Vec<u8>) -> Result<()> {
        valid_key(&key)?;
        if value.len() > self.options.max_value_bytes {
            return Err(StorageError::ResourceLimit("record value too large".into()));
        }
        if !self.records.contains_key(&key) && self.records.len() >= self.options.max_records {
            return Err(StorageError::ResourceLimit("too many records".into()));
        }
        let next_size = self.encoded_bytes
            - self
                .records
                .get(&key)
                .map_or(0, |previous| record_bytes(&key, previous))
            + record_bytes(&key, &value);
        if next_size > self.options.max_snapshot_bytes {
            return Err(StorageError::ResourceLimit(
                "transaction exceeds snapshot capacity".into(),
            ));
        }
        self.records.insert(key, value);
        self.encoded_bytes = next_size;
        Ok(())
    }
    pub fn remove(&mut self, key: &str) -> Result<bool> {
        if key.starts_with('@') {
            return Err(StorageError::InvalidInput(
                "reserved record namespace".into(),
            ));
        }
        if let Some(value) = self.records.remove(key) {
            self.encoded_bytes -= record_bytes(key, &value);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Reserve quota DURABLY by committing this transaction BEFORE payload is authorized.
    /// Unconsumed reservations survive crashes and are intentionally not refunded implicitly.
    /// Period IDs must be monotonically increasing, independently of wall-clock rollback.
    pub fn reserve_quota(
        &mut self,
        id: &str,
        period: u64,
        limit: u64,
        amount: u64,
        reservation_id: &str,
    ) -> Result<QuotaStatus> {
        valid_id(id)?;
        valid_id(reservation_id)?;
        let quota_key = format!("{QUOTA_PREFIX}{id}");
        let reservation_key = format!("{RESERVED_PREFIX}{id}/{reservation_id}");
        let current = self.get(&quota_key).map(decode_quota).transpose()?;
        if let Some(existing) = self.get(&reservation_key) {
            if existing.len() != 40
                || u64_at(existing, 0)? != period
                || u64_at(existing, 8)? != amount
                || u64_at(existing, 16)? != limit
            {
                return Err(StorageError::InvalidInput(
                    "reservation ID reused with different content".into(),
                ));
            }
            if u64_at(existing, 24)? != 0 {
                return Err(StorageError::InvalidInput(
                    "reservation is already settled".into(),
                ));
            }
            let current = current
                .ok_or_else(|| StorageError::Integrity("reservation without quota".into()))?;
            if current.period != period {
                return Err(StorageError::InvalidInput(
                    "reservation belongs to an expired quota period".into(),
                ));
            }
            return Ok(current);
        }
        let reserved = match current {
            Some(q) if period < q.period => {
                return Err(StorageError::InvalidInput(
                    "quota period cannot move backwards".into(),
                ));
            }
            Some(q) if period == q.period => q.reserved,
            _ => 0,
        };
        let remaining = limit.saturating_sub(reserved);
        if amount > remaining {
            return Err(StorageError::QuotaExceeded {
                remaining,
                requested: amount,
            });
        }
        let quota = QuotaStatus {
            period,
            limit,
            reserved: reserved
                .checked_add(amount)
                .ok_or_else(|| StorageError::ResourceLimit("quota overflow".into()))?,
        };
        let mut quota_bytes = Vec::with_capacity(24);
        quota_bytes.extend_from_slice(&quota.period.to_le_bytes());
        quota_bytes.extend_from_slice(&quota.limit.to_le_bytes());
        quota_bytes.extend_from_slice(&quota.reserved.to_le_bytes());
        let mut reservation_bytes = Vec::with_capacity(40);
        reservation_bytes.extend_from_slice(&period.to_le_bytes());
        reservation_bytes.extend_from_slice(&amount.to_le_bytes());
        reservation_bytes.extend_from_slice(&limit.to_le_bytes());
        reservation_bytes.extend_from_slice(&0u64.to_le_bytes()); // unsettled
        reservation_bytes.extend_from_slice(&0u64.to_le_bytes()); // actual consumed bytes when settled
        // Preflight both insertions so a rejected reservation does not mutate the transaction.
        let additional = usize::from(!self.records.contains_key(&quota_key))
            + usize::from(!self.records.contains_key(&reservation_key));
        if self.records.len().saturating_add(additional) > self.options.max_records
            || self.options.max_value_bytes < 40
        {
            return Err(StorageError::ResourceLimit("quota record capacity".into()));
        }
        let next_size = self.encoded_bytes
            - self
                .records
                .get(&quota_key)
                .map_or(0, |value| record_bytes(&quota_key, value))
            - self
                .records
                .get(&reservation_key)
                .map_or(0, |value| record_bytes(&reservation_key, value))
            + record_bytes(&quota_key, &quota_bytes)
            + record_bytes(&reservation_key, &reservation_bytes);
        if next_size > self.options.max_snapshot_bytes {
            return Err(StorageError::ResourceLimit(
                "quota snapshot capacity".into(),
            ));
        }
        self.put_internal(quota_key, quota_bytes)?;
        self.put_internal(reservation_key, reservation_bytes)?;
        Ok(quota)
    }

    /// Reconcile one reservation once transport has stopped using it. A crash before this
    /// commit leaves the full reservation spent; a repeated identical settlement is idempotent.
    pub fn settle_quota_reservation(
        &mut self,
        id: &str,
        period: u64,
        reservation_id: &str,
        consumed_bytes: u64,
    ) -> Result<QuotaStatus> {
        valid_id(id)?;
        valid_id(reservation_id)?;
        let quota_key = format!("{QUOTA_PREFIX}{id}");
        let reservation_key = format!("{RESERVED_PREFIX}{id}/{reservation_id}");
        let mut quota = self
            .get(&quota_key)
            .map(decode_quota)
            .transpose()?
            .ok_or_else(|| StorageError::InvalidInput("quota not found".into()))?;
        let reservation = self
            .get(&reservation_key)
            .ok_or_else(|| StorageError::InvalidInput("reservation not found".into()))?;
        if reservation.len() != 40 {
            return Err(StorageError::Integrity("reservation length".into()));
        }
        let original = u64_at(reservation, 8)?;
        if quota.period != period || u64_at(reservation, 0)? != period || consumed_bytes > original
        {
            return Err(StorageError::InvalidInput(
                "reservation period or consumed bytes invalid".into(),
            ));
        }
        if u64_at(reservation, 24)? == 1 {
            if u64_at(reservation, 32)? == consumed_bytes {
                return Ok(quota);
            }
            return Err(StorageError::InvalidInput(
                "settlement content conflict".into(),
            ));
        }
        if u64_at(reservation, 24)? != 0 {
            return Err(StorageError::Integrity("reservation state".into()));
        }
        quota.reserved = quota
            .reserved
            .checked_sub(original - consumed_bytes)
            .ok_or_else(|| StorageError::Integrity("quota refund underflow".into()))?;
        let mut reservation = reservation.to_vec();
        reservation[24..32].copy_from_slice(&1u64.to_le_bytes());
        reservation[32..40].copy_from_slice(&consumed_bytes.to_le_bytes());
        let mut encoded_quota = Vec::with_capacity(24);
        encoded_quota.extend_from_slice(&period.to_le_bytes());
        encoded_quota.extend_from_slice(&quota.limit.to_le_bytes());
        encoded_quota.extend_from_slice(&quota.reserved.to_le_bytes());
        self.put_internal(quota_key, encoded_quota)?;
        self.put_internal(reservation_key, reservation)?;
        Ok(quota)
    }

    pub fn record_operation(&mut self, record: &OperationRecord) -> Result<()> {
        valid_id(&record.id)?;
        valid_id(&record.kind)?;
        valid_id(&record.target_id)?;
        let key = format!("{OP_PREFIX}{}", record.id);
        if let Some(existing) = self.get(&key) {
            let previous = decode_operation(&record.id, existing)?;
            if previous.kind != record.kind || previous.target_id != record.target_id {
                return Err(StorageError::InvalidInput(
                    "operation ID content conflict".into(),
                ));
            }
            if previous.updated_unix_ms > record.updated_unix_ms {
                return Err(StorageError::InvalidInput(
                    "operation timestamp moved backwards".into(),
                ));
            }
            let terminal = matches!(
                previous.state,
                OperationState::Completed | OperationState::Cancelled | OperationState::Failed
            );
            if terminal && previous.state != record.state {
                return Err(StorageError::InvalidInput(
                    "terminal operation cannot transition".into(),
                ));
            }
        }
        let mut bytes = vec![match record.state {
            OperationState::Started => 0,
            OperationState::DestinationVerified => 1,
            OperationState::Completed => 2,
            OperationState::Cancelled => 3,
            OperationState::Failed => 4,
        }];
        bytes.extend_from_slice(&record.updated_unix_ms.to_le_bytes());
        bytes.extend_from_slice(&(record.kind.len() as u16).to_le_bytes());
        bytes.extend_from_slice(record.kind.as_bytes());
        bytes.extend_from_slice(record.target_id.as_bytes());
        self.put_internal(key, bytes)
    }
}

fn valid_key(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > MAX_KEY || key.chars().any(char::is_control) {
        return Err(StorageError::InvalidInput(
            "record key empty, long or contains controls".into(),
        ));
    }
    Ok(())
}
fn record_bytes(key: &str, value: &[u8]) -> u64 {
    8 + key.len() as u64 + value.len() as u64
}
fn valid_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(StorageError::InvalidInput(
            "ID must contain 1..=128 ASCII letters/digits/_/-".into(),
        ));
    }
    Ok(())
}
fn decode_quota(bytes: &[u8]) -> Result<QuotaStatus> {
    if bytes.len() != 24 {
        return Err(StorageError::Integrity("quota length".into()));
    }
    Ok(QuotaStatus {
        period: u64_at(bytes, 0)?,
        limit: u64_at(bytes, 8)?,
        reserved: u64_at(bytes, 16)?,
    })
}
fn decode_operation(id: &str, bytes: &[u8]) -> Result<OperationRecord> {
    if bytes.len() < 11 {
        return Err(StorageError::Integrity("operation length".into()));
    }
    let state = match bytes[0] {
        0 => OperationState::Started,
        1 => OperationState::DestinationVerified,
        2 => OperationState::Completed,
        3 => OperationState::Cancelled,
        4 => OperationState::Failed,
        _ => return Err(StorageError::Integrity("operation state".into())),
    };
    let kind_len = u16::from_le_bytes([bytes[9], bytes[10]]) as usize;
    if kind_len > bytes.len() - 11 {
        return Err(StorageError::Integrity("operation field length".into()));
    }
    let kind = std::str::from_utf8(&bytes[11..11 + kind_len])
        .map_err(|_| StorageError::Integrity("operation UTF8".into()))?
        .to_owned();
    let target_id = std::str::from_utf8(&bytes[11 + kind_len..])
        .map_err(|_| StorageError::Integrity("operation UTF8".into()))?
        .to_owned();
    valid_id(&kind)?;
    valid_id(&target_id)?;
    Ok(OperationRecord {
        id: id.into(),
        kind,
        target_id,
        state,
        updated_unix_ms: u64_at(bytes, 1)?,
    })
}

fn generation_name(revision: u64) -> String {
    format!("state-{revision:020}.bps")
}
fn generations(root: &Path) -> Result<Vec<(u64, PathBuf)>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.len() == 30
            && name.starts_with("state-")
            && name.ends_with(".bps")
            && name[6..26].bytes().all(|b| b.is_ascii_digit())
        {
            let revision = name[6..26]
                .parse()
                .map_err(|_| StorageError::Integrity("generation revision overflow".into()))?;
            let metadata = fs::symlink_metadata(entry.path())?;
            crate::path::reject_link(&metadata)?;
            if !metadata.is_file() {
                return Err(StorageError::Integrity("generation is not a file".into()));
            }
            files.push((revision, entry.path()));
        }
    }
    files.sort_by_key(|v| v.0);
    Ok(files)
}
fn encode_snapshot(
    revision: u64,
    records: &BTreeMap<String, Vec<u8>>,
    options: &StoreOptions,
) -> Result<Vec<u8>> {
    if records.len() > options.max_records || records.len() > u32::MAX as usize {
        return Err(StorageError::ResourceLimit("record count".into()));
    }
    let mut total = HEADER as u64;
    for (key, value) in records {
        valid_key(key)?;
        if value.len() > options.max_value_bytes || value.len() > u32::MAX as usize {
            return Err(StorageError::ResourceLimit("record value".into()));
        }
        total = total
            .checked_add(8 + key.len() as u64 + value.len() as u64)
            .ok_or_else(|| StorageError::ResourceLimit("snapshot length overflow".into()))?;
    }
    if total > options.max_snapshot_bytes || total > usize::MAX as u64 {
        return Err(StorageError::ResourceLimit("snapshot capacity".into()));
    }
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&SCHEMA.to_le_bytes());
    out.extend_from_slice(&revision.to_le_bytes());
    out.extend_from_slice(&(records.len() as u32).to_le_bytes());
    out.extend_from_slice(&(total - HEADER as u64).to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    for (key, value) in records {
        out.extend_from_slice(&(key.len() as u32).to_le_bytes());
        out.extend_from_slice(&(value.len() as u32).to_le_bytes());
        out.extend_from_slice(key.as_bytes());
        out.extend_from_slice(value);
    }
    let checksum = envelope_checksum(&out);
    out[32..40].copy_from_slice(&checksum.to_le_bytes());
    Ok(out)
}
fn envelope_checksum(bytes: &[u8]) -> u64 {
    // CRC the header without the checksum field and the payload as a single stream.
    let mut checksum_input = Vec::with_capacity(bytes.len().saturating_sub(8));
    checksum_input.extend_from_slice(&bytes[..32]);
    checksum_input.extend_from_slice(&bytes[40..]);
    crc64(&checksum_input)
}
fn read_snapshot(path: &Path, options: &StoreOptions) -> Result<(u64, BTreeMap<String, Vec<u8>>)> {
    let metadata = fs::symlink_metadata(path)?;
    crate::path::reject_link(&metadata)?;
    if metadata.len() < HEADER as u64 || metadata.len() > options.max_snapshot_bytes {
        return Err(StorageError::Integrity(
            "snapshot size outside limits".into(),
        ));
    }
    let file = crate::path::open_payload(path, false, false)?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(options.max_snapshot_bytes + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != metadata.len() || &bytes[..8] != MAGIC {
        return Err(StorageError::Integrity(
            "snapshot magic or concurrent length change".into(),
        ));
    }
    let schema = u32_at(&bytes, 8)?;
    if schema != SCHEMA {
        return Err(StorageError::UnsupportedSchema(schema));
    }
    let revision = u64_at(&bytes, 12)?;
    let count = u32_at(&bytes, 20)? as usize;
    if count > options.max_records
        || u64_at(&bytes, 24)? != (bytes.len() - HEADER) as u64
        || u64_at(&bytes, 32)? != envelope_checksum(&bytes)
    {
        return Err(StorageError::Integrity(
            "snapshot checksum, size or record count".into(),
        ));
    }
    let mut position = HEADER;
    let mut records = BTreeMap::new();
    let mut previous_key: Option<String> = None;
    for _ in 0..count {
        let key_len = u32_at(&bytes, position)? as usize;
        let value_len = u32_at(&bytes, position + 4)? as usize;
        position += 8;
        if key_len > MAX_KEY
            || value_len > options.max_value_bytes
            || key_len
                .checked_add(value_len)
                .is_none_or(|n| n > bytes.len().saturating_sub(position))
        {
            return Err(StorageError::Integrity("record bounds".into()));
        }
        let key = std::str::from_utf8(&bytes[position..position + key_len])
            .map_err(|_| StorageError::Integrity("record key UTF8".into()))?
            .to_owned();
        valid_key(&key)?;
        if previous_key.as_ref().is_some_and(|p| p >= &key) {
            return Err(StorageError::Integrity(
                "record keys not strictly sorted".into(),
            ));
        }
        position += key_len;
        records.insert(key.clone(), bytes[position..position + value_len].to_vec());
        position += value_len;
        previous_key = Some(key);
    }
    if position != bytes.len() {
        return Err(StorageError::Integrity("trailing snapshot bytes".into()));
    }
    Ok((revision, records))
}
fn u32_at(bytes: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        bytes
            .get(offset..offset + 4)
            .ok_or_else(|| StorageError::Integrity("truncated integer".into()))?
            .try_into()
            .expect("exact checked length"),
    ))
}
fn u64_at(bytes: &[u8], offset: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(
        bytes
            .get(offset..offset + 8)
            .ok_or_else(|| StorageError::Integrity("truncated integer".into()))?
            .try_into()
            .expect("exact checked length"),
    ))
}

#[cfg(windows)]
fn writer_lock(path: &Path) -> Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(0x0020_0000)
        .open(path)
    {
        Ok(file) => {
            crate::path::reject_link(&file.metadata()?)?;
            Ok(file)
        }
        Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) => Err(StorageError::Locked),
        Err(e) => Err(e.into()),
    }
}
#[cfg(not(windows))]
fn writer_lock(path: &Path) -> Result<File> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => Ok(file),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(StorageError::Locked),
        Err(e) => Err(e.into()),
    }
}

#[cfg(windows)]
fn publish_new_file(source: &Path, destination: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    // No REPLACE_EXISTING: a published generation can never be silently overwritten.
    // WRITE_THROUGH requests completion of the filesystem move before return.
    let result = unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), 0x8) };
    if result == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}
#[cfg(not(windows))]
fn publish_new_file(source: &Path, destination: &Path) -> Result<()> {
    // Hard-link atomically refuses an existing destination, unlike rename on Unix.
    fs::hard_link(source, destination)?;
    File::open(destination.parent().expect("generation has parent"))?.sync_all()?;
    fs::remove_file(source)?;
    Ok(())
}
