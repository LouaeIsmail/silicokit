export type ModelInstallState =
  | "not_installed"
  | "downloading"
  | "verifying"
  | "installing_env"
  | "smoke_testing"
  | "ready"
  | "partial"
  | "corrupted"
  | "failed";

export type ModelValidationStatus =
  | "not_installed"
  | "installed_unverified"
  | "smoke_tested"
  | "reference_parity_verified"
  | "unsupported"
  | "blocked_gate";

export type ModelLicenseGate =
  | "open"
  | "terms_acknowledgment"
  | "hf_gated"
  | "external_api_key";

export type ModelExecutionMode = "local_weights" | "hosted_api" | "remote_worker";

/**
 * Strictly typed Scientific Model catalog entry (NEVER mixed with reasoning LLM providers).
 */
export interface ScientificModelItem {
  readonly pickerKind: "scientific_model";
  adapterId: string;
  displayName: string;
  variantId: string;
  versionLabel: string;
  publisher: string;
  taskId: string;
  taskLabel: string;
  executionMode: ModelExecutionMode;
  installState: ModelInstallState;
  validationStatus: ModelValidationStatus;
  licenseSpdx: string;
  licenseGate: ModelLicenseGate;
  precision: string;
  quantizationLabel?: string | null;
  backendLabel: string;
  /** Net bytes remaining to download (cached bytes already excluded); null/undefined if unresolved. */
  remainingDownloadBytes?: number | null;
  cachedBytes?: number | null;
  apiConnected?: boolean;
  /** Whether this model is compatible with the current experiment draft / task. */
  compatible: boolean;
  incompatibilityReason?: string;
}

export interface MemoryEstimate {
  minBytes: number;
  maxBytes: number;
  provenance: "measured_m1_max" | "upstream_doc" | "estimated";
}

export interface ModelInstallPlan {
  adapterId: string;
  displayName: string;
  variantId: string;
  publisher: string;
  upstreamRepoId?: string | null;
  upstreamCommitSha?: string | null;
  executionMode: ModelExecutionMode;
  precision: string;
  quantizationLabel?: string | null;
  backendLabel: string;
  licenseSpdx: string;
  licenseUrl: string;
  licenseGate: ModelLicenseGate;
  usageRestrictions: string[];
  installState: ModelInstallState;
  /** Net network download bytes (excluding cached bytes); null if unresolved. */
  networkDownloadBytes: number | null;
  /** Bytes already cached locally and excluded from download total. */
  cachedBytesReused: number;
  /** Expected additional installed disk footprint after commit. */
  additionalInstalledBytes: number | null;
  /** Temporary peak disk required during download/verify/extraction. */
  tempPeakDiskBytes: number | null;
  /** Currently available free disk bytes on target volume. */
  availableDiskBytes: number | null;
  /** Isolated Python/uv runtime dependency download size. */
  runtimeDownloadBytes: number | null;
  /** Backend-specific estimated peak unified memory (null if unknown). */
  estimatedPeakMemory: MemoryEstimate | null;
  /** Optional assets such as CellGemma dataset-specific decoders. */
  optionalAssets?: { id: string; label: string; bytes: number | null; selected: boolean }[];
  /** Reason if byte size could not be resolved remotely. */
  unresolvedSizeReason?: string;
  /** API endpoint & credential notice for hosted_api models. */
  externalEndpoint?: string;
  apiConnected?: boolean;
  /** Whether the required Keychain API key is currently configured for hosted_api models. */
  apiKeyConfigured?: boolean;
  /** Pickle weight artifacts (`.bin`, `.pt`, `.pth`, `.pkl`) requiring explicit SHA-256-pinned opt-in (SEC-03). */
  pickleArtifacts?: { relativePath: string; sha256: string }[];
  /** Shared CAS blobs / referenced run impact shown before uninstall. */
  uninstallImpact?: {
    referencedByRuns: number;
    sharedAssetBytesRetained: number;
    reclaimableBytes: number;
  };
}

export type InstallStage =
  | "idle"
  | "resolve"
  | "download"
  | "verify"
  | "environment"
  | "smoke_test"
  | "ready"
  | "failed"
  | "cancelled";

export interface InstallProgressState {
  stage: InstallStage;
  bytesDone: number;
  bytesTotal: number | null;
  rateBytesPerSec?: number;
  etaSeconds?: number;
  currentFile?: string;
  errorMessage?: string;
}

/**
 * Strictly typed Compute Target item (independent of scientific model and agent provider).
 */
export interface ComputeTargetItem {
  readonly pickerKind: "compute_target";
  id: string;
  name: string;
  kind: "local_apple_silicon" | "remote_ssh_worker" | "remote_mtls_worker" | "hosted_api";
  backend: string;
  deviceLabel: string;
  dataDestinationLabel: string;
  availableMemoryBytes?: number | null;
  maxConcurrentHeavyJobs: number;
  requiresNetwork: boolean;
  compatible: boolean;
  incompatibilityReason?: string;
}

/**
 * Strictly typed Reasoning Agent Provider & Model items (optional assistant pane ONLY).
 */
export interface AgentProviderItem {
  readonly pickerKind: "agent_provider";
  providerId:
    | "openai_api"
    | "anthropic_api"
    | "gemini_api"
    | "local_openai_compat"
    | "codex_cli"
    | "claude_code_cli"
    | "gemini_cli";
  displayName: string;
  transportKind: "direct_api" | "authenticated_cli" | "local_endpoint";
  authStatus: "authenticated" | "not_configured" | "cli_missing" | "offline_blocked";
  verificationStatus: "live_verified" | "unverified_no_credentials";
  endpointLabel?: string;
  supportsCustomModelId?: boolean;
  note?: string;
}

export interface AgentModelItem {
  modelId: string;
  displayName: string;
  providerId: AgentProviderItem["providerId"];
  capabilities?: {
    tools?: boolean;
    vision?: boolean;
    streaming?: boolean;
    resume?: boolean;
    reasoningConfig?: boolean;
    contextWindowTokens?: number;
  };
}
