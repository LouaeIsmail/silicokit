import type {
  ApprovalDecision,
  AssertionStatusWire,
  ByteCount,
  ComputeBackend,
  EntityId,
  ExecutionMode,
  ExtendedDataOrigin,
  LicenseGate,
  PrecisionDtype,
  RelativePath,
  RiskLevel,
  RunOrigin,
  RunStatus,
  SchemaVersion,
  Sha256Hex,
  StructuredError,
  TimestampUtc,
  TrainingExposureStatus,
  ValidationStatus,
} from "./primitives.js";
import type { CriterionNode } from "./assertion.js";
import type { WorkflowEdge, WorkflowNode } from "./workflow.js";

export interface TransformStep {
  op: string;
  params: Record<string, unknown>;
  library_name: string;
  library_version: string;
  executed_at: TimestampUtc;
}

export interface AdapterTaskSchema {
  task_id: string;
  display_name: string;
  description: string;
  input_port_type: string;
  output_port_types: string[];
  output_units?: string | null;
  parameters_json_schema: Record<string, unknown>;
  example_params: Record<string, unknown>;
}

export interface ModelArtifactFile {
  relative_path: RelativePath;
  download_url: string;
  byte_size?: ByteCount | null;
  sha256?: Sha256Hex | null;
  is_safetensors: boolean;
  asset_group: "weights" | "tokenizer" | "config" | "decoder" | "reference_asset";
  decoder_name?: string | null;
}

export interface MemoryEstimate {
  min_bytes: ByteCount;
  max_bytes: ByteCount;
  provenance: "measured_m1_max" | "upstream_doc" | "estimated";
}

// 1. Project
export interface Project {
  id: EntityId;
  schema_version: SchemaVersion;
  name: string;
  slug: string;
  description: string;
  root_path: string;
  tags: string[];
  default_compute_target_id?: EntityId | null;
  created_at: TimestampUtc;
  updated_at: TimestampUtc;
  archived_at?: TimestampUtc | null;
}

// 2. Dataset
export interface Dataset {
  id: EntityId;
  schema_version: SchemaVersion;
  project_id: EntityId;
  name: string;
  description?: string | null;
  source_kind:
    | "local_import"
    | "geo"
    | "cellxgene"
    | "arc_vca"
    | "scperturb"
    | "biomcp"
    | "official_example"
    | "synthetic_fixture";
  accession?: string | null;
  license: string;
  redistribution_allowed: boolean;
  source_url?: string | null;
  citation_doi?: string | null;
  data_origin: ExtendedDataOrigin;
  organism?: string | null;
  assay?: string | null;
  created_at: TimestampUtc;
}

// 3. DatasetRevision
export interface DatasetRevision {
  id: EntityId;
  schema_version: SchemaVersion;
  dataset_id: EntityId;
  parent_revision_id?: EntityId | null;
  version_num: number;
  format: "h5ad" | "parquet" | "csv" | "tsv" | "fasta" | "json" | "pdb" | "mmcif";
  artifact_id: EntityId;
  row_count: number;
  col_count: number;
  is_sparse: boolean;
  feature_namespace?:
    | "hgnc_symbol"
    | "ensembl_gene_id"
    | "entrez_id"
    | "iupac_amino_acid"
    | "smiles"
    | "genomic_interval"
    | "unknown"
    | null;
  normalization_state:
    | "raw_counts"
    | "cp10k_log1p"
    | "zscore"
    | "other_normalized"
    | "not_applicable"
    | "unknown";
  replicate_unit?:
    | "well"
    | "donor"
    | "batch"
    | "condition"
    | "cell_only_pseudoreplicate"
    | "none"
    | null;
  transform_recipe: TransformStep[];
  missing_fraction?: number | null;
  metadata_summary: Record<string, unknown>;
  checksum_sha256: Sha256Hex;
  created_at: TimestampUtc;
}

// 4. AdapterManifest
export interface AdapterManifest {
  id: string;
  schema_version: SchemaVersion;
  display_name: string;
  adapter_version: string;
  publisher: string;
  upstream_repo_url: string;
  model_card_url: string;
  license_spdx: string;
  license_url: string;
  license_gate: LicenseGate;
  usage_restrictions: string[];
  execution_mode: ExecutionMode;
  trust_level: "builtin_verified" | "signed_plugin" | "local_dev_approved";
  supported_platforms: ("macos-arm64" | "linux-x86_64" | "linux-arm64")[];
  supported_backends: ComputeBackend[];
  tasks: AdapterTaskSchema[];
  limitations: string[];
  validation_status: ValidationStatus;
}

// 5. ModelRevision
export interface ModelRevision {
  id: EntityId;
  schema_version: SchemaVersion;
  adapter_id: string;
  variant_id: string;
  precision: PrecisionDtype;
  quantization_label?: string | null;
  upstream_repo_id: string;
  upstream_commit_sha: string;
  resolved_at: TimestampUtc;
  files: ModelArtifactFile[];
  optional_assets: ModelArtifactFile[];
  total_bytes?: ByteCount | null;
  runtime_download_bytes?: ByteCount | null;
  installed_disk_bytes?: ByteCount | null;
  temp_peak_disk_bytes?: ByteCount | null;
  estimated_peak_memory_bytes_by_backend: Record<string, MemoryEstimate>;
  env_lock_id?: EntityId | null;
  install_state:
    | "not_installed"
    | "downloading"
    | "verifying"
    | "installing_env"
    | "smoke_testing"
    | "ready"
    | "partial"
    | "corrupted"
    | "failed";
  smoke_test_run_id?: EntityId | null;
  validation_status: ValidationStatus;
  installed_at?: TimestampUtc | null;
}

// 6. EnvironmentLock
export interface EnvironmentLock {
  id: EntityId;
  schema_version: SchemaVersion;
  name: string;
  python_version: string;
  platform_triple: string;
  uv_lock_sha256: Sha256Hex;
  lockfile_relative_path: RelativePath;
  venv_path?: string | null;
  packages: { name: string; version: string; license?: string | null }[];
  created_at: TimestampUtc;
}

// 7. ComputeTarget
export interface ComputeTarget {
  id: EntityId;
  schema_version: SchemaVersion;
  name: string;
  kind: "local_apple_silicon" | "remote_ssh_worker" | "remote_mtls_worker" | "hosted_api";
  backend: ComputeBackend;
  host?: string | null;
  port?: number | null;
  max_concurrent_heavy_jobs: number;
  available_memory_bytes?: ByteCount | null;
  device_label: string;
  requires_network: boolean;
  data_destination_label: string;
  verified_at?: TimestampUtc | null;
}

// 8. WorkflowRevision
export interface WorkflowRevision {
  id: EntityId;
  schema_version: SchemaVersion;
  project_id: EntityId;
  workflow_id: EntityId;
  version_num: number;
  parent_revision_id?: EntityId | null;
  name: string;
  description?: string | null;
  nodes: WorkflowNode[];
  edges: WorkflowEdge[];
  canonical_hash: Sha256Hex;
  created_at: TimestampUtc;
}

// 9. Run
export interface Run {
  id: EntityId;
  schema_version: SchemaVersion;
  project_id: EntityId;
  workflow_revision_id?: EntityId | null;
  node_id?: string | null;
  parent_run_id?: EntityId | null;
  adapter_id: string;
  model_revision_id?: EntityId | null;
  decoder_id?: string | null;
  env_lock_id?: EntityId | null;
  compute_target_id: EntityId;
  task_id: string;
  origin_kind: RunOrigin;
  agent_session_id?: EntityId | null;
  status: RunStatus;
  params: Record<string, unknown>;
  seed?: number | null;
  is_stochastic: boolean;
  precision: PrecisionDtype;
  backend_requested: ComputeBackend;
  backend_actual?: ComputeBackend | null;
  backend_fallback_reason?: string | null;
  cache_key: Sha256Hex;
  cache_hit_from_run_id?: EntityId | null;
  input_digests: Record<string, Sha256Hex>;
  output_digests: Record<string, Sha256Hex>;
  dependency_versions: Record<string, string>;
  device_info: {
    os: string;
    arch: string;
    cpu: string;
    unified_memory_bytes?: ByteCount | null;
  };
  timings_ms: {
    queue?: number | null;
    prepare?: number | null;
    inference?: number | null;
    decode?: number | null;
    total?: number | null;
  };
  resource_usage: {
    peak_rss_bytes?: ByteCount | null;
    peak_gpu_memory_bytes?: ByteCount | null;
    peak_temp_disk_bytes?: ByteCount | null;
  };
  preflight_overrides: {
    rule_id: string;
    justification: string;
    approved_at: TimestampUtc;
  }[];
  exit_code?: number | null;
  stderr_excerpt?: string | null;
  error?: StructuredError | null;
  started_at?: TimestampUtc | null;
  finished_at?: TimestampUtc | null;
  immutable_sealed_at?: TimestampUtc | null;
}

// 10. Artifact
export type ArtifactKind =
  | "dataset_raw"
  | "dataset_derived"
  | "residual_tokens"
  | "continuous_expression"
  | "log_fold_change"
  | "embeddings"
  | "property_predictions"
  | "genomic_tracks"
  | "evaluation_table"
  | "plot_svg"
  | "plot_png"
  | "report_markdown"
  | "report_html"
  | "report_pdf"
  | "bundle_archive"
  | "notebook"
  | "structure_pdb";

export interface Artifact {
  id: EntityId;
  schema_version: SchemaVersion;
  project_id: EntityId;
  run_id?: EntityId | null;
  dataset_revision_id?: EntityId | null;
  kind: ArtifactKind;
  media_type: string;
  data_origin: ExtendedDataOrigin;
  relative_path: RelativePath;
  cas_sha256: Sha256Hex;
  byte_size: ByteCount;
  metadata: Record<string, unknown>;
  created_at: TimestampUtc;
}

// 11. MetricRecord
export interface MetricRecord {
  id: EntityId;
  schema_version: SchemaVersion;
  project_id: EntityId;
  run_id: EntityId;
  metric_key: string;
  display_name: string;
  value_num?: number | null;
  value_json?: unknown;
  is_finite: boolean;
  unit: string;
  formula: string;
  library_name: string;
  library_version: string;
  split_id?: string | null;
  training_exposure: TrainingExposureStatus;
  gene_set_label?: string | null;
  normalization_state?: string | null;
  denominator_n: number;
  missing_n: number;
  replicate_unit: string;
  uncertainty?: {
    method: string;
    ci_low: number;
    ci_high: number;
    level: number;
  } | null;
  caveats: string[];
  artifact_id?: EntityId | null;
  created_at: TimestampUtc;
}

// 12. AssertionRevision
export interface AssertionScope {
  evaluation_split?: string | null;
  aggregation?: string | null;
  gene_set?: string | null;
  min_denominator_n?: number | null;
}

export interface AssertionRevision {
  id: EntityId;
  schema_version: SchemaVersion;
  project_id: EntityId;
  assertion_id: EntityId;
  version_num: number;
  parent_revision_id?: EntityId | null;
  claim_text: string;
  metric_ref: string;
  baseline_ref?: string | null;
  criterion_ast: CriterionNode;
  scope: AssertionScope;
  rationale: string;
  evaluator_id?: string | null;
  created_at: TimestampUtc;
}

// 13. AssertionEvaluation
export interface AssertionEvaluation {
  id: EntityId;
  schema_version: SchemaVersion;
  project_id: EntityId;
  assertion_revision_id: EntityId;
  run_id?: EntityId | null;
  status: AssertionStatusWire;
  observed_value?: unknown;
  baseline_value?: unknown;
  computed_delta?: number | null;
  caveats: string[];
  dependency_digests: Record<string, Sha256Hex>;
  evaluated_at: TimestampUtc;
  stale_since?: TimestampUtc | null;
  stale_reason?: string | null;
}

// 14. EvidenceEdge
export interface EvidenceEdge {
  id: EntityId;
  schema_version: SchemaVersion;
  project_id: EntityId;
  source_kind:
    | "dataset_revision"
    | "model_revision"
    | "run"
    | "artifact"
    | "metric_record"
    | "assertion_revision"
    | "citation";
  source_id: EntityId;
  target_kind:
    | "dataset_revision"
    | "run"
    | "artifact"
    | "metric_record"
    | "assertion_revision"
    | "assertion_evaluation";
  target_id: EntityId;
  edge_type:
    | "input_to"
    | "produced"
    | "evaluated_by"
    | "baseline_for"
    | "invalidates"
    | "cites"
    | "derived_from";
  metadata?: Record<string, unknown> | null;
  created_at: TimestampUtc;
}

// 15. AgentSession
export type AgentProviderId =
  | "openai_api"
  | "anthropic_api"
  | "gemini_api"
  | "local_openai_compat"
  | "codex_cli"
  | "claude_code_cli"
  | "gemini_cli";

export interface AgentSession {
  id: EntityId;
  schema_version: SchemaVersion;
  project_id: EntityId;
  provider_id: AgentProviderId;
  transport_kind: "direct_http_sse" | "cli_json_rpc" | "cli_ndjson";
  model_id: string;
  mode: "plan" | "ask" | "agent";
  title: string;
  external_thread_id?: string | null;
  status: "idle" | "streaming" | "awaiting_approval" | "error" | "closed";
  capabilities: {
    tools: boolean;
    vision: boolean;
    streaming: boolean;
    resume: boolean;
    reasoning_config: boolean;
    context_window_tokens?: number | null;
  };
  created_at: TimestampUtc;
  updated_at: TimestampUtc;
}

// 16. ToolInvocation
export interface ToolInvocation {
  id: EntityId;
  schema_version: SchemaVersion;
  project_id: EntityId;
  session_id: EntityId;
  tool_name: string;
  server_id: string;
  risk_level: RiskLevel;
  args_redacted: Record<string, unknown>;
  approval_id?: EntityId | null;
  status:
    | "pending_approval"
    | "running"
    | "completed"
    | "denied"
    | "failed"
    | "cancelled";
  result_summary?: Record<string, unknown> | null;
  artifact_refs: EntityId[];
  started_at: TimestampUtc;
  finished_at?: TimestampUtc | null;
}

// 17. Approval
export interface Approval {
  id: EntityId;
  schema_version: SchemaVersion;
  project_id: EntityId;
  subject_kind:
    | "tool_invocation"
    | "network_egress"
    | "preflight_override"
    | "plugin_install"
    | "remote_upload"
    | "computer_use"
    | "pickle_override";
  subject_id: EntityId;
  action_kind: string;
  risk_level: RiskLevel;
  payload_preview: Record<string, unknown>;
  decision: ApprovalDecision;
  justification?: string | null;
  decided_by: "user";
  created_at: TimestampUtc;
  decided_at?: TimestampUtc | null;
  expires_at?: TimestampUtc | null;
}

// 18. Citation
export interface Citation {
  id: EntityId;
  schema_version: SchemaVersion;
  project_id: EntityId;
  doi?: string | null;
  pmid?: string | null;
  arxiv_id?: string | null;
  title: string;
  authors: string[];
  venue?: string | null;
  year?: number | null;
  url?: string | null;
  source_api:
    | "pubmed"
    | "europe_pmc"
    | "crossref"
    | "semantic_scholar"
    | "biomcp"
    | "manual";
  retrieved_at: TimestampUtc;
  license?: string | null;
  local_artifact_id?: EntityId | null;
  notes?: string | null;
  linked_entity_ids: EntityId[];
}

export const CORE_ENTITY_NAMES = [
  "Project",
  "Dataset",
  "DatasetRevision",
  "AdapterManifest",
  "ModelRevision",
  "EnvironmentLock",
  "ComputeTarget",
  "WorkflowRevision",
  "Run",
  "Artifact",
  "MetricRecord",
  "AssertionRevision",
  "AssertionEvaluation",
  "EvidenceEdge",
  "AgentSession",
  "ToolInvocation",
  "Approval",
  "Citation",
] as const;

export type CoreEntityName = (typeof CORE_ENTITY_NAMES)[number];
