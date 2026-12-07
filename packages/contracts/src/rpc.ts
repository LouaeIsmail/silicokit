import type {
  ByteCount,
  ComputeBackend,
  EntityId,
  ExtendedDataOrigin,
  PrecisionDtype,
  Sha256Hex,
  StructuredError,
  TimestampUtc,
} from "./primitives.js";
import type { AdapterManifest } from "./entities.js";
import type { LintDiagnostic } from "./manifests.js";

export const RPC_METHODS = [
  "handshake",
  "capabilities",
  "preflight",
  "install",
  "validate",
  "run",
  "cancel",
  "inspect",
  "evaluate",
  "export",
  "health",
] as const;

export type RpcMethod = (typeof RPC_METHODS)[number];

export interface ProjectScope {
  project_id: EntityId;
  project_root: string;
  offline_mode: boolean;
}

export interface JsonRpcRequest<TParams extends Record<string, unknown> = Record<string, unknown>> {
  jsonrpc: "2.0";
  protocol_version: "1.0";
  id: string;
  method: RpcMethod;
  project_scope?: ProjectScope | null;
  params: TParams;
}

export interface JsonRpcErrorObject {
  code: number;
  message: string;
  data?: StructuredError | null;
}

export interface JsonRpcResponse<TResult = unknown> {
  jsonrpc: "2.0";
  protocol_version: "1.0";
  id: string;
  result?: TResult;
  error?: JsonRpcErrorObject;
}

export interface ArtifactRef {
  path: string;
  sha256: Sha256Hex;
  byte_size: ByteCount;
  kind: string;
  media_type: string;
  data_origin: ExtendedDataOrigin;
}

export interface JsonRpcStreamEventParams {
  seq: number;
  job_id: EntityId;
  phase: string;
  progress?: number | null;
  message?: string | null;
  artifact_refs?: ArtifactRef[];
  resource_sample?: {
    rss_bytes: ByteCount;
    gpu_memory_bytes?: ByteCount | null;
  } | null;
  timestamp: TimestampUtc;
}

export interface JsonRpcStreamNotification {
  jsonrpc: "2.0";
  protocol_version: "1.0";
  method: "event";
  params: JsonRpcStreamEventParams;
}

// Legacy scaffold aliases preserved for seamless compatibility
export interface RpcRequest {
  version: string;
  request_id: string;
  method: RpcMethod;
  project_scope: string | null;
  params: Record<string, unknown>;
}

export interface RpcErrorBody {
  code: string;
  message: string;
  recoverable: boolean;
  details: Record<string, unknown> | null;
}

export interface RpcResponse {
  version: string;
  request_id: string;
  result?: unknown;
  error?: RpcErrorBody;
}

export interface RpcStreamEvent {
  version: string;
  seq: number;
  job_id: string;
  phase: string;
  progress: number | null;
  message: string | null;
  artifact_refs: string[];
}

// Typed method params & results for all 11 canonical RPC methods
export interface HandshakeParams {
  client_version: string;
  expected_adapter_id?: string | null;
  replay_since_seq?: number | null;
  job_id?: EntityId | null;
}

export interface HandshakeResult {
  worker_version: string;
  protocol_version: "1.0";
  python_version: string;
  platform: string;
  devices: {
    mps_available: boolean;
    mlx_available: boolean;
    cpu_count: number;
  };
  replayed_events?: JsonRpcStreamEventParams[];
}

export interface CapabilitiesParams {
  adapter_id?: string | null;
}

export interface CapabilitiesResult {
  adapters: AdapterManifest[];
  installed_packages: Record<string, string>;
}

export interface PreflightRpcParams {
  adapter_id: string;
  task_id: string;
  model_revision?: string | null;
  params: Record<string, unknown>;
  dataset_ref?: string | null;
  compute_backend: ComputeBackend;
}

export interface PreflightRpcResult {
  passed: boolean;
  diagnostics: LintDiagnostic[];
  estimated_peak_memory_bytes?: ByteCount | null;
  estimated_peak_disk_bytes?: ByteCount | null;
}

export interface InstallRpcParams {
  adapter_id: string;
  model_revision: string;
  artifact_dir: string;
  run_smoke_test: boolean;
}

export interface InstallRpcResult {
  verified: boolean;
  smoke_test_passed: boolean;
  timings_ms: Record<string, number>;
  peak_rss_bytes?: ByteCount | null;
  diagnostics: LintDiagnostic[];
}

export interface ValidateDatasetRpcParams {
  dataset_ref: string;
  format: string;
  schema_expectation?: Record<string, unknown> | null;
}

export interface ValidateDatasetRpcResult {
  valid: boolean;
  row_count: number;
  col_count: number;
  is_sparse: boolean;
  feature_namespace?: string | null;
  normalization_state: string;
  missing_fraction?: number | null;
  diagnostics: LintDiagnostic[];
}

export interface RunRpcParams {
  job_id: EntityId;
  adapter_id: string;
  task_id: string;
  model_revision?: string | null;
  decoder_id?: string | null;
  params: Record<string, unknown>;
  inputs: Record<string, unknown>;
  output_dir: string;
  seed?: number | null;
  precision: PrecisionDtype;
  backend: ComputeBackend;
}

export interface RunRpcResult {
  status: "completed" | "failed" | "cancelled";
  backend_actual: ComputeBackend;
  backend_fallback_reason?: string | null;
  artifacts: ArtifactRef[];
  metrics: Record<string, unknown>[];
  timings_ms: Record<string, number>;
  resource_usage: {
    peak_rss_bytes?: ByteCount | null;
    peak_gpu_memory_bytes?: ByteCount | null;
    peak_temp_disk_bytes?: ByteCount | null;
  };
}

export interface CancelRpcParams {
  job_id: EntityId;
  reason?: string | null;
}

export interface CancelRpcResult {
  acknowledged: boolean;
  state: string;
}

export interface InspectRpcParams {
  artifact_path: string;
  kind: string;
  page?: { offset: number; limit: number } | null;
  filter?: Record<string, unknown> | null;
  sort?: { column: string; direction: "asc" | "desc" } | null;
  downsample_max_points?: number | null;
}

export interface InspectRpcResult {
  columns?: string[];
  rows?: unknown[][];
  total_rows?: number;
  plot_series?: Record<string, unknown>[];
  downsampled: boolean;
  downsampling_method?: string | null;
  metadata: Record<string, unknown>;
}

export interface EvaluateRpcParams {
  job_id: EntityId;
  pred_artifact: string;
  obs_dataset_ref: string;
  split_spec: Record<string, unknown>;
  baseline_spec: Record<string, unknown>;
  metrics_requested: string[];
  blinded_commit_hash?: Sha256Hex | null;
}

export interface EvaluateRpcResult {
  metrics: Record<string, unknown>[];
  baseline_metrics: Record<string, unknown>[];
  leakage_checks: Record<string, unknown>;
  caveats: string[];
  artifacts: ArtifactRef[];
}

export interface ExportRpcParams {
  job_id: EntityId;
  source_artifacts: string[];
  format: string;
  output_path: string;
  options?: Record<string, unknown>;
}

export interface ExportRpcResult {
  output_path: string;
  sha256: Sha256Hex;
  byte_size: ByteCount;
}

export interface HealthRpcResult {
  alive: true;
  rss_bytes: ByteCount;
  active_jobs: string[];
  loaded_models: string[];
  uptime_ms: number;
}

export const TAURI_EVENT_CHANNELS = {
  INSTALL_PROGRESS: "silicokit://install-progress",
  RUN_EVENT: "silicokit://run-event",
  RUN_LOG_BATCH: "silicokit://run-log-batch",
  EVIDENCE_STALE: "silicokit://evidence-stale",
  AGENT_STREAM: "silicokit://agent-stream",
  TERMINAL_DATA: "silicokit://terminal-data",
  NOTEBOOK_OUTPUT: "silicokit://notebook-output",
  RESOURCE_METRICS: "silicokit://resource-metrics",
} as const;
