//! Application error type shared by every backend service and IPC command.
//!
//! Errors crossing the IPC boundary carry a stable machine-readable [`ErrorCode`],
//! a safe human-readable message, a retryability hint and optional sanitized
//! details. Messages and details must never contain secrets, raw source code or
//! unsanitized subprocess output.

use std::fmt;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Stable error codes. Renaming a variant is a breaking IPC change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[ts(export)]
pub enum ErrorCode {
    GitNotFound,
    GitUnsupportedVersion,
    GitCapabilityMissing,
    GitCommandFailed,
    GitTimeout,
    GitOutputTooLarge,
    Cancelled,
    NotARepository,
    BareRepository,
    UnsafeRepositoryOwnership,
    RepositoryUnavailable,
    UnsupportedRepository,
    PathOutsideRepository,
    InvalidArgument,
    InvalidReference,
    ObjectMissing,
    EndpointUnavailable,
    SessionNotFound,
    StaleGeneration,
    LimitExceeded,
    /// An action was refused to protect the user's work.
    ActionBlocked,
    /// The remote needs credentials Git does not have.
    AuthenticationRequired,
    /// The remote could not be reached.
    NetworkUnavailable,
    /// The operating system's secure storage could not be used.
    SecureStorageUnavailable,
    /// The editor is not configured, not found or could not be started.
    EditorUnavailable,
    Io,
    Settings,
    Internal,
}

/// Error returned by backend services and IPC commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AppError {
    pub code: ErrorCode,
    /// Safe, user-facing description of the failure.
    pub message: String,
    /// Whether retrying the same request may succeed (for example after an
    /// external lock is released or a file stops changing).
    pub retryable: bool,
    /// Optional sanitized technical details for diagnostics.
    #[ts(optional = nullable)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: false,
            details: None,
        }
    }

    pub fn retryable(mut self) -> Self {
        self.retryable = true;
        self
    }

    pub fn with_details(mut self, details: impl Into<String>) -> Self {
        self.details = Some(details.into());
        self
    }

    pub fn cancelled() -> Self {
        Self::new(ErrorCode::Cancelled, "The operation was cancelled.")
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidArgument, message)
    }

    pub fn io(context: &str, error: &std::io::Error) -> Self {
        // `io::ErrorKind` is safe to expose; the raw OS message can contain paths.
        Self::new(ErrorCode::Io, format!("{context} failed."))
            .with_details(format!("{:?}", error.kind()))
            .retryable()
    }

    pub fn is_cancelled(&self) -> bool {
        self.code == ErrorCode::Cancelled
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for AppError {}

pub type AppResult<T> = Result<T, AppError>;
