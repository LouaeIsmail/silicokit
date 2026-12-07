import type {
  ByteCount,
  ComputeBackend,
  DiagnosticSeverity,
  EntityId,
  ExecutionMode,
  ExtendedDataOrigin,
  LicenseGate,
  PrecisionDtype,
  RelativePath,
  SchemaVersion,
  Sha256Hex,
  TimestampUtc,
  ValidationStatus,
} from "./primitives.js";
import type {
  AdapterTaskSchema,
  MemoryEstimate,
  ModelArtifactFile,
} from "./entities.js";

export interface ModelRegistryRevisionSpec {
  variant_id: string;
  precision: PrecisionDtype;
  quantization_label?: string | null;
  upstream_ref: string;
  env_lock_file: RelativePath;
  files: ModelArtifactFile[];
  optional_assets?: ModelArtifactFile[];
  memory_requirements?: Record<string, MemoryEstimate>;
  reference_examples?: {
    example_id: string;
    title: string;
    path: RelativePath;
  }[];
}

export interface ModelRegistryManifest {
  schema_version: SchemaVersion;
  id: string;
  display_name: string;
  adapter_version: string;
  publisher: string;
  upstream_repo_id?: string | null;
  upstream_repo_url?: string | null;
  model_card_url: string;
  license_spdx: string;
  license_url: string;
  license_gate: LicenseGate;
  usage_restrictions?: string[];
  execution_mode: ExecutionMode;
  trust_level?: "builtin_verified" | "signed_plugin" | "local_dev_approved";
  supported_platforms: ("macos-arm64" | "linux-x86_64" | "linux-arm64")[];
  supported_backends: ComputeBackend[];
  revisions: ModelRegistryRevisionSpec[];
  tasks: AdapterTaskSchema[];
  limitations: string[];
  validation_status: ValidationStatus;
}

export interface BundleModelReference {
  adapter_id: string;
  variant_id: string;
  upstream_repo_id: string;
  upstream_commit_sha: string;
  decoder_id?: string | null;
  license_spdx: string;
  included_in_bundle: boolean;
}

export interface BundleEnvironmentLockRef {
  id: EntityId;
  name: string;
  python_version: string;
  platform_triple: string;
  uv_lock_sha256: Sha256Hex;
  lockfile_relative_path: RelativePath;
}

export interface BundleDatasetRef {
  dataset_id: EntityId;
  name: string;
  accession?: string | null;
  source_url?: string | null;
  license: string;
  redistribution_allowed: boolean;
  included_in_bundle: boolean;
  data_origin: ExtendedDataOrigin;
  checksum_sha256?: Sha256Hex | null;
}

export interface BundleFileEntry {
  relative_path: RelativePath;
  sha256: Sha256Hex;
  byte_size: ByteCount;
}

export interface BundleManifest {
  schema_version: SchemaVersion;
  bundle_id: EntityId;
  created_at: TimestampUtc;
  silicokit_version: string;
  project_id: EntityId;
  project_name: string;
  description?: string | null;
  contains_weights: boolean;
  contains_secrets: false;
  reproducibility_tolerance?: {
    atol?: number;
    rtol?: number;
    notes?: string;
  } | null;
  model_references: BundleModelReference[];
  environment_locks: BundleEnvironmentLockRef[];
  datasets: BundleDatasetRef[];
  files: BundleFileEntry[];
}

export type LintCategory =
  | "assay_species_context"
  | "feature_space"
  | "decoder_pairing"
  | "identifier_version"
  | "units"
  | "controls"
  | "replicate_metadata"
  | "missingness"
  | "leakage_overlap"
  | "confounders"
  | "normalization"
  | "input_shape"
  | "precision_task"
  | "resources"
  | "network_egress";

export interface LintDiagnostic {
  rule_id: string;
  rule_version: string;
  severity: DiagnosticSeverity;
  category: LintCategory;
  message: string;
  evidence: Record<string, unknown>;
  remediation: string;
  limits: string;
  citation?: string | null;
  overridable: boolean;
}

export interface WarningOverride {
  rule_id: string;
  justification: string;
  approved_at: TimestampUtc;
}

export interface ExperimentDraft {
  schema_version: SchemaVersion;
  draft_id?: EntityId | null;
  project_id: EntityId;
  name: string;
  adapter_id: string;
  model_revision_id?: EntityId | null;
  decoder_id?: string | null;
  task_id: string;
  compute_target_id: EntityId;
  backend_requested: ComputeBackend;
  precision: PrecisionDtype;
  dataset_revision_id?: EntityId | null;
  control_ref?: string | null;
  seed?: number | null;
  params: Record<string, unknown>;
  notes?: string | null;
}

export interface PreflightReport {
  schema_version: SchemaVersion;
  passed: boolean;
  blocking_error_count: number;
  warning_count: number;
  unknown_count: number;
  diagnostics: LintDiagnostic[];
  estimated_peak_memory_bytes?: ByteCount | null;
  estimated_peak_disk_bytes?: ByteCount | null;
  external_data_transfer: {
    required: boolean;
    destination_host?: string | null;
    estimated_upload_bytes?: ByteCount | null;
  };
  checked_at: TimestampUtc;
}

export interface SensitivityAxis {
  axis_id: string;
  label: string;
  target_path: string;
  values: unknown[];
}

export interface SensitivityMatrixSpec {
  schema_version: SchemaVersion;
  project_id: EntityId;
  name: string;
  base_draft: ExperimentDraft;
  axes: SensitivityAxis[];
  max_branches: number;
  reuse_cache: boolean;
}

export interface DataManifestEntry {
  id: EntityId;
  name: string;
  description?: string | null;
  data_origin: ExtendedDataOrigin;
  synthetic_label?: string | null;
  accession?: string | null;
  source_url?: string | null;
  source_revision?: string | null;
  citation_doi?: string | null;
  license: string;
  redistribution_allowed: boolean;
  organism?: string | null;
  assay?: string | null;
  sample_count?: number | null;
  feature_count?: number | null;
  feature_namespace?: string | null;
  normalization_state?: string | null;
  replicate_unit?: string | null;
  format: "h5ad" | "parquet" | "csv" | "tsv" | "fasta" | "json" | "pdb" | "mmcif";
  relative_path: RelativePath;
  sha256: Sha256Hex;
  byte_size: ByteCount;
}

export interface DataManifest {
  schema_version: SchemaVersion;
  manifest_id: string;
  updated_at: TimestampUtc;
  entries: DataManifestEntry[];
}

export type CoverageMatchKind =
  | "measured_exact"
  | "measured_partial"
  | "no_indexed_match"
  | "unknown";

export interface CoverageQuery {
  cell_context?: string;
  perturbation?: string;
  assay?: string;
  organism?: string;
  source_id?: string;
  limit?: number;
}

export interface CoverageEntry {
  entry_id: EntityId;
  source_id: string;
  source_revision: string;
  accession: string;
  cell_context: string;
  perturbation: string;
  assay: string;
  organism: string;
  dose?: string | null;
  timepoint?: string | null;
  license: string;
  publication_doi?: string | null;
  match_kind: CoverageMatchKind;
}
