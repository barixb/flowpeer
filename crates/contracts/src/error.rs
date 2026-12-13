use std::fmt;

pub type Result<T> = std::result::Result<T, AppError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    InvalidInput,
    MetadataMissing,
    UnsupportedCapability,
    RevisionConflict,
    NotFound,
    InvalidState,
    ResourceLimit,
    NetworkConstraint,
    Protocol,
    Integrity,
    DiskFull,
    AccessDenied,
    PathConflict,
    Timeout,
    Cancelled,
    CorruptStorage,
    Io,
    Internal,
}

impl ErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidInput => "invalid_input",
            Self::MetadataMissing => "metadata_missing",
            Self::UnsupportedCapability => "unsupported_capability",
            Self::RevisionConflict => "revision_conflict",
            Self::NotFound => "not_found",
            Self::InvalidState => "invalid_state",
            Self::ResourceLimit => "resource_limit",
            Self::NetworkConstraint => "network_constraint",
            Self::Protocol => "protocol",
            Self::Integrity => "integrity",
            Self::DiskFull => "disk_full",
            Self::AccessDenied => "access_denied",
            Self::PathConflict => "path_conflict",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::CorruptStorage => "corrupt_storage",
            Self::Io => "io",
            Self::Internal => "internal",
        }
    }
}

/// Context is deliberately omitted: credentials, tracker passkeys and complete
/// request payloads must not accidentally enter logs or persisted events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: bool,
}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: false,
        }
    }

    pub fn retryable(mut self, retryable: bool) -> Self {
        self.retryable = retryable;
        self
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for AppError {}

impl From<std::io::Error> for AppError {
    fn from(error: std::io::Error) -> Self {
        let code = match error.kind() {
            std::io::ErrorKind::NotFound => ErrorCode::NotFound,
            std::io::ErrorKind::PermissionDenied => ErrorCode::AccessDenied,
            std::io::ErrorKind::AlreadyExists => ErrorCode::PathConflict,
            std::io::ErrorKind::TimedOut => ErrorCode::Timeout,
            std::io::ErrorKind::InvalidInput | std::io::ErrorKind::InvalidData => {
                ErrorCode::InvalidInput
            }
            _ => ErrorCode::Io,
        };
        // The raw error may contain a private path or remote URL.
        Self::new(code, "Operating system I/O operation failed")
    }
}
