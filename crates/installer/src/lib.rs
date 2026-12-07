pub mod downloader;
pub mod env_manager;
pub mod error;
pub mod preflight;
pub mod registry;
pub mod transport;

pub use downloader::{
    detect_hf_hub_cache_roots, sha256_file, sha256_file_cancellable, CancellationToken,
    DownloadProgressEvent, InstallLedger, InstalledFileRecord, InstalledModelRevision,
    ModelCasStore, ModelDownloader, RepairReport, UninstallImpact,
};
pub use env_manager::{
    is_process_alive, signal_process_group, terminate_process_group, ProvisionedEnvironment,
    SmokeTestResult, UvEnvManager,
};
pub use error::{InstallerError, InstallerErrorCode, Result, StructuredInstallerError};
pub use preflight::{
    available_disk_bytes_for, parse_df_pk_output, resolve_uv_binary, HardwarePreflight,
};
pub use registry::{
    format_decimal_gb, ExecutionMode, HfHubResolver, InstallStage, InstallState, LicenseGate,
    MemoryRequirement, ModelArtifactFile, ModelInstallQuote, ModelRegistryManifest,
    ModelVariantSpec, ResolvedInstallPlan, ValidationStatus, DECIMAL_GB, DEFAULT_HF_BASE_URL,
};
pub use transport::{HttpByteStream, HttpRequest, HttpResponse, HttpTransport, ReqwestTransport};
