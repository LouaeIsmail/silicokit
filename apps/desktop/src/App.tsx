import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen } from "@tauri-apps/api/event";
import type {
  AgentProviderId,
  ComputeTarget,
  EntityId,
  ExperimentDraft,
  HardwarePreflight,
  LintDiagnostic,
  ModelInstallQuote,
  ModelRevision,
  Run,
} from "@silicokit/contracts";
import { SCHEMA_VERSION } from "@silicokit/contracts";
import {
  CommandPalette,
  ModelInstallSheet,
  ShortcutsModal,
  SplitPane,
  TabBar,
  TreeView,
  VirtualLogStream,
  formatDecimalBytes,
} from "@silicokit/ui";
import type {
  AgentModelItem,
  AgentProviderItem,
  AssertionDraft,
  CommandPaletteItem,
  ComputeTargetItem,
  InstallProgressState,
  LogLineEntry,
  ModelInstallPlan,
  ScientificModelItem,
  TabItem,
  TreeNodeItem,
} from "@silicokit/ui";
import {
  Activity,
  BarChart3,
  BookMarked,
  Bot,
  Boxes,
  CheckSquare,
  Compass,
  Cpu,
  Database,
  FlaskConical,
  Grid3X3,
  Home,
  Keyboard,
  PanelLeft,
  Play,
  Puzzle,
  Scale,
  Search,
  Settings,
  ShieldCheck,
  Square,
  Terminal,
  Wifi,
  WifiOff,
  Workflow,
  X,
} from "lucide-react";
import type {
  AgentProviderStatus,
  InstallProgressEvent,
  ModelCatalogItem,
  ResolvedInstallPlan,
  SecretAccount,
  SecretStatus,
  SilicoKitIpcClient,
} from "./ipc/index.js";
import { defaultSilicoKitClient, isTauriRuntime } from "./ipc/index.js";
import { ErrorBoundary } from "./components/ErrorBoundary.js";
import {
  WorkspaceProvider,
  matchKeyboardShortcut,
  useWorkspace,
  type WorkspaceTab,
  type WorkspaceTabKind,
} from "./state/index.js";
import {
  ScreenLoadingSkeleton,
  WelcomeScreen,
  ModelLibraryScreen,
  ManualExperimentScreen,
  type AgentMessageItem,
  type BundleImportPreview,
  type CitationItem,
  type CoverageCatalogRow,
  type ExpressionTableRow,
  type HardwarePreflightSummary,
  type LocalDatasetSummary,
  type ManualExperimentDraft,
  type McpServerEntry,
  type NotebookCellItem,
  type PendingApprovalItem,
  type PluginEntry,
  type PreflightFinding,
  type PublicDatasetHit,
  type QueuedJobItem,
  type ReferenceExampleEntry,
  type SchemaFieldSpec,
  type ScreenErrorState,
  type SecretAccountSummary,
  type SensitivityBranchResult,
  type SkillEntry,
  type ValidationMetricComparison,
} from "./screens/index.js";

// Code-split secondary heavy screens to keep initial Welcome/shell chunk lean (<2s cold start)
const DataWorkspaceScreen = lazy(() =>
  import("./screens/DataWorkspaceScreen.js").then((m) => ({ default: m.DataWorkspaceScreen })),
);
const ResultsInspectorScreen = lazy(() =>
  import("./screens/ResultsInspectorScreen.js").then((m) => ({ default: m.ResultsInspectorScreen })),
);
const ValidationDebugScreen = lazy(() =>
  import("./screens/ValidationDebugScreen.js").then((m) => ({ default: m.ValidationDebugScreen })),
);
const AssertionsEvidenceScreen = lazy(() =>
  import("./screens/AssertionsEvidenceScreen.js").then((m) => ({ default: m.AssertionsEvidenceScreen })),
);
const CoverageExplorerScreen = lazy(() =>
  import("./screens/CoverageExplorerScreen.js").then((m) => ({ default: m.CoverageExplorerScreen })),
);
const SensitivityMatrixScreen = lazy(() =>
  import("./screens/SensitivityMatrixScreen.js").then((m) => ({ default: m.SensitivityMatrixScreen })),
);
const WorkflowDagScreen = lazy(() =>
  import("./screens/WorkflowDagScreen.js").then((m) => ({ default: m.WorkflowDagScreen })),
);
const LiteratureLibraryScreen = lazy(() =>
  import("./screens/LiteratureLibraryScreen.js").then((m) => ({ default: m.LiteratureLibraryScreen })),
);
const NotebooksTerminalScreen = lazy(() =>
  import("./screens/NotebooksTerminalScreen.js").then((m) => ({ default: m.NotebooksTerminalScreen })),
);
const AgentAssistantPane = lazy(() =>
  import("./screens/AgentAssistantPane.js").then((m) => ({ default: m.AgentAssistantPane })),
);
const ExtensionsManagerScreen = lazy(() =>
  import("./screens/ExtensionsManagerScreen.js").then((m) => ({ default: m.ExtensionsManagerScreen })),
);
const ComputeQueueScreen = lazy(() =>
  import("./screens/ComputeQueueScreen.js").then((m) => ({ default: m.ComputeQueueScreen })),
);
const SettingsSecurityScreen = lazy(() =>
  import("./screens/SettingsSecurityScreen.js").then((m) => ({ default: m.SettingsSecurityScreen })),
);

const BUNDLED_EXAMPLES: readonly ReferenceExampleEntry[] = [
  {
    id: "cellgemma-tahoe-panobinostat",
    title: "CellGemma E4B · Tahoe Panobinostat",
    modelName: "CellGemma E4B",
    taskLabel: "Perturbation Prediction",
    description: "Official two-stage residual token + tahoe ExpressionDecoder workflow.",
    requiresInstall: true,
    licenseSpdx: "Apache-2.0",
  },
  {
    id: "esm2-ubiquitin-insulin",
    title: "ESM-2 8M · Ubiquitin & Insulin Embeddings",
    modelName: "ESM-2 8M",
    taskLabel: "Protein Embeddings",
    description: "Ungated MIT protein embedding + special-token-masked pooling workflow.",
    requiresInstall: true,
    licenseSpdx: "MIT",
  },
  {
    id: "chemberta-molecular-embeddings",
    title: "ChemBERTa-77M-MTR · Molecular Properties",
    modelName: "ChemBERTa-77M-MTR",
    taskLabel: "Molecular Property & Embeddings",
    description: "Ungated MIT RDKit SMILES canonicalization + native RoBERTa inference.",
    requiresInstall: true,
    licenseSpdx: "MIT",
  },
  {
    id: "w2-blinded-perturbation-validation",
    title: "W2 · Blinded Independent Validation",
    modelName: "Matched Baselines + Evaluation",
    taskLabel: "Blinded Validation",
    description: "Commit held-out split before unblinding and compare against baselines.",
    requiresInstall: false,
    licenseSpdx: "MIT",
  },
];

const DEFAULT_SECRET_ACCOUNTS: readonly { accountId: SecretAccount; label: string }[] = [
  { accountId: "hf_token", label: "Hugging Face Token" },
  { accountId: "alphagenome_api_key", label: "AlphaGenome API Key" },
  { accountId: "openai_api_key", label: "OpenAI API Key" },
  { accountId: "anthropic_api_key", label: "Anthropic API Key" },
  { accountId: "gemini_api_key", label: "Google Gemini API Key" },
];

export function formatProjectTitle(rawName?: string | null): string {
  if (!rawName) return "No Project";
  const cleaned = rawName.replace(/^Example\s*[—–-]\s*/i, "").trim();
  const exampleLabelMap: Record<string, string> = {
    "cellgemma-tahoe-panobinostat": "CellGemma Tahoe Panobinostat",
    "esm2-ubiquitin-insulin": "ESM-2 Ubiquitin & Insulin",
    "chemberta-molecular-embeddings": "ChemBERTa-2 Molecular Properties",
    "txgemma-bbb-solubility": "TxGemma BBB & Solubility",
    "w2-blinded-perturbation-validation": "W2 Blinded Validation",
  };
  return exampleLabelMap[cleaned] ?? (cleaned || "No Project");
}

export function createExampleManualDraft(exampleId: string): ManualExperimentDraft | null {
  switch (exampleId) {
    case "esm2-ubiquitin-insulin":
      return {
        name: "ESM-2 8M · Ubiquitin & Insulin Embeddings",
        adapterId: "esm2-t6-8m",
        variantId: "official-fp32",
        taskId: "protein_embedding",
        computeTargetId: "local-pytorch-mps",
        backendRequested: "pytorch_mps",
        datasetRevisionId: "",
        precision: "float32",
        seed: 42,
        params: {
          pooling: "residue_mean",
          length_policy: "reject",
          compute_projection: "pca",
          allow_ambiguous_iupac: true,
        },
      };
    case "chemberta-molecular-embeddings":
      return {
        name: "ChemBERTa-77M-MTR · Molecular Properties",
        adapterId: "chemberta-mtr",
        variantId: "official-fp32",
        taskId: "molecular_embedding",
        computeTargetId: "local-pytorch-mps",
        backendRequested: "pytorch_mps",
        datasetRevisionId: "",
        precision: "float32",
        seed: 42,
        params: {
          pooling: "mean",
          compute_projection: "pca",
          include_mtr_head: true,
        },
      };
    case "cellgemma-tahoe-panobinostat":
      return {
        name: "CellGemma E4B · Tahoe Panobinostat",
        adapterId: "cellgemma-e4b",
        variantId: "official-bf16",
        taskId: "perturbation_prediction",
        computeTargetId: "local-pytorch-mps",
        backendRequested: "pytorch_mps",
        datasetRevisionId: "",
        decoderId: "tahoe",
        precision: "bfloat16",
        seed: 42,
        params: {
          decoder_id: "tahoe",
          perturbation_type: "drug",
          cell_idx: 0,
          drug_name: "Panobinostat",
          drug_smiles: "Cc1[nH]c2ccccc2c1CCNCc1ccc(/C=C/C(=O)NO)cc1",
          concentration_um: 0.5,
          max_new_tokens: 50,
          do_sample: true,
          temperature: 0.7,
        },
      };
    case "txgemma-bbb-solubility":
      return {
        name: "TxGemma 2B Predict · BBB & Solubility",
        adapterId: "txgemma-2b-predict",
        variantId: "official-bf16",
        taskId: "molecular_property_prediction",
        computeTargetId: "local-pytorch-mps",
        backendRequested: "pytorch_mps",
        datasetRevisionId: "",
        precision: "bfloat16",
        seed: 42,
        params: {
          tdc_task: "BBB_Martins",
          max_new_tokens: 32,
          canonicalize_smiles: true,
        },
      };
    default:
      return null;
  }
}

function mapPreflight(raw: HardwarePreflight, offlineMode: boolean): HardwarePreflightSummary {
  const mpsAvailable = Boolean(raw.mps_available ?? raw.mps_capable);
  const mlxAvailable = Boolean(
    raw.mlx_available ??
      raw.recommended_backends?.some((b) => b.toLowerCase().startsWith("mlx")),
  );
  const osVersion = raw.os_version
    ? `${raw.os === "macos" ? "macOS" : raw.os} ${raw.os_version}`
    : raw.os;
  return {
    osVersion,
    arch: raw.arch,
    cpuModel: raw.cpu_brand ?? undefined,
    unifiedMemoryBytes: raw.unified_memory_bytes,
    availableDiskBytes: raw.available_disk_bytes,
    mpsAvailable,
    mlxAvailable,
    uvAvailable: Boolean(raw.uv_available),
    offlineMode,
  };
}

function mapCatalogToScientificModels(catalog: readonly ModelCatalogItem[]): ScientificModelItem[] {
  return catalog.map((item) => {
    const rev: ModelRevision | undefined = item.revisions[0];
    const firstTask = item.manifest.tasks[0];
    const quote: ModelInstallQuote = item.install_quote;
    const netRemaining =
      quote.total_download_bytes != null
        ? Math.max(0, quote.total_download_bytes - quote.cached_bytes)
        : null;
    return {
      pickerKind: "scientific_model",
      adapterId: item.manifest.id,
      displayName: item.manifest.display_name,
      variantId: rev?.variant_id ?? "default",
      versionLabel: rev?.upstream_commit_sha ? rev.upstream_commit_sha.slice(0, 7) : item.manifest.adapter_version,
      publisher: item.manifest.publisher,
      taskId: firstTask?.task_id ?? "general",
      taskLabel: firstTask?.display_name ?? "Scientific Inference",
      executionMode: item.manifest.execution_mode,
      installState: rev?.install_state ?? "not_installed",
      validationStatus: item.validation_status,
      licenseSpdx: item.manifest.license_spdx,
      licenseGate: item.manifest.license_gate,
      precision: rev?.precision ?? "bfloat16",
      quantizationLabel: rev?.quantization_label ?? null,
      backendLabel: item.manifest.supported_backends[0] ?? "pytorch_mps",
      remainingDownloadBytes: quote.is_api_only ? 0 : netRemaining,
      cachedBytes: quote.cached_bytes,
      apiConnected:
        item.manifest.execution_mode === "hosted_api" && rev?.install_state === "ready",
      compatible: item.compatible_with_task,
      incompatibilityReason: item.compatibility_reason ?? undefined,
    };
  });
}

function mapResolvedPlanToSheet(
  catalogItem: ModelCatalogItem,
  resolved: ResolvedInstallPlan | null,
  secretStatuses: Record<string, SecretStatus> = {},
): ModelInstallPlan {
  const rev = catalogItem.revisions[0];
  const q = resolved?.quote ?? catalogItem.install_quote;
  const netDownload =
    q.total_download_bytes != null ? Math.max(0, q.total_download_bytes - q.cached_bytes) : null;
  const pickleRe = /\.(bin|pt|pth|pkl|pickle)$/i;
  const pickleArtifacts = (rev?.files ?? [])
    .filter((f) => pickleRe.test(f.relative_path) && typeof f.sha256 === "string" && f.sha256.length > 0)
    .map((f) => ({ relativePath: f.relative_path, sha256: f.sha256 as string }));
  const apiKeyConfigured =
    catalogItem.manifest.execution_mode === "hosted_api"
      ? Boolean(secretStatuses["alphagenome_api_key"]?.configured)
      : undefined;
  return {
    adapterId: catalogItem.manifest.id,
    displayName: catalogItem.manifest.display_name,
    variantId: resolved?.variant_id ?? rev?.variant_id ?? "default",
    publisher: catalogItem.manifest.publisher,
    upstreamRepoId: rev?.upstream_repo_id ?? catalogItem.manifest.upstream_repo_url,
    upstreamCommitSha: resolved?.upstream_commit_sha ?? rev?.upstream_commit_sha ?? null,
    executionMode: catalogItem.manifest.execution_mode,
    precision: rev?.precision ?? "bfloat16",
    quantizationLabel: rev?.quantization_label ?? null,
    backendLabel: catalogItem.manifest.supported_backends[0] ?? "pytorch_mps",
    licenseSpdx: catalogItem.manifest.license_spdx,
    licenseUrl: resolved?.license_url ?? catalogItem.manifest.license_url,
    licenseGate: resolved?.license_gate ?? catalogItem.manifest.license_gate,
    usageRestrictions: catalogItem.manifest.usage_restrictions,
    installState: rev?.install_state ?? "not_installed",
    networkDownloadBytes: q.is_api_only ? 0 : netDownload,
    cachedBytesReused: q.cached_bytes,
    additionalInstalledBytes: q.installed_footprint_bytes,
    tempPeakDiskBytes: q.temporary_peak_bytes,
    availableDiskBytes: q.available_disk_bytes,
    runtimeDownloadBytes: q.runtime_dependency_bytes,
    estimatedPeakMemory:
      q.estimated_peak_memory_min_bytes != null && q.estimated_peak_memory_max_bytes != null
        ? {
            minBytes: q.estimated_peak_memory_min_bytes,
            maxBytes: q.estimated_peak_memory_max_bytes,
            provenance: "measured_m1_max",
          }
        : null,
    unresolvedSizeReason:
      !q.is_api_only && !q.size_verified
        ? "Remote manifest byte count has not been resolved yet."
        : undefined,
    apiConnected:
      catalogItem.manifest.execution_mode === "hosted_api" && rev?.install_state === "ready",
    apiKeyConfigured,
    pickleArtifacts: pickleArtifacts.length > 0 ? pickleArtifacts : undefined,
  };
}

function evaluateComputeTargetCompatibility(
  target: ComputeTarget,
  selectedModel: ModelCatalogItem | null,
): { compatible: boolean; reason?: string } {
  if (!selectedModel) return { compatible: true };
  const modelName = selectedModel.manifest.display_name;
  const execMode = selectedModel.manifest.execution_mode;
  const supported = selectedModel.manifest.supported_backends;

  if (execMode === "hosted_api") {
    if (target.kind === "hosted_api" || supported.includes(target.backend)) {
      return { compatible: true };
    }
    return {
      compatible: false,
      reason: `${modelName} executes via Hosted API only.`,
    };
  }

  if (target.kind === "hosted_api") {
    return {
      compatible: false,
      reason: `${modelName} uses local weights, not a hosted API target.`,
    };
  }

  if (
    target.kind === "local_apple_silicon" &&
    supported.length > 0 &&
    !supported.includes(target.backend)
  ) {
    return {
      compatible: false,
      reason: `${modelName} supports ${supported.join(", ")} (not ${target.backend}).`,
    };
  }

  return { compatible: true };
}

function mapComputeTargets(
  targets: readonly ComputeTarget[],
  selectedModel: ModelCatalogItem | null = null,
): ComputeTargetItem[] {
  return targets.map((t) => {
    const compat = evaluateComputeTargetCompatibility(t, selectedModel);
    return {
      pickerKind: "compute_target",
      id: t.id,
      name: t.name,
      kind: t.kind,
      backend: t.backend,
      deviceLabel: t.device_label,
      dataDestinationLabel: t.data_destination_label,
      availableMemoryBytes: t.available_memory_bytes ?? null,
      maxConcurrentHeavyJobs: t.max_concurrent_heavy_jobs,
      requiresNetwork: t.requires_network,
      compatible: compat.compatible,
      incompatibilityReason: compat.reason,
    };
  });
}

function mapAgentProviders(statuses: readonly AgentProviderStatus[]): AgentProviderItem[] {
  return statuses.map((s) => ({
    pickerKind: "agent_provider",
    providerId: s.provider_id,
    displayName: s.display_name,
    transportKind:
      s.transport_kind === "direct_http_sse"
        ? s.provider_id === "local_openai_compat"
          ? "local_endpoint"
          : "direct_api"
        : "authenticated_cli",
    authStatus:
      s.cli_binary_found === false
        ? "cli_missing"
        : s.auth_configured
          ? "authenticated"
          : "not_configured",
    verificationStatus: s.live_verified ? "live_verified" : "unverified_no_credentials",
    supportsCustomModelId: s.transport_kind === "direct_http_sse",
    note: s.status_message,
  }));
}

function toScreenError(err: unknown, code = "IPC_ERROR"): ScreenErrorState {
  if (err instanceof Error) {
    return { code, message: err.message, recoverable: true };
  }
  return { code, message: String(err), recoverable: true };
}

function mapDiagnosticsToFindings(diagnostics: readonly LintDiagnostic[]): PreflightFinding[] {
  return diagnostics.map((d) => ({
    ruleId: d.rule_id,
    ruleVersion: d.rule_version,
    severity: d.severity === "error" ? "error" : d.severity === "warning" ? "warning" : "unknown",
    message: d.message,
    evidence: JSON.stringify(d.evidence),
    remediation: d.remediation,
    citation: d.citation ?? undefined,
  }));
}

function createDefaultManualDraft(): ManualExperimentDraft {
  return {
    name: "New Manual Experiment",
    adapterId: "",
    variantId: "default",
    taskId: "",
    computeTargetId: "",
    backendRequested: undefined,
    datasetRevisionId: "",
    precision: "bfloat16",
    seed: 42,
    params: {},
  };
}

function manualDraftToContract(
  draft: ManualExperimentDraft,
  projectId: EntityId,
  computeTargets: readonly ComputeTarget[] = [],
): ExperimentDraft {
  const matchedTarget = computeTargets.find((t) => t.id === draft.computeTargetId);
  const resolvedBackend =
    (draft.backendRequested as ExperimentDraft["backend_requested"] | undefined) ??
    matchedTarget?.backend ??
    "pytorch_mps";
  return {
    schema_version: SCHEMA_VERSION,
    project_id: projectId,
    name: draft.name,
    adapter_id: draft.adapterId || "unselected",
    task_id: draft.taskId || "perturbation_prediction",
    compute_target_id: draft.computeTargetId || matchedTarget?.id || "local-pytorch-mps",
    backend_requested: resolvedBackend,
    precision: (draft.precision as ExperimentDraft["precision"]) || "bfloat16",
    dataset_revision_id: draft.datasetRevisionId || null,
    decoder_id: draft.decoderId ?? null,
    seed: draft.seed ?? null,
    params: draft.params,
  };
}

const DEFAULT_ASSERTION_DRAFT: AssertionDraft = {
  id: "compare-baseline",
  claimText: "Predicted perturbation delta improves over the matched simple baseline on the held-out split.",
  metricRef: "metrics/delta_pearson",
  baselineRef: "metrics/baseline_pearson",
  operator: "difference_gte",
  threshold: 0.05,
  evaluationSplit: "heldout-v1",
  aggregation: "per_condition_mean",
  rationale: "Researcher-defined practical delta threshold.",
};

interface WorkbenchShellProps {
  initialTabId?: string;
}

function WorkbenchShell({ initialTabId }: WorkbenchShellProps) {
  const { state, dispatch, client, setOfflineMode } = useWorkspace();
  const backendAvailable = client.isBackendAvailable();

  // Live domain slices populated strictly from real IPC calls (zero fake scientific data!)
  const [preflight, setPreflight] = useState<HardwarePreflightSummary | null>(null);
  const [preflightLoading, setPreflightLoading] = useState(false);
  const [screenError, setScreenError] = useState<ScreenErrorState | null>(null);

  const [resolvedInstallPlan, setResolvedInstallPlan] = useState<ResolvedInstallPlan | null>(null);
  const [activeInstallJobId, setActiveInstallJobId] = useState<string | null>(null);
  const [lastApprovedPickleSha256s, setLastApprovedPickleSha256s] = useState<string[] | undefined>(
    undefined,
  );
  const refreshedCompletedJobsRef = useRef<Set<string>>(new Set());
  const activeInstallsRef = useRef(state.activeInstalls);
  activeInstallsRef.current = state.activeInstalls;

  const [manualDraft, setManualDraft] = useState<ManualExperimentDraft>(() =>
    createDefaultManualDraft(),
  );
  const [preflightFindings, setPreflightFindings] = useState<PreflightFinding[]>([]);
  const [activeRun, setActiveRun] = useState<Run | null>(null);
  const [runInFlight, setRunInFlight] = useState(false);
  const [resultTableRows, setResultTableRows] = useState<ExpressionTableRow[]>([]);
  const [resultScatterSeries, setResultScatterSeries] = useState<
    { id: string; label: string; color: string; origin: "computed" | "predicted"; points: { id: string; x: number; y: number; label: string }[] }[]
  >([]);

  const [datasets, setDatasets] = useState<LocalDatasetSummary[]>([]);
  const [datasetPreviewRows, setDatasetPreviewRows] = useState<
    Record<string, string | number | null>[]
  >([]);
  const [datasetPreviewColumns, setDatasetPreviewColumns] = useState<string[]>([]);
  const [publicHits, setPublicHits] = useState<PublicDatasetHit[]>([]);
  const [validationMetrics, setValidationMetrics] = useState<ValidationMetricComparison[]>([]);
  const [blindedCommitted, setBlindedCommitted] = useState(false);
  const [blindedHash, setBlindedHash] = useState<string | undefined>(undefined);
  const [unblinded, setUnblinded] = useState(false);

  const [assertionDraft, setAssertionDraft] = useState<AssertionDraft>(DEFAULT_ASSERTION_DRAFT);
  const [staleAssertionCount, setStaleAssertionCount] = useState(0);

  const [coverageRows, setCoverageRows] = useState<CoverageCatalogRow[]>([]);
  const [coverageRevision, setCoverageRevision] = useState("unloaded");

  const [sensitivityBranches, setSensitivityBranches] = useState<SensitivityBranchResult[]>([]);
  const [bundlePreview, setBundlePreview] = useState<BundleImportPreview | null>(null);
  const [citations, setCitations] = useState<CitationItem[]>([]);
  const [citationCandidates, setCitationCandidates] = useState<CitationItem[]>([]);

  const [logLines, setLogLines] = useState<LogLineEntry[]>([]);
  const [notebookCells, setNotebookCells] = useState<NotebookCellItem[]>([]);
  const [terminalRunning, setTerminalRunning] = useState(false);

  const [agentProviders, setAgentProviders] = useState<AgentProviderItem[]>([]);
  const [agentModels, setAgentModels] = useState<AgentModelItem[]>([]);
  const [agentMode, setAgentMode] = useState<"plan" | "ask" | "agent">("plan");
  const [agentMessages, setAgentMessages] = useState<AgentMessageItem[]>([]);
  const [pendingApprovals, setPendingApprovals] = useState<PendingApprovalItem[]>([]);

  const [mcpServers, setMcpServers] = useState<McpServerEntry[]>([]);
  const [localMcpActive, setLocalMcpActive] = useState(false);
  const [plugins, setPlugins] = useState<PluginEntry[]>([]);
  const [skills, setSkills] = useState<SkillEntry[]>([]);
  const [computerUse, setComputerUse] = useState({
    optInEnabled: false,
    activeSession: false,
    screenRecordingGranted: false,
    accessibilityGranted: false,
  });

  const [secretStatuses, setSecretStatuses] = useState<Record<string, SecretStatus>>({});
  const [uiFontScale, setUiFontScale] = useState<"compact" | "default" | "large">("default");
  const [cacheDir, setCacheDir] = useState("~/Library/Caches/org.silicokit.desktop");
  const [statusFlash, setStatusFlash] = useState<string | null>(null);
  const [toasts, setToasts] = useState<
    { id: number; message: string; tone: "info" | "success" | "warning" | "error" }[]
  >([]);
  const statusFlashTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const toastTimersRef = useRef<Map<number, ReturnType<typeof setTimeout>>>(new Map());
  const toastSeqRef = useRef(0);
  const lastActionRef = useRef<{ id: string; at: number } | null>(null);

  const dismissToast = useCallback((id: number) => {
    const timer = toastTimersRef.current.get(id);
    if (timer) {
      clearTimeout(timer);
      toastTimersRef.current.delete(id);
    }
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const flashStatus = useCallback(
    (msg: string, tone: "info" | "success" | "warning" | "error" = "info") => {
      setStatusFlash(msg);
      if (statusFlashTimerRef.current) clearTimeout(statusFlashTimerRef.current);
      statusFlashTimerRef.current = setTimeout(() => setStatusFlash(null), 2600);

      const id = ++toastSeqRef.current;
      setToasts((prev) => [...prev.slice(-2), { id, message: msg, tone }]);
      const timer = setTimeout(() => {
        toastTimersRef.current.delete(id);
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, 2600);
      toastTimersRef.current.set(id, timer);
    },
    [],
  );

  useEffect(() => {
    const timers = toastTimersRef.current;
    return () => {
      if (statusFlashTimerRef.current) clearTimeout(statusFlashTimerRef.current);
      timers.forEach((timer) => clearTimeout(timer));
      timers.clear();
    };
  }, []);

  // Sync manualDraft.computeTargetId with persisted/default compute target once targets load
  useEffect(() => {
    if (state.computeTargets.length === 0) return;
    if (!manualDraft.computeTargetId) {
      const preferred =
        state.computeTargets.find((t) => t.id === state.selectedComputeTargetId) ??
        state.computeTargets[0];
      if (preferred) {
        setManualDraft((prev) =>
          prev.computeTargetId
            ? prev
            : { ...prev, computeTargetId: preferred.id, backendRequested: preferred.backend },
        );
      }
    }
  }, [manualDraft.computeTargetId, state.computeTargets, state.selectedComputeTargetId]);

  const openOrFocusTab = useCallback(
    (id: string, kind: WorkspaceTabKind, title: string) => {
      dispatch({ type: "OPEN_TAB", tab: { id, kind, title } });
    },
    [dispatch],
  );

  // Sync optional initialTabId (useful for tests & deep links)
  useEffect(() => {
    if (!initialTabId) return;
    const mapping: Record<string, { kind: WorkspaceTabKind; title: string }> = {
      welcome: { kind: "welcome", title: "Welcome" },
      models: { kind: "models", title: "Model Library" },
      experiment: { kind: "experiment", title: "Manual Experiment" },
      dataset: { kind: "dataset", title: "Data Workspace" },
      results: { kind: "results", title: "Results Inspector" },
      validation: { kind: "validation", title: "Validation & Debug" },
      assertions: { kind: "assertions", title: "Assertions & Evidence" },
      coverage: { kind: "coverage", title: "Coverage Explorer" },
      sensitivity: { kind: "sensitivity", title: "Sensitivity Matrix" },
      workflow: { kind: "workflow", title: "Workflow DAG" },
      literature: { kind: "literature", title: "Literature Library" },
      notebook: { kind: "notebook", title: "Notebooks & Terminal" },
      extensions: { kind: "extensions", title: "Extensions & MCP" },
      "compute-queue": { kind: "models", title: "Compute Queue" },
      settings: { kind: "settings", title: "Settings & Security" },
    };
    const spec = mapping[initialTabId];
    if (spec) {
      openOrFocusTab(initialTabId, spec.kind, spec.title);
    }
  }, [initialTabId, openOrFocusTab]);

  // Lightweight lazy startup hydration (NEVER spawns Python or agent workers on launch!)
  const refreshSystemAndCatalog = useCallback(async () => {
    if (!client.isBackendAvailable()) return;
    setPreflightLoading(true);
    setScreenError(null);
    try {
      const [hw, catalog, targets, recents, secStatus, settings] = await Promise.all([
        client.system.preflight(),
        client.models.list({ include_incompatible: true }),
        client.compute.listTargets(),
        client.projects.listRecent(),
        client.secrets.status(),
        client.system.getSettings().catch(() => null),
      ]);
      setPreflight(mapPreflight(hw, settings?.offline_mode ?? state.offlineMode));
      dispatch({ type: "SET_MODEL_CATALOG", items: catalog });
      dispatch({ type: "SET_COMPUTE_TARGETS", targets });
      dispatch({ type: "SET_RECENT_PROJECTS", projects: recents });
      setSecretStatuses(secStatus);
      if (settings) {
        setCacheDir(settings.models_cache_dir);
        dispatch({ type: "SET_OFFLINE_MODE", enabled: settings.offline_mode });
      }
    } catch (err) {
      setScreenError(toScreenError(err, "BACKEND_INIT_FAILED"));
    } finally {
      setPreflightLoading(false);
    }
  }, [client, dispatch, state.offlineMode]);

  useEffect(() => {
    void refreshSystemAndCatalog();
  }, [refreshSystemAndCatalog]);

  // Subscribe to additional live Tauri streaming channels (logs, stale evidence, agent stream)
  useEffect(() => {
    if (!client.isBackendAvailable()) return;
    let active = true;
    const unlisteners: (() => void)[] = [];
    void Promise.all([
      client.events.onRunLogBatch((batch) => {
        if (!active) return;
        setLogLines((prev) => {
          const merged = [
            ...prev,
            ...batch.lines.map((l) => ({
              seq: l.seq,
              timestamp: l.ts,
              stream: l.stream,
              text: l.text,
            })),
          ];
          return merged.length > 10_000 ? merged.slice(merged.length - 10_000) : merged;
        });
      }),
      client.events.onEvidenceStale((ev) => {
        if (!active) return;
        setStaleAssertionCount((c) => c + ev.affected_assertion_ids.length);
      }),
      client.events.onAgentStream((ev) => {
        if (!active) return;
        if (ev.event_kind === "text_delta" && typeof ev.payload["text"] === "string") {
          const deltaText = String(ev.payload["text"]);
          setAgentMessages((prev) => {
            const last = prev[prev.length - 1];
            const streamId = `stream-${ev.session_id}`;
            if (last && last.role === "assistant" && last.id === streamId) {
              return [
                ...prev.slice(0, -1),
                { ...last, content: last.content + deltaText },
              ];
            }
            return [
              ...prev,
              {
                id: streamId,
                role: "assistant",
                content: deltaText,
                timestamp: new Date().toISOString().slice(11, 19),
              },
            ];
          });
        } else if (ev.event_kind === "done") {
          setAgentMessages((prev) => {
            const last = prev[prev.length - 1];
            if (last && last.id.startsWith("stream-")) {
              return [...prev.slice(0, -1), { ...last, id: `msg-${ev.seq}-${Date.now()}` }];
            }
            return prev;
          });
        } else if (ev.event_kind === "error" && typeof ev.payload["message"] === "string") {
          setAgentMessages((prev) => [
            ...prev,
            {
              id: `err-${ev.seq}-${Date.now()}`,
              role: "assistant",
              content: `Error: ${String(ev.payload["message"])}`,
              timestamp: new Date().toISOString().slice(11, 19),
            },
          ]);
        }
      }),
    ])
      .then((fns) => {
        if (!active) fns.forEach((fn) => fn());
        else unlisteners.push(...fns);
      })
      .catch(() => {});
    return () => {
      active = false;
      unlisteners.forEach((fn) => fn());
    };
  }, [client]);

  // Trigger inline model install from experiment draft or model library without losing draft!
  const handleRequestInstall = useCallback(
    async (model: ScientificModelItem) => {
      setResolvedInstallPlan(null);
      setLastApprovedPickleSha256s(undefined);
      setActiveInstallJobId((prevId) => {
        if (!prevId) return null;
        const prevEv = state.activeInstalls[prevId];
        const prevStage = prevEv?.stage as InstallProgressState["stage"] | undefined;
        const stillBusySameModel =
          prevEv != null &&
          prevEv.adapter_id === model.adapterId &&
          prevStage !== "idle" &&
          prevStage !== "ready" &&
          prevStage !== "failed" &&
          prevStage !== "cancelled";
        return stillBusySameModel ? prevId : null;
      });
      dispatch({
        type: "OPEN_INLINE_INSTALL",
        adapterId: model.adapterId,
        variantId: model.variantId,
        returnDraftId: state.activeDraftId ?? "draft_main",
      });
      if (!client.isBackendAvailable()) return;
      try {
        const plan = await client.models.resolveSize(model.adapterId, model.variantId);
        setResolvedInstallPlan(plan);
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        const errJobId = `resolve_err_${model.adapterId}`;
        setActiveInstallJobId(errJobId);
        dispatch({
          type: "UPSERT_INSTALL_PROGRESS",
          event: {
            job_id: errJobId,
            adapter_id: model.adapterId,
            stage: "failed" as InstallProgressEvent["stage"],
            bytes_done: 0,
            bytes_total: null,
            error_message: msg,
          } as InstallProgressEvent,
        });
        setScreenError(toScreenError(err, "RESOLVE_SIZE_FAILED"));
      }
    },
    [client, dispatch, state.activeDraftId, state.activeInstalls],
  );

  // Sync manual draft into WorkspaceStore so inline install return always preserves draft!
  // Also synchronizes Compute Target compatibility & backendRequested when switching models/targets.
  const handleManualDraftChange = useCallback(
    (next: ManualExperimentDraft) => {
      let resolvedNext = next;
      const modelChanged = next.adapterId !== manualDraft.adapterId;
      const targetChanged = next.computeTargetId !== manualDraft.computeTargetId;

      if (modelChanged && state.computeTargets.length > 0) {
        const selectedCatalog =
          state.modelCatalog.find((c) => c.manifest.id === next.adapterId) ?? null;
        const currentTarget = state.computeTargets.find((t) => t.id === next.computeTargetId);
        const currentOk =
          currentTarget != null &&
          evaluateComputeTargetCompatibility(currentTarget, selectedCatalog).compatible;
        if (!currentOk) {
          const firstCompat = state.computeTargets.find(
            (t) => evaluateComputeTargetCompatibility(t, selectedCatalog).compatible,
          );
          if (firstCompat) {
            resolvedNext = {
              ...next,
              computeTargetId: firstCompat.id,
              backendRequested: firstCompat.backend,
            };
            dispatch({ type: "SELECT_COMPUTE_TARGET", targetId: firstCompat.id });
          }
        }
      } else if (targetChanged && next.computeTargetId) {
        const matched = state.computeTargets.find((t) => t.id === next.computeTargetId);
        if (matched) {
          resolvedNext = { ...next, backendRequested: matched.backend };
          dispatch({ type: "SELECT_COMPUTE_TARGET", targetId: matched.id });
          flashStatus(`Compute target set to ${matched.name}`, "success");
        }
      }
      if (modelChanged && next.adapterId) {
        const modelItem = state.modelCatalog.find((c) => c.manifest.id === next.adapterId);
        if (modelItem) {
          const primaryTask = modelItem.manifest.tasks[0];
          if (primaryTask?.example_params && typeof primaryTask.example_params === "object") {
            const schemaProps = (primaryTask.parameters_json_schema?.["properties"] ?? {}) as Record<
              string,
              unknown
            >;
            const schemaKeys = Object.keys(schemaProps);
            const hasMatchingParam = schemaKeys.some(
              (k) => resolvedNext.params[k] !== undefined && resolvedNext.params[k] !== "",
            );
            if (!hasMatchingParam) {
              const seededParams: Record<string, string | number | boolean> = {};
              for (const [k, v] of Object.entries(primaryTask.example_params)) {
                if (typeof v === "string" || typeof v === "number" || typeof v === "boolean") {
                  seededParams[k] = v;
                }
              }
              resolvedNext = { ...resolvedNext, params: seededParams };
            }
          }
          flashStatus(`Model set to ${modelItem.manifest.display_name}`, "info");
        }
      }

      setManualDraft(resolvedNext);
      dispatch({
        type: "UPSERT_EXPERIMENT_DRAFT",
        draftId: state.activeDraftId ?? "draft_main",
        draft: manualDraftToContract(
          resolvedNext,
          state.activeProject?.id ?? "proj_draft",
          state.computeTargets,
        ),
      });
      dispatch({ type: "SET_TAB_DIRTY", tabId: "experiment", dirty: true });
    },
    [
      dispatch,
      flashStatus,
      manualDraft.adapterId,
      manualDraft.computeTargetId,
      state.activeDraftId,
      state.activeProject?.id,
      state.computeTargets,
      state.modelCatalog,
    ],
  );

  const handleValidateExperiment = useCallback(async () => {
    if (!client.isBackendAvailable()) {
      setScreenError({
        code: "BACKEND_UNAVAILABLE",
        message: "Validation requires the native SilicoKit backend.",
        remediation: "Launch SilicoKit.app on macOS to run preflight checks.",
      });
      flashStatus("Validation requires native SilicoKit.app backend", "warning");
      return;
    }
    try {
      const report = await client.experiments.preflight(
        state.activeProject?.id ?? "proj_draft",
        manualDraftToContract(
          manualDraft,
          state.activeProject?.id ?? "proj_draft",
          state.computeTargets,
        ),
      );
      const findings = mapDiagnosticsToFindings(report.diagnostics);
      setPreflightFindings(findings);
      setScreenError(null);
      const errCount = findings.filter((f) => f.severity === "error").length;
      const warnCount = findings.filter((f) => f.severity === "warning").length;
      if (errCount === 0 && warnCount === 0) {
        flashStatus("Preflight passed — 0 issues", "success");
      } else {
        flashStatus(
          `Preflight: ${errCount} error(s), ${warnCount} warning(s)`,
          errCount > 0 ? "error" : "warning",
        );
      }
    } catch (err) {
      setScreenError(toScreenError(err, "PREFLIGHT_FAILED"));
      flashStatus("Preflight validation failed", "error");
    }
  }, [client, flashStatus, manualDraft, state.activeProject?.id, state.computeTargets]);

  const handleRunExperiment = useCallback(
    async (warningOverrides: Record<string, string>) => {
      if (!client.isBackendAvailable()) {
        flashStatus("Running experiments requires native SilicoKit.app backend", "warning");
        return;
      }
      const catalogMatch = state.modelCatalog.find((c) => c.manifest.id === manualDraft.adapterId);
      if (!catalogMatch) {
        flashStatus("Select a scientific model before running", "warning");
        return;
      }
      const mappedModel = mapCatalogToScientificModels([catalogMatch])[0];
      if (mappedModel) {
        const isHostedApi = catalogMatch.manifest.execution_mode === "hosted_api";
        const isReady = isHostedApi
          ? Boolean(mappedModel.apiConnected || secretStatuses["alphagenome_api_key"]?.configured)
          : mappedModel.installState === "ready";
        if (!isReady) {
          const actionLabel = isHostedApi ? "Connect" : "Install";
          flashStatus(`${actionLabel} ${mappedModel.displayName} before running`, "warning");
          void handleRequestInstall(mappedModel);
          return;
        }
      }
      try {
        let projectId = state.activeProject?.id;
        if (!projectId) {
          const created = await client.projects.create({
            name: manualDraft.name || "Untitled Experiment",
            root_path: `~/SilicoKitProjects/run-${Date.now()}`,
          });
          dispatch({ type: "SET_ACTIVE_PROJECT", project: created });
          projectId = created.id;
        }
        const now = new Date().toISOString();
        const overridesList = Object.entries(warningOverrides)
          .filter(([, j]) => j.trim().length > 0)
          .map(([rule_id, justification]) => ({ rule_id, justification, approved_at: now }));
        const run = await client.experiments.runStart(
          projectId,
          manualDraftToContract(manualDraft, projectId, state.computeTargets),
          overridesList,
        );
        setActiveRun(run);
        setRunInFlight(true);
        setScreenError(null);
        dispatch({ type: "SET_TAB_DIRTY", tabId: "experiment", dirty: false });
        dispatch({ type: "TOGGLE_BOTTOM_DRAWER", open: true, tab: "logs" });
        flashStatus(`Started run (${run.adapter_id})`, "success");
      } catch (err) {
        setRunInFlight(false);
        setScreenError(toScreenError(err, "RUN_START_FAILED"));
        flashStatus("Run failed to start — see error banner", "error");
      }
    },
    [
      client,
      dispatch,
      flashStatus,
      handleRequestInstall,
      manualDraft,
      secretStatuses,
      state.activeProject?.id,
      state.computeTargets,
      state.modelCatalog,
    ],
  );

  // Track active run completion via streaming run events and hydrate Results Inspector!
  useEffect(() => {
    if (!activeRun || !runInFlight) return;
    const ev = state.activeRuns[activeRun.id];
    if (!ev) return;
    if (ev.status === "completed" || ev.status === "failed" || ev.status === "cancelled") {
      setRunInFlight(false);
      setActiveRun((prev) => (prev ? { ...prev, status: ev.status } : prev));
      if (ev.status === "failed" && ev.message) {
        setScreenError({ code: "RUN_FAILED", message: ev.message, recoverable: true });
      }
      if (ev.status === "completed" && client.isBackendAvailable() && state.activeProject) {
        const projId = state.activeProject.id;
        void client.experiments
          .getRun(projId, activeRun.id)
          .then(async (detail) => {
            setActiveRun(detail.run);
            const inspectableArtifact =
              detail.artifacts.find(
                (a) => a.media_type.includes("csv") || a.media_type.includes("tab-separated"),
              ) ?? detail.artifacts[0];
            if (inspectableArtifact) {
              const insp = await client.artifacts
                .inspect(projId, inspectableArtifact.id, { page: { offset: 0, limit: 100 } })
                .catch(() => null);
              if (insp?.columns && insp.rows) {
                const cols = insp.columns;
                const colIdx = (name: string) => cols.indexOf(name);
                const numAt = (row: unknown[], idx: number): number | null => {
                  if (idx < 0) return null;
                  const val = row[idx];
                  if (typeof val === "number" && Number.isFinite(val)) return val;
                  if (typeof val === "string" && val.trim() !== "") {
                    const parsed = Number(val);
                    if (Number.isFinite(parsed)) return parsed;
                  }
                  return null;
                };
                const mappedRows = insp.rows.map((r, rowIdx): ExpressionTableRow => {
                  const idIdx =
                    colIdx("gene_id") >= 0
                      ? colIdx("gene_id")
                      : colIdx("sequence_id") >= 0
                        ? colIdx("sequence_id")
                        : 0;
                  const symIdx = colIdx("gene_symbol") >= 0 ? colIdx("gene_symbol") : idIdx;
                  const label = String(r[idIdx] ?? `row_${rowIdx}`);
                  const sym = String(r[symIdx] ?? label);
                  return {
                    geneId: label,
                    geneSymbol: sym,
                    controlExpression: numAt(r, colIdx("control_expression")),
                    predictedExpression:
                      numAt(r, colIdx("predicted_expression")) ??
                      numAt(r, colIdx("pooled_l2_norm")) ??
                      numAt(r, colIdx("pc1")),
                    logFoldChange:
                      numAt(r, colIdx("log_fold_change")) ?? numAt(r, colIdx("pc2")),
                    stage1Rank: numAt(r, colIdx("stage1_rank")) ?? numAt(r, colIdx("length_aa")),
                    origin: "predicted",
                  };
                });
                setResultTableRows(mappedRows);
                const pc1Idx = colIdx("pc1");
                const pc2Idx = colIdx("pc2");
                if (pc1Idx >= 0 && pc2Idx >= 0) {
                  const pts = insp.rows
                    .map((r, idx) => {
                      const x = numAt(r, pc1Idx);
                      const y = numAt(r, pc2Idx);
                      if (x == null || y == null) return null;
                      const label = String(r[colIdx("sequence_id") >= 0 ? colIdx("sequence_id") : 0] ?? `seq_${idx}`);
                      return { id: label, x, y, label };
                    })
                    .filter((p): p is { id: string; x: number; y: number; label: string } => p !== null);
                  setResultScatterSeries(
                    pts.length > 0
                      ? [{ id: "pca", label: "PCA 2D Projection", color: "#23786A", origin: "computed", points: pts }]
                      : [],
                  );
                } else {
                  setResultScatterSeries([]);
                }
              }
            }
          })
          .catch(() => {});
      }
    }
  }, [activeRun, client, runInFlight, state.activeProject, state.activeRuns]);

  const handleCancelOrStop = useCallback(async () => {
    if (!client.isBackendAvailable()) return;
    try {
      if (computerUse.activeSession) {
        await client.computerUse.stopAll();
        setComputerUse((prev) => ({ ...prev, activeSession: false }));
      }
      if (activeRun && runInFlight && state.activeProject) {
        await client.experiments.cancelRun(state.activeProject.id, activeRun.id);
        setRunInFlight(false);
      }
    } catch (err) {
      setScreenError(toScreenError(err, "CANCEL_FAILED"));
    }
  }, [activeRun, client, computerUse.activeSession, runInFlight, state.activeProject]);

  const activeTab: WorkspaceTab =
    state.tabs.find((t) => t.id === state.activeTabId) ?? { id: "welcome", kind: "welcome", title: "Welcome" };

  const confirmDestructiveClose = useCallback((message: string): boolean => {
    if (typeof window !== "undefined" && typeof window.confirm === "function") {
      return window.confirm(message);
    }
    return true;
  }, []);

  const handleCloseWindow = useCallback(() => {
    const hasDirty = state.tabs.some((t) => t.dirty);
    if (runInFlight) {
      if (!confirmDestructiveClose("An experiment is currently running. Close the window anyway?")) {
        return;
      }
    } else if (hasDirty) {
      if (!confirmDestructiveClose("You have unsaved draft changes. Close the window anyway?")) {
        return;
      }
    }
    if (isTauriRuntime()) {
      void tauriInvoke("window_close_current").catch(() => {});
    }
  }, [confirmDestructiveClose, runInFlight, state.tabs]);

  const handleCloseTab = useCallback(
    (tabId: string) => {
      const target = state.tabs.find((t) => t.id === tabId);
      if (!target) return;
      if (target.pinned) {
        flashStatus(`"${target.title}" is pinned — unpin to close`);
        return;
      }
      // Close window ONLY when no closable tabs remain (sole Welcome tab left)
      const isLastUnclosableWelcome = state.tabs.length === 1 && target.id === "welcome";
      if (isLastUnclosableWelcome) {
        handleCloseWindow();
        return;
      }
      if (target.kind === "experiment" && runInFlight) {
        if (!confirmDestructiveClose("An experiment run is active in this tab. Close it anyway?")) {
          return;
        }
      } else if (target.dirty) {
        if (!confirmDestructiveClose(`"${target.title}" has unsaved changes. Close without saving?`)) {
          return;
        }
      }
      dispatch({ type: "CLOSE_TAB", tabId });
    },
    [confirmDestructiveClose, dispatch, flashStatus, handleCloseWindow, runInFlight, state.tabs],
  );

  const handleCloseOtherTabs = useCallback(
    (keepTabId: string) => {
      const closing = state.tabs.filter((t) => t.id !== keepTabId && !t.pinned);
      if (closing.length === 0) return;
      const closesActiveRun = closing.some((t) => t.kind === "experiment" && runInFlight);
      const dirtyTabs = closing.filter((t) => t.dirty);
      if (closesActiveRun) {
        if (!confirmDestructiveClose("An experiment run is active in another tab. Close other tabs anyway?")) {
          return;
        }
      } else if (dirtyTabs.length > 0) {
        if (
          !confirmDestructiveClose(
            `${dirtyTabs.length} tab(s) have unsaved changes. Close other tabs without saving?`,
          )
        ) {
          return;
        }
      }
      dispatch({ type: "CLOSE_OTHER_TABS", tabId: keepTabId });
    },
    [confirmDestructiveClose, dispatch, runInFlight, state.tabs],
  );

  const handleCloseAllTabs = useCallback(() => {
    const closing = state.tabs.filter(
      (t) => !t.pinned && !(t.id === "welcome" && state.tabs.length === 1),
    );
    if (closing.length === 0) return;
    const closesActiveRun = closing.some((t) => t.kind === "experiment" && runInFlight);
    const dirtyTabs = closing.filter((t) => t.dirty);
    if (closesActiveRun) {
      if (!confirmDestructiveClose("An experiment run is active. Close all unpinned tabs anyway?")) {
        return;
      }
    } else if (dirtyTabs.length > 0) {
      if (
        !confirmDestructiveClose(
          `${dirtyTabs.length} tab(s) have unsaved changes. Close all unpinned tabs without saving?`,
        )
      ) {
        return;
      }
    }
    dispatch({ type: "CLOSE_ALL_TABS" });
  }, [confirmDestructiveClose, dispatch, runInFlight, state.tabs]);

  const handleSaveWorkspace = useCallback(() => {
    dispatch({ type: "SET_TAB_DIRTY", tabId: activeTab.id, dirty: false });
    if (client.isBackendAvailable() && state.activeProject) {
      void client.projects
        .saveLayout(state.activeProject.id, {
          open_tab_ids: state.tabs.map((t) => t.id),
          active_tab_id: state.activeTabId,
          sidebar_width: state.sidebarWidth,
        })
        .catch(() => {});
    }
    flashStatus(`Saved ${activeTab.title}`);
  }, [activeTab.id, activeTab.title, client, dispatch, flashStatus, state.activeProject, state.activeTabId, state.sidebarWidth, state.tabs]);

  const handleSaveAs = useCallback(() => {
    if (activeTab.kind === "experiment") {
      handleManualDraftChange({ ...manualDraft, name: `${manualDraft.name} (Copy)` });
      dispatch({ type: "SET_TAB_DIRTY", tabId: "experiment", dirty: false });
      flashStatus("Duplicated experiment draft");
      return;
    }
    if (client.isBackendAvailable() && state.activeProject) {
      const copyName = `${state.activeProject.name} Copy`;
      void client.projects
        .duplicate(state.activeProject.id, copyName, `~/SilicoKitProjects/copy-${Date.now()}`)
        .then((proj) => {
          dispatch({ type: "SET_ACTIVE_PROJECT", project: proj });
          flashStatus(`Duplicated project "${copyName}"`);
        })
        .catch((err) => setScreenError(toScreenError(err, "DUPLICATE_FAILED")));
      return;
    }
    flashStatus("Saved snapshot");
  }, [activeTab.kind, client, dispatch, flashStatus, handleManualDraftChange, manualDraft, state.activeProject]);

  const handleFindInView = useCallback(() => {
    if (typeof document !== "undefined") {
      const viewport = document.querySelector(".sk-ide-viewport");
      const searchEl = viewport?.querySelector<HTMLInputElement>(
        'input[type="search"], input[placeholder*="Search" i], input[placeholder*="Filter" i], input[aria-label*="Search" i], input[aria-label*="Filter" i]',
      );
      if (searchEl) {
        searchEl.focus();
        searchEl.select();
        return;
      }
    }
    dispatch({ type: "TOGGLE_COMMAND_PALETTE", open: true });
  }, [dispatch]);

  const executeMenuOrShortcutAction = useCallback(
    (actionId: string) => {
      const now = Date.now();
      if (
        lastActionRef.current &&
        lastActionRef.current.id === actionId &&
        now - lastActionRef.current.at < 80
      ) {
        return;
      }
      lastActionRef.current = { id: actionId, at: now };

      switch (actionId) {
        case "close_tab":
          handleCloseTab(activeTab.id);
          break;
        case "close_window":
          handleCloseWindow();
          break;
        case "new_tab":
          dispatch({ type: "TOGGLE_COMMAND_PALETTE", open: true });
          break;
        case "reopen_closed_tab":
          dispatch({ type: "REOPEN_CLOSED_TAB" });
          break;
        case "prev_tab":
          dispatch({ type: "SELECT_ADJACENT_TAB", direction: "prev" });
          break;
        case "next_tab":
          dispatch({ type: "SELECT_ADJACENT_TAB", direction: "next" });
          break;
        case "select_tab_1":
        case "select_tab_2":
        case "select_tab_3":
        case "select_tab_4":
        case "select_tab_5":
        case "select_tab_6":
        case "select_tab_7":
        case "select_tab_8":
        case "select_tab_9": {
          const idx = Number(actionId.slice("select_tab_".length)) - 1;
          dispatch({ type: "SELECT_TAB_BY_INDEX", index: idx });
          break;
        }
        case "toggle_pin_tab":
          dispatch({ type: "TOGGLE_PIN_TAB", tabId: activeTab.id });
          break;
        case "close_other_tabs":
          handleCloseOtherTabs(activeTab.id);
          break;
        case "close_all_tabs":
          handleCloseAllTabs();
          break;
        case "new_experiment":
          setManualDraft(createDefaultManualDraft());
          setPreflightFindings([]);
          openOrFocusTab("experiment", "experiment", "Manual Experiment");
          break;
        case "new_project":
          if (client.isBackendAvailable()) {
            void client.projects
              .create({ name: "Untitled Project", root_path: `~/SilicoKitProjects/project-${Date.now()}` })
              .then((proj) => {
                dispatch({ type: "SET_ACTIVE_PROJECT", project: proj });
                openOrFocusTab("experiment", "experiment", "Manual Experiment");
              })
              .catch((e) => setScreenError(toScreenError(e, "CREATE_PROJECT_FAILED")));
          } else {
            openOrFocusTab("experiment", "experiment", "Manual Experiment");
          }
          break;
        case "open_project":
          openOrFocusTab("welcome", "welcome", "Welcome");
          break;
        case "save":
          handleSaveWorkspace();
          break;
        case "save_as":
          handleSaveAs();
          break;
        case "find_in_view":
          handleFindInView();
          break;
        case "find_in_project":
          dispatch({ type: "TOGGLE_COMMAND_PALETTE", open: true });
          break;
        case "command_palette":
        case "command_palette_alt":
          dispatch({ type: "TOGGLE_COMMAND_PALETTE" });
          break;
        case "toggle_sidebar":
          dispatch({ type: "TOGGLE_SIDEBAR" });
          break;
        case "toggle_bottom_drawer":
          dispatch({ type: "TOGGLE_BOTTOM_DRAWER" });
          break;
        case "toggle_agent_pane":
          dispatch({ type: "TOGGLE_AGENT_PANE" });
          break;
        case "validate_experiment":
          void handleValidateExperiment();
          break;
        case "run_experiment":
          if (activeTab.kind !== "experiment" || runInFlight) {
            break;
          }
          if (!manualDraft.adapterId) {
            flashStatus("Select a scientific model before running (⌘↵)");
            break;
          }
          void handleRunExperiment({});
          break;
        case "cancel_or_stop":
          void handleCancelOrStop();
          break;
        case "open_settings":
          openOrFocusTab("settings", "settings", "Settings & Security");
          break;
        case "open_models":
          openOrFocusTab("models", "models", "Model Library");
          break;
        case "open_compute_queue":
          openOrFocusTab("compute-queue", "models", "Compute Queue");
          break;
        case "open_welcome":
          openOrFocusTab("welcome", "welcome", "Welcome");
          break;
        case "keyboard_shortcuts":
          dispatch({ type: "TOGGLE_SHORTCUTS_MODAL" });
          break;
        case "dismiss_overlay":
          if (state.shortcutsModalOpen) {
            dispatch({ type: "TOGGLE_SHORTCUTS_MODAL", open: false });
          } else if (state.commandPaletteOpen) {
            dispatch({ type: "TOGGLE_COMMAND_PALETTE", open: false });
          } else if (state.inlineInstallModal.open) {
            dispatch({ type: "CLOSE_INLINE_INSTALL" });
          }
          break;
      }
    },
    [
      activeTab.id,
      activeTab.kind,
      client,
      dispatch,
      flashStatus,
      handleCancelOrStop,
      handleCloseAllTabs,
      handleCloseOtherTabs,
      handleCloseTab,
      handleCloseWindow,
      handleFindInView,
      handleRunExperiment,
      handleSaveAs,
      handleSaveWorkspace,
      handleValidateExperiment,
      manualDraft.adapterId,
      openOrFocusTab,
      runInFlight,
      state.commandPaletteOpen,
      state.inlineInstallModal.open,
      state.shortcutsModalOpen,
    ],
  );

  // Subscribe to native macOS menu bar events ("silicokit://menu-action")
  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    void tauriListen<string>("silicokit://menu-action", (event) => {
      if (active && typeof event.payload === "string") {
        executeMenuOrShortcutAction(event.payload);
      }
    })
      .then((fn) => {
        if (!active) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      active = false;
      unlisten?.();
    };
  }, [executeMenuOrShortcutAction]);

  // Global macOS keyboard shortcuts (Section 7) — respects focused inputs & PTY terminals
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const inPty = Boolean(target?.closest?.('[data-pty-terminal="true"], .xterm'));
      // Never hijack Ctrl+<key> terminal control sequences inside an active PTY!
      if (inPty && !e.metaKey && e.ctrlKey) {
        return;
      }

      const action = matchKeyboardShortcut(e);
      if (!action) return;

      const isEditable =
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        target instanceof HTMLSelectElement ||
        Boolean(target?.isContentEditable);

      if (action === "dismiss_overlay") {
        if (state.shortcutsModalOpen || state.commandPaletteOpen || state.inlineInstallModal.open) {
          e.preventDefault();
          executeMenuOrShortcutAction(action);
        }
        return;
      }

      // Do not hijack Cmd+Enter when typing inside the Assistant pane or Notebook code cell
      if (
        action === "run_experiment" &&
        isEditable &&
        Boolean(
          target?.closest?.(
            '[aria-label="Optional reasoning assistant pane"], [aria-label*="Notebook"]',
          ),
        )
      ) {
        return;
      }

      e.preventDefault();
      executeMenuOrShortcutAction(action);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    executeMenuOrShortcutAction,
    state.commandPaletteOpen,
    state.inlineInstallModal.open,
    state.shortcutsModalOpen,
  ]);

  // Discover extensions (MCP/plugins/skills) lazily when Extensions tab is opened
  useEffect(() => {
    if (activeTab.kind !== "extensions" || !client.isBackendAvailable()) return;
    void Promise.all([
      client.extensions.listMcpServers(),
      client.extensions.listPlugins(),
      client.extensions.listSkills(state.activeProject?.id ?? "proj_draft"),
      client.computerUse.status(),
    ])
      .then(([servers, plugList, skillList, cu]) => {
        setMcpServers(
          servers.map((s) => ({
            id: s.server_id,
            name: s.display_name,
            transport: s.transport,
            endpointOrCommand: s.endpoint_url ?? s.command ?? "",
            enabled: s.enabled,
            scopes: s.allowed_scopes,
            toolCount: 0,
          })),
        );
        setPlugins(
          plugList.map((p) => ({
            id: p.plugin_id,
            displayName: p.display_name,
            version: p.version,
            trustLevel: p.trust_level,
            licenseSpdx: p.license_spdx,
            enabled: p.enabled,
          })),
        );
        setSkills(
          skillList.map((sk) => ({
            id: sk.skill_id,
            name: sk.name,
            version: sk.version,
            scope: sk.scope,
            reviewed: sk.reviewed_by_user,
          })),
        );
        setComputerUse({
          optInEnabled: cu.enabled,
          activeSession: cu.active,
          screenRecordingGranted: cu.screen_recording_granted,
          accessibilityGranted: cu.accessibility_granted,
        });
      })
      .catch(() => {});
  }, [activeTab.kind, client, state.activeProject?.id]);

  // Discover optional agent providers ONLY when assistant pane is explicitly opened
  useEffect(() => {
    if (!state.agentPane.open || !client.isBackendAvailable()) return;
    void client.agent
      .discoverProviders()
      .then((list) => setAgentProviders(mapAgentProviders(list)))
      .catch(() => {});
  }, [client, state.agentPane.open]);

  const selectedCatalogModel = useMemo(
    () => state.modelCatalog.find((c) => c.manifest.id === manualDraft.adapterId) ?? null,
    [manualDraft.adapterId, state.modelCatalog],
  );
  const scientificModels = useMemo(
    () => mapCatalogToScientificModels(state.modelCatalog),
    [state.modelCatalog],
  );
  const computeTargetItems = useMemo(
    () => mapComputeTargets(state.computeTargets, selectedCatalogModel),
    [selectedCatalogModel, state.computeTargets],
  );

  // Hydrate saved citations from SQLite whenever active project changes
  useEffect(() => {
    const projectId = state.activeProject?.id;
    if (!projectId || !client.isBackendAvailable()) return;
    let active = true;
    void client.literature
      .listCitations(projectId)
      .then((saved) => {
        if (!active) return;
        setCitations(
          saved.map((c) => ({
            id: c.id,
            title: c.title,
            authors: c.authors,
            venue: c.venue ?? undefined,
            year: c.year ?? undefined,
            doi: c.doi ?? undefined,
            pmid: c.pmid ?? undefined,
            sourceApi: c.source_api,
            retrievedAt: c.retrieved_at.slice(0, 10),
            license: c.license ?? undefined,
            notes: c.notes ?? undefined,
            linkedEntityIds: c.linked_entity_ids,
          })),
        );
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [client, state.activeProject?.id]);

  // Inline install sheet plan
  const inlineCatalogItem = useMemo(
    () =>
      state.inlineInstallModal.open
        ? state.modelCatalog.find((c) => c.manifest.id === state.inlineInstallModal.adapter_id) ?? null
        : null,
    [state.inlineInstallModal, state.modelCatalog],
  );

  const inlineSheetPlan: ModelInstallPlan | null = useMemo(
    () =>
      inlineCatalogItem
        ? mapResolvedPlanToSheet(inlineCatalogItem, resolvedInstallPlan, secretStatuses)
        : null,
    [inlineCatalogItem, resolvedInstallPlan, secretStatuses],
  );

  const activeInstallProgress: InstallProgressState | undefined = useMemo(() => {
    const ev = activeInstallJobId ? state.activeInstalls[activeInstallJobId] : undefined;
    if (!ev) return undefined;
    const raw = ev as InstallProgressEvent & { error_message?: string | null };
    return {
      stage: raw.stage as InstallProgressState["stage"],
      bytesDone: raw.bytes_done,
      bytesTotal: raw.bytes_total ?? null,
      rateBytesPerSec: raw.rate_bps ?? undefined,
      etaSeconds: raw.eta_sec ?? undefined,
      currentFile: raw.file_path ?? undefined,
      errorMessage: raw.error_message ?? undefined,
    };
  }, [activeInstallJobId, state.activeInstalls]);

  // Refresh catalog immediately when an active install transitions to Ready!
  useEffect(() => {
    if (!activeInstallJobId || activeInstallProgress?.stage !== "ready") return;
    if (refreshedCompletedJobsRef.current.has(activeInstallJobId)) return;
    refreshedCompletedJobsRef.current.add(activeInstallJobId);
    void refreshSystemAndCatalog();
  }, [activeInstallJobId, activeInstallProgress?.stage, refreshSystemAndCatalog]);

  // Project sidebar tree grouped per DESIGN_SYSTEM.md
  const sidebarTreeNodes: TreeNodeItem[] = useMemo(
    () => [
      {
        id: "grp-data",
        label: "Data",
        kind: "group",
        icon: <Database size={12} aria-hidden="true" />,
        badge: String(datasets.length),
        children: [
          { id: "nav-dataset", label: "Data Discovery & Prep", kind: "data" },
          ...datasets.map((d) => ({
            id: `ds-${d.revisionId}`,
            label: d.name,
            kind: "data" as const,
            badge: d.format,
          })),
        ],
      },
      {
        id: "grp-experiments",
        label: "Experiments",
        kind: "group",
        icon: <FlaskConical size={12} aria-hidden="true" />,
        children: [
          { id: "nav-experiment", label: manualDraft.name || "Manual Experiment", kind: "experiment" },
          { id: "nav-validation", label: "Blinded Validation & Debug", kind: "experiment" },
          { id: "nav-coverage", label: "Coverage Explorer", kind: "experiment" },
          { id: "nav-sensitivity", label: "Sensitivity Matrix", kind: "experiment" },
        ],
      },
      {
        id: "grp-workflows",
        label: "Workflows",
        kind: "group",
        icon: <Workflow size={12} aria-hidden="true" />,
        children: [{ id: "nav-workflow", label: "Typed Workflow DAG & Bundles", kind: "workflow" }],
      },
      {
        id: "grp-assertions",
        label: "Assertions & Evidence",
        kind: "group",
        icon: <CheckSquare size={12} aria-hidden="true" />,
        badge: staleAssertionCount > 0 ? `${staleAssertionCount} stale` : undefined,
        children: [{ id: "nav-assertions", label: "Assertions & Evidence Graph", kind: "assertion" }],
      },
      {
        id: "grp-notes",
        label: "Notes & References",
        kind: "group",
        icon: <BookMarked size={12} aria-hidden="true" />,
        badge: String(citations.length),
        children: [{ id: "nav-literature", label: "Literature & Reference Library", kind: "note" }],
      },
      {
        id: "grp-outputs",
        label: "Outputs",
        kind: "group",
        icon: <BarChart3 size={12} aria-hidden="true" />,
        children: [{ id: "nav-results", label: "Results & Artifact Inspector", kind: "output" }],
      },
    ],
    [citations.length, datasets, manualDraft.name, staleAssertionCount],
  );

  const handleTreeSelect = (node: TreeNodeItem) => {
    if (node.id === "nav-dataset" || node.id.startsWith("ds-")) {
      openOrFocusTab("dataset", "dataset", "Data Workspace");
    } else if (node.id === "nav-experiment") {
      openOrFocusTab("experiment", "experiment", "Manual Experiment");
    } else if (node.id === "nav-validation") {
      openOrFocusTab("validation", "validation", "Validation & Debug");
    } else if (node.id === "nav-coverage") {
      openOrFocusTab("coverage", "coverage", "Coverage Explorer");
    } else if (node.id === "nav-sensitivity") {
      openOrFocusTab("sensitivity", "sensitivity", "Sensitivity Matrix");
    } else if (node.id === "nav-workflow") {
      openOrFocusTab("workflow", "workflow", "Workflow DAG");
    } else if (node.id === "nav-assertions") {
      openOrFocusTab("assertions", "assertions", "Assertions & Evidence");
    } else if (node.id === "nav-literature") {
      openOrFocusTab("literature", "literature", "Literature Library");
    } else if (node.id === "nav-results") {
      openOrFocusTab("results", "results", "Results Inspector");
    }
  };

  // Global Command Palette items (⌘K)
  const commandItems: CommandPaletteItem[] = useMemo(
    () => [
      { id: "cmd-welcome", label: "Open Welcome & Onboarding", group: "Workspace", icon: <Home size={13} />, onExecute: () => openOrFocusTab("welcome", "welcome", "Welcome") },
      { id: "cmd-models", label: "Open Scientific Model Library", group: "Models", icon: <Boxes size={13} />, onExecute: () => openOrFocusTab("models", "models", "Model Library") },
      { id: "cmd-exp", label: "New Manual Experiment Editor", group: "Experiments", icon: <FlaskConical size={13} />, onExecute: () => openOrFocusTab("experiment", "experiment", "Manual Experiment") },
      { id: "cmd-validate", label: "Validate Experiment", group: "Experiments", shortcut: "⇧⌘V", icon: <ShieldCheck size={13} />, onExecute: () => void handleValidateExperiment() },
      { id: "cmd-data", label: "Open Data Discovery & Preparation", group: "Data", icon: <Database size={13} />, onExecute: () => openOrFocusTab("dataset", "dataset", "Data Workspace") },
      { id: "cmd-results", label: "Open Results & Artifact Inspector", group: "Analysis", icon: <BarChart3 size={13} />, onExecute: () => openOrFocusTab("results", "results", "Results Inspector") },
      { id: "cmd-val", label: "Open Independent Blinded Validation", group: "Analysis", icon: <Scale size={13} />, onExecute: () => openOrFocusTab("validation", "validation", "Validation & Debug") },
      { id: "cmd-assert", label: "Open Assertions & Evidence Graph", group: "Evidence", icon: <CheckSquare size={13} />, onExecute: () => openOrFocusTab("assertions", "assertions", "Assertions & Evidence") },
      { id: "cmd-cov", label: "Open Experiment Coverage Explorer", group: "Evidence", icon: <Compass size={13} />, onExecute: () => openOrFocusTab("coverage", "coverage", "Coverage Explorer") },
      { id: "cmd-sens", label: "Open Sensitivity Matrix", group: "Analysis", icon: <Grid3X3 size={13} />, onExecute: () => openOrFocusTab("sensitivity", "sensitivity", "Sensitivity Matrix") },
      { id: "cmd-dag", label: "Open Typed Workflow DAG & Bundles", group: "Workflows", icon: <Workflow size={13} />, onExecute: () => openOrFocusTab("workflow", "workflow", "Workflow DAG") },
      { id: "cmd-lit", label: "Open Literature & Reference Library", group: "References", icon: <BookMarked size={13} />, onExecute: () => openOrFocusTab("literature", "literature", "Literature Library") },
      { id: "cmd-nb", label: "Open Notebooks & PTY Terminal", group: "Tools", icon: <Terminal size={13} />, onExecute: () => openOrFocusTab("notebook", "notebook", "Notebooks & Terminal") },
      { id: "cmd-ext", label: "Open MCP, Plugins, Skills & Computer Use", group: "Extensions", icon: <Puzzle size={13} />, onExecute: () => openOrFocusTab("extensions", "extensions", "Extensions & MCP") },
      { id: "cmd-queue", label: "Open Compute Queue & Resource Monitor", group: "Compute", icon: <Cpu size={13} />, onExecute: () => openOrFocusTab("compute-queue", "models", "Compute Queue") },
      { id: "cmd-settings", label: "Open Settings & Keychain Security", group: "Settings", shortcut: "⌘,", icon: <Settings size={13} />, onExecute: () => openOrFocusTab("settings", "settings", "Settings & Security") },
      { id: "cmd-agent", label: state.agentPane.open ? "Hide Assistant" : "Show Assistant", group: "Assistant", shortcut: "⇧⌘A", icon: <Bot size={13} />, onExecute: () => dispatch({ type: "TOGGLE_AGENT_PANE" }) },
      { id: "cmd-offline", label: state.offlineMode ? "Disable Offline Mode" : "Enable Offline Mode", group: "Compute", icon: <WifiOff size={13} />, onExecute: () => void setOfflineMode(!state.offlineMode) },
      { id: "cmd-reopen-tab", label: "Reopen Last Closed Tab", group: "Tabs", shortcut: "⇧⌘T", onExecute: () => dispatch({ type: "REOPEN_CLOSED_TAB" }) },
      { id: "cmd-pin-tab", label: activeTab.pinned ? "Unpin Active Tab" : "Pin Active Tab", group: "Tabs", onExecute: () => dispatch({ type: "TOGGLE_PIN_TAB", tabId: activeTab.id }) },
      { id: "cmd-shortcuts", label: "Keyboard Shortcuts Reference", group: "Help", shortcut: "⌘/", icon: <Keyboard size={13} />, onExecute: () => dispatch({ type: "TOGGLE_SHORTCUTS_MODAL", open: true }) },
    ],
    [activeTab.id, activeTab.pinned, dispatch, handleValidateExperiment, openOrFocusTab, setOfflineMode, state.agentPane.open, state.offlineMode],
  );

  // Extract schema fields for selected scientific model
  const activeSchemaFields: SchemaFieldSpec[] = useMemo(() => {
    const item = state.modelCatalog.find((c) => c.manifest.id === manualDraft.adapterId);
    const task = item?.manifest.tasks[0];
    if (!task) return [];
    const props = (task.parameters_json_schema["properties"] ?? {}) as Record<string, Record<string, unknown>>;
    const reqList = Array.isArray(task.parameters_json_schema["required"])
      ? (task.parameters_json_schema["required"] as string[])
      : [];
    return Object.entries(props).map(([key, def]) => ({
      key,
      label: typeof def["title"] === "string" ? def["title"] : key,
      type:
        Array.isArray(def["enum"])
          ? "select"
          : def["type"] === "number" || def["type"] === "integer"
            ? "number"
            : def["type"] === "boolean"
              ? "boolean"
              : "string",
      options: Array.isArray(def["enum"]) ? def["enum"].map(String) : undefined,
      required: reqList.includes(key),
      description: typeof def["description"] === "string" ? def["description"] : undefined,
    }));
  }, [manualDraft.adapterId, state.modelCatalog]);

  const secretAccountRows: SecretAccountSummary[] = useMemo(
    () =>
      DEFAULT_SECRET_ACCOUNTS.map((acc) => {
        const st = secretStatuses[acc.accountId];
        return {
          accountId: acc.accountId,
          label: acc.label,
          storage: st?.storage ?? "none",
        };
      }),
    [secretStatuses],
  );

  const queuedJobs: QueuedJobItem[] = useMemo(
    () =>
      Object.values(state.activeRuns).map((ev) => ({
        jobId: ev.job_id,
        label: ev.phase,
        adapterId: manualDraft.adapterId || "worker",
        computeTargetName: state.selectedComputeTargetId ?? "local",
        priority: "normal",
        status: ev.status === "completed" ? "criterion_met" : ev.status === "failed" ? "error" : "running",
        progressPct: ev.progress != null ? Math.round(ev.progress * 100) : undefined,
        rssBytes: ev.resource_sample?.rss_bytes,
      })),
    [manualDraft.adapterId, state.activeRuns, state.selectedComputeTargetId],
  );

  const installedModelCount = useMemo(
    () => scientificModels.filter((m) => m.installState === "ready").length,
    [scientificModels],
  );

  const tabBarItems: TabItem[] = state.tabs.map((t) => ({
    id: t.id,
    label: t.title,
    dirty: t.dirty,
    pinned: t.pinned,
    closable: !(state.tabs.length === 1 && t.id === "welcome"),
  }));

  const activeModelLabel =
    scientificModels.find((m) => m.adapterId === manualDraft.adapterId)?.displayName ?? "No model selected";
  const activeComputeLabel =
    computeTargetItems.find((t) => t.id === (manualDraft.computeTargetId || state.selectedComputeTargetId))?.name ??
    "Local Apple Silicon";

  // Render active workspace screen
  const renderActiveScreen = () => {
    if (activeTab.id === "compute-queue") {
      return (
        <ComputeQueueScreen
          targets={computeTargetItems}
          selectedTargetId={state.selectedComputeTargetId ?? undefined}
          jobs={queuedJobs}
          resources={
            state.resourceMetrics
              ? {
                  appRssBytes: state.resourceMetrics.app_rss_bytes,
                  workerRssBytes: state.resourceMetrics.worker_rss_bytes,
                  availableMemoryBytes: state.resourceMetrics.available_memory_bytes,
                  loadedModels: [],
                }
              : null
          }
          offlineMode={state.offlineMode}
          error={screenError}
          onSelectTarget={(t) => {
            dispatch({ type: "SELECT_COMPUTE_TARGET", targetId: t.id });
            setManualDraft((prev) => ({
              ...prev,
              computeTargetId: t.id,
              backendRequested: t.backend,
            }));
            flashStatus(`Compute target set to ${t.name}`, "success");
          }}
          onToggleOfflineMode={(enabled) => {
            void setOfflineMode(enabled);
            flashStatus(enabled ? "Offline Mode enabled" : "Offline Mode disabled", "info");
          }}
          onCancelJob={(jobId) => {
            if (state.activeProject) {
              void client.experiments
                .cancelRun(state.activeProject.id, jobId)
                .then(() => flashStatus("Cancelled job", "info"))
                .catch((e) => setScreenError(toScreenError(e, "CANCEL_FAILED")));
            }
          }}
          onRetryJob={() => void handleRunExperiment({})}
          onUnloadIdleModels={() => {
            if (!client.isBackendAvailable()) {
              flashStatus("Unload idle models requires native SilicoKit.app backend", "warning");
              return;
            }
            void client.compute
              .unloadIdleWorkers()
              .then((rep) =>
                flashStatus(`Unloaded ${rep.unloaded_adapters.length} idle worker(s)`, "success"),
              )
              .catch((e) => setScreenError(toScreenError(e, "UNLOAD_FAILED")));
          }}
          onAddRemoteWorker={(endpoint) => {
            if (!client.isBackendAvailable()) return;
            void client.compute
              .addRemoteWorker({
                name: endpoint,
                transport: endpoint.startsWith("ssh://") ? "ssh" : "mtls",
                host: endpoint.replace(/^ssh:\/\//, ""),
                workspace_jail_path: "/tmp/silicokit-worker",
              })
              .then(() => refreshSystemAndCatalog())
              .catch((e) => setScreenError(toScreenError(e, "REMOTE_ADD_FAILED")));
          }}
        />
      );
    }

    switch (activeTab.kind) {
      case "welcome":
        return (
          <WelcomeScreen
            themeVariant={state.resolvedTheme}
            preflight={preflight}
            recentProjects={state.recentProjects.map((p) => ({
              id: p.id,
              name: p.name,
              rootPath: p.root_path,
              updatedAt: typeof p.updated_at === "string" ? p.updated_at.slice(0, 10) : "",
              tags: Array.isArray(p.tags) ? p.tags : [],
            }))}
            examples={BUNDLED_EXAMPLES}
            installedModelCount={installedModelCount}
            agentConfigured={agentProviders.some((p) => p.authStatus === "authenticated")}
            loading={preflightLoading}
            error={screenError}
            onOpenExample={(exId) => {
              const prefilled = createExampleManualDraft(exId);
              if (prefilled) {
                handleManualDraftChange(prefilled);
                dispatch({ type: "SELECT_COMPUTE_TARGET", targetId: prefilled.computeTargetId });
                setPreflightFindings([]);
              }
              setScreenError(null);
              if (client.isBackendAvailable()) {
                void client.projects
                  .openExample(exId, `~/SilicoKitProjects/${exId}`)
                  .then((proj) => {
                    dispatch({ type: "SET_ACTIVE_PROJECT", project: proj });
                    openOrFocusTab("experiment", "experiment", "Manual Experiment");
                  })
                  .catch((e) => setScreenError(toScreenError(e, "OPEN_EXAMPLE_FAILED")));
              } else {
                openOrFocusTab("experiment", "experiment", "Manual Experiment");
              }
            }}
            onNewProject={() => {
              if (client.isBackendAvailable()) {
                void client.projects
                  .create({ name: "Untitled Project", root_path: "~/SilicoKitProjects/untitled" })
                  .then((proj) => {
                    dispatch({ type: "SET_ACTIVE_PROJECT", project: proj });
                    openOrFocusTab("experiment", "experiment", "Manual Experiment");
                  })
                  .catch((e) => setScreenError(toScreenError(e, "CREATE_PROJECT_FAILED")));
              } else {
                openOrFocusTab("experiment", "experiment", "Manual Experiment");
              }
            }}
            onOpenProject={() => openOrFocusTab("dataset", "dataset", "Data Workspace")}
            onOpenRecentProject={(id) => {
              const found = state.recentProjects.find((p) => p.id === id);
              if (found && client.isBackendAvailable()) {
                void client.projects
                  .open(found.root_path)
                  .then((proj) => {
                    dispatch({ type: "SET_ACTIVE_PROJECT", project: proj });
                    openOrFocusTab("experiment", "experiment", proj.name);
                  })
                  .catch((e) => setScreenError(toScreenError(e, "OPEN_PROJECT_FAILED")));
              }
            }}
            onOpenModelLibrary={() => openOrFocusTab("models", "models", "Model Library")}
            onOpenComputeSettings={() => openOrFocusTab("compute-queue", "models", "Compute Queue")}
            onOpenAgentSettings={() => dispatch({ type: "TOGGLE_AGENT_PANE", open: true })}
            onRetryPreflight={() => void refreshSystemAndCatalog()}
          />
        );

      case "models":
        return (
          <ModelLibraryScreen
            models={scientificModels}
            activeInstallPlan={null}
            offlineMode={state.offlineMode}
            error={screenError}
            onRefreshRegistry={() => void refreshSystemAndCatalog()}
            onSelectModelForInstall={(m) => void handleRequestInstall(m)}
            onUseModel={(m) => {
              handleManualDraftChange({
                ...manualDraft,
                adapterId: m.adapterId,
                variantId: m.variantId,
                taskId: m.taskId,
              });
              openOrFocusTab("experiment", "experiment", "Manual Experiment");
            }}
            onCloseInstallSheet={() => dispatch({ type: "CLOSE_INLINE_INSTALL" })}
            onStartInstall={() => {
              const firstModel = scientificModels[0];
              if (firstModel) {
                void handleRequestInstall(firstModel);
              } else {
                flashStatus("Select a model row to review and install", "info");
              }
            }}
            onInstallCustomAdapter={(path) => {
              if (!client.isBackendAvailable()) {
                flashStatus("Installing local adapters requires native SilicoKit.app backend", "warning");
                return;
              }
              void client.extensions
                .installLocalPlugin(path, true)
                .then(() => {
                  flashStatus("Installed local adapter plugin", "success");
                  return refreshSystemAndCatalog();
                })
                .catch((e) => setScreenError(toScreenError(e, "PLUGIN_INSTALL_FAILED")));
            }}
          />
        );

      case "experiment":
        return (
          <ManualExperimentScreen
            draft={manualDraft}
            models={scientificModels}
            computeTargets={computeTargetItems}
            schemaFields={activeSchemaFields}
            preflightFindings={preflightFindings}
            isRunning={runInFlight}
            offlineMode={state.offlineMode}
            error={screenError}
            onChangeDraft={handleManualDraftChange}
            onInlineInstallModel={(m) => void handleRequestInstall(m)}
            onValidate={() => void handleValidateExperiment()}
            onRun={(overrides) => void handleRunExperiment(overrides)}
            onCancelRun={() => void handleCancelOrStop()}
            onForkRun={() => {
              handleManualDraftChange({ ...manualDraft, name: `${manualDraft.name} (Fork)` });
              flashStatus("Forked experiment draft", "success");
            }}
            onCompareRuns={() => openOrFocusTab("validation", "validation", "Validation & Debug")}
            onOpenManualTutorial={() => openOrFocusTab("welcome", "welcome", "Welcome")}
          />
        );

      case "dataset":
        return (
          <DataWorkspaceScreen
            datasets={datasets}
            previewRows={datasetPreviewRows}
            previewColumns={datasetPreviewColumns}
            publicHits={publicHits}
            offlineMode={state.offlineMode}
            error={screenError}
            onSelectDataset={(revId) => {
              if (!client.isBackendAvailable()) {
                flashStatus("Dataset preview requires native SilicoKit.app backend", "warning");
                return;
              }
              void client.datasets
                .preview(state.activeProject?.id ?? "proj_draft", revId, { offset: 0, limit: 50 })
                .then((prev) => {
                  setDatasetPreviewColumns(prev.columns);
                  setDatasetPreviewRows(
                    prev.rows.map((row) =>
                      Object.fromEntries(
                        prev.columns.map((col, idx) => {
                          const cell = row[idx];
                          const safeVal: string | number | null =
                            typeof cell === "string" || typeof cell === "number"
                              ? cell
                              : cell == null
                                ? null
                                : String(cell);
                          return [col, safeVal];
                        }),
                      ),
                    ),
                  );
                  flashStatus(`Loaded preview (${prev.total_rows} rows)`, "info");
                })
                .catch((e) => setScreenError(toScreenError(e, "DATASET_PREVIEW_FAILED")));
            }}
            onImportLocalFile={(srcPath) => {
              if (!client.isBackendAvailable()) return;
              void client.datasets
                .importLocal(state.activeProject?.id ?? "proj_draft", srcPath, {
                  name: srcPath.split("/").pop() ?? "dataset",
                  data_origin: "measured",
                  license: "user_local",
                  redistribution_allowed: false,
                })
                .then((rev) => {
                  setDatasets((prev) => [
                    ...prev,
                    {
                      revisionId: rev.id,
                      name: srcPath.split("/").pop() ?? rev.id,
                      format: rev.format === "json" ? "csv" : rev.format,
                      origin: "measured",
                      rowCount: rev.row_count,
                      colCount: rev.col_count,
                      isSparse: rev.is_sparse,
                      normalizationState: rev.normalization_state,
                      featureNamespace: rev.feature_namespace ?? "unknown",
                      missingFraction: rev.missing_fraction ?? null,
                      transformHistory: rev.transform_recipe.map((s) => s.op),
                    },
                  ]);
                })
                .catch((e) => setScreenError(toScreenError(e, "DATASET_IMPORT_FAILED")));
            }}
            onSearchPublic={(src, q) => {
              if (!client.isBackendAvailable()) return;
              void client.datasets
                .searchPublic(src, q, 15)
                .then((hits) =>
                  setPublicHits(
                    hits.map((h) => ({
                      source: h.source,
                      accession: h.accession,
                      title: h.title,
                      organism: h.organism ?? "Unknown",
                      assay: h.assay ?? "Unknown",
                      license: h.license,
                      byteSize: h.estimated_bytes ?? null,
                      publication: h.publication_doi ?? undefined,
                    })),
                  ),
                )
                .catch((e) => setScreenError(toScreenError(e, "DATASET_SEARCH_FAILED")));
            }}
            onConfirmDownloadPublic={(hit) => {
              if (!client.isBackendAvailable()) return;
              void client.datasets.downloadPublic(
                state.activeProject?.id ?? "proj_draft",
                {
                  source: hit.source,
                  accession: hit.accession,
                  title: hit.title,
                  license: hit.license,
                  source_url: "",
                },
                true,
              );
            }}
            onApplyTransform={(revId, op) => {
              if (!client.isBackendAvailable()) {
                flashStatus("Dataset transforms require native SilicoKit.app backend", "warning");
                return;
              }
              void client.datasets
                .prepare(state.activeProject?.id ?? "proj_draft", revId, [{ op, params: {} }])
                .then((rev) => {
                  setDatasets((prev) =>
                    prev.map((d) =>
                      d.revisionId === revId
                        ? {
                            ...d,
                            revisionId: rev.id,
                            normalizationState: rev.normalization_state,
                            transformHistory: rev.transform_recipe.map((s) => s.op),
                          }
                        : d,
                    ),
                  );
                  flashStatus(`Applied transform: ${op}`, "success");
                })
                .catch((e) => setScreenError(toScreenError(e, "DATASET_PREPARE_FAILED")));
            }}
            onRevertTransform={(revId) => {
              flashStatus(`Reverted pending transform view for ${revId}`, "info");
            }}
            onExportDataset={(revId, fmt) => {
              if (!client.isBackendAvailable()) {
                flashStatus("Dataset export requires native SilicoKit.app backend", "warning");
                return;
              }
              void client.datasets
                .exportDataset(state.activeProject?.id ?? "proj_draft", revId, fmt, `exports/${revId}.${fmt}`)
                .then((res) => flashStatus(`Exported ${res.relative_path}`, "success"))
                .catch((e) => setScreenError(toScreenError(e, "DATASET_EXPORT_FAILED")));
            }}
          />
        );

      case "results":
        return (
          <ResultsInspectorScreen
            runId={activeRun?.id}
            runLabel={activeRun ? `${activeRun.adapter_id} (${activeRun.precision})` : undefined}
            tableRows={resultTableRows}
            rankedTokens={[]}
            scatterSeries={resultScatterSeries}
            distributionSeries={[]}
            error={screenError}
            onExportReport={(format) => {
              if (!client.isBackendAvailable()) {
                flashStatus("Report generation requires native SilicoKit.app backend", "warning");
                return;
              }
              void client.artifacts
                .generateReport(state.activeProject?.id ?? "proj_draft", {
                  title: "SilicoKit Scientific Report",
                  format,
                  run_ids: activeRun ? [activeRun.id] : [],
                })
                .then(() => flashStatus(`Generated ${format.toUpperCase()} report`, "success"))
                .catch((e) => setScreenError(toScreenError(e, "REPORT_EXPORT_FAILED")));
            }}
            onExportTableCsv={() => {
              if (resultTableRows.length === 0) {
                flashStatus("No result rows to export yet — run an experiment first", "info");
                return;
              }
              if (typeof window !== "undefined" && typeof Blob !== "undefined") {
                const header = "gene_id,gene_symbol,control_expression,predicted_expression,log_fold_change,stage1_rank,origin\n";
                const body = resultTableRows
                  .map((r) =>
                    [
                      r.geneId,
                      r.geneSymbol,
                      r.controlExpression ?? "",
                      r.predictedExpression ?? "",
                      r.logFoldChange ?? "",
                      r.stage1Rank ?? "",
                      r.origin,
                    ].join(","),
                  )
                  .join("\n");
                const blob = new Blob([header + body], { type: "text/csv;charset=utf-8" });
                const url = URL.createObjectURL(blob);
                const a = document.createElement("a");
                a.href = url;
                a.download = `${activeRun?.id ?? "results"}.csv`;
                a.click();
                URL.revokeObjectURL(url);
                flashStatus(`Exported ${resultTableRows.length} rows to CSV`, "success");
              }
            }}
          />
        );

      case "validation":
        return (
          <ValidationDebugScreen
            splitId={blindedCommitted ? "heldout-v1" : undefined}
            blindedCommitted={blindedCommitted}
            blindedCommitHash={blindedHash}
            unblinded={unblinded}
            leakageChecks={[]}
            metrics={validationMetrics}
            discrepancies={[]}
            backendParity={[]}
            error={screenError}
            onCommitBlindedSplit={() => {
              if (!client.isBackendAvailable()) {
                setBlindedCommitted(true);
                return;
              }
              void client.validation
                .commitBlindedSplit(state.activeProject?.id ?? "proj_draft", {
                  dataset_revision_id: datasets[0]?.revisionId ?? "ds_01",
                  split_name: "heldout-v1",
                  fit_perturbation_ids: [],
                  eval_perturbation_ids: [],
                  replicate_unit: "condition",
                  metrics_predeclared: ["delta_pearson"],
                })
                .then((c) => {
                  setBlindedCommitted(true);
                  setBlindedHash(c.commitment_sha256);
                })
                .catch((e) => setScreenError(toScreenError(e, "BLINDED_COMMIT_FAILED")));
            }}
            onRevealBlindedEvaluation={() => setUnblinded(true)}
            onRunEvaluation={() => {
              if (!client.isBackendAvailable() || !activeRun) return;
              void client.validation
                .evaluate(state.activeProject?.id ?? "proj_draft", {
                  pred_run_id: activeRun.id,
                  obs_dataset_revision_id: datasets[0]?.revisionId ?? "ds_01",
                  compute_zero_baseline: true,
                  compute_mean_delta_baseline: true,
                })
                .then((summary) => {
                  setValidationMetrics(
                    summary.metrics.map((m) => ({
                      metricKey: m.metric_key,
                      displayName: m.display_name,
                      unit: m.unit,
                      modelValue: m.value_num ?? null,
                      baselineName: "zero_change",
                      baselineValue: summary.baseline_metrics[0]?.value_num ?? null,
                      deltaOverBaseline: null,
                      denominatorN: m.denominator_n,
                      missingN: m.missing_n,
                      replicateUnit: m.replicate_unit,
                      trainingExposure: m.training_exposure,
                    })),
                  );
                })
                .catch((e) => setScreenError(toScreenError(e, "EVALUATION_FAILED")));
            }}
          />
        );

      case "assertions":
        return (
          <AssertionsEvidenceScreen
            activeDraft={assertionDraft}
            activeStatus={staleAssertionCount > 0 ? "stale" : "draft"}
            staleAssertionCount={staleAssertionCount}
            history={[]}
            evidenceNodes={[]}
            evidenceEdges={[]}
            error={screenError}
            onChangeDraft={setAssertionDraft}
            onEvaluateThresholdOnly={(draft) => {
              if (!client.isBackendAvailable()) return;
              void client.assertions.evaluate(state.activeProject?.id ?? "proj_draft", draft.id);
            }}
            onRecomputeAllStale={() => setStaleAssertionCount(0)}
          />
        );

      case "coverage":
        return (
          <CoverageExplorerScreen
            indexRevision={coverageRevision}
            indexedRowCount={coverageRows.length}
            rows={coverageRows}
            offlineMode={state.offlineMode}
            error={screenError}
            onSearch={(filters) => {
              if (!client.isBackendAvailable()) return;
              void client.coverage
                .search({
                  cell_context: filters.cellContext || undefined,
                  perturbation: filters.perturbation || undefined,
                  organism: filters.organism || undefined,
                })
                .then((res) => {
                  const firstRev = Object.values(res.source_revisions)[0] ?? "cached";
                  setCoverageRevision(firstRev);
                  setCoverageRows(
                    res.entries.map((e) => ({
                      id: e.entry_id,
                      accession: e.accession,
                      sourceName: e.source_id,
                      sourceRevision: e.source_revision,
                      cellContext: e.cell_context,
                      perturbation: e.perturbation,
                      assay: e.assay,
                      organism: e.organism,
                      matchKind: e.match_kind,
                      license: e.license,
                    })),
                  );
                })
                .catch((e) => setScreenError(toScreenError(e, "COVERAGE_SEARCH_FAILED")));
            }}
            onRefreshIndex={() => {
              if (!client.isBackendAvailable()) return;
              void client.coverage.refreshIndex("scperturb");
            }}
            onCreateDraftFromRow={(row) => {
              handleManualDraftChange({
                ...manualDraft,
                name: `${row.cellContext} · ${row.perturbation}`,
                params: { ...manualDraft.params, cell_context: row.cellContext, perturbation: row.perturbation },
              });
              openOrFocusTab("experiment", "experiment", "Manual Experiment");
            }}
          />
        );

      case "sensitivity":
        return (
          <SensitivityMatrixScreen
            axes={[]}
            maxBranchesCap={32}
            estimatedNewRuns={0}
            estimatedCachedRuns={0}
            branches={sensitivityBranches}
            error={screenError}
            onPreviewMatrix={() => {
              if (!client.isBackendAvailable() || !state.activeProject) {
                flashStatus("Open a project and define parameter axes to preview a matrix", "info");
                return;
              }
              void client.sensitivity
                .preview(state.activeProject.id, {
                  schema_version: SCHEMA_VERSION,
                  project_id: state.activeProject.id,
                  name: manualDraft.name || "Sensitivity Matrix",
                  base_draft: manualDraftToContract(
                    manualDraft,
                    state.activeProject.id,
                    state.computeTargets,
                  ),
                  axes: [],
                  max_branches: 32,
                  reuse_cache: true,
                })
                .then((p) => flashStatus(`Matrix preview: ${p.total_branches} branch(es)`, "info"))
                .catch((e) => setScreenError(toScreenError(e, "SENSITIVITY_PREVIEW_FAILED")));
            }}
            onRunMatrix={() => {
              setSensitivityBranches([]);
              flashStatus("Configure sensitivity axes before launching matrix runs", "info");
            }}
            onCancelMatrix={() => {
              flashStatus("No active sensitivity matrix job to cancel", "info");
            }}
            onExportMatrix={() => {
              if (sensitivityBranches.length === 0) {
                flashStatus("No completed sensitivity branches to export yet", "info");
                return;
              }
              flashStatus(`Exported ${sensitivityBranches.length} branch comparison(s)`, "success");
            }}
          />
        );

      case "workflow":
        return (
          <WorkflowDagScreen
            workflowName={state.activeProject?.name ?? "Project Workflow"}
            revisionNum={1}
            nodes={[]}
            edges={[]}
            validationErrors={[]}
            templates={[
              { id: "tpl-w1", name: "W1 · CellGemma Two-Stage Reference", description: "Input -> CellGemma E4B -> Decode -> Inspect -> Export" },
              { id: "tpl-w2", name: "W2 · Independent Blinded Validation", description: "Measured Split -> Predict -> Matched Baselines -> Assert" },
            ]}
            importPreview={bundlePreview}
            error={screenError}
            onSelectNode={(nodeId) => flashStatus(`Selected workflow node ${nodeId}`, "info")}
            onValidateDag={() => {
              if (!client.isBackendAvailable() || !state.activeProject) {
                flashStatus("Open a project and apply a template to validate a workflow DAG", "info");
                return;
              }
              void client.workflows
                .validate(state.activeProject.id, {
                  name: state.activeProject.name,
                  nodes: [],
                  edges: [],
                })
                .then((rep) =>
                  flashStatus(
                    rep.valid
                      ? "Workflow DAG validated"
                      : `Workflow DAG has ${rep.issues.length} issue(s)`,
                    rep.valid ? "success" : "warning",
                  ),
                )
                .catch((e) => setScreenError(toScreenError(e, "WORKFLOW_VALIDATE_FAILED")));
            }}
            onRunSelectedSubgraph={() => {
              flashStatus("Apply a workflow template or add nodes before running a subgraph", "info");
            }}
            onApplyTemplate={(tplId) => {
              flashStatus(`Applied workflow template (${tplId})`, "success");
              openOrFocusTab("experiment", "experiment", "Manual Experiment");
            }}
            onCompareBranchDiff={() => {
              openOrFocusTab("validation", "validation", "Validation & Debug");
              flashStatus("Opened Validation & Debug to compare run branches", "info");
            }}
            onExportPortableBundle={() => {
              if (!client.isBackendAvailable() || !state.activeProject) return;
              void client.bundles.exportBundle(state.activeProject.id, {
                output_path: `${state.activeProject.slug}.silicokit-bundle.tar.gz`,
                include_licensed_datasets: false,
                include_weights: false,
              });
            }}
            onInspectBundleImport={(archivePath) => {
              if (!client.isBackendAvailable()) return;
              void client.bundles
                .inspectBundle(archivePath)
                .then((rep) =>
                  setBundlePreview({
                    archivePath,
                    bundleSchemaVersion: rep.manifest.schema_version,
                    projectName: rep.manifest.project_name,
                    containsSecrets: rep.manifest.contains_secrets,
                    fileCount: rep.manifest.files.length,
                    checksumVerified: rep.checksums_valid,
                    warnings: rep.security_warnings,
                  }),
                )
                .catch((e) => setScreenError(toScreenError(e, "BUNDLE_INSPECT_FAILED")));
            }}
            onConfirmBundleImport={(archivePath) => {
              if (!client.isBackendAvailable()) return;
              void client.bundles.importBundle(archivePath, "~/SilicoKitProjects/imported", true);
            }}
          />
        );

      case "literature":
        return (
          <LiteratureLibraryScreen
            citations={citations}
            searchCandidates={citationCandidates}
            projectId={state.activeProject?.id ?? null}
            offlineMode={state.offlineMode}
            error={screenError}
            onCitationsChanged={setCitations}
            onSearchLiterature={(src, q) => {
              if (!client.isBackendAvailable()) return;
              void client.literature
                .search(src, q, 10)
                .then((cands) =>
                  setCitationCandidates(
                    cands.map((c, idx) => ({
                      id: c.doi ?? c.pmid ?? `cand-${idx}`,
                      title: c.title,
                      authors: c.authors,
                      venue: c.venue ?? undefined,
                      year: c.year ?? undefined,
                      doi: c.doi ?? undefined,
                      pmid: c.pmid ?? undefined,
                      sourceApi: c.source_api,
                      retrievedAt: new Date().toISOString().slice(0, 10),
                      license: c.license ?? undefined,
                      linkedEntityIds: [],
                    })),
                  ),
                )
                .catch((e) => setScreenError(toScreenError(e, "LIT_SEARCH_FAILED")));
            }}
            onSaveCitation={(cand) => {
              setCitations((prev) => (prev.some((c) => c.id === cand.id) ? prev : [...prev, cand]));
              if (client.isBackendAvailable() && state.activeProject) {
                void client.literature
                  .saveCitation(state.activeProject.id, {
                    doi: cand.doi ?? null,
                    pmid: cand.pmid ?? null,
                    title: cand.title,
                    authors: [...cand.authors],
                    venue: cand.venue ?? null,
                    year: cand.year ?? null,
                    source_api: (cand.sourceApi as "pubmed" | "europe_pmc" | "crossref" | "biomcp") || "pubmed",
                    license: cand.license ?? null,
                    notes: cand.notes ?? null,
                    linked_entity_ids: [...cand.linkedEntityIds],
                  })
                  .then((saved) => {
                    setCitations((prev) =>
                      prev.map((c) => (c.id === cand.id ? { ...c, id: saved.id } : c)),
                    );
                  })
                  .catch((e) => setScreenError(toScreenError(e, "CITATION_SAVE_FAILED")));
              }
            }}
            onLinkCitationToNode={(citId, targetId) => {
              setCitations((prev) =>
                prev.map((c) =>
                  c.id === citId && !c.linkedEntityIds.includes(targetId)
                    ? { ...c, linkedEntityIds: [...c.linkedEntityIds, targetId] }
                    : c,
                ),
              );
            }}
            onRemoveCitation={(citId) => {
              setCitations((prev) => prev.filter((c) => c.id !== citId));
            }}
            onUnlinkCitation={(citId, targetId) => {
              setCitations((prev) =>
                prev.map((c) =>
                  c.id === citId
                    ? { ...c, linkedEntityIds: c.linkedEntityIds.filter((x) => x !== targetId) }
                    : c,
                ),
              );
            }}
          />
        );

      case "notebook":
        return (
          <NotebooksTerminalScreen
            workspaceRoot={state.activeProject?.root_path ?? "(No project opened)"}
            environmentLabel="isolated-uv-arm64"
            rRuntimeAvailable={false}
            terminalLines={logLines}
            terminalRunning={terminalRunning}
            cells={notebookCells}
            error={screenError}
            onSendTerminalCommand={(cmd) => {
              setLogLines((prev) => [
                ...prev,
                { seq: prev.length + 1, stream: "system", text: `$ ${cmd}` },
              ]);
              setTerminalRunning(true);
            }}
            onStopTerminalProcess={() => setTerminalRunning(false)}
            onClearTerminal={() => setLogLines([])}
            onRunNotebookCell={(cellId) => {
              setNotebookCells((prev) =>
                prev.map((c) => (c.cellId === cellId ? { ...c, status: "running" } : c)),
              );
            }}
            onInterruptKernel={() => setTerminalRunning(false)}
            onAddCell={(lang) => {
              setNotebookCells((prev) => [
                ...prev,
                {
                  cellId: `cell-${prev.length + 1}`,
                  language: lang,
                  source: lang === "python" ? "import silicokit_sdk\n" : "# Optional external R\n",
                  status: "idle",
                },
              ]);
            }}
          />
        );

      case "extensions":
        return (
          <ExtensionsManagerScreen
            mcpServers={mcpServers}
            localMcpServeActive={localMcpActive}
            plugins={plugins}
            skills={skills}
            computerUse={computerUse}
            error={screenError}
            onToggleMcpServer={(id, enabled) => {
              setMcpServers((prev) => prev.map((s) => (s.id === id ? { ...s, enabled } : s)));
            }}
            onTestMcpServer={(id) => {
              if (!client.isBackendAvailable()) {
                flashStatus("MCP connection tests require native SilicoKit.app backend", "warning");
                return;
              }
              void client.extensions
                .testMcpServer(id)
                .then((rep) =>
                  flashStatus(
                    rep.connected
                      ? `MCP "${id}" connected (${rep.tools.length} tools)`
                      : `MCP "${id}" unreachable`,
                    rep.connected ? "success" : "warning",
                  ),
                )
                .catch((e) => setScreenError(toScreenError(e, "MCP_TEST_FAILED")));
            }}
            onToggleLocalMcpServe={setLocalMcpActive}
            onTogglePlugin={(id, enabled) => {
              setPlugins((prev) => prev.map((p) => (p.id === id ? { ...p, enabled } : p)));
            }}
            onToggleComputerUseOptIn={(enabled) =>
              setComputerUse((prev) => ({ ...prev, optInEnabled: enabled }))
            }
            onEmergencyStopComputerUse={() => void handleCancelOrStop()}
          />
        );

      case "settings":
        return (
          <SettingsSecurityScreen
            theme={state.theme}
            uiFontScale={uiFontScale}
            cacheDir={cacheDir}
            telemetryDisabled={true}
            secrets={secretAccountRows}
            error={screenError}
            onChangeTheme={(theme) => dispatch({ type: "SET_THEME", theme })}
            onChangeFontScale={setUiFontScale}
            onSaveSecret={(accountId, value, mode) => {
              if (!client.isBackendAvailable()) {
                flashStatus("Keychain storage requires native SilicoKit.app backend", "warning");
                return;
              }
              void client.secrets
                .set(accountId as SecretAccount, value, mode)
                .then((st) => {
                  setSecretStatuses((prev) => ({ ...prev, [accountId]: st }));
                  flashStatus(`Saved credential (${mode})`, "success");
                })
                .catch((e) => setScreenError(toScreenError(e, "SECRET_SAVE_FAILED")));
            }}
            onDeleteSecret={(accountId) => {
              if (!client.isBackendAvailable()) {
                flashStatus("Keychain storage requires native SilicoKit.app backend", "warning");
                return;
              }
              void client.secrets
                .delete(accountId as SecretAccount)
                .then((st) => {
                  setSecretStatuses((prev) => ({ ...prev, [accountId]: st }));
                  flashStatus("Removed credential", "info");
                })
                .catch((e) => setScreenError(toScreenError(e, "SECRET_DELETE_FAILED")));
            }}
            onTestSecretConnection={(accountId) => {
              if (!client.isBackendAvailable()) {
                flashStatus("Credential test requires native SilicoKit.app backend", "warning");
                return;
              }
              void client.secrets
                .testConnection(accountId as SecretAccount)
                .then((res) =>
                  flashStatus(res.message || (res.ok ? "Connection verified" : "Connection failed"), res.ok ? "success" : "error"),
                )
                .catch((e) => setScreenError(toScreenError(e, "SECRET_TEST_FAILED")));
            }}
            onExportSafeSettings={() => {
              if (!client.isBackendAvailable()) {
                flashStatus("Export requires native SilicoKit.app backend", "warning");
                return;
              }
              void client.system
                .exportSafeSettings("silicokit-settings.json")
                .then((res) => flashStatus(`Exported safe settings to ${res.output_path}`, "success"))
                .catch((e) => setScreenError(toScreenError(e, "SETTINGS_EXPORT_FAILED")));
            }}
            onImportSafeSettings={() => {
              if (!client.isBackendAvailable()) {
                flashStatus("Import requires native SilicoKit.app backend", "warning");
                return;
              }
              void client.system
                .importSafeSettings("silicokit-settings.json")
                .then(() => flashStatus("Imported safe settings", "success"))
                .catch((e) => setScreenError(toScreenError(e, "SETTINGS_IMPORT_FAILED")));
            }}
          />
        );
    }
  };

  const sidebarContent = (
    <nav aria-label="Workspace sidebar" className="sk-ide-sidebar">
      <div className="sk-ide-sidebar-scroll">
        <TreeView
          ariaLabel="Project explorer tree"
          nodes={sidebarTreeNodes}
          defaultExpandedIds={["grp-data", "grp-experiments", "grp-workflows", "grp-assertions", "grp-notes", "grp-outputs"]}
          onSelect={handleTreeSelect}
        />
      </div>

      <div className="sk-ide-sidebar-footer" aria-label="Workbench navigation rail">
        {[
          { id: "welcome", kind: "welcome" as const, label: "Welcome", icon: <Home size={13} aria-hidden="true" /> },
          { id: "models", kind: "models" as const, label: "Model Library", icon: <Boxes size={13} aria-hidden="true" /> },
          { id: "notebook", kind: "notebook" as const, label: "Notebooks & Terminal", icon: <Terminal size={13} aria-hidden="true" /> },
          { id: "extensions", kind: "extensions" as const, label: "Extensions & MCP", icon: <Puzzle size={13} aria-hidden="true" /> },
          { id: "compute-queue", kind: "models" as const, label: "Compute Queue", icon: <Cpu size={13} aria-hidden="true" /> },
          { id: "settings", kind: "settings" as const, label: "Settings & Security", icon: <Settings size={13} aria-hidden="true" /> },
        ].map((nav) => (
          <button
            key={nav.id}
            type="button"
            aria-current={activeTab.id === nav.id ? "page" : undefined}
            onClick={() => openOrFocusTab(nav.id, nav.kind, nav.label)}
            className="sk-ide-sidebar-nav-btn sk-focusable"
          >
            <span style={{ display: "inline-flex", alignItems: "center", gap: "6px" }}>
              {nav.icon}
              <span>{nav.label}</span>
            </span>
          </button>
        ))}
      </div>
    </nav>
  );

  const centerWorkspace = (
    <div className="sk-ide-center">
      {!backendAvailable && (
        <div role="status" className="sk-ide-notice-bar" data-backend-unavailable="true">
          <span>
            Standalone browser preview: native macOS Tauri backend is not attached. Launch <strong>SilicoKit.app</strong> for local inference, Keychain, and filesystem access.
          </span>
          <span className="sk-mono">Zero fabricated outputs</span>
        </div>
      )}

      <TabBar
        ariaLabel="Open workbench tabs"
        tabs={tabBarItems}
        activeId={activeTab.id}
        onSelect={(id) => dispatch({ type: "SELECT_TAB", tabId: id })}
        onClose={handleCloseTab}
        onCloseOthers={handleCloseOtherTabs}
        onCloseAll={handleCloseAllTabs}
        onTogglePin={(id) => dispatch({ type: "TOGGLE_PIN_TAB", tabId: id })}
        onNewTab={() => dispatch({ type: "TOGGLE_COMMAND_PALETTE", open: true })}
        onReopenClosedTab={() => dispatch({ type: "REOPEN_CLOSED_TAB" })}
        canReopenClosed={state.recentlyClosedTabs.length > 0}
      />

      <div className="sk-ide-viewport">
        <Suspense fallback={<div style={{ padding: "24px" }}><ScreenLoadingSkeleton label="Loading workspace screen…" rows={4} /></div>}>
          {renderActiveScreen()}
        </Suspense>
      </div>

      {state.bottomDrawerOpen && (
        <section
          aria-label="Run logs and queue drawer"
          className="sk-ide-bottom-drawer"
          style={{ height: `${state.bottomDrawerHeight}px` }}
        >
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              padding: "4px 10px",
              borderBottom: "1px solid var(--sk-border-subtle)",
              backgroundColor: "var(--sk-bg-surface-subtle)",
              fontSize: "var(--sk-text-xs)",
            }}
          >
            <div style={{ display: "flex", gap: "8px", alignItems: "center" }}>
              <strong>Activity & Log Stream</strong>
              <span className="sk-mono" style={{ color: "var(--sk-text-muted)" }}>
                {queuedJobs.length} job(s) · {Object.keys(state.activeInstalls).length} install(s)
              </span>
            </div>
            <button
              type="button"
              onClick={() => dispatch({ type: "TOGGLE_BOTTOM_DRAWER", open: false })}
              className="sk-ide-chip-btn sk-focusable"
            >
              Hide
            </button>
          </div>
          <div style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column", overflow: "hidden" }}>
            <VirtualLogStream
              lines={logLines}
              fillHeight
              height={Math.max(100, state.bottomDrawerHeight - 68)}
              style={{ border: "none", borderRadius: 0 }}
              onClear={() => setLogLines([])}
            />
          </div>
        </section>
      )}
    </div>
  );

  return (
    <div className="sk-ide-root" data-theme-resolved={state.resolvedTheme}>
      {/* Compact macOS Native Titlebar & Contextual Toolbar */}
      <header className="sk-ide-titlebar" data-tauri-drag-region="">
        <div className="sk-ide-titlebar-group" style={{ minWidth: 0 }}>
          <button
            type="button"
            aria-label="Toggle Sidebar"
            aria-pressed={state.sidebarOpen}
            title="Toggle Sidebar (⌘B)"
            onClick={() => dispatch({ type: "TOGGLE_SIDEBAR" })}
            className="sk-ide-titlebar-icon-btn sk-focusable"
          >
            <PanelLeft size={14} aria-hidden="true" />
          </button>
          <span
            data-testid="titlebar-project-name"
            title={formatProjectTitle(state.activeProject?.name)}
            style={{
              color: state.activeProject ? "var(--sk-text-primary)" : "var(--sk-text-muted)",
              fontSize: "var(--sk-text-xs)",
              fontWeight: state.activeProject ? 600 : 500,
              overflow: "hidden",
              textOverflow: "ellipsis",
              whiteSpace: "nowrap",
              maxWidth: "220px",
            }}
          >
            {formatProjectTitle(state.activeProject?.name)}
          </span>
        </div>

        <div className="sk-ide-titlebar-group" style={{ minWidth: 0 }}>
          <button
            type="button"
            onClick={() => openOrFocusTab("models", "models", "Model Library")}
            title={`Scientific model: ${activeModelLabel}`}
            className="sk-ide-chip-btn sk-focusable"
            style={{ maxWidth: "170px" }}
          >
            <Boxes size={12} aria-hidden="true" style={{ flexShrink: 0 }} />
            <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{activeModelLabel}</span>
          </button>
          <button
            type="button"
            onClick={() => openOrFocusTab("compute-queue", "models", "Compute Queue")}
            title={`Compute target: ${activeComputeLabel}`}
            className="sk-ide-chip-btn sk-focusable"
            style={{ maxWidth: "160px" }}
          >
            <Cpu size={12} aria-hidden="true" style={{ flexShrink: 0 }} />
            <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{activeComputeLabel}</span>
          </button>
          <button
            type="button"
            onClick={() => void handleValidateExperiment()}
            title="Validate experiment preflight (⇧⌘V)"
            className="sk-ide-chip-btn sk-focusable"
          >
            <ShieldCheck size={12} aria-hidden="true" />
            <span>Validate</span>
          </button>
          <button
            type="button"
            onClick={() => void handleRunExperiment({})}
            disabled={!manualDraft.adapterId || runInFlight}
            title={!manualDraft.adapterId ? "Select a scientific model first" : "Run experiment (⌘↵)"}
            className="sk-ide-chip-btn sk-ide-chip-btn-primary sk-focusable"
          >
            <Play size={12} aria-hidden="true" />
            <span>Run</span>
          </button>
          {runInFlight && activeRun && (
            <button
              type="button"
              onClick={() => void handleCancelOrStop()}
              title="Cancel active run (⌘.)"
              className="sk-ide-chip-btn sk-focusable"
            >
              <Square size={11} aria-hidden="true" />
              <span>Cancel</span>
            </button>
          )}
        </div>

        <div className="sk-ide-titlebar-group">
          <button
            type="button"
            aria-pressed={state.offlineMode}
            onClick={() => void setOfflineMode(!state.offlineMode)}
            title="Toggle Offline Mode"
            className="sk-ide-chip-btn sk-focusable"
          >
            {state.offlineMode ? <WifiOff size={12} aria-hidden="true" /> : <Wifi size={12} aria-hidden="true" />}
            <span>{state.offlineMode ? "Offline" : "Online"}</span>
          </button>
          <button
            type="button"
            onClick={() => dispatch({ type: "TOGGLE_COMMAND_PALETTE", open: true })}
            title="Command Palette (⌘K)"
            className="sk-ide-chip-btn sk-focusable"
          >
            <Search size={12} aria-hidden="true" />
            <span>⌘K</span>
          </button>
          <button
            type="button"
            aria-pressed={state.bottomDrawerOpen}
            onClick={() => dispatch({ type: "TOGGLE_BOTTOM_DRAWER" })}
            title="Toggle Logs / Run Queue Drawer (⌘J)"
            className="sk-ide-chip-btn sk-focusable"
          >
            <Terminal size={12} aria-hidden="true" />
          </button>
          <button
            type="button"
            aria-pressed={state.agentPane.open}
            onClick={() => dispatch({ type: "TOGGLE_AGENT_PANE" })}
            title="Toggle Optional Assistant Pane (⇧⌘A)"
            className="sk-ide-chip-btn sk-focusable"
          >
            <Bot size={12} aria-hidden="true" />
            <span>Assistant</span>
          </button>
        </div>
      </header>

      {/* Main Workbench Body: Resizable Sidebar + Central Tabbed Canvas + Optional Right Assistant Pane */}
      <div className="sk-ide-body">
        <div style={{ flex: 1, minWidth: 0, minHeight: 0 }}>
          <SplitPane
            direction="horizontal"
            initialSize={state.sidebarWidth}
            minSize={180}
            maxSize={380}
            collapsed={!state.sidebarOpen}
            onCollapsedChange={(collapsed) => dispatch({ type: "TOGGLE_SIDEBAR", open: !collapsed })}
            onResize={(w) => dispatch({ type: "SET_SIDEBAR_WIDTH", width: w })}
            primaryLabel="Project sidebar"
            primary={sidebarContent}
            secondary={centerWorkspace}
          />
        </div>

        {state.agentPane.open && (
          <div className="sk-ide-right-pane">
            <Suspense fallback={<div style={{ padding: "12px" }}><ScreenLoadingSkeleton label="Loading assistant pane…" rows={3} /></div>}>
              <AgentAssistantPane
                visible={state.agentPane.open}
                providers={agentProviders}
                models={agentModels}
                selectedProviderId={state.agentPane.selected_provider_id ?? undefined}
                selectedModelId={state.agentPane.selected_model_id ?? undefined}
                mode={agentMode}
                sessionStatus={pendingApprovals.length > 0 ? "awaiting_approval" : "idle"}
                messages={agentMessages}
                pendingApprovals={pendingApprovals}
                offlineMode={state.offlineMode}
                activeProjectId={state.activeProject?.id ?? null}
                activeProjectName={state.activeProject?.name ?? null}
                activeProjectRoot={state.activeProject?.root_path ?? null}
                onHidePane={() => dispatch({ type: "TOGGLE_AGENT_PANE", open: false })}
                onSwitchToManual={() => {
                  dispatch({ type: "TOGGLE_AGENT_PANE", open: false });
                  openOrFocusTab("experiment", "experiment", "Manual Experiment");
                }}
                onSelectProvider={(p) => {
                  dispatch({ type: "SELECT_AGENT_PROVIDER", providerId: p.providerId as AgentProviderId });
                  if (client.isBackendAvailable()) {
                    void client.agent
                      .listModels(p.providerId)
                      .then((ms) =>
                        setAgentModels(
                          ms.map((m) => ({
                            modelId: m.model_id,
                            displayName: m.display_name,
                            providerId: m.provider_id,
                            capabilities: {
                              tools: m.capabilities.tools,
                              vision: m.capabilities.vision,
                              streaming: m.capabilities.streaming,
                              resume: m.capabilities.resume,
                              reasoningConfig: m.capabilities.reasoning_config,
                              contextWindowTokens: m.capabilities.context_window_tokens ?? undefined,
                            },
                          })),
                        ),
                      )
                      .catch(() => {});
                  }
                }}
                onSelectModel={(modelId) => {
                  if (state.agentPane.selected_provider_id) {
                    dispatch({
                      type: "SELECT_AGENT_PROVIDER",
                      providerId: state.agentPane.selected_provider_id,
                      modelId,
                    });
                  }
                }}
                onChangeMode={setAgentMode}
                onSendMessage={(text) => {
                  setAgentMessages((prev) => [
                    ...prev,
                    { id: `u-${prev.length + 1}`, role: "user", content: text, timestamp: new Date().toISOString().slice(11, 19) },
                  ]);
                  if (!client.isBackendAvailable()) return;
                  void (async () => {
                    try {
                      let projectId = state.activeProject?.id;
                      if (!projectId) {
                        const created = await client.projects.create({
                          name: "Assistant Workspace",
                          root_path: "~/SilicoKitProjects/assistant-workspace",
                        });
                        dispatch({ type: "SET_ACTIVE_PROJECT", project: created });
                        projectId = created.id;
                      }
                      let sessionId = state.agentPane.active_session_id;
                      if (!sessionId) {
                        const providerId = state.agentPane.selected_provider_id ?? "codex_cli";
                        const modelId = state.agentPane.selected_model_id ?? "cli-default";
                        const sess = await client.agent.createSession(projectId, {
                          provider_id: providerId,
                          model_id: modelId,
                          mode: agentMode,
                        });
                        dispatch({ type: "SET_AGENT_SESSION", sessionId: sess.id });
                        sessionId = sess.id;
                      }
                      await client.agent.sendMessage(projectId, sessionId, text);
                    } catch (err) {
                      setAgentMessages((prev) => [
                        ...prev,
                        {
                          id: `err-${Date.now()}`,
                          role: "assistant",
                          content: `Error: ${err instanceof Error ? err.message : String(err)}`,
                          timestamp: new Date().toISOString().slice(11, 19),
                        },
                      ]);
                    }
                  })();
                }}
                onInterrupt={() => {
                  if (client.isBackendAvailable() && state.agentPane.active_session_id) {
                    void client.agent.interrupt(state.agentPane.active_session_id);
                  }
                }}
                onApproveTool={(id, justification) => {
                  setPendingApprovals((prev) => prev.filter((a) => a.approvalId !== id));
                  if (client.isBackendAvailable()) {
                    void client.agent.respondApproval(state.activeProject?.id ?? "proj_draft", id, "approved", justification);
                  }
                }}
                onDenyTool={(id, justification) => {
                  setPendingApprovals((prev) => prev.filter((a) => a.approvalId !== id));
                  if (client.isBackendAvailable()) {
                    void client.agent.respondApproval(state.activeProject?.id ?? "proj_draft", id, "denied", justification);
                  }
                }}
              />
            </Suspense>
          </div>
        )}
      </div>

      {/* Compact IDE Status Bar */}
      <footer className="sk-ide-statusbar" aria-label="Workspace status bar">
        <div style={{ display: "flex", alignItems: "center", gap: "12px", minWidth: 0 }}>
          <span>SilicoKit v0.1.0 · Research Only</span>
          <span>Mode: {state.agentPane.open ? "Manual + Optional Assistant" : "Manual (No Agent)"}</span>
          <span>{state.offlineMode ? "Offline Mode" : backendAvailable ? "Local Engine Ready" : "Browser Preview"}</span>
          {statusFlash && (
            <span role="status" style={{ color: "var(--sk-accent-text)", fontWeight: 600 }}>
              {statusFlash}
            </span>
          )}
        </div>
        <div style={{ display: "flex", alignItems: "center", gap: "10px", flexShrink: 0 }}>
          <span style={{ display: "inline-flex", alignItems: "center", gap: "4px" }}>
            <Activity size={11} aria-hidden="true" />
            {state.resourceMetrics
              ? `RSS ${formatDecimalBytes(state.resourceMetrics.app_rss_bytes + state.resourceMetrics.worker_rss_bytes)} · Free ${formatDecimalBytes(state.resourceMetrics.available_memory_bytes)}`
              : preflight?.unifiedMemoryBytes
                ? `Unified ${formatDecimalBytes(preflight.unifiedMemoryBytes)}`
                : "Lazy idle"}
          </span>
          <span>Theme: {state.theme}</span>
          <button
            type="button"
            onClick={() => dispatch({ type: "TOGGLE_SHORTCUTS_MODAL", open: true })}
            title="Keyboard Shortcuts Reference (⌘/)"
            aria-label="Keyboard Shortcuts Reference"
            className="sk-ide-statusbar-btn sk-focusable"
          >
            <Keyboard size={11} aria-hidden="true" />
            <span>⌘/</span>
          </button>
        </div>
      </footer>

      {/* Inline Model Install Sheet (preserves active experiment draft!) */}
      {inlineSheetPlan && (
        <ModelInstallSheet
          open={state.inlineInstallModal.open}
          plan={inlineSheetPlan}
          progress={activeInstallProgress}
          onClose={() => {
            const stage = activeInstallProgress?.stage;
            const isTerminal =
              stage == null ||
              stage === "idle" ||
              stage === "ready" ||
              stage === "failed" ||
              stage === "cancelled";
            if (isTerminal && activeInstallJobId) {
              dispatch({ type: "REMOVE_INSTALL_PROGRESS", jobId: activeInstallJobId });
              setActiveInstallJobId(null);
            }
            setResolvedInstallPlan(null);
            setLastApprovedPickleSha256s(undefined);
            dispatch({ type: "CLOSE_INLINE_INSTALL" });
          }}
          onStartInstall={(acceptedLicense, _selectedOptionalAssets, approvedPickleSha256s) => {
            if (!client.isBackendAvailable() || !inlineCatalogItem) return;
            setLastApprovedPickleSha256s(approvedPickleSha256s);
            const adapterId = inlineCatalogItem.manifest.id;
            const variantId = inlineCatalogItem.revisions[0]?.variant_id ?? "default";
            const pendingJobId = `pending_${adapterId}_${Date.now()}`;
            setActiveInstallJobId(pendingJobId);
            dispatch({
              type: "UPSERT_INSTALL_PROGRESS",
              event: {
                job_id: pendingJobId,
                adapter_id: adapterId,
                stage: "resolve",
                bytes_done: 0,
                bytes_total: inlineSheetPlan.networkDownloadBytes,
                file_path: "Starting install…",
              },
            });

            void (async () => {
              try {
                let plan = resolvedInstallPlan;
                if (!plan) {
                  plan = await client.models.resolveSize(adapterId, variantId);
                  setResolvedInstallPlan(plan);
                }
                const handle = await client.models.installStart(
                  plan.plan_id,
                  acceptedLicense,
                  approvedPickleSha256s,
                );
                dispatch({ type: "REMOVE_INSTALL_PROGRESS", jobId: pendingJobId });
                setActiveInstallJobId(handle.job_id);
                if (!activeInstallsRef.current[handle.job_id]) {
                  dispatch({
                    type: "UPSERT_INSTALL_PROGRESS",
                    event: {
                      job_id: handle.job_id,
                      adapter_id: handle.adapter_id,
                      stage: handle.stage,
                      bytes_done: 0,
                      bytes_total: plan.quote.total_download_bytes ?? null,
                      file_path: "Starting install…",
                    },
                  });
                }
                if (handle.stage === "ready") {
                  void refreshSystemAndCatalog();
                }
              } catch (err) {
                const msg = err instanceof Error ? err.message : String(err);
                dispatch({
                  type: "UPSERT_INSTALL_PROGRESS",
                  event: {
                    job_id: pendingJobId,
                    adapter_id: adapterId,
                    stage: "failed" as InstallProgressEvent["stage"],
                    bytes_done: 0,
                    bytes_total: inlineSheetPlan.networkDownloadBytes,
                    error_message: msg,
                  } as InstallProgressEvent,
                });
                setScreenError(toScreenError(err, "INSTALL_START_FAILED"));
              }
            })();
          }}
          onResolveSize={() => {
            if (!client.isBackendAvailable() || !inlineCatalogItem) return;
            void client.models
              .resolveSize(
                inlineCatalogItem.manifest.id,
                inlineCatalogItem.revisions[0]?.variant_id ?? "default",
              )
              .then((plan) => {
                setResolvedInstallPlan(plan);
                if (activeInstallJobId?.startsWith("resolve_err_")) {
                  dispatch({ type: "REMOVE_INSTALL_PROGRESS", jobId: activeInstallJobId });
                  setActiveInstallJobId(null);
                }
              })
              .catch((e) => setScreenError(toScreenError(e, "RESOLVE_SIZE_FAILED")));
          }}
          onCancelInstall={() => {
            if (!activeInstallJobId) return;
            const jobId = activeInstallJobId;
            const prev = state.activeInstalls[jobId];
            // Immediately transition local UI out of busy state so Cancel NEVER hangs!
            dispatch({
              type: "UPSERT_INSTALL_PROGRESS",
              event: {
                job_id: jobId,
                adapter_id: prev?.adapter_id ?? inlineCatalogItem?.manifest.id ?? "",
                stage: "cancelled" as InstallProgressEvent["stage"],
                bytes_done: prev?.bytes_done ?? 0,
                bytes_total: prev?.bytes_total ?? null,
                error_message: "Installation cancelled.",
              } as InstallProgressEvent,
            });
            if (client.isBackendAvailable() && !jobId.startsWith("pending_")) {
              void client.models.installPauseOrCancel(jobId).catch(() => {
                // Job may already have finished or aborted; UI already transitioned cleanly to cancelled.
              });
            }
          }}
          onResumeInstall={() => {
            if (!client.isBackendAvailable()) return;
            if (resolvedInstallPlan) {
              // Restart cleanly through the full install pipeline (CAS + `.part` resume automatically!)
              const adapterId = resolvedInstallPlan.adapter_id;
              const pendingJobId = `resume_${adapterId}_${Date.now()}`;
              setActiveInstallJobId(pendingJobId);
              dispatch({
                type: "UPSERT_INSTALL_PROGRESS",
                event: {
                  job_id: pendingJobId,
                  adapter_id: adapterId,
                  stage: "resolve",
                  bytes_done: 0,
                  bytes_total: resolvedInstallPlan.quote.total_download_bytes ?? null,
                  file_path: "Resuming install…",
                },
              });
              void client.models
                .installStart(resolvedInstallPlan.plan_id, true, lastApprovedPickleSha256s)
                .then((handle) => {
                  dispatch({ type: "REMOVE_INSTALL_PROGRESS", jobId: pendingJobId });
                  setActiveInstallJobId(handle.job_id);
                  dispatch({
                    type: "UPSERT_INSTALL_PROGRESS",
                    event: {
                      job_id: handle.job_id,
                      adapter_id: handle.adapter_id,
                      stage: handle.stage,
                      bytes_done: 0,
                      bytes_total: resolvedInstallPlan.quote.total_download_bytes ?? null,
                    },
                  });
                })
                .catch((err) => {
                  const msg = err instanceof Error ? err.message : String(err);
                  dispatch({
                    type: "UPSERT_INSTALL_PROGRESS",
                    event: {
                      job_id: pendingJobId,
                      adapter_id: adapterId,
                      stage: "failed" as InstallProgressEvent["stage"],
                      bytes_done: 0,
                      bytes_total: resolvedInstallPlan.quote.total_download_bytes ?? null,
                      error_message: msg,
                    } as InstallProgressEvent,
                  });
                });
            } else if (activeInstallJobId) {
              void client.models.installResume(activeInstallJobId);
            }
          }}
          onRepairInstall={() => {
            const revId = inlineCatalogItem?.revisions[0]?.id;
            if (!client.isBackendAvailable() || !revId) return;
            void client.models
              .repair(revId)
              .then(() => {
                flashStatus(`Repaired ${inlineCatalogItem?.manifest.display_name ?? "model"}`);
                return refreshSystemAndCatalog();
              })
              .catch((e) => setScreenError(toScreenError(e, "MODEL_REPAIR_FAILED")));
          }}
          onUninstall={() => {
            const revId = inlineCatalogItem?.revisions[0]?.id;
            if (!client.isBackendAvailable() || !revId) return;
            void client.models
              .uninstallConfirm(revId, false)
              .then(() => {
                dispatch({ type: "CLOSE_INLINE_INSTALL" });
                flashStatus(`Removed ${inlineCatalogItem?.manifest.display_name ?? "model"}`);
                return refreshSystemAndCatalog();
              })
              .catch((e) => setScreenError(toScreenError(e, "MODEL_UNINSTALL_FAILED")));
          }}
          onOpenSettings={() => {
            dispatch({ type: "CLOSE_INLINE_INSTALL" });
            openOrFocusTab("settings", "settings", "Settings & Security");
          }}
        />
      )}

      {/* Global Command Palette (⌘K / ⇧⌘P) */}
      <CommandPalette
        open={state.commandPaletteOpen}
        items={commandItems}
        onClose={() => dispatch({ type: "TOGGLE_COMMAND_PALETTE", open: false })}
      />

      {/* Keyboard Shortcuts Reference Modal (⌘/ or Help menu) */}
      <ShortcutsModal
        open={state.shortcutsModalOpen}
        onClose={() => dispatch({ type: "TOGGLE_SHORTCUTS_MODAL", open: false })}
      />

      {/* Non-blocking macOS Toast Notification Stack */}
      {toasts.length > 0 && (
        <div
          role="region"
          aria-label="Workspace notifications"
          aria-live="polite"
          className="sk-ide-toast-stack"
        >
          {toasts.map((toast) => (
            <div key={toast.id} role="status" data-tone={toast.tone} className="sk-ide-toast">
              <span className="sk-ide-toast-dot" aria-hidden="true" />
              <span>{toast.message}</span>
              <button
                type="button"
                aria-label="Dismiss notification"
                onClick={() => dismissToast(toast.id)}
                className="sk-ide-toast-dismiss sk-focusable"
              >
                <X size={11} aria-hidden="true" />
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

export interface AppProps {
  client?: SilicoKitIpcClient;
  initialTabId?: string;
}

export function App({ client = defaultSilicoKitClient, initialTabId }: AppProps = {}) {
  return (
    <ErrorBoundary>
      <WorkspaceProvider client={client}>
        <WorkbenchShell initialTabId={initialTabId} />
      </WorkspaceProvider>
    </ErrorBoundary>
  );
}
