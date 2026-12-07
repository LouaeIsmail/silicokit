use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use thiserror::Error;

/// Canonical wire error codes aligned 1:1 with `docs/contracts-spec.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    ValidationError,
    PreflightBlocked,
    CompatibilityMismatch,
    LicenseGateRequired,
    AuthRequired,
    AuthFailed,
    OfflineModeBlocked,
    InsufficientDisk,
    InsufficientMemory,
    ChecksumMismatch,
    ArchiveUnsafe,
    PathOutsideRoot,
    ApprovalRequired,
    ApprovalDenied,
    WorkerTimeout,
    WorkerCrashed,
    Cancelled,
    NotFound,
    Conflict,
    NumericNonfinite,
    InternalError,
}

/// Structured error envelope suitable for IPC, CLI JSON output, and Run persistence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructuredError {
    pub code: ErrorCode,
    pub message: String,
    pub recoverable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<BTreeMap<String, Value>>,
}

impl StructuredError {
    pub fn new(code: ErrorCode, message: impl Into<String>, recoverable: bool) -> Self {
        Self {
            code,
            message: message.into(),
            recoverable,
            remediation: None,
            details: None,
        }
    }

    pub fn with_remediation(mut self, remediation: impl Into<String>) -> Self {
        self.remediation = Some(remediation.into());
        self
    }

    pub fn with_detail(mut self, key: impl Into<String>, value: Value) -> Self {
        self.details
            .get_or_insert_with(BTreeMap::new)
            .insert(key.into(), value);
        self
    }
}

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("yaml serialization error: {0}")]
    Yaml(#[from] serde_yaml::Error),

    #[error("path escape detected: {candidate} is outside project root {root}")]
    PathEscape { root: PathBuf, candidate: PathBuf },

    #[error("workflow graph contains a cycle involving node '{0}'")]
    GraphCycle(String),

    #[error("invalid schema or entity: {0}")]
    Validation(String),

    #[error("preflight blocked execution: {0}")]
    PreflightBlocked(String),

    #[error("compatibility mismatch: {0}")]
    CompatibilityMismatch(String),

    #[error("entity not found: {kind} '{id}'")]
    NotFound { kind: String, id: String },

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("immutable record cannot be modified after sealing: {kind} '{id}'")]
    ImmutableRecord { kind: String, id: String },

    #[error("checksum mismatch for '{target}': expected {expected}, actual {actual}")]
    ChecksumMismatch {
        target: String,
        expected: String,
        actual: String,
    },

    #[error("unsafe archive rejected: {0}")]
    ArchiveUnsafe(String),

    #[error("secret pattern detected in exportable content ({location}): {pattern}")]
    SecretLeakDetected { location: String, pattern: String },

    #[error("project lock contention on '{path}': {message}")]
    LockContention { path: PathBuf, message: String },

    #[error("migration integrity check failed: {0}")]
    MigrationIntegrity(String),

    #[error("non-finite numeric value: {0}")]
    NumericNonfinite(String),
}

impl CoreError {
    pub fn to_structured_error(&self) -> StructuredError {
        match self {
            CoreError::Validation(msg) => {
                StructuredError::new(ErrorCode::ValidationError, msg.clone(), true)
            }
            CoreError::PreflightBlocked(msg) => {
                StructuredError::new(ErrorCode::PreflightBlocked, msg.clone(), true)
                    .with_remediation("Resolve blocking preflight errors before running.")
            }
            CoreError::CompatibilityMismatch(msg) => {
                StructuredError::new(ErrorCode::CompatibilityMismatch, msg.clone(), true)
            }
            CoreError::PathEscape { root, candidate } => StructuredError::new(
                ErrorCode::PathOutsideRoot,
                self.to_string(),
                false,
            )
            .with_detail("root", Value::String(root.display().to_string()))
            .with_detail("candidate", Value::String(candidate.display().to_string())),
            CoreError::GraphCycle(node) => {
                StructuredError::new(ErrorCode::ValidationError, self.to_string(), true)
                    .with_detail("cycle_node", Value::String(node.clone()))
            }
            CoreError::NotFound { kind, id } => {
                StructuredError::new(ErrorCode::NotFound, self.to_string(), true)
                    .with_detail("kind", Value::String(kind.clone()))
                    .with_detail("id", Value::String(id.clone()))
            }
            CoreError::Conflict(msg) => {
                StructuredError::new(ErrorCode::Conflict, msg.clone(), true)
            }
            CoreError::ImmutableRecord { kind, id } => StructuredError::new(
                ErrorCode::Conflict,
                self.to_string(),
                true,
            )
            .with_remediation("Create a new revision or append an audit event instead of mutating a sealed record.")
            .with_detail("kind", Value::String(kind.clone()))
            .with_detail("id", Value::String(id.clone())),
            CoreError::ChecksumMismatch {
                target,
                expected,
                actual,
            } => StructuredError::new(ErrorCode::ChecksumMismatch, self.to_string(), false)
                .with_detail("target", Value::String(target.clone()))
                .with_detail("expected", Value::String(expected.clone()))
                .with_detail("actual", Value::String(actual.clone())),
            CoreError::ArchiveUnsafe(msg) => {
                StructuredError::new(ErrorCode::ArchiveUnsafe, msg.clone(), false)
            }
            CoreError::SecretLeakDetected { location, pattern } => StructuredError::new(
                ErrorCode::ValidationError,
                self.to_string(),
                true,
            )
            .with_remediation("Remove credentials or secret tokens from project files before exporting.")
            .with_detail("location", Value::String(location.clone()))
            .with_detail("pattern", Value::String(pattern.clone())),
            CoreError::LockContention { path, message } => StructuredError::new(
                ErrorCode::Conflict,
                format!("lock contention on {}: {message}", path.display()),
                true,
            ),
            CoreError::NumericNonfinite(msg) => {
                StructuredError::new(ErrorCode::NumericNonfinite, msg.clone(), true)
            }
            CoreError::Database(_)
            | CoreError::Io(_)
            | CoreError::Serialization(_)
            | CoreError::Yaml(_)
            | CoreError::MigrationIntegrity(_) => {
                StructuredError::new(ErrorCode::InternalError, self.to_string(), false)
            }
        }
    }
}

pub type Result<T> = std::result::Result<T, CoreError>;
