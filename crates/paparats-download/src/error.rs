use paparats_core::DownloadErrorCode;
use paparats_install::{Cancelled, InstallError};

/// Errors of the download engine and its transfers.
#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("download was cancelled")]
    Cancelled,
    #[error("the package has no download URL")]
    MissingUrl,
    #[error("the package manifest has no SHA-256 hash")]
    MissingHash,
    #[error("invalid download URL: {0}")]
    InvalidUrl(String),
    #[error("host is not on the network allowlist: {0}")]
    HostNotAllowed(String),
    #[error("plain HTTP is only allowed for loopback hosts: {0}")]
    InsecureUrl(String),
    #[error("server answered HTTP {0}")]
    Http(u16),
    #[error("network error: {0}")]
    Network(String),
    #[error("download is larger than the manifest says ({expected} bytes)")]
    TooLarge { expected: u64 },
    #[error("not enough free disk space (need {required} bytes, {available} bytes available)")]
    DiskFull { required: u64, available: u64 },
    #[error("SHA-256 mismatch: expected {expected}, got {actual}")]
    HashMismatch { expected: String, actual: String },
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    #[error("install failed: {0}")]
    Install(#[from] InstallError),
    #[error("invalid download concurrency {0} (must be at least 1)")]
    InvalidConcurrency(u8),
}

impl DownloadError {
    /// Machine-readable reason mapped to localised UI copy.
    pub fn code(&self) -> DownloadErrorCode {
        match self {
            Self::Http(404 | 410) => DownloadErrorCode::AssetNotFound,
            Self::Http(_) => DownloadErrorCode::Http,
            Self::Network(_) => DownloadErrorCode::Network,
            Self::HashMismatch { .. } => DownloadErrorCode::HashMismatch,
            Self::DiskFull { .. } => DownloadErrorCode::DiskFull,
            Self::Install(e) => install_error_code(e),
            _ => DownloadErrorCode::Unknown,
        }
    }
}

/// Maps an [`InstallError`] to the wire [`DownloadErrorCode`].
pub fn install_error_code(error: &InstallError) -> DownloadErrorCode {
    match error {
        InstallError::HashMismatch => DownloadErrorCode::HashMismatch,
        InstallError::Unsigned => DownloadErrorCode::Unsigned,
        InstallError::BadSignature(_) => DownloadErrorCode::BadSignature,
        InstallError::SignerMismatch { .. } => DownloadErrorCode::SignerMismatch,
        InstallError::ElevationDeclined => DownloadErrorCode::ElevationDeclined,
        InstallError::NeedsMachineWide => DownloadErrorCode::NeedsMachineWide,
        InstallError::InstallerCancelled => DownloadErrorCode::InstallerCancelled,
        InstallError::Busy => DownloadErrorCode::Busy,
        InstallError::TimedOut => DownloadErrorCode::TimedOut,
        InstallError::DiskFull { .. } => DownloadErrorCode::DiskFull,
        InstallError::AppRunning => DownloadErrorCode::AppRunning,
        InstallError::ExitCode(_) => DownloadErrorCode::ExitCode,
        _ => DownloadErrorCode::Unknown,
    }
}

impl From<Cancelled> for DownloadError {
    fn from(_: Cancelled) -> Self {
        Self::Cancelled
    }
}

impl From<reqwest::Error> for DownloadError {
    fn from(e: reqwest::Error) -> Self {
        // `without_url` keeps query strings (tokens) out of messages and logs.
        Self::Network(e.without_url().to_string())
    }
}
