use crate::{AppError, ErrorCode, Result};
use std::fmt;

macro_rules! identifier {
    ($($name:ident),+ $(,)?) => {$ (
        #[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub u128);
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{:032x}", self.0)
            }
        }
    )+ };
}

identifier!(
    SessionId,
    TorrentId,
    ConnectionId,
    RequestId,
    OperationId,
    ProfileId,
    GroupId,
    RuleId,
    TraceId
);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Revision(pub u64);

impl Revision {
    pub fn next(self) -> Result<Self> {
        self.0
            .checked_add(1)
            .map(Self)
            .ok_or_else(|| AppError::new(ErrorCode::ResourceLimit, "Revision exhausted"))
    }
}

/// UTC Unix milliseconds. Monotonic durations must use std::time::Instant.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UtcMillis(pub u64);

impl UtcMillis {
    pub fn now() -> Result<Self> {
        let value = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| {
                AppError::new(ErrorCode::InvalidState, "System time predates Unix epoch")
            })?;
        u64::try_from(value.as_millis()).map(Self).map_err(|_| {
            AppError::new(
                ErrorCode::ResourceLimit,
                "Timestamp exceeds supported range",
            )
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hash20(pub [u8; 20]);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hash32(pub [u8; 32]);

fn decode_hex<const N: usize>(value: &str) -> Result<[u8; N]> {
    if value.len() != N * 2 {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Incorrect hash length",
        ));
    }
    let mut result = [0; N];
    for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        fn nibble(value: u8) -> Option<u8> {
            match value {
                b'0'..=b'9' => Some(value - b'0'),
                b'a'..=b'f' => Some(value - b'a' + 10),
                b'A'..=b'F' => Some(value - b'A' + 10),
                _ => None,
            }
        }
        result[index] = nibble(pair[0])
            .zip(nibble(pair[1]))
            .map(|(a, b)| (a << 4) | b)
            .ok_or_else(|| AppError::new(ErrorCode::InvalidInput, "Invalid hexadecimal hash"))?;
    }
    Ok(result)
}

macro_rules! hash_format {
    ($name:ident, $size:literal) => {
        impl $name {
            pub fn from_hex(value: &str) -> Result<Self> {
                decode_hex::<$size>(value).map(Self)
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                for byte in self.0 {
                    write!(f, "{byte:02x}")?;
                }
                Ok(())
            }
        }
    };
}
hash_format!(Hash20, 20);
hash_format!(Hash32, 32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TorrentHashes {
    V1(Hash20),
    V2(Hash32),
    Hybrid { v1: Hash20, v2: Hash32 },
}

impl TorrentHashes {
    pub fn v1(self) -> Option<Hash20> {
        match self {
            Self::V1(hash) | Self::Hybrid { v1: hash, .. } => Some(hash),
            Self::V2(_) => None,
        }
    }
    pub fn v2(self) -> Option<Hash32> {
        match self {
            Self::V2(hash) | Self::Hybrid { v2: hash, .. } => Some(hash),
            Self::V1(_) => None,
        }
    }
    /// True if the full identities share an alias. A v2 wire truncation is never
    /// considered an application identity.
    pub fn shares_alias(self, other: Self) -> bool {
        self.v1().zip(other.v1()).is_some_and(|(a, b)| a == b)
            || self.v2().zip(other.v2()).is_some_and(|(a, b)| a == b)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileId {
    pub torrent_id: TorrentId,
    pub metadata_revision: Revision,
    pub index: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PieceId {
    pub torrent_id: TorrentId,
    pub metadata_revision: Revision,
    pub index: u32,
}
