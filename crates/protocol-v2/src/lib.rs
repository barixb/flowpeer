//! Original, dependency-free metadata and integrity primitives.
//! This crate does not implement a torrent network engine.
#![forbid(unsafe_code)]

pub mod bencode;
pub mod hash;
pub mod magnet;
pub mod merkle;
pub mod metainfo;
pub mod wire;

use std::fmt;

pub use magnet::{Magnet, parse_magnet};
pub use metainfo::{
    Metainfo, TorrentFile, TorrentFormat, TorrentMetadata, parse_metainfo, parse_torrent,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_bytes: usize,
    pub max_depth: usize,
    pub max_nodes: usize,
    pub max_files: usize,
    pub max_piece_length: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 32 * 1024 * 1024,
            max_depth: 64,
            max_nodes: 1_000_000,
            max_files: 100_000,
            max_piece_length: 64 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidBencode { offset: usize, reason: &'static str },
    Limit(&'static str),
    Missing(&'static str),
    Invalid(&'static str),
    UnsupportedVersion(i128),
    UnsafePath(String),
    Integrity(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBencode { offset, reason } => {
                write!(f, "invalid bencode at {offset}: {reason}")
            }
            Self::Limit(s) => write!(f, "resource limit: {s}"),
            Self::Missing(s) => write!(f, "missing field: {s}"),
            Self::Invalid(s) => write!(f, "invalid field: {s}"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported metadata version: {v}"),
            Self::UnsafePath(_) => write!(f, "unsafe or ambiguous file path"),
            Self::Integrity(s) => write!(f, "integrity mismatch: {s}"),
        }
    }
}
impl std::error::Error for Error {}
