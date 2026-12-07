use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use silicokit_core::domain::{
    AdapterManifest, AgentCapabilities, AgentMode, AgentProviderId, AgentSession, Approval,
    Artifact, AssertionEvaluation, AssertionRevision, AssertionScope, ByteCount, Citation,
    CitationSourceApi, ComputeBackend, ComputeTarget, CriterionNode, DataOrigin, Dataset,
    DatasetRevision, EntityId, EnvironmentLock, EvidenceEdge, EvidenceSourceKind, LicenseGate,
    MetricRecord, ModelRevision, PrecisionDtype, RelativePath, Run, RunOrigin, RunStatus,
    Sha256Hex, TransformStep, TransportKind, TrustLevel, ValidationStatus, WorkflowEdge,
    WorkflowNode,
};
use silicokit_core::error::{CoreError, ErrorCode, StructuredError};
use silicokit_installer::{HardwarePreflight, InstallStage, InstallerError, ModelInstallQuote};
use silicokit_security::{SecretStorageKind, SecurityError};
use silicokit_workers::WorkerError;
use std::collections::BTreeMap;

pub type IpcResult<T> = std::result::Result<T, StructuredError>;

/// Canonical Tauri streaming event channel names matching `packages/contracts/src/rpc.ts`.
pub mod events {
    pub const INSTALL_PROGRESS: &str = "silicokit://install-progress";
    pub const RUN_EVENT: &str = "silicokit://run-event";
    pub const RUN_LOG_BATCH: &str = "silicokit://run-log-batch";
    pub const EVIDENCE_STALE: &str = "silicokit://evidence-stale";
    pub const AGENT_STREAM: &str = "silicokit://agent-stream";
    pub const TERMINAL_DATA: &str = "silicokit://terminal-data";
    pub const NOTEBOOK_OUTPUT: &str = "silicokit://notebook-output";
    pub const RESOURCE_METRICS: &str = "silicokit://resource-metrics";
}

pub fn map_core_err(err: CoreError) -> StructuredError {
    err.to_structured_error()
}

pub fn map_security_err(err: SecurityError) -> StructuredError {
    let sec = err.to_structured();
    let code = match sec.code {
        silicokit_security::ErrorCode::ValidationError => ErrorCode::ValidationError,
        silicokit_security::ErrorCode::AuthRequired => ErrorCode::AuthRequired,
        silicokit_security::ErrorCode::AuthFailed => ErrorCode::AuthFailed,
        silicokit_security::ErrorCode::OfflineModeBlocked => ErrorCode::OfflineModeBlocked,
        silicokit_security::ErrorCode::ArchiveUnsafe => ErrorCode::ArchiveUnsafe,
        silicokit_security::ErrorCode::PathOutsideRoot => ErrorCode::PathOutsideRoot,
        silicokit_security::ErrorCode::ApprovalRequired => ErrorCode::ApprovalRequired,
        silicokit_security::ErrorCode::ApprovalDenied => ErrorCode::ApprovalDenied,
        silicokit_security::ErrorCode::NotFound => ErrorCode::NotFound,
        silicokit_security::ErrorCode::InternalError => ErrorCode::InternalError,
    };
    StructuredError {
        code,
        message: sec.message,
        recoverable: sec.recoverable,
        remediation: sec.remediation,
        details: None,
    }
}

pub fn map_installer_err(err: InstallerError) -> StructuredError {
    let st = err.to_structured();
    let code = match st.code {
        silicokit_installer::InstallerErrorCode::ValidationError => ErrorCode::ValidationError,
        silicokit_installer::InstallerErrorCode::LicenseGateRequired => {
            ErrorCode::LicenseGateRequired
        }
        silicokit_installer::InstallerErrorCode::AuthRequired => ErrorCode::AuthRequired,
        silicokit_installer::InstallerErrorCode::AuthFailed => ErrorCode::AuthFailed,
        silicokit_installer::InstallerErrorCode::OfflineModeBlocked => {
            ErrorCode::OfflineModeBlocked
        }
        silicokit_installer::InstallerErrorCode::InsufficientDisk => ErrorCode::InsufficientDisk,
        silicokit_installer::InstallerErrorCode::ChecksumMismatch => ErrorCode::ChecksumMismatch,
        silicokit_installer::InstallerErrorCode::Cancelled => ErrorCode::Cancelled,
        silicokit_installer::InstallerErrorCode::NotFound => ErrorCode::NotFound,
        silicokit_installer::InstallerErrorCode::Conflict => ErrorCode::Conflict,
        silicokit_installer::InstallerErrorCode::InternalError => ErrorCode::InternalError,
    };
    StructuredError {
        code,
        message: st.message,
        recoverable: st.recoverable,
        remediation: st.remediation,
        details: None,
    }
}

pub fn map_worker_err(err: WorkerError) -> StructuredError {
    let st = err.to_structured();
    let code = match st.code {
        silicokit_workers::ErrorCode::ValidationError => ErrorCode::ValidationError,
        silicokit_workers::ErrorCode::PreflightBlocked => ErrorCode::PreflightBlocked,
        silicokit_workers::ErrorCode::CompatibilityMismatch => ErrorCode::CompatibilityMismatch,
        silicokit_workers::ErrorCode::LicenseGateRequired => ErrorCode::LicenseGateRequired,
        silicokit_workers::ErrorCode::AuthRequired => ErrorCode::AuthRequired,
        silicokit_workers::ErrorCode::AuthFailed => ErrorCode::AuthFailed,
        silicokit_workers::ErrorCode::OfflineModeBlocked => ErrorCode::OfflineModeBlocked,
        silicokit_workers::ErrorCode::InsufficientDisk => ErrorCode::InsufficientDisk,
        silicokit_workers::ErrorCode::InsufficientMemory => ErrorCode::InsufficientMemory,
        silicokit_workers::ErrorCode::ChecksumMismatch => ErrorCode::ChecksumMismatch,
        silicokit_workers::ErrorCode::ArchiveUnsafe => ErrorCode::ArchiveUnsafe,
        silicokit_workers::ErrorCode::PathOutsideRoot => ErrorCode::PathOutsideRoot,
        silicokit_workers::ErrorCode::ApprovalRequired => ErrorCode::ApprovalRequired,
        silicokit_workers::ErrorCode::ApprovalDenied => ErrorCode::ApprovalDenied,
        silicokit_workers::ErrorCode::WorkerTimeout => ErrorCode::WorkerTimeout,
        silicokit_workers::ErrorCode::WorkerCrashed => ErrorCode::WorkerCrashed,
        silicokit_workers::ErrorCode::Cancelled => ErrorCode::Cancelled,
        silicokit_workers::ErrorCode::NotFound => ErrorCode::NotFound,
        silicokit_workers::ErrorCode::Conflict => ErrorCode::Conflict,
        silicokit_workers::ErrorCode::NumericNonfinite => ErrorCode::NumericNonfinite,
        silicokit_workers::ErrorCode::InternalError => ErrorCode::InternalError,
    };
    StructuredError {
        code,
        message: st.message,
        recoverable: st.recoverable,
        remediation: st.remediation,
        details: None,
    }
}

pub fn map_io_err(err: std::io::Error) -> StructuredError {
    StructuredError::new(ErrorCode::InternalError, err.to_string(), false)
}

// ---------------------------------------------------------------------------
// System, Settings & Secrets DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub theme: ThemeMode,
    pub font_ui: String,
    pub font_mono: String,
    pub offline_mode: bool,
    pub projects_root_dir: String,
    pub models_cache_dir: String,
    pub max_concurrent_heavy_jobs: u32,
    pub idle_worker_unload_seconds: u64,
    pub check_github_updates_opt_in: bool,
    pub computer_use_enabled: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AppSettingsPatch {
    pub theme: Option<ThemeMode>,
    pub font_ui: Option<String>,
    pub font_mono: Option<String>,
    pub offline_mode: Option<bool>,
    pub projects_root_dir: Option<String>,
    pub models_cache_dir: Option<String>,
    pub max_concurrent_heavy_jobs: Option<u32>,
    pub idle_worker_unload_seconds: Option<u64>,
    pub check_github_updates_opt_in: Option<bool>,
    pub computer_use_enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportResult {
    pub output_path: String,
    pub sha256: Sha256Hex,
    pub byte_size: ByteCount,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeDiagnostics {
    pub app_version: String,
    pub schema_version: u32,
    pub preflight: HardwarePreflight,
    pub offline_mode: bool,
    pub active_workers: usize,
    pub keychain_available: bool,
}

/// Safe metadata-only secret status. NEVER carries plaintext secret bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcSecretStatus {
    pub account: String,
    pub configured: bool,
    pub storage: SecretStorageKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretTestResult {
    pub account: String,
    pub ok: bool,
    pub message: String,
    pub checked_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Models DTOs (M01)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ModelsListFilter {
    pub task_id: Option<String>,
    pub include_incompatible: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCatalogItem {
    pub manifest: AdapterManifest,
    pub revisions: Vec<ModelRevision>,
    pub install_quote: ModelInstallQuote,
    pub compatible_with_task: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compatibility_reason: Option<String>,
    pub validation_status: ValidationStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedInstallPlanDto {
    pub plan_id: EntityId,
    pub adapter_id: String,
    pub variant_id: String,
    pub upstream_commit_sha: String,
    pub quote: ModelInstallQuote,
    pub license_gate: LicenseGate,
    pub license_url: String,
    pub insufficient_disk: bool,
    pub optional_assets_selected: Vec<String>,
    pub resolved_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadJobHandle {
    pub job_id: EntityId,
    pub adapter_id: String,
    pub variant_id: String,
    pub stage: InstallStage,
    pub started_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UninstallImpactDto {
    pub model_revision_id: EntityId,
    pub reclaimable_bytes: ByteCount,
    pub shared_bytes_retained: ByteCount,
    pub referenced_run_ids: Vec<EntityId>,
    pub can_safe_uninstall: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReclaimedBytes {
    pub reclaimed_bytes: ByteCount,
    pub removed_files: usize,
}

// ---------------------------------------------------------------------------
// Projects DTOs (M02)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub id: EntityId,
    pub name: String,
    pub slug: String,
    pub root_path: String,
    pub tags: Vec<String>,
    pub updated_at: DateTime<Utc>,
    pub archived: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateProjectRequest {
    pub name: String,
    pub root_path: String,
    pub description: Option<String>,
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectTreeNode {
    pub id: String,
    pub section: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relative_path: Option<RelativePath>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity_id: Option<EntityId>,
    pub is_dir: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<ProjectTreeNode>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileContent {
    pub relative_path: RelativePath,
    pub content: String,
    pub truncated: bool,
    pub byte_size: ByteCount,
    pub sha256: Sha256Hex,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileMeta {
    pub relative_path: RelativePath,
    pub byte_size: ByteCount,
    pub sha256: Sha256Hex,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcReindexReport {
    pub project_id: EntityId,
    pub records_reindexed: usize,
    pub warnings: Vec<String>,
    pub reindexed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SavedProjectLayout {
    pub open_tab_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tab_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_positions: Option<BTreeMap<String, f64>>,
}

// ---------------------------------------------------------------------------
// Datasets DTOs (M04)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicDatasetHit {
    pub source: String,
    pub accession: String,
    pub title: String,
    pub organism: Option<String>,
    pub assay: Option<String>,
    pub cell_context: Option<String>,
    pub license: String,
    pub estimated_bytes: Option<ByteCount>,
    pub source_url: String,
    pub publication_doi: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DatasetImportMeta {
    pub name: String,
    pub description: Option<String>,
    pub data_origin: DataOrigin,
    pub license: String,
    pub redistribution_allowed: bool,
    pub organism: Option<String>,
    pub assay: Option<String>,
    pub accession: Option<String>,
    pub source_url: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PageRequest {
    pub offset: usize,
    pub limit: usize,
    pub filter: Option<BTreeMap<String, Value>>,
    pub sort_column: Option<String>,
    pub sort_direction: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatasetPreview {
    pub dataset: Dataset,
    pub revision: DatasetRevision,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub total_rows: usize,
    pub missing_by_column: BTreeMap<String, usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub obs_summary: Option<BTreeMap<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub var_summary: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransformStepSpec {
    pub op: String,
    #[serde(default)]
    pub params: BTreeMap<String, Value>,
}

// ---------------------------------------------------------------------------
// Experiments, Runs, Artifacts & Reports DTOs (M03/M05/M06)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExperimentDraft {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<EntityId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub adapter_id: String,
    pub task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_revision_id: Option<EntityId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoder_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compute_target_id: Option<EntityId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dataset_revision_id: Option<EntityId>,
    #[serde(default)]
    pub params: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision: Option<PrecisionDtype>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_requested: Option<ComputeBackend>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcLintDiagnostic {
    pub rule_id: String,
    pub rule_version: String,
    pub severity: String,
    pub message: String,
    pub evidence: BTreeMap<String, Value>,
    pub remediation: String,
    pub citation: String,
    pub limitations: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcPreflightReport {
    pub passed: bool,
    pub can_execute: bool,
    pub engine_version: String,
    pub diagnostics: Vec<IpcLintDiagnostic>,
    pub error_count: usize,
    pub warning_count: usize,
    pub unknown_count: usize,
    pub unacknowledged_warning_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RunFilter {
    pub adapter_id: Option<String>,
    pub status: Option<RunStatus>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunSummary {
    pub id: EntityId,
    pub adapter_id: String,
    pub task_id: String,
    pub status: RunStatus,
    pub origin_kind: RunOrigin,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend_actual: Option<ComputeBackend>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunDetail {
    pub run: Run,
    pub artifacts: Vec<Artifact>,
    pub metrics: Vec<MetricRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamDiffEntry {
    pub key: String,
    pub a: Value,
    pub b: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricDiffEntry {
    pub metric_key: String,
    pub unit: String,
    pub a: Option<f64>,
    pub b: Option<f64>,
    pub delta: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunComparison {
    pub run_a_id: EntityId,
    pub run_b_id: EntityId,
    pub param_diffs: Vec<ParamDiffEntry>,
    pub metric_diffs: Vec<MetricDiffEntry>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct InspectQuery {
    pub page: Option<PageRequest>,
    pub downsample_max_points: Option<usize>,
    pub view_kind: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectResult {
    pub artifact: Artifact,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<Vec<Value>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_rows: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plot_series: Option<Vec<BTreeMap<String, Value>>>,
    pub downsampled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downsampling_method: Option<String>,
    pub metadata: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReportRequest {
    pub title: String,
    pub format: String, // "markdown" | "html" | "pdf"
    pub run_ids: Vec<EntityId>,
    #[serde(default)]
    pub assertion_ids: Option<Vec<EntityId>>,
    #[serde(default)]
    pub include_plots: Option<bool>,
    #[serde(default)]
    pub output_relative_path: Option<RelativePath>,
}

// ---------------------------------------------------------------------------
// Validation, Assertions, Coverage, Sensitivity, Workflows, Bundles DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlindedSplitSpec {
    pub dataset_revision_id: EntityId,
    pub split_name: String,
    pub fit_perturbation_ids: Vec<String>,
    pub eval_perturbation_ids: Vec<String>,
    pub replicate_unit: String,
    pub metrics_predeclared: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlindedCommitment {
    pub commitment_id: EntityId,
    pub split_name: String,
    pub commitment_sha256: Sha256Hex,
    pub committed_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unblinded_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EvaluationRequest {
    pub pred_run_id: EntityId,
    pub obs_dataset_revision_id: EntityId,
    pub blinded_commitment_id: Option<EntityId>,
    pub compute_zero_baseline: bool,
    pub compute_mean_delta_baseline: bool,
    pub top_k_degs: Option<Vec<usize>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvaluationSummary {
    pub run_id: EntityId,
    pub metrics: Vec<MetricRecord>,
    pub baseline_metrics: Vec<MetricRecord>,
    pub leakage_passed: bool,
    pub leakage_findings: Vec<String>,
    pub caveats: Vec<String>,
    pub artifacts: Vec<Artifact>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssertionUpsertRequest {
    pub assertion_id: Option<EntityId>,
    pub claim_text: String,
    pub metric_ref: String,
    pub baseline_ref: Option<String>,
    pub criterion_ast: CriterionNode,
    pub scope: AssertionScope,
    pub rationale: String,
    pub evaluator_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceNodeDto {
    pub id: EntityId,
    pub kind: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceGraphSnapshot {
    pub nodes: Vec<EvidenceNodeDto>,
    pub edges: Vec<EvidenceEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcCoverageSearchResult {
    pub overall_status: silicokit_core::CoverageMatchStatus,
    pub entries: Vec<silicokit_core::CoverageEntry>,
    pub source_revisions: BTreeMap<String, String>,
    pub disclaimer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoverageIndexMeta {
    pub source_id: String,
    pub source_revision: String,
    pub entry_count: usize,
    pub refreshed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreflightFailureSummary {
    pub branch_index: usize,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SensitivityPlanPreview {
    pub total_branches: usize,
    pub capped: bool,
    pub estimated_cache_hits: usize,
    pub preflight_failures: Vec<PreflightFailureSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SensitivityJobHandle {
    pub sensitivity_id: EntityId,
    pub branch_run_ids: Vec<EntityId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SensitivityComparisonBranch {
    pub branch_index: usize,
    pub run_id: EntityId,
    pub status: RunStatus,
    pub axis_values: BTreeMap<String, Value>,
    pub metrics: BTreeMap<String, Option<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SensitivityComparison {
    pub sensitivity_id: EntityId,
    pub branches: Vec<SensitivityComparisonBranch>,
    pub shared_denominators: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WorkflowRevisionDraft {
    pub workflow_id: Option<EntityId>,
    pub name: String,
    pub description: Option<String>,
    pub nodes: Vec<WorkflowNode>,
    pub edges: Vec<WorkflowEdge>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IpcBundleExportOptions {
    pub output_path: String,
    #[serde(default)]
    pub include_licensed_datasets: bool,
    #[serde(default)]
    pub include_weights: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcBundleExportResult {
    pub archive_path: String,
    pub sha256: Sha256Hex,
    pub byte_size: ByteCount,
    pub manifest: silicokit_core::BundleManifest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcBundleInspectionReport {
    pub manifest: silicokit_core::BundleManifest,
    pub checksums_valid: bool,
    pub missing_model_refs: Vec<String>,
    pub security_warnings: Vec<String>,
}

// ---------------------------------------------------------------------------
// Literature, Agent, Extensions, Terminal, Notebooks, Computer Use, Compute DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CitationCandidate {
    pub doi: Option<String>,
    pub pmid: Option<String>,
    pub arxiv_id: Option<String>,
    pub title: String,
    pub authors: Vec<String>,
    pub venue: Option<String>,
    pub year: Option<u32>,
    pub url: Option<String>,
    pub source_api: CitationSourceApi,
    pub abstract_excerpt: Option<String>,
    pub license: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IpcCitationDraft {
    pub doi: Option<String>,
    pub pmid: Option<String>,
    pub arxiv_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub authors: Vec<String>,
    pub venue: Option<String>,
    pub year: Option<u32>,
    pub url: Option<String>,
    pub source_api: CitationSourceApi,
    pub license: Option<String>,
    pub notes: Option<String>,
    #[serde(default)]
    pub linked_entity_ids: Vec<EntityId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentProviderStatus {
    pub provider_id: AgentProviderId,
    pub display_name: String,
    pub transport_kind: TransportKind,
    pub auth_configured: bool,
    pub cli_binary_found: Option<bool>,
    pub live_verified: bool,
    pub status_message: String,
    pub capabilities: AgentCapabilities,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentModelInfo {
    pub model_id: String,
    pub display_name: String,
    pub provider_id: AgentProviderId,
    pub source: String, // "live_enumerated" | "documented_fallback" | "cli_managed"
    pub capabilities: AgentCapabilities,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateAgentSessionRequest {
    pub provider_id: AgentProviderId,
    pub model_id: String,
    pub mode: AgentMode,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub server_id: String,
    pub display_name: String,
    pub transport: String, // "stdio" | "streamable_http"
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    pub endpoint_url: Option<String>,
    pub enabled: bool,
    #[serde(default)]
    pub allowed_scopes: Vec<String>,
    pub upstream_terms_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolSchemaDto {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpCapabilitiesReport {
    pub server_id: String,
    pub connected: bool,
    pub protocol_version: Option<String>,
    pub tools: Vec<McpToolSchemaDto>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginRecord {
    pub plugin_id: String,
    pub version: String,
    pub display_name: String,
    pub trust_level: TrustLevel,
    pub license_spdx: String,
    pub env_lock: Option<EnvironmentLock>,
    pub enabled: bool,
    pub installed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillRecord {
    pub skill_id: String,
    pub name: String,
    pub version: String,
    pub scope: String, // "project" | "user"
    pub description: String,
    pub relative_path: RelativePath,
    pub reviewed_by_user: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputerUsePermissionStatus {
    pub enabled: bool,
    pub screen_recording_granted: bool,
    pub accessibility_granted: bool,
    pub active: bool,
    pub allowed_target_app: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadedModelMemoryInfo {
    pub adapter_id: String,
    pub rss_bytes: ByteCount,
    pub idle_seconds: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueSnapshot {
    pub running_job_ids: Vec<EntityId>,
    pub queued_job_ids: Vec<EntityId>,
    pub max_concurrent_heavy_jobs: u32,
    pub available_memory_bytes: Option<ByteCount>,
    pub loaded_models: Vec<LoadedModelMemoryInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnloadReport {
    pub unloaded_adapters: Vec<String>,
    pub estimated_freed_bytes: ByteCount,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RemoteWorkerConfig {
    pub name: String,
    pub transport: String, // "ssh" | "mtls"
    pub host: String,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub workspace_jail_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteHandshakeReport {
    pub target_id: EntityId,
    pub reachable: bool,
    pub protocol_version: Option<String>,
    pub remote_devices: Vec<String>,
    pub available_memory_bytes: Option<ByteCount>,
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// Streaming Event Payloads
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallProgressEvent {
    pub job_id: EntityId,
    pub adapter_id: String,
    pub stage: InstallStage,
    pub bytes_done: ByteCount,
    pub bytes_total: Option<ByteCount>,
    pub rate_bps: Option<f64>,
    pub eta_sec: Option<f64>,
    pub file_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceStaleEvent {
    pub project_id: EntityId,
    pub affected_assertion_ids: Vec<EntityId>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalDataEvent {
    pub session_id: String,
    pub chunk_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotebookOutputEvent {
    pub kernel_id: String,
    pub cell_exec_id: String,
    pub msg_type: String,
    pub payload: Value,
}

pub fn evidence_source_kind_str(k: EvidenceSourceKind) -> &'static str {
    match k {
        EvidenceSourceKind::DatasetRevision => "dataset_revision",
        EvidenceSourceKind::ModelRevision => "model_revision",
        EvidenceSourceKind::Run => "run",
        EvidenceSourceKind::Artifact => "artifact",
        EvidenceSourceKind::MetricRecord => "metric_record",
        EvidenceSourceKind::AssertionRevision => "assertion_revision",
        EvidenceSourceKind::Citation => "citation",
    }
}

pub fn unused_type_anchor() -> Option<(
    AgentSession,
    Approval,
    AssertionEvaluation,
    AssertionRevision,
    Citation,
    ComputeTarget,
    Run,
    TransformStep,
)> {
    None
}
