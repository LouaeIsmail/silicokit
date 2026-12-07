use crate::error::StructuredError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use uuid::Uuid;

pub const SCHEMA_VERSION: u32 = 1;

pub type EntityId = String;
pub type Sha256Hex = String;
pub type RelativePath = String;
pub type ByteCount = u64;

/// Generates a lexicographically time-sortable prefixed entity identifier (e.g., `proj_...`, `run_...`).
pub fn new_id(prefix: &str) -> EntityId {
    let millis = Utc::now().timestamp_millis().max(0) as u64;
    let rand_hex = Uuid::new_v4().simple().to_string();
    format!("{prefix}_{millis:013x}_{}", &rand_hex[..12])
}

/// Converts a display name into a filesystem-safe lowercase slug.
pub fn slugify(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() {
        "project".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Recursively canonicalizes JSON values by sorting all object keys deterministically.
pub fn canonicalize_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted: BTreeMap<&String, Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k, canonicalize_json(v));
            }
            let mut out = serde_json::Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k.clone(), v);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalize_json).collect()),
        other => other.clone(),
    }
}

/// Computes a deterministic SHA-256 hex digest of a canonicalized JSON value.
pub fn canonical_json_sha256(value: &Value) -> Sha256Hex {
    let canon = canonicalize_json(value);
    let bytes = serde_json::to_vec(&canon).unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    hex::encode(hasher.finalize())
}

// ---------------------------------------------------------------------------
// Core Enumerations (exact snake_case wire strings per docs/contracts-spec.md)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataOrigin {
    Measured,
    Predicted,
    Computed,
    Synthetic,
    ReferenceExample,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationStatus {
    NotInstalled,
    InstalledUnverified,
    SmokeTested,
    ReferenceParityVerified,
    Unsupported,
    BlockedGate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LicenseGate {
    Open,
    TermsAcknowledgment,
    HfGated,
    ExternalApiKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    LocalWeights,
    HostedApi,
    RemoteWorker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputeBackend {
    PytorchMps,
    PytorchCpu,
    MlxBf16,
    MlxQuantizedPleSafe,
    RemoteCuda,
    RemoteMps,
    RemoteCpu,
    HostedApi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrecisionDtype {
    Float32,
    Bfloat16,
    Float16,
    Int8PleSafe,
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Queued,
    Validating,
    Running,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOrigin {
    ManualUi,
    Cli,
    AgentApproved,
    McpApproved,
    WorkflowDag,
    SensitivityBranch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssertionStatus {
    Draft,
    Pending,
    Running,
    CriterionMet,
    CriterionNotMet,
    Inconclusive,
    Error,
    Stale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrainingExposureStatus {
    VerifiedDisjointSplit,
    DomainOverlapPossible,
    KnownTrainingExposure,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    ReadOnly,
    LocalWrite,
    HeavyCompute,
    NetworkEgress,
    SystemControl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Pending,
    Approved,
    Denied,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Info,
}

// ---------------------------------------------------------------------------
// 2.1 Project
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: EntityId,
    pub schema_version: u32,
    pub name: String,
    pub slug: String,
    pub description: String,
    pub root_path: String,
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_compute_target_id: Option<EntityId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<DateTime<Utc>>,
}

// ---------------------------------------------------------------------------
// 2.2 Dataset
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatasetSourceKind {
    LocalImport,
    Geo,
    Cellxgene,
    ArcVca,
    Scperturb,
    Biomcp,
    OfficialExample,
    SyntheticFixture,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dataset {
    pub id: EntityId,
    pub schema_version: u32,
    pub project_id: EntityId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub source_kind: DatasetSourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accession: Option<String>,
    pub license: String,
    pub redistribution_allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citation_doi: Option<String>,
    pub data_origin: DataOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organism: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assay: Option<String>,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// 2.3 DatasetRevision
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatasetFormat {
    H5ad,
    Parquet,
    Csv,
    Tsv,
    Fasta,
    Json,
    Pdb,
    Mmcif,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeatureNamespace {
    HgncSymbol,
    EnsemblGeneId,
    EntrezId,
    IupacAminoAcid,
    Smiles,
    GenomicInterval,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NormalizationState {
    RawCounts,
    Cp10kLog1p,
    Zscore,
    OtherNormalized,
    NotApplicable,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplicateUnit {
    Well,
    Donor,
    Batch,
    Condition,
    CellOnlyPseudoreplicate,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransformStep {
    pub op: String,
    pub params: BTreeMap<String, Value>,
    pub library_name: String,
    pub library_version: String,
    pub executed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatasetRevision {
    pub id: EntityId,
    pub schema_version: u32,
    pub dataset_id: EntityId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_revision_id: Option<EntityId>,
    pub version_num: u32,
    pub format: DatasetFormat,
    pub artifact_id: EntityId,
    pub row_count: u64,
    pub col_count: u64,
    pub is_sparse: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature_namespace: Option<FeatureNamespace>,
    pub normalization_state: NormalizationState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replicate_unit: Option<ReplicateUnit>,
    pub transform_recipe: Vec<TransformStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_fraction: Option<f64>,
    pub metadata_summary: BTreeMap<String, Value>,
    pub checksum_sha256: Sha256Hex,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// 2.4 AdapterManifest
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustLevel {
    BuiltinVerified,
    SignedPlugin,
    LocalDevApproved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SupportedPlatform {
    #[serde(rename = "macos-arm64")]
    MacosArm64,
    #[serde(rename = "linux-x86_64")]
    LinuxX86_64,
    #[serde(rename = "linux-arm64")]
    LinuxArm64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdapterTaskSchema {
    pub task_id: String,
    pub display_name: String,
    pub description: String,
    pub input_port_type: String,
    pub output_port_types: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_units: Option<String>,
    pub parameters_json_schema: BTreeMap<String, Value>,
    pub example_params: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdapterManifest {
    pub id: String,
    pub schema_version: u32,
    pub display_name: String,
    pub adapter_version: String,
    pub publisher: String,
    pub upstream_repo_url: String,
    pub model_card_url: String,
    pub license_spdx: String,
    pub license_url: String,
    pub license_gate: LicenseGate,
    pub usage_restrictions: Vec<String>,
    pub execution_mode: ExecutionMode,
    pub trust_level: TrustLevel,
    pub supported_platforms: Vec<SupportedPlatform>,
    pub supported_backends: Vec<ComputeBackend>,
    pub tasks: Vec<AdapterTaskSchema>,
    pub limitations: Vec<String>,
    pub validation_status: ValidationStatus,
}

// ---------------------------------------------------------------------------
// 2.5 ModelRevision
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelAssetGroup {
    Weights,
    Tokenizer,
    Config,
    Decoder,
    ReferenceAsset,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelArtifactFile {
    pub relative_path: String,
    pub download_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byte_size: Option<ByteCount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<Sha256Hex>,
    pub is_safetensors: bool,
    pub asset_group: ModelAssetGroup,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoder_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryProvenance {
    MeasuredM1Max,
    UpstreamDoc,
    Estimated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendMemoryEstimate {
    pub min_bytes: ByteCount,
    pub max_bytes: ByteCount,
    pub provenance: MemoryProvenance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelInstallState {
    NotInstalled,
    Downloading,
    Verifying,
    InstallingEnv,
    SmokeTesting,
    Ready,
    Partial,
    Corrupted,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRevision {
    pub id: EntityId,
    pub schema_version: u32,
    pub adapter_id: String,
    pub variant_id: String,
    pub precision: PrecisionDtype,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantization_label: Option<String>,
    pub upstream_repo_id: String,
    pub upstream_commit_sha: String,
    pub resolved_at: DateTime<Utc>,
    pub files: Vec<ModelArtifactFile>,
    pub optional_assets: Vec<ModelArtifactFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<ByteCount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_download_bytes: Option<ByteCount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_disk_bytes: Option<ByteCount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temp_peak_disk_bytes: Option<ByteCount>,
    pub estimated_peak_memory_bytes_by_backend: BTreeMap<String, BackendMemoryEstimate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_lock_id: Option<EntityId>,
    pub install_state: ModelInstallState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smoke_test_run_id: Option<EntityId>,
    pub validation_status: ValidationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_at: Option<DateTime<Utc>>,
}

// ---------------------------------------------------------------------------
// 2.6 EnvironmentLock
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockedPackage {
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentLock {
    pub id: EntityId,
    pub schema_version: u32,
    pub name: String,
    pub python_version: String,
    pub platform_triple: String,
    pub uv_lock_sha256: Sha256Hex,
    pub lockfile_relative_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venv_path: Option<String>,
    pub packages: Vec<LockedPackage>,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// 2.7 ComputeTarget
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputeTargetKind {
    LocalAppleSilicon,
    RemoteSshWorker,
    RemoteMtlsWorker,
    HostedApi,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputeTarget {
    pub id: EntityId,
    pub schema_version: u32,
    pub name: String,
    pub kind: ComputeTargetKind,
    pub backend: ComputeBackend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    pub max_concurrent_heavy_jobs: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_memory_bytes: Option<ByteCount>,
    pub device_label: String,
    pub requires_network: bool,
    pub data_destination_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<DateTime<Utc>>,
}

// ---------------------------------------------------------------------------
// 2.8 WorkflowRevision
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowNodeKind {
    Input,
    Preparation,
    Transform,
    AdapterInference,
    Analysis,
    Baseline,
    Evaluation,
    Assertion,
    Export,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputPort {
    pub port_id: String,
    pub semantic_type: String,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputPort {
    pub port_id: String,
    pub semantic_type: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodePosition {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowNode {
    pub node_id: String,
    pub kind: WorkflowNodeKind,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_revision_id: Option<EntityId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compute_target_id: Option<EntityId>,
    pub config: BTreeMap<String, Value>,
    pub input_ports: Vec<InputPort>,
    pub output_ports: Vec<OutputPort>,
    pub position: NodePosition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowEdge {
    pub edge_id: String,
    pub source_node_id: String,
    pub source_port_id: String,
    pub target_node_id: String,
    pub target_port_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowRevision {
    pub id: EntityId,
    pub schema_version: u32,
    pub project_id: EntityId,
    pub workflow_id: EntityId,
    pub version_num: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_revision_id: Option<EntityId>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub nodes: Vec<WorkflowNode>,
    pub edges: Vec<WorkflowEdge>,
    pub canonical_hash: Sha256Hex,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// 2.9 Run (immutable after `immutable_sealed_at`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub os: String,
    pub arch: String,
    pub cpu: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unified_memory_bytes: Option<ByteCount>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunTimingsMs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepare: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inference: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decode: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_rss_bytes: Option<ByteCount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_gpu_memory_bytes: Option<ByteCount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_temp_disk_bytes: Option<ByteCount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightOverride {
    pub rule_id: String,
    pub justification: String,
    pub approved_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub id: EntityId,
    pub schema_version: u32,
    pub project_id: EntityId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_revision_id: Option<EntityId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_run_id: Option<EntityId>,
    pub adapter_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_revision_id: Option<EntityId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoder_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_lock_id: Option<EntityId>,
    pub compute_target_id: EntityId,
    pub task_id: String,
    pub origin_kind: RunOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_session_id: Option<EntityId>,
    pub status: RunStatus,
    pub params: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    pub is_stochastic: bool,
    pub precision: PrecisionDtype,
    pub backend_requested: ComputeBackend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_actual: Option<ComputeBackend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_fallback_reason: Option<String>,
    pub cache_key: Sha256Hex,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_hit_from_run_id: Option<EntityId>,
    pub input_digests: BTreeMap<String, Sha256Hex>,
    pub output_digests: BTreeMap<String, Sha256Hex>,
    pub dependency_versions: BTreeMap<String, String>,
    pub device_info: DeviceInfo,
    pub timings_ms: RunTimingsMs,
    pub resource_usage: ResourceUsage,
    pub preflight_overrides: Vec<PreflightOverride>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr_excerpt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<StructuredError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub immutable_sealed_at: Option<DateTime<Utc>>,
}

// ---------------------------------------------------------------------------
// 2.10 Artifact
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    DatasetRaw,
    DatasetDerived,
    ResidualTokens,
    ContinuousExpression,
    LogFoldChange,
    Embeddings,
    PropertyPredictions,
    GenomicTracks,
    EvaluationTable,
    PlotSvg,
    PlotPng,
    ReportMarkdown,
    ReportHtml,
    ReportPdf,
    BundleArchive,
    Notebook,
    StructurePdb,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Artifact {
    pub id: EntityId,
    pub schema_version: u32,
    pub project_id: EntityId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<EntityId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dataset_revision_id: Option<EntityId>,
    pub kind: ArtifactKind,
    pub media_type: String,
    pub data_origin: DataOrigin,
    pub relative_path: RelativePath,
    pub cas_sha256: Sha256Hex,
    pub byte_size: ByteCount,
    pub metadata: BTreeMap<String, Value>,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// 2.11 MetricRecord
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UncertaintyInterval {
    pub method: String,
    pub ci_low: f64,
    pub ci_high: f64,
    pub level: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricRecord {
    pub id: EntityId,
    pub schema_version: u32,
    pub project_id: EntityId,
    pub run_id: EntityId,
    pub metric_key: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_num: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_json: Option<Value>,
    pub is_finite: bool,
    pub unit: String,
    pub formula: String,
    pub library_name: String,
    pub library_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_id: Option<String>,
    pub training_exposure: TrainingExposureStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gene_set_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalization_state: Option<String>,
    pub denominator_n: u64,
    pub missing_n: u64,
    pub replicate_unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncertainty: Option<UncertaintyInterval>,
    pub caveats: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_id: Option<EntityId>,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// 2.12 AssertionRevision & Safe Criterion AST
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Operand {
    MetricRef {
        #[serde(rename = "ref")]
        metric_ref: String,
    },
    BaselineRef {
        #[serde(rename = "ref")]
        baseline_ref: String,
    },
    Constant {
        value: f64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SetOperand {
    MetricSetRef {
        #[serde(rename = "ref")]
        metric_ref: String,
    },
    BaselineSetRef {
        #[serde(rename = "ref")]
        baseline_ref: String,
    },
    ConstantSet {
        items: Vec<String>,
    },
}

/// Safe, validated, side-effect-free Assertion Criterion AST (ADR-008, M08).
/// Arbitrary expressions or `eval()` are strictly impossible by construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CriterionNode {
    Gt {
        left: Operand,
        right: Operand,
    },
    Gte {
        left: Operand,
        right: Operand,
    },
    Lt {
        left: Operand,
        right: Operand,
    },
    Lte {
        left: Operand,
        right: Operand,
    },
    Eq {
        left: Operand,
        right: Operand,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tol: Option<f64>,
    },
    Neq {
        left: Operand,
        right: Operand,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tol: Option<f64>,
    },
    WithinTolerance {
        left: Operand,
        right: Operand,
        tolerance: f64,
    },
    DifferenceGte {
        left: Operand,
        right: Operand,
        threshold: f64,
    },
    DifferenceLte {
        left: Operand,
        right: Operand,
        threshold: f64,
    },
    RatioGte {
        left: Operand,
        right: Operand,
        threshold: f64,
    },
    RatioLte {
        left: Operand,
        right: Operand,
        threshold: f64,
    },
    InRange {
        value: Operand,
        min: f64,
        max: f64,
        #[serde(default = "default_true")]
        inclusive_min: bool,
        #[serde(default = "default_true")]
        inclusive_max: bool,
    },
    IsFinite {
        value: Operand,
    },
    SetOverlapGte {
        left: SetOperand,
        right: SetOperand,
        /// Minimum overlap fraction in [0.0, 1.0] or Jaccard when `use_jaccard` is true.
        threshold: f64,
        #[serde(default)]
        use_jaccard: bool,
    },
    StatTestSupported {
        /// Reference to metric holding p-value (or adjusted p-value).
        p_value_ref: String,
        alpha: f64,
        test_name: String,
        min_independent_replicates: u64,
        #[serde(default)]
        require_fdr_adjusted: bool,
    },
    All {
        children: Vec<CriterionNode>,
    },
    Any {
        children: Vec<CriterionNode>,
    },
    Not {
        child: Box<CriterionNode>,
    },
    RegisteredEvaluator {
        evaluator_id: String,
        #[serde(default)]
        params: BTreeMap<String, Value>,
    },
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssertionScope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluation_split: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aggregation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gene_set: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_denominator_n: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssertionRevision {
    pub id: EntityId,
    pub schema_version: u32,
    pub project_id: EntityId,
    pub assertion_id: EntityId,
    pub version_num: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_revision_id: Option<EntityId>,
    pub claim_text: String,
    pub metric_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_ref: Option<String>,
    pub criterion_ast: CriterionNode,
    pub scope: AssertionScope,
    pub rationale: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluator_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric_implementation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric_version: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_artifact_ids: Vec<EntityId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub caveats: Vec<String>,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// 2.13 AssertionEvaluation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssertionEvaluation {
    pub id: EntityId,
    pub schema_version: u32,
    pub project_id: EntityId,
    pub assertion_revision_id: EntityId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<EntityId>,
    pub status: AssertionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computed_delta: Option<f64>,
    pub caveats: Vec<String>,
    pub dependency_digests: BTreeMap<String, Sha256Hex>,
    pub evaluated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_since: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_reason: Option<String>,
}

// ---------------------------------------------------------------------------
// 2.14 EvidenceEdge
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceSourceKind {
    DatasetRevision,
    ModelRevision,
    Run,
    Artifact,
    MetricRecord,
    AssertionRevision,
    Citation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceTargetKind {
    DatasetRevision,
    Run,
    Artifact,
    MetricRecord,
    AssertionRevision,
    AssertionEvaluation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceEdgeType {
    InputTo,
    Produced,
    EvaluatedBy,
    BaselineFor,
    Invalidates,
    Cites,
    DerivedFrom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvidenceEdge {
    pub id: EntityId,
    pub schema_version: u32,
    pub project_id: EntityId,
    pub source_kind: EvidenceSourceKind,
    pub source_id: EntityId,
    pub target_kind: EvidenceTargetKind,
    pub target_id: EntityId,
    pub edge_type: EvidenceEdgeType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, Value>>,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// 2.15 AgentSession
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentProviderId {
    OpenaiApi,
    AnthropicApi,
    GeminiApi,
    LocalOpenaiCompat,
    CodexCli,
    ClaudeCodeCli,
    GeminiCli,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    DirectHttpSse,
    CliJsonRpc,
    CliNdjson,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentMode {
    Plan,
    Ask,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentSessionStatus {
    Idle,
    Streaming,
    AwaitingApproval,
    Error,
    Closed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCapabilities {
    pub tools: bool,
    pub vision: bool,
    pub streaming: bool,
    pub resume: bool,
    pub reasoning_config: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSession {
    pub id: EntityId,
    pub schema_version: u32,
    pub project_id: EntityId,
    pub provider_id: AgentProviderId,
    pub transport_kind: TransportKind,
    pub model_id: String,
    pub mode: AgentMode,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_thread_id: Option<String>,
    pub status: AgentSessionStatus,
    pub capabilities: AgentCapabilities,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// 2.16 ToolInvocation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolInvocationStatus {
    PendingApproval,
    Running,
    Completed,
    Denied,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolInvocation {
    pub id: EntityId,
    pub schema_version: u32,
    pub project_id: EntityId,
    pub session_id: EntityId,
    pub tool_name: String,
    pub server_id: String,
    pub risk_level: RiskLevel,
    pub args_redacted: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<EntityId>,
    pub status: ToolInvocationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_summary: Option<BTreeMap<String, Value>>,
    pub artifact_refs: Vec<EntityId>,
    pub started_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
}

// ---------------------------------------------------------------------------
// 2.17 Approval
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalSubjectKind {
    ToolInvocation,
    NetworkEgress,
    PreflightOverride,
    PluginInstall,
    RemoteUpload,
    ComputerUse,
    PickleOverride,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    pub id: EntityId,
    pub schema_version: u32,
    pub project_id: EntityId,
    pub subject_kind: ApprovalSubjectKind,
    pub subject_id: EntityId,
    pub action_kind: String,
    pub risk_level: RiskLevel,
    pub payload_preview: BTreeMap<String, Value>,
    pub decision: ApprovalDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub justification: Option<String>,
    pub decided_by: String,
    pub created_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
}

// ---------------------------------------------------------------------------
// 2.18 Citation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CitationSourceApi {
    Pubmed,
    EuropePmc,
    Crossref,
    SemanticScholar,
    Biomcp,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Citation {
    pub id: EntityId,
    pub schema_version: u32,
    pub project_id: EntityId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doi: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pmid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arxiv_id: Option<String>,
    pub title: String,
    pub authors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venue: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub source_api: CitationSourceApi,
    pub retrieved_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_artifact_id: Option<EntityId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub linked_entity_ids: Vec<EntityId>,
}

// ---------------------------------------------------------------------------
// Supporting Workspace & Audit Entities (M02 / ADR-002)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditEvent {
    pub id: EntityId,
    pub schema_version: u32,
    pub project_id: EntityId,
    pub entity_kind: String,
    pub entity_id: EntityId,
    pub event_type: String,
    pub actor: String,
    pub detail: BTreeMap<String, Value>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UiLayoutState {
    pub open_tabs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tab: Option<String>,
    pub sidebar_collapsed: bool,
    pub inspector_width_px: u32,
    pub scroll_positions: BTreeMap<String, f64>,
    pub selections: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectNote {
    pub slug: String,
    pub title: String,
    pub relative_path: RelativePath,
    pub content_markdown: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentProjectEntry {
    pub project_id: EntityId,
    pub name: String,
    pub root_path: String,
    pub tags: Vec<String>,
    pub last_opened_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<DateTime<Utc>>,
}
