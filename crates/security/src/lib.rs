pub mod archive_guard;
pub mod error;
pub mod path_guard;
pub mod policy;
pub mod redactor;
pub mod secrets;

pub use archive_guard::{
    extract_tar_gz_safe, extract_zip_safe, validate_archive_entry_path, ArchiveExtractReport,
    ArchivePolicy,
};
pub use error::{ErrorCode, Result, SecurityError, StructuredError};
pub use path_guard::{canonicalize_within_any_root, canonicalize_within_root, validate_relative_path};
pub use policy::{
    scrubbed_worker_env, AgentMode, ApprovalDecision, ApprovalRecord, AuditEvent,
    ComputerUseGuard, PermissionScope, PolicyEngine, PolicyOutcome, PolicyRequest, RiskLevel,
};
pub use redactor::{Redactor, SecretRedactor};
pub use secrets::{
    KeychainSecretStore, MacOsKeychainStore, SecretAccount, SecretManager, SecretPersistenceMode,
    SecretStatus, SecretStorageKind, SecretStore, SessionSecretStore, KEYCHAIN_SERVICE,
};
