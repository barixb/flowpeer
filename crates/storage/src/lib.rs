//! Durable application records and payload access. No torrent engine state is invented here.
//! Application records are opaque bytes; secrets must use an external protected secret store.

mod archive;
mod checksum;
mod path;
mod payload;

pub use archive::{
    CommitReceipt, OperationRecord, OperationState, QuotaStatus, Record, ScanPage, Store,
    StoreOptions, Transaction,
};
pub use path::{SafeRoot, validate_layout_paths, validate_relative_path};
pub use payload::{Durability, FileRange, PayloadFile, PayloadStore, WriteReceipt};

use std::{fmt, io};

#[derive(Debug)]
pub enum StorageError {
    Io(io::Error),
    Integrity(String),
    UnsupportedSchema(u32),
    Conflict { expected: u64, actual: u64 },
    InvalidInput(String),
    UnsafePath(String),
    ResourceLimit(String),
    QuotaExceeded { remaining: u64, requested: u64 },
    DiskFull { available: u64, required: u64 },
    Locked,
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "storage I/O: {e}"),
            Self::Integrity(e) => write!(f, "storage integrity: {e}"),
            Self::UnsupportedSchema(v) => write!(f, "unsupported archive schema {v}"),
            Self::Conflict { expected, actual } => {
                write!(f, "revision conflict: expected {expected}, actual {actual}")
            }
            Self::InvalidInput(e) => write!(f, "invalid storage input: {e}"),
            Self::UnsafePath(e) => write!(f, "unsafe path: {e}"),
            Self::ResourceLimit(e) => write!(f, "storage resource limit: {e}"),
            Self::QuotaExceeded {
                remaining,
                requested,
            } => write!(
                f,
                "quota exhausted: {remaining} bytes remain, {requested} requested"
            ),
            Self::Locked => write!(f, "archive already has a writer"),
            Self::DiskFull {
                available,
                required,
            } => write!(
                f,
                "insufficient destination space: {required} bytes required for new files, {available} bytes available; select another destination or free disk space"
            ),
        }
    }
}

impl std::error::Error for StorageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}
impl From<io::Error> for StorageError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}
pub type Result<T> = std::result::Result<T, StorageError>;
