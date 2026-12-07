use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Canonical error codes matching `docs/contracts-spec.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructuredError {
    pub code: ErrorCode,
    pub message: String,
    pub recoverable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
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

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }
}

#[derive(Debug, Error)]
pub enum WorkerError {
    #[error("worker process spawn or I/O error: {0}")]
    Spawn(#[from] std::io::Error),

    #[error("rpc serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("rpc protocol error ({code}): {message}")]
    Rpc {
        code: String,
        message: String,
        recoverable: bool,
        remediation: Option<String>,
        details: Option<Value>,
    },

    #[error("frame size {size} bytes exceeds maximum allowed {max} bytes")]
    FrameTooLarge { size: usize, max: usize },

    #[error("protocol framing error: {0}")]
    Protocol(String),

    #[error("worker operation timed out after {0} ms")]
    Timeout(u64),

    #[error("worker cancelled")]
    Cancelled,

    #[error("worker process exited unexpectedly (code: {exit_code:?}): {stderr_excerpt}")]
    Crashed {
        exit_code: Option<i32>,
        stderr_excerpt: String,
    },

    #[error("offline mode blocks network operation '{operation}': {reason}")]
    OfflineModeBlocked { operation: String, reason: String },

    #[error("insufficient memory: required {required_bytes} B, available {available_bytes} B")]
    InsufficientMemory {
        required_bytes: u64,
        available_bytes: u64,
    },

    #[error("insufficient disk space at '{path}': required {required_bytes} B, available {available_bytes} B")]
    InsufficientDisk {
        path: String,
        required_bytes: u64,
        available_bytes: u64,
    },

    #[error("queue capacity exceeded (max {max_queued} queued jobs)")]
    QueueFull { max_queued: usize },

    #[error("compatibility mismatch: {0}")]
    CompatibilityMismatch(String),

    #[error("approval required for action '{action}': {reason}")]
    ApprovalRequired { action: String, reason: String },

    #[error("approval denied for action '{action}': {reason}")]
    ApprovalDenied { action: String, reason: String },

    #[error("path '{candidate}' escapes allowed root '{root}'")]
    PathOutsideRoot { root: String, candidate: String },

    #[error("authentication error ({provider}): {message}")]
    Auth { provider: String, message: String },

    #[error("http/network transport error: {0}")]
    Transport(String),

    #[error("computer use blocked by safety guardrail ({rule}): {reason}")]
    SafetyGuardrail { rule: String, reason: String },

    #[error("validation error: {0}")]
    Validation(String),

    #[error("resource not found: {0}")]
    NotFound(String),

    #[error("security error: {0}")]
    Security(#[from] silicokit_security::SecurityError),
}

impl WorkerError {
    pub fn to_structured(&self) -> StructuredError {
        match self {
            WorkerError::OfflineModeBlocked { operation, reason } => StructuredError::new(
                ErrorCode::OfflineModeBlocked,
                format!("Offline mode blocked '{operation}': {reason}"),
                true,
            )
            .with_remediation("Disable Offline Mode in Settings or switch to a local compute target."),
            WorkerError::InsufficientMemory {
                required_bytes,
                available_bytes,
            } => StructuredError::new(
                ErrorCode::InsufficientMemory,
                self.to_string(),
                true,
            )
            .with_remediation("Unload idle models, close memory-intensive apps, or pick a smaller variant.")
            .with_details(serde_json::json!({
                "required_bytes": required_bytes,
                "available_bytes": available_bytes
            })),
            WorkerError::InsufficientDisk {
                path,
                required_bytes,
                available_bytes,
            } => StructuredError::new(ErrorCode::InsufficientDisk, self.to_string(), true)
                .with_remediation("Free disk space or run Disk Manager garbage collection.")
                .with_details(serde_json::json!({
                    "path": path,
                    "required_bytes": required_bytes,
                    "available_bytes": available_bytes
                })),
            WorkerError::CompatibilityMismatch(msg) => {
                StructuredError::new(ErrorCode::CompatibilityMismatch, msg.clone(), true)
            }
            WorkerError::ApprovalRequired { action, reason } => StructuredError::new(
                ErrorCode::ApprovalRequired,
                format!("Approval required for '{action}': {reason}"),
                true,
            ),
            WorkerError::ApprovalDenied { action, reason } => StructuredError::new(
                ErrorCode::ApprovalDenied,
                format!("Approval denied for '{action}': {reason}"),
                false,
            ),
            WorkerError::PathOutsideRoot { root, candidate } => StructuredError::new(
                ErrorCode::PathOutsideRoot,
                format!("Path '{candidate}' escapes root '{root}'"),
                false,
            ),
            WorkerError::Timeout(ms) => StructuredError::new(
                ErrorCode::WorkerTimeout,
                format!("Worker operation timed out after {ms} ms"),
                true,
            ),
            WorkerError::Cancelled => {
                StructuredError::new(ErrorCode::Cancelled, "Operation cancelled", true)
            }
            WorkerError::Crashed {
                exit_code,
                stderr_excerpt,
            } => StructuredError::new(ErrorCode::WorkerCrashed, self.to_string(), true)
                .with_details(serde_json::json!({
                    "exit_code": exit_code,
                    "stderr_excerpt": stderr_excerpt
                })),
            WorkerError::Auth { provider, message } => StructuredError::new(
                ErrorCode::AuthFailed,
                format!("{provider}: {message}"),
                true,
            ),
            WorkerError::Validation(msg) | WorkerError::Protocol(msg) => {
                StructuredError::new(ErrorCode::ValidationError, msg.clone(), true)
            }
            WorkerError::NotFound(msg) => {
                StructuredError::new(ErrorCode::NotFound, msg.clone(), false)
            }
            WorkerError::SafetyGuardrail { rule, reason } => StructuredError::new(
                ErrorCode::ApprovalDenied,
                format!("Safety guardrail '{rule}': {reason}"),
                false,
            ),
            WorkerError::Rpc {
                code,
                message,
                recoverable,
                remediation,
                details,
            } => StructuredError {
                code: parse_error_code(code),
                message: message.clone(),
                recoverable: *recoverable,
                remediation: remediation.clone(),
                details: details.clone(),
            },
            _ => StructuredError::new(ErrorCode::InternalError, self.to_string(), true),
        }
    }
}

fn parse_error_code(code: &str) -> ErrorCode {
    match code {
        "VALIDATION_ERROR" => ErrorCode::ValidationError,
        "PREFLIGHT_BLOCKED" => ErrorCode::PreflightBlocked,
        "COMPATIBILITY_MISMATCH" => ErrorCode::CompatibilityMismatch,
        "LICENSE_GATE_REQUIRED" => ErrorCode::LicenseGateRequired,
        "AUTH_REQUIRED" => ErrorCode::AuthRequired,
        "AUTH_FAILED" => ErrorCode::AuthFailed,
        "OFFLINE_MODE_BLOCKED" => ErrorCode::OfflineModeBlocked,
        "INSUFFICIENT_DISK" => ErrorCode::InsufficientDisk,
        "INSUFFICIENT_MEMORY" => ErrorCode::InsufficientMemory,
        "CHECKSUM_MISMATCH" => ErrorCode::ChecksumMismatch,
        "ARCHIVE_UNSAFE" => ErrorCode::ArchiveUnsafe,
        "PATH_OUTSIDE_ROOT" => ErrorCode::PathOutsideRoot,
        "APPROVAL_REQUIRED" => ErrorCode::ApprovalRequired,
        "APPROVAL_DENIED" => ErrorCode::ApprovalDenied,
        "WORKER_TIMEOUT" => ErrorCode::WorkerTimeout,
        "WORKER_CRASHED" => ErrorCode::WorkerCrashed,
        "CANCELLED" => ErrorCode::Cancelled,
        "NOT_FOUND" => ErrorCode::NotFound,
        "CONFLICT" => ErrorCode::Conflict,
        "NUMERIC_NONFINITE" => ErrorCode::NumericNonfinite,
        _ => ErrorCode::InternalError,
    }
}

pub type Result<T> = std::result::Result<T, WorkerError>;
