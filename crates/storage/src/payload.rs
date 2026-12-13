use crate::{Result, SafeRoot, StorageError, path::open_payload, validate_layout_paths};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PayloadFile {
    pub relative_path: String,
    pub length: u64,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileRange {
    pub file_index: u32,
    pub file_offset: u64,
    pub length: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Durability {
    WrittenNotFlushed,
    FlushedToOs,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WriteReceipt {
    pub bytes_written: u64,
    pub durability: Durability,
}

/// Payload is never marked verified by this component: only the protocol has the expected hash.
/// Write/flush acknowledgements describe storage, not BitTorrent integrity.
pub struct PayloadStore {
    root: SafeRoot,
    files: Vec<PayloadFile>,
    starts: Vec<u64>,
    total: u64,
    max_io_bytes: usize,
}

impl PayloadStore {
    pub fn open(root: impl AsRef<Path>, files: Vec<PayloadFile>) -> Result<Self> {
        if files.len() > 100_000 {
            return Err(StorageError::ResourceLimit("payload file count".into()));
        }
        validate_layout_paths(files.iter().map(|f| f.relative_path.as_str()))?;
        let mut total = 0u64;
        let mut starts = Vec::with_capacity(files.len());
        for file in &files {
            starts.push(total);
            total = total
                .checked_add(file.length)
                .ok_or_else(|| StorageError::ResourceLimit("payload length overflow".into()))?;
        }
        Ok(Self {
            root: SafeRoot::create(root)?,
            files,
            starts,
            total,
            max_io_bytes: 8 * 1024 * 1024,
        })
    }
    pub fn root(&self) -> &Path {
        self.root.path()
    }
    pub fn files(&self) -> &[PayloadFile] {
        &self.files
    }
    pub fn total_length(&self) -> u64 {
        self.total
    }

    /// Creates missing files and checks existing lengths; never truncates an existing file.
    /// Existing content is permitted for user-requested recheck, and remains unverified.
    pub fn prepare(&self) -> Result<()> {
        // Check capacity before creating payload files. In particular Windows
        // set_len on ordinary NTFS files can exhaust a small destination while
        // provisioning a much larger torrent. Existing files are never credited
        // unless their opened handle has the expected length and safe identity.
        let required = self.new_file_bytes()?;
        if let Some(available) = crate::path::available_space(self.root.path())? {
            ensure_capacity(required, available)?;
        }
        for spec in &self.files {
            let (path, _guards) = self.root.prepare_file(&spec.relative_path, true)?;
            match fs::symlink_metadata(&path) {
                Ok(metadata) => {
                    crate::path::reject_link(&metadata)?;
                    let file = open_payload(&path, true, false)?;
                    if file.metadata()?.len() != spec.length {
                        return Err(StorageError::InvalidInput(
                            "existing payload length differs; no truncation performed".into(),
                        ));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let file = open_payload(&path, true, true)?;
                    file.set_len(spec.length)?;
                    file.sync_all()?;
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    fn new_file_bytes(&self) -> Result<u64> {
        let mut required = 0u64;
        for spec in &self.files {
            let existing = match self.root.prepare_file(&spec.relative_path, false) {
                Ok((path, _guards)) => match fs::symlink_metadata(&path) {
                    Ok(metadata) => {
                        crate::path::reject_link(&metadata)?;
                        let file = open_payload(&path, true, false)?;
                        if file.metadata()?.len() != spec.length {
                            return Err(StorageError::InvalidInput(
                                "existing payload length differs; no truncation performed".into(),
                            ));
                        }
                        true
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                    Err(error) => return Err(error.into()),
                },
                Err(StorageError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                    false
                }
                Err(error) => return Err(error),
            };
            if !existing {
                required = required.checked_add(spec.length).ok_or_else(|| {
                    StorageError::ResourceLimit("new file allocation overflow".into())
                })?;
            }
        }
        Ok(required)
    }

    pub fn map_range(&self, offset: u64, length: u64) -> Result<Vec<FileRange>> {
        let end = offset
            .checked_add(length)
            .ok_or_else(|| StorageError::InvalidInput("range overflow".into()))?;
        if end > self.total {
            return Err(StorageError::InvalidInput(
                "payload range outside layout".into(),
            ));
        }
        if length == 0 {
            return Ok(Vec::new());
        }
        let mut ranges = Vec::new();
        // Binary search skips preceding files, including arbitrary zero-length files.
        let mut index = self
            .starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1);
        while index < self.files.len() {
            let start = self.starts[index];
            let file_end = start + self.files[index].length;
            if start >= end {
                break;
            }
            let lower = offset.max(start);
            let upper = end.min(file_end);
            if upper > lower {
                ranges.push(FileRange {
                    file_index: index as u32,
                    file_offset: lower - start,
                    length: upper - lower,
                });
            }
            index += 1;
        }
        let mapped: u64 = ranges.iter().map(|r| r.length).sum();
        if mapped != length {
            return Err(StorageError::Integrity("incomplete range mapping".into()));
        }
        Ok(ranges)
    }

    fn checked_file(&self, index: u32, offset: u64, length: usize) -> Result<&PayloadFile> {
        let spec = self
            .files
            .get(index as usize)
            .ok_or_else(|| StorageError::InvalidInput("file index outside layout".into()))?;
        if length > self.max_io_bytes {
            return Err(StorageError::ResourceLimit(
                "single payload I/O exceeds 8 MiB".into(),
            ));
        }
        if offset
            .checked_add(length as u64)
            .is_none_or(|end| end > spec.length)
        {
            return Err(StorageError::InvalidInput(
                "file range outside layout".into(),
            ));
        }
        Ok(spec)
    }
    pub fn read_range(&self, index: u32, offset: u64, length: usize) -> Result<Vec<u8>> {
        let spec = self.checked_file(index, offset, length)?;
        let (path, _guards) = self.root.prepare_file(&spec.relative_path, false)?;
        let mut file = open_payload(&path, false, false)?;
        if file.metadata()?.len() != spec.length {
            return Err(StorageError::Integrity("payload length changed".into()));
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut bytes = vec![0; length];
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    }
    pub fn write_range(&self, index: u32, offset: u64, bytes: &[u8]) -> Result<WriteReceipt> {
        let spec = self.checked_file(index, offset, bytes.len())?;
        let (path, _guards) = self.root.prepare_file(&spec.relative_path, false)?;
        let mut file = open_payload(&path, true, false)?;
        if file.metadata()?.len() != spec.length {
            return Err(StorageError::Integrity("payload length changed".into()));
        }
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(bytes)?;
        Ok(WriteReceipt {
            bytes_written: bytes.len() as u64,
            durability: Durability::WrittenNotFlushed,
        })
    }
    pub fn flush_file(&self, index: u32) -> Result<Durability> {
        let spec = self.checked_file(index, 0, 0)?;
        let (path, _guards) = self.root.prepare_file(&spec.relative_path, false)?;
        let file = open_payload(&path, true, false)?;
        file.sync_all()?;
        Ok(Durability::FlushedToOs)
    }
    pub fn flush(&self) -> Result<Durability> {
        for index in 0..self.files.len() {
            self.flush_file(index as u32)?;
        }
        Ok(Durability::FlushedToOs)
    }
}

fn ensure_capacity(required: u64, available: u64) -> Result<()> {
    if required > available {
        return Err(StorageError::DiskFull {
            available,
            required,
        });
    }
    Ok(())
}

#[cfg(test)]
mod capacity_tests {
    use super::*;

    #[test]
    fn capacity_error_preserves_required_and_available_without_allocating_large_files() {
        assert!(ensure_capacity(0, 0).is_ok());
        assert!(ensure_capacity(10, 10).is_ok());
        assert!(matches!(
            ensure_capacity(148_603_182_386, 6_272_806_912),
            Err(StorageError::DiskFull {
                available: 6_272_806_912,
                required: 148_603_182_386
            })
        ));
    }
}
