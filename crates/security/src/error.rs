use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Canonical structured error codes aligned with `docs/contracts-spec.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    ValidationError,
    AuthRequired,
    AuthFailed,
    OfflineModeBlocked,
    ArchiveUnsafe,
    PathOutsideRoot,
    ApprovalRequired,
    ApprovalDenied,
    NotFound,
    InternalError,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructuredError {
    pub code: ErrorCode,
    pub message: String,
    pub recoverable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

#[derive(Debug, Error)]
pub enum SecurityError {
    #[error("keychain error: {0}")]
    Keychain(String),

    #[error("secret not found for account '{0}'")]
    SecretNotFound(String),

    #[error("invalid secret account identifier '{0}'")]
    InvalidAccount(String),

    #[error("secret detected in export payload: {0}")]
    SecretLeakDetected(String),

    #[error("path outside allowed root: {0}")]
    PathOutsideRoot(String),

    #[error("unsafe archive rejected: {0}")]
    ArchiveUnsafe(String),

    #[error("offline mode active; network operation blocked: {0}")]
    OfflineModeBlocked(String),

    #[error("explicit user approval required for action '{0}'")]
    ApprovalRequired(String),

    #[error("action denied by security policy: {0}")]
    ApprovalDenied(String),

    #[error("unsafe model artifact or remote code execution blocked: {0}")]
    UnsafeModelExecution(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl SecurityError {
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Keychain(_) => ErrorCode::InternalError,
            Self::SecretNotFound(_) => ErrorCode::NotFound,
            Self::InvalidAccount(_) => ErrorCode::ValidationError,
            Self::SecretLeakDetected(_) => ErrorCode::ValidationError,
            Self::PathOutsideRoot(_) => ErrorCode::PathOutsideRoot,
            Self::ArchiveUnsafe(_) => ErrorCode::ArchiveUnsafe,
            Self::OfflineModeBlocked(_) => ErrorCode::OfflineModeBlocked,
            Self::ApprovalRequired(_) => ErrorCode::ApprovalRequired,
            Self::ApprovalDenied(_) | Self::UnsafeModelExecution(_) => ErrorCode::ApprovalDenied,
            Self::Io(_) => ErrorCode::InternalError,
        }
    }

    pub fn to_structured(&self) -> StructuredError {
        let recoverable = matches!(
            self,
            Self::SecretNotFound(_)
                | Self::OfflineModeBlocked(_)
                | Self::ApprovalRequired(_)
                | Self::UnsafeModelExecution(_)
        );
        StructuredError {
            code: self.code(),
            message: self.to_string(),
            recoverable,
            remediation: None,
            details: None,
        }
    }
}

pub type Result<T> = std::result::Result<T, SecurityError>;
