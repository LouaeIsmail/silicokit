use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Canonical installer error codes aligned with `docs/contracts-spec.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InstallerErrorCode {
    ValidationError,
    LicenseGateRequired,
    AuthRequired,
    AuthFailed,
    OfflineModeBlocked,
    InsufficientDisk,
    ChecksumMismatch,
    Cancelled,
    NotFound,
    Conflict,
    InternalError,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructuredInstallerError {
    pub code: InstallerErrorCode,
    pub message: String,
    pub recoverable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

#[derive(Debug, Error)]
pub enum InstallerError {
    #[error("insufficient disk space: need {required_bytes} bytes, available {available_bytes} bytes")]
    InsufficientDisk {
        required_bytes: u64,
        available_bytes: u64,
    },

    #[error("checksum mismatch for {artifact}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        artifact: String,
        expected: String,
        actual: String,
    },

    #[error("license acceptance required for '{model_id}' ({license_url})")]
    LicenseGateRequired {
        model_id: String,
        license_url: String,
        message: String,
    },

    #[error("authentication token required for gated repository '{repo_id}' ({model_card_url})")]
    AuthRequired {
        repo_id: String,
        model_card_url: String,
    },

    #[error("authentication failed for repository '{repo_id}': {detail}")]
    AuthFailed { repo_id: String, detail: String },

    #[error("offline mode active; network operation blocked: {0}")]
    OfflineModeBlocked(String),

    #[error("installation cancelled")]
    Cancelled,

    #[error("revision '{0}' is still referenced by existing runs: {1:?}")]
    RevisionInUse(String, Vec<String>),

    #[error("resource not found: {0}")]
    NotFound(String),

    #[error("invalid manifest or install request: {0}")]
    Validation(String),

    #[error("uv environment provisioning failed: {0}")]
    EnvironmentProvision(String),

    #[error("smoke test failed for '{model_id}': {detail}")]
    SmokeTestFailed { model_id: String, detail: String },

    #[error("security policy rejected operation: {0}")]
    Security(#[from] silicokit_security::SecurityError),

    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),

    #[error("json parse error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl InstallerError {
    pub fn code(&self) -> InstallerErrorCode {
        match self {
            Self::InsufficientDisk { .. } => InstallerErrorCode::InsufficientDisk,
            Self::ChecksumMismatch { .. } => InstallerErrorCode::ChecksumMismatch,
            Self::LicenseGateRequired { .. } => InstallerErrorCode::LicenseGateRequired,
            Self::AuthRequired { .. } => InstallerErrorCode::AuthRequired,
            Self::AuthFailed { .. } => InstallerErrorCode::AuthFailed,
            Self::OfflineModeBlocked(_) => InstallerErrorCode::OfflineModeBlocked,
            Self::Cancelled => InstallerErrorCode::Cancelled,
            Self::RevisionInUse(_, _) => InstallerErrorCode::Conflict,
            Self::NotFound(_) => InstallerErrorCode::NotFound,
            Self::Validation(_) => InstallerErrorCode::ValidationError,
            Self::Security(sec) => match sec.code() {
                silicokit_security::ErrorCode::OfflineModeBlocked => {
                    InstallerErrorCode::OfflineModeBlocked
                }
                _ => InstallerErrorCode::ValidationError,
            },
            Self::EnvironmentProvision(_)
            | Self::SmokeTestFailed { .. }
            | Self::Network(_)
            | Self::Json(_)
            | Self::Io(_) => InstallerErrorCode::InternalError,
        }
    }

    pub fn to_structured(&self) -> StructuredInstallerError {
        let recoverable = matches!(
            self,
            Self::InsufficientDisk { .. }
                | Self::ChecksumMismatch { .. }
                | Self::LicenseGateRequired { .. }
                | Self::AuthRequired { .. }
                | Self::AuthFailed { .. }
                | Self::OfflineModeBlocked(_)
                | Self::Cancelled
                | Self::RevisionInUse(_, _)
                | Self::Network(_)
        );
        StructuredInstallerError {
            code: self.code(),
            message: self.to_string(),
            recoverable,
            remediation: None,
            details: None,
        }
    }
}

pub type Result<T> = std::result::Result<T, InstallerError>;
