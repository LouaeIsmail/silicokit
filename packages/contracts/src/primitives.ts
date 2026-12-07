export const SCHEMA_VERSION = 1 as const;
export const RPC_PROTOCOL_VERSION = "1.0" as const;

export type EntityId = string;
export type TimestampUtc = string;
export type Sha256Hex = string;
export type RelativePath = string;
export type SchemaVersion = number;
export type ByteCount = number;

/**
 * Core 4-variant DataOrigin consumed exhaustively by UI tags.
 * Use ExtendedDataOrigin / normalizeDataOrigin when parsing external manifests.
 */
export type DataOrigin =
  | "measured"
  | "predicted"
  | "computed"
  | "synthetic_fixture";

export type ExtendedDataOrigin =
  | DataOrigin
  | "synthetic"
  | "reference_example";

export type ValidationStatus =
  | "not_installed"
  | "installed_unverified"
  | "smoke_tested"
  | "reference_parity_verified"
  | "unsupported"
  | "blocked_gate";

export type LicenseGate =
  | "open"
  | "terms_acknowledgment"
  | "hf_gated"
  | "external_api_key";

export type ExecutionMode = "local_weights" | "hosted_api" | "remote_worker";

export type ComputeBackend =
  | "pytorch_mps"
  | "pytorch_cpu"
  | "mlx_bf16"
  | "mlx_quantized_ple_safe"
  | "remote_cuda"
  | "remote_mps"
  | "remote_cpu"
  | "hosted_api";

export type PrecisionDtype =
  | "float32"
  | "bfloat16"
  | "float16"
  | "int8_ple_safe"
  | "mixed";

export type RunStatus =
  | "queued"
  | "validating"
  | "running"
  | "cancelling"
  | "completed"
  | "succeeded"
  | "failed"
  | "cancelled";

export type RunOrigin =
  | "manual_ui"
  | "human"
  | "cli"
  | "agent"
  | "agent_approved"
  | "mcp_approved"
  | "workflow_dag"
  | "sensitivity_branch";

/**
 * Canonical assertion status values shared by the UI and worker contracts (kebab-case).
 * Wire payloads using snake_case (`criterion_met`, `criterion_not_met`) are accepted via AssertionStatusWire.
 */
export type AssertionStatus =
  | "draft"
  | "pending"
  | "running"
  | "criterion-met"
  | "criterion-not-met"
  | "inconclusive"
  | "error"
  | "stale";

export type AssertionStatusWire =
  | AssertionStatus
  | "criterion_met"
  | "criterion_not_met";

export type TrainingExposureStatus =
  | "verified_disjoint_split"
  | "domain_overlap_possible"
  | "known_training_exposure"
  | "unknown";

export type RiskLevel =
  | "read_only"
  | "local_write"
  | "heavy_compute"
  | "network_egress"
  | "system_control";

export type ApprovalDecision = "pending" | "approved" | "denied" | "expired";

export type DiagnosticSeverity = "error" | "warning" | "unknown" | "info";

export type InstallStage =
  | "resolve"
  | "download"
  | "verify"
  | "environment"
  | "smoke_test"
  | "ready";

export type ErrorCode =
  | "VALIDATION_ERROR"
  | "PREFLIGHT_BLOCKED"
  | "COMPATIBILITY_MISMATCH"
  | "LICENSE_GATE_REQUIRED"
  | "AUTH_REQUIRED"
  | "AUTH_FAILED"
  | "OFFLINE_MODE_BLOCKED"
  | "INSUFFICIENT_DISK"
  | "INSUFFICIENT_MEMORY"
  | "CHECKSUM_MISMATCH"
  | "ARCHIVE_UNSAFE"
  | "PATH_OUTSIDE_ROOT"
  | "APPROVAL_REQUIRED"
  | "APPROVAL_DENIED"
  | "WORKER_TIMEOUT"
  | "WORKER_CRASHED"
  | "CANCELLED"
  | "NOT_FOUND"
  | "CONFLICT"
  | "NUMERIC_NONFINITE"
  | "INTERNAL_ERROR";

export interface StructuredError {
  code: ErrorCode;
  message: string;
  recoverable: boolean;
  remediation?: string | null;
  details?: Record<string, unknown> | null;
}

export interface HardwarePreflight {
  os: string;
  os_version?: string | null;
  os_build?: string | null;
  arch: string;
  cpu_brand?: string | null;
  logical_cores?: number | null;
  is_apple_silicon: boolean;
  available_disk_bytes: number | null;
  unified_memory_bytes: number | null;
  metal_supported?: boolean;
  mps_capable?: boolean;
  mps_available?: boolean;
  mlx_available?: boolean;
  recommended_backends?: string[];
  uv_available?: boolean;
  uv_version?: string | null;
}

export interface ModelInstallQuote {
  model_name: string;
  upstream_revision: string;
  is_api_only: boolean;
  size_verified: boolean;
  total_download_bytes: number | null;
  cached_bytes: number;
  runtime_dependency_bytes: number | null;
  installed_footprint_bytes: number | null;
  temporary_peak_bytes: number | null;
  available_disk_bytes: number | null;
  estimated_peak_memory_min_bytes: number | null;
  estimated_peak_memory_max_bytes: number | null;
  gated_access_required: boolean;
  license: string;
}

export const ALL_DATA_ORIGINS = [
  "measured",
  "predicted",
  "computed",
  "synthetic_fixture",
  "synthetic",
  "reference_example",
] as const;

export const ALL_ASSERTION_STATUSES = [
  "draft",
  "pending",
  "running",
  "criterion-met",
  "criterion-not-met",
  "criterion_met",
  "criterion_not_met",
  "inconclusive",
  "error",
  "stale",
] as const;

export const ALL_COMPUTE_BACKENDS = [
  "pytorch_mps",
  "pytorch_cpu",
  "mlx_bf16",
  "mlx_quantized_ple_safe",
  "remote_cuda",
  "remote_mps",
  "remote_cpu",
  "hosted_api",
] as const;

export const ALL_ERROR_CODES = [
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
] as const;

export function normalizeAssertionStatus(status: AssertionStatusWire): AssertionStatus {
  if (status === "criterion_met") {
    return "criterion-met";
  }
  if (status === "criterion_not_met") {
    return "criterion-not-met";
  }
  return status;
}

export function normalizeDataOrigin(origin: ExtendedDataOrigin): DataOrigin {
  if (origin === "synthetic") {
    return "synthetic_fixture";
  }
  if (origin === "reference_example") {
    return "measured";
  }
  return origin;
}

export function formatDecimalBytes(bytes: number): string {
  const safe = Math.max(0, bytes);
  if (safe < 1_000) {
    return `${Math.round(safe)} B`;
  }
  if (safe < 1_000_000) {
    return `${(safe / 1_000).toFixed(1)} KB`;
  }
  if (safe < 100_000_000) {
    return `${(safe / 1_000_000).toFixed(1)} MB`;
  }
  return `${(safe / 1_000_000_000).toFixed(1)} GB`;
}

export function formatInstallActionLabel(quote: ModelInstallQuote): string {
  if (quote.is_api_only) {
    return "Connect";
  }
  if (!quote.size_verified || quote.total_download_bytes === null) {
    return "Calculate download size";
  }
  const remaining = Math.max(0, quote.total_download_bytes - quote.cached_bytes);
  if (remaining === 0 && quote.cached_bytes > 0) {
    return `Verify & Setup ${quote.model_name} · 0.0 MB download`;
  }
  const formatted = formatDecimalBytes(remaining);
  if (quote.cached_bytes > 0 && remaining > 0) {
    return `Resume · ${formatted} remaining`;
  }
  return `Install ${quote.model_name} · ${formatted}`;
}
