"""Canonical Pydantic v2 domain models matching docs/contracts-spec.md (Schema v1).

These models mirror the Rust domain structs in crates/core and the JSON Schemas
in schemas/*.schema.json so Python workers, adapters, and tests share one strict
type contract.
"""

from __future__ import annotations

import datetime as dt
from typing import Any, Literal
from pydantic import BaseModel, ConfigDict, Field

SCHEMA_VERSION: int = 1
RPC_PROTOCOL_VERSION: str = "1.0"

# --- Core Enumerations (exact snake_case wire strings) ---

DataOrigin = Literal[
    "measured",
    "predicted",
    "computed",
    "synthetic",
    "reference_example",
]

ValidationStatus = Literal[
    "not_installed",
    "installed_unverified",
    "smoke_tested",
    "reference_parity_verified",
    "unsupported",
    "blocked_gate",
]

LicenseGate = Literal[
    "open",
    "terms_acknowledgment",
    "hf_gated",
    "external_api_key",
]

ExecutionMode = Literal["local_weights", "hosted_api", "remote_worker"]

ComputeBackend = Literal[
    "pytorch_mps",
    "pytorch_cpu",
    "mlx_bf16",
    "mlx_quantized_ple_safe",
    "remote_cuda",
    "remote_mps",
    "remote_cpu",
    "hosted_api",
]

PrecisionDtype = Literal["float32", "bfloat16", "float16", "int8_ple_safe", "mixed"]

RunStatus = Literal[
    "queued",
    "validating",
    "running",
    "cancelling",
    "completed",
    "failed",
    "cancelled",
]

RunOrigin = Literal[
    "manual_ui",
    "cli",
    "agent_approved",
    "mcp_approved",
    "workflow_dag",
    "sensitivity_branch",
]

AssertionStatus = Literal[
    "draft",
    "pending",
    "running",
    "criterion_met",
    "criterion_not_met",
    "inconclusive",
    "error",
    "stale",
]

TrainingExposureStatus = Literal[
    "verified_disjoint_split",
    "domain_overlap_possible",
    "known_training_exposure",
    "unknown",
]

RiskLevel = Literal[
    "read_only",
    "local_write",
    "heavy_compute",
    "network_egress",
    "system_control",
]

ApprovalDecision = Literal["pending", "approved", "denied", "expired"]

DiagnosticSeverity = Literal["error", "warning", "info"]

ErrorCode = Literal[
    "VALIDATION_ERROR",
    "PREFLIGHT_BLOCKED",
    "COMPATIBILITY_MISMATCH",
    "LICENSE_GATE_REQUIRED",
    "AUTH_REQUIRED",
    "AUTH_FAILED",
    "OFFLINE_MODE_BLOCKED",
    "INSUFFICIENT_DISK",
    "INSUFFICIENT_MEMORY",
    "CHECKSUM_MISMATCH",
    "ARCHIVE_UNSAFE",
    "PATH_OUTSIDE_ROOT",
    "APPROVAL_REQUIRED",
    "APPROVAL_DENIED",
    "WORKER_TIMEOUT",
    "WORKER_CRASHED",
    "CANCELLED",
    "NOT_FOUND",
    "CONFLICT",
    "NUMERIC_NONFINITE",
    "INTERNAL_ERROR",
]

DatasetFormat = Literal[
    "h5ad", "parquet", "csv", "tsv", "fasta", "json", "pdb", "mmcif"
]

FeatureNamespace = Literal[
    "hgnc_symbol",
    "ensembl_gene_id",
    "entrez_id",
    "iupac_amino_acid",
    "smiles",
    "genomic_interval",
    "unknown",
]

NormalizationState = Literal[
    "raw_counts",
    "cp10k_log1p",
    "zscore",
    "other_normalized",
    "not_applicable",
    "unknown",
]

ReplicateUnit = Literal[
    "well",
    "donor",
    "batch",
    "condition",
    "cell_only_pseudoreplicate",
    "none",
]

ArtifactKind = Literal[
    "dataset_raw",
    "dataset_derived",
    "residual_tokens",
    "continuous_expression",
    "log_fold_change",
    "embeddings",
    "property_predictions",
    "genomic_tracks",
    "evaluation_table",
    "plot_svg",
    "plot_png",
    "report_markdown",
    "report_html",
    "report_pdf",
    "bundle_archive",
    "notebook",
    "structure_pdb",
]

SupportedPlatform = Literal["macos-arm64", "linux-x86_64", "linux-arm64"]

TrustLevel = Literal["builtin_verified", "signed_plugin", "local_dev_approved"]


def utc_now_iso() -> str:
    """Return RFC 3339 / ISO-8601 UTC timestamp with millisecond precision."""
    now = dt.datetime.now(dt.timezone.utc)
    return now.strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"


class SilicoKitBaseModel(BaseModel):
    model_config = ConfigDict(extra="ignore", populate_by_name=True)


# --- Error & Diagnostic Models ---


class StructuredError(SilicoKitBaseModel):
    code: ErrorCode
    message: str
    recoverable: bool = True
    remediation: str | None = None
    details: dict[str, Any] | None = None


class LintDiagnostic(SilicoKitBaseModel):
    rule_id: str
    rule_version: str = "1.0.0"
    severity: DiagnosticSeverity
    message: str
    evidence: dict[str, Any] = Field(default_factory=dict)
    remediation: str | None = None
    limits: str | None = None
    citation: str | None = None
    status: Literal["fail", "warn", "unknown", "info"] | None = None


# --- Adapter & Model Registry Manifest Models ---


class AdapterTaskSchema(SilicoKitBaseModel):
    task_id: str
    display_name: str
    description: str
    input_port_type: str
    output_port_types: list[str]
    output_units: str | None = None
    parameters_json_schema: dict[str, Any] = Field(default_factory=dict)
    example_params: dict[str, Any] = Field(default_factory=dict)


class ModelArtifactFile(SilicoKitBaseModel):
    relative_path: str
    download_url: str
    byte_size: int | None = None
    sha256: str | None = None
    is_safetensors: bool = False
    asset_group: Literal[
        "weights", "tokenizer", "config", "decoder", "reference_asset"
    ]
    decoder_name: str | None = None


class MemoryEstimate(SilicoKitBaseModel):
    min_bytes: int
    max_bytes: int
    provenance: Literal["measured_m1_max", "upstream_doc", "estimated"]


class ReferenceExampleEntry(SilicoKitBaseModel):
    example_id: str
    title: str
    path: str


class ManifestRevisionEntry(SilicoKitBaseModel):
    model_config = ConfigDict(extra="forbid", populate_by_name=True)

    variant_id: str
    precision: PrecisionDtype
    quantization_label: str | None = None
    upstream_ref: str
    env_lock_file: str
    files: list[ModelArtifactFile] = Field(default_factory=list)
    optional_assets: list[ModelArtifactFile] = Field(default_factory=list)
    memory_requirements: dict[str, MemoryEstimate] = Field(default_factory=dict)
    reference_examples: list[ReferenceExampleEntry] = Field(default_factory=list)


class ModelRegistryManifest(SilicoKitBaseModel):
    """Conforms strictly to schemas/model-registry-manifest.schema.json (additionalProperties: false)."""

    model_config = ConfigDict(extra="forbid", populate_by_name=True)

    schema_version: Literal[1] = 1
    id: str = Field(pattern=r"^[a-z0-9][a-z0-9-]{1,48}$")
    display_name: str
    adapter_version: str
    publisher: str
    upstream_repo_id: str | None = None
    upstream_repo_url: str | None = None
    model_card_url: str
    license_spdx: str
    license_url: str
    license_gate: LicenseGate
    usage_restrictions: list[str] = Field(default_factory=list)
    execution_mode: ExecutionMode
    trust_level: TrustLevel = "builtin_verified"
    supported_platforms: list[SupportedPlatform]
    supported_backends: list[ComputeBackend]
    revisions: list[ManifestRevisionEntry] = Field(min_length=1)
    tasks: list[AdapterTaskSchema] = Field(min_length=1)
    limitations: list[str] = Field(min_length=1)
    validation_status: ValidationStatus


# --- Canonical 18 Core Entities ---


class Project(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    name: str
    slug: str
    description: str = ""
    root_path: str
    tags: list[str] = Field(default_factory=list)
    default_compute_target_id: str | None = None
    created_at: str = Field(default_factory=utc_now_iso)
    updated_at: str = Field(default_factory=utc_now_iso)
    archived_at: str | None = None


class TransformStep(SilicoKitBaseModel):
    op: str
    params: dict[str, Any] = Field(default_factory=dict)
    library_name: str
    library_version: str
    executed_at: str = Field(default_factory=utc_now_iso)


class Dataset(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    project_id: str
    name: str
    description: str | None = None
    source_kind: Literal[
        "local_import",
        "geo",
        "cellxgene",
        "arc_vca",
        "scperturb",
        "biomcp",
        "official_example",
        "synthetic_fixture",
    ]
    accession: str | None = None
    license: str
    redistribution_allowed: bool = False
    source_url: str | None = None
    citation_doi: str | None = None
    data_origin: DataOrigin
    organism: str | None = None
    assay: str | None = None
    created_at: str = Field(default_factory=utc_now_iso)


class DatasetRevision(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    dataset_id: str
    parent_revision_id: str | None = None
    version_num: int = 1
    format: DatasetFormat
    artifact_id: str
    row_count: int
    col_count: int
    is_sparse: bool = False
    feature_namespace: FeatureNamespace | None = None
    normalization_state: NormalizationState = "unknown"
    replicate_unit: ReplicateUnit | None = None
    transform_recipe: list[TransformStep] = Field(default_factory=list)
    missing_fraction: float | None = None
    metadata_summary: dict[str, Any] = Field(default_factory=dict)
    checksum_sha256: str
    created_at: str = Field(default_factory=utc_now_iso)


class AdapterManifest(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    display_name: str
    adapter_version: str
    publisher: str
    upstream_repo_url: str
    model_card_url: str
    license_spdx: str
    license_url: str
    license_gate: LicenseGate
    usage_restrictions: list[str] = Field(default_factory=list)
    execution_mode: ExecutionMode
    trust_level: TrustLevel
    supported_platforms: list[SupportedPlatform]
    supported_backends: list[ComputeBackend]
    tasks: list[AdapterTaskSchema]
    limitations: list[str]
    validation_status: ValidationStatus


class ModelRevision(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    adapter_id: str
    variant_id: str
    precision: PrecisionDtype
    quantization_label: str | None = None
    upstream_repo_id: str
    upstream_commit_sha: str
    resolved_at: str = Field(default_factory=utc_now_iso)
    files: list[ModelArtifactFile] = Field(default_factory=list)
    optional_assets: list[ModelArtifactFile] = Field(default_factory=list)
    total_bytes: int | None = None
    runtime_download_bytes: int | None = None
    installed_disk_bytes: int | None = None
    temp_peak_disk_bytes: int | None = None
    estimated_peak_memory_bytes_by_backend: dict[str, MemoryEstimate] = Field(
        default_factory=dict
    )
    env_lock_id: str | None = None
    install_state: Literal[
        "not_installed",
        "downloading",
        "verifying",
        "installing_env",
        "smoke_testing",
        "ready",
        "partial",
        "corrupted",
        "failed",
    ] = "not_installed"
    smoke_test_run_id: str | None = None
    validation_status: ValidationStatus = "not_installed"
    installed_at: str | None = None


class EnvironmentLock(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    name: str
    python_version: str
    platform_triple: str
    uv_lock_sha256: str
    lockfile_relative_path: str
    venv_path: str | None = None
    packages: list[dict[str, Any]] = Field(default_factory=list)
    created_at: str = Field(default_factory=utc_now_iso)


class ComputeTarget(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    name: str
    kind: Literal[
        "local_apple_silicon",
        "remote_ssh_worker",
        "remote_mtls_worker",
        "hosted_api",
    ]
    backend: ComputeBackend
    host: str | None = None
    port: int | None = None
    max_concurrent_heavy_jobs: int = 1
    available_memory_bytes: int | None = None
    device_label: str
    requires_network: bool = False
    data_destination_label: str = "Local device only"
    verified_at: str | None = None


class WorkflowNode(SilicoKitBaseModel):
    node_id: str
    kind: Literal[
        "input",
        "preparation",
        "transform",
        "adapter_inference",
        "analysis",
        "baseline",
        "evaluation",
        "assertion",
        "export",
    ]
    label: str
    adapter_id: str | None = None
    model_revision_id: str | None = None
    compute_target_id: str | None = None
    config: dict[str, Any] = Field(default_factory=dict)
    input_ports: list[dict[str, Any]] = Field(default_factory=list)
    output_ports: list[dict[str, Any]] = Field(default_factory=list)
    position: dict[str, float] = Field(default_factory=lambda: {"x": 0.0, "y": 0.0})


class WorkflowEdge(SilicoKitBaseModel):
    edge_id: str
    source_node_id: str
    source_port_id: str
    target_node_id: str
    target_port_id: str


class WorkflowRevision(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    project_id: str
    workflow_id: str
    version_num: int = 1
    parent_revision_id: str | None = None
    name: str
    description: str | None = None
    nodes: list[WorkflowNode] = Field(default_factory=list)
    edges: list[WorkflowEdge] = Field(default_factory=list)
    canonical_hash: str
    created_at: str = Field(default_factory=utc_now_iso)


class Run(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    project_id: str
    workflow_revision_id: str | None = None
    node_id: str | None = None
    parent_run_id: str | None = None
    adapter_id: str
    model_revision_id: str | None = None
    decoder_id: str | None = None
    env_lock_id: str | None = None
    compute_target_id: str
    task_id: str
    origin_kind: RunOrigin
    agent_session_id: str | None = None
    status: RunStatus
    params: dict[str, Any] = Field(default_factory=dict)
    seed: int | None = None
    is_stochastic: bool = False
    precision: PrecisionDtype
    backend_requested: ComputeBackend
    backend_actual: ComputeBackend | None = None
    backend_fallback_reason: str | None = None
    cache_key: str
    cache_hit_from_run_id: str | None = None
    input_digests: dict[str, str] = Field(default_factory=dict)
    output_digests: dict[str, str] = Field(default_factory=dict)
    dependency_versions: dict[str, str] = Field(default_factory=dict)
    device_info: dict[str, Any] = Field(default_factory=dict)
    timings_ms: dict[str, float] = Field(default_factory=dict)
    resource_usage: dict[str, int] = Field(default_factory=dict)
    preflight_overrides: list[dict[str, Any]] = Field(default_factory=list)
    exit_code: int | None = None
    stderr_excerpt: str | None = None
    error: StructuredError | None = None
    started_at: str | None = None
    finished_at: str | None = None
    immutable_sealed_at: str | None = None


class Artifact(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    project_id: str
    run_id: str | None = None
    dataset_revision_id: str | None = None
    kind: ArtifactKind
    media_type: str
    data_origin: DataOrigin
    relative_path: str
    cas_sha256: str
    byte_size: int
    metadata: dict[str, Any] = Field(default_factory=dict)
    created_at: str = Field(default_factory=utc_now_iso)


class UncertaintyInterval(SilicoKitBaseModel):
    method: str
    ci_low: float
    ci_high: float
    level: float = 0.95


class MetricRecord(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    project_id: str
    run_id: str
    metric_key: str
    display_name: str
    value_num: float | None = None
    value_json: Any = None
    is_finite: bool = True
    unit: str
    formula: str
    library_name: str
    library_version: str
    split_id: str | None = None
    training_exposure: TrainingExposureStatus = "unknown"
    gene_set_label: str | None = None
    normalization_state: str | None = None
    denominator_n: int
    missing_n: int = 0
    replicate_unit: ReplicateUnit = "none"
    uncertainty: UncertaintyInterval | None = None
    caveats: list[str] = Field(default_factory=list)
    artifact_id: str | None = None
    created_at: str = Field(default_factory=utc_now_iso)


class AssertionRevision(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    project_id: str
    assertion_id: str
    version_num: int = 1
    parent_revision_id: str | None = None
    claim_text: str
    metric_ref: str
    baseline_ref: str | None = None
    criterion_ast: dict[str, Any]
    scope: dict[str, Any] = Field(default_factory=dict)
    rationale: str = ""
    evaluator_id: str | None = None
    created_at: str = Field(default_factory=utc_now_iso)


class AssertionEvaluation(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    project_id: str
    assertion_revision_id: str
    run_id: str | None = None
    status: AssertionStatus
    observed_value: Any = None
    baseline_value: Any = None
    computed_delta: float | None = None
    caveats: list[str] = Field(default_factory=list)
    dependency_digests: dict[str, str] = Field(default_factory=dict)
    evaluated_at: str = Field(default_factory=utc_now_iso)
    stale_since: str | None = None
    stale_reason: str | None = None


class EvidenceEdge(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    project_id: str
    source_kind: Literal[
        "dataset_revision",
        "model_revision",
        "run",
        "artifact",
        "metric_record",
        "assertion_revision",
        "citation",
    ]
    source_id: str
    target_kind: Literal[
        "dataset_revision",
        "run",
        "artifact",
        "metric_record",
        "assertion_revision",
        "assertion_evaluation",
    ]
    target_id: str
    edge_type: Literal[
        "input_to",
        "produced",
        "evaluated_by",
        "baseline_for",
        "invalidates",
        "cites",
        "derived_from",
    ]
    metadata: dict[str, Any] | None = None
    created_at: str = Field(default_factory=utc_now_iso)


class AgentSession(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    project_id: str
    provider_id: Literal[
        "openai_api",
        "anthropic_api",
        "gemini_api",
        "local_openai_compat",
        "codex_cli",
        "claude_code_cli",
        "gemini_cli",
    ]
    transport_kind: Literal["direct_http_sse", "cli_json_rpc", "cli_ndjson"]
    model_id: str
    mode: Literal["plan", "ask", "agent"]
    title: str
    external_thread_id: str | None = None
    status: Literal["idle", "streaming", "awaiting_approval", "error", "closed"]
    capabilities: dict[str, Any] = Field(default_factory=dict)
    created_at: str = Field(default_factory=utc_now_iso)
    updated_at: str = Field(default_factory=utc_now_iso)


class ToolInvocation(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    project_id: str
    session_id: str
    tool_name: str
    server_id: str
    risk_level: RiskLevel
    args_redacted: dict[str, Any] = Field(default_factory=dict)
    approval_id: str | None = None
    status: Literal[
        "pending_approval", "running", "completed", "denied", "failed", "cancelled"
    ]
    result_summary: dict[str, Any] | None = None
    artifact_refs: list[str] = Field(default_factory=list)
    started_at: str = Field(default_factory=utc_now_iso)
    finished_at: str | None = None


class Approval(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    project_id: str
    subject_kind: Literal[
        "tool_invocation",
        "network_egress",
        "preflight_override",
        "plugin_install",
        "remote_upload",
        "computer_use",
        "pickle_override",
    ]
    subject_id: str
    action_kind: str
    risk_level: RiskLevel
    payload_preview: dict[str, Any] = Field(default_factory=dict)
    decision: ApprovalDecision = "pending"
    justification: str | None = None
    decided_by: Literal["user"] = "user"
    created_at: str = Field(default_factory=utc_now_iso)
    decided_at: str | None = None
    expires_at: str | None = None


class Citation(SilicoKitBaseModel):
    id: str
    schema_version: int = SCHEMA_VERSION
    project_id: str
    doi: str | None = None
    pmid: str | None = None
    arxiv_id: str | None = None
    title: str
    authors: list[str] = Field(default_factory=list)
    venue: str | None = None
    year: int | None = None
    url: str | None = None
    source_api: Literal[
        "pubmed", "europe_pmc", "crossref", "semantic_scholar", "biomcp", "manual"
    ]
    retrieved_at: str = Field(default_factory=utc_now_iso)
    license: str | None = None
    local_artifact_id: str | None = None
    notes: str | None = None
    linked_entity_ids: list[str] = Field(default_factory=list)


# --- Worker RPC Helper Specs ---


class ArtifactSpec(SilicoKitBaseModel):
    kind: ArtifactKind
    media_type: str
    data_origin: DataOrigin
    path: str
    sha256: str
    byte_size: int
    metadata: dict[str, Any] = Field(default_factory=dict)


class MetricSpec(SilicoKitBaseModel):
    metric_key: str
    display_name: str
    value_num: float | None = None
    value_json: Any = None
    is_finite: bool = True
    unit: str
    formula: str
    library_name: str
    library_version: str
    split_id: str | None = None
    training_exposure: TrainingExposureStatus = "unknown"
    gene_set_label: str | None = None
    normalization_state: str | None = None
    denominator_n: int
    missing_n: int = 0
    replicate_unit: ReplicateUnit = "none"
    uncertainty: UncertaintyInterval | None = None
    caveats: list[str] = Field(default_factory=list)


class ProjectScope(SilicoKitBaseModel):
    project_id: str = "default"
    project_root: str | None = None
    offline_mode: bool = True
