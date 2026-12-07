import { createRoot } from "react-dom/client";
import "@silicokit/ui/tokens.css";
import "../../apps/desktop/src/styles/workbench.css";
import { SCHEMA_VERSION } from "@silicokit/contracts";
import {
  DataOriginTag,
  SilicoKitMark,
  SplitPane,
  TabBar,
  TreeView,
  VirtualTable,
  type AgentModelItem,
  type AgentProviderItem,
  type ComputeTargetItem,
  type DagEdgeSpec,
  type DagNodeSpec,
  type ModelInstallPlan,
  type RankedTokenEntry,
  type ScientificModelItem,
} from "@silicokit/ui";
import {
  AgentAssistantPane,
  AssertionsEvidenceScreen,
  ManualExperimentScreen,
  ModelLibraryScreen,
  ResultsInspectorScreen,
  SettingsSecurityScreen,
  WelcomeScreen,
  WorkflowDagScreen,
  type ExpressionTableRow,
} from "../../apps/desktop/src/screens/index.js";
import {
  Activity,
  BarChart3,
  BookMarked,
  Bot,
  Boxes,
  CheckSquare,
  Cpu,
  Database,
  FlaskConical,
  Home,
  Play,
  Puzzle,
  Search,
  Settings,
  ShieldCheck,
  Terminal,
  Wifi,
  Workflow,
} from "lucide-react";

const noop = () => {};

// Screenshot-only reference fixture. Host values are generic; this harness is not scientific output or model validation.
const PREVIEW_PREFLIGHT = {
  osVersion: "macOS preview fixture",
  arch: "aarch64",
  unifiedMemoryBytes: null,
  availableDiskBytes: null,
  mpsAvailable: true,
  mlxAvailable: true,
  uvAvailable: true,
  offlineMode: false,
};

const PREVIEW_SCIENTIFIC_MODELS: ScientificModelItem[] = [
  {
    pickerKind: "scientific_model",
    adapterId: "cellgemma-e4b",
    displayName: "CellGemma E4B",
    variantId: "official-bf16",
    versionLabel: "6212145",
    publisher: "Google DeepMind",
    taskId: "perturbation_prediction",
    taskLabel: "Perturbation Prediction",
    executionMode: "local_weights",
    installState: "not_installed",
    validationStatus: "reference_parity_verified",
    licenseSpdx: "Apache-2.0",
    licenseGate: "open",
    precision: "bfloat16",
    backendLabel: "MLX Metal bf16 / PyTorch MPS",
    remainingDownloadBytes: 15_605_677_626,
    cachedBytes: 0,
    compatible: true,
  },
  {
    pickerKind: "scientific_model",
    adapterId: "esm2-t6-8m",
    displayName: "ESM-2 8M",
    variantId: "official-fp32",
    versionLabel: "c731040",
    publisher: "Meta AI",
    taskId: "protein_embedding",
    taskLabel: "Protein Embeddings",
    executionMode: "local_weights",
    installState: "ready",
    validationStatus: "reference_parity_verified",
    licenseSpdx: "MIT",
    licenseGate: "open",
    precision: "float32",
    backendLabel: "PyTorch MPS / CPU",
    remainingDownloadBytes: 0,
    cachedBytes: 31_385_380,
    compatible: true,
  },
  {
    pickerKind: "scientific_model",
    adapterId: "txgemma-2b-predict",
    displayName: "TxGemma 2B Predict",
    variantId: "official-bf16",
    versionLabel: "6b0eb81",
    publisher: "Google",
    taskId: "tdc_property_prediction",
    taskLabel: "Therapeutics Property Prediction",
    executionMode: "local_weights",
    installState: "not_installed",
    validationStatus: "blocked_gate",
    licenseSpdx: "HAI-DEF",
    licenseGate: "hf_gated",
    precision: "bfloat16",
    backendLabel: "PyTorch MPS (HTTP 401 Gate)",
    remainingDownloadBytes: 10_480_021_515,
    cachedBytes: 0,
    compatible: true,
  },
  {
    pickerKind: "scientific_model",
    adapterId: "alphagenome-api",
    displayName: "AlphaGenome API",
    variantId: "hosted-v1",
    versionLabel: "v1",
    publisher: "Google DeepMind",
    taskId: "genomic_track_prediction",
    taskLabel: "Genomic Tracks (Hosted API)",
    executionMode: "hosted_api",
    installState: "not_installed",
    validationStatus: "not_installed",
    licenseSpdx: "Non-Commercial",
    licenseGate: "external_api_key",
    precision: "mixed",
    backendLabel: "Hosted API (0 B local)",
    apiConnected: false,
    compatible: true,
  },
];

const PREVIEW_CELLGEMMA_INSTALL_PLAN: ModelInstallPlan = {
  adapterId: "cellgemma-e4b",
  displayName: "CellGemma E4B",
  variantId: "official-bf16",
  publisher: "Google DeepMind",
  upstreamRepoId: "google/cellgemma-e4b",
  upstreamCommitSha: "6212145e0131d3744171739ea5232afc6aaa7c76",
  executionMode: "local_weights",
  precision: "bfloat16",
  quantizationLabel: "Unquantized PLE-safe bf16",
  backendLabel: "MLX Metal bf16 / PyTorch MPS",
  licenseSpdx: "Apache-2.0",
  licenseUrl: "https://huggingface.co/google/cellgemma-e4b",
  licenseGate: "open",
  usageRestrictions: ["research_only", "non_clinical"],
  installState: "not_installed",
  networkDownloadBytes: 15_605_677_626,
  cachedBytesReused: 0,
  additionalInstalledBytes: 15_605_677_626,
  tempPeakDiskBytes: 17_800_000_000,
  availableDiskBytes: null,
  runtimeDownloadBytes: 1_420_000_000,
  estimatedPeakMemory: {
    minBytes: 16_000_000_000,
    maxBytes: 20_000_000_000,
    provenance: "estimated",
  },
  optionalAssets: [
    { id: "decoders/tahoe", label: "ExpressionDecoder: tahoe (Panobinostat / cancer lines)", bytes: 382_400, selected: true },
    { id: "decoders/k562", label: "ExpressionDecoder: k562 (CRISPRi Perturb-seq)", bytes: 368_120, selected: true },
  ],
};

const PREVIEW_COMPUTE_TARGETS: ComputeTargetItem[] = [
  {
    pickerKind: "compute_target",
    id: "local-mlx",
    name: "Local Apple Silicon (MLX bf16)",
    kind: "local_apple_silicon",
    backend: "mlx_bf16",
    deviceLabel: "Apple Silicon (preview fixture)",
    dataDestinationLabel: "Local device only",
    availableMemoryBytes: null,
    maxConcurrentHeavyJobs: 1,
    requiresNetwork: false,
    compatible: true,
  },
  {
    pickerKind: "compute_target",
    id: "local-mps",
    name: "Local Apple Silicon (PyTorch MPS bf16)",
    kind: "local_apple_silicon",
    backend: "pytorch_mps",
    deviceLabel: "Apple Silicon (preview fixture)",
    dataDestinationLabel: "Local device only",
    availableMemoryBytes: null,
    maxConcurrentHeavyJobs: 1,
    requiresNetwork: false,
    compatible: true,
  },
  {
    pickerKind: "compute_target",
    id: "remote-ssh",
    name: "Lab GPU Worker (SSH)",
    kind: "remote_ssh_worker",
    backend: "remote_cuda",
    deviceLabel: "ssh://gpu-box.lab (explicit upload preview)",
    dataDestinationLabel: "ssh://gpu-box.lab",
    maxConcurrentHeavyJobs: 1,
    requiresNetwork: true,
    compatible: true,
  },
];

// Reference Stage 1 and Stage 2 CellGemma outputs used only to render the screenshot preview
const REFERENCE_STAGE1_STAGE2_TOKENS: RankedTokenEntry[] = [
  { rank: 1, geneSymbol: "HSPA5", stage1Token: "+HSPA5", stage2LogFoldChange: 0.1128 },
  { rank: 2, geneSymbol: "MDM2", stage1Token: "-MDM2", stage2LogFoldChange: -0.15 },
  { rank: 3, geneSymbol: "AREG", stage1Token: "+AREG", stage2LogFoldChange: 0.1144 },
  { rank: 4, geneSymbol: "CA12", stage1Token: "-CA12", stage2LogFoldChange: -0.1586 },
  { rank: 5, geneSymbol: "HSP90AA1", stage1Token: "+HSP90AA1", stage2LogFoldChange: 0.1808 },
  { rank: 6, geneSymbol: "SMAD3", stage1Token: "-SMAD3", stage2LogFoldChange: -0.1094 },
  { rank: 7, geneSymbol: "HSP90B1", stage1Token: "+HSP90B1", stage2LogFoldChange: 0.1211 },
  { rank: 8, geneSymbol: "SERPINE1", stage1Token: "-SERPINE1", stage2LogFoldChange: -0.2214 },
  { rank: 9, geneSymbol: "FNDC3B", stage1Token: "-FNDC3B", stage2LogFoldChange: -0.1928 },
  { rank: 10, geneSymbol: "NDRG1", stage1Token: "-NDRG1", stage2LogFoldChange: -0.1697 },
  { rank: 11, geneSymbol: "PDE4D", stage1Token: "-PDE4D", stage2LogFoldChange: -0.1401 },
  { rank: 12, geneSymbol: "HSPA8", stage1Token: "+HSPA8", stage2LogFoldChange: 0.1716 },
];

// Reference prediction rows plus strictly labeled synthetic stress rows for 100,000-row virtualization and long-ID layout
const REFERENCE_PLUS_STRESS_TABLE_ROWS: ExpressionTableRow[] = [
  {
    geneId: "ENSG00000141510.18_TP53_TRANSCRIPT_LONG_VERIFICATION_ID",
    geneSymbol: "HSP90AA1",
    controlExpression: 0.3212,
    predictedExpression: 0.502,
    logFoldChange: 0.1808,
    stage1Rank: 5,
    origin: "predicted",
  },
  {
    geneId: "ENSG00000106366.9_SERPINE1_PAI1_ENDOTHELIAL_LONG_ID",
    geneSymbol: "SERPINE1",
    controlExpression: 2.017,
    predictedExpression: 1.7956,
    logFoldChange: -0.2214,
    stage1Rank: 8,
    origin: "predicted",
  },
  {
    geneId: "ENSG00000109971.14_HSPA8",
    geneSymbol: "HSPA8",
    controlExpression: 0.1411,
    predictedExpression: 0.3127,
    logFoldChange: 0.1716,
    stage1Rank: 12,
    origin: "predicted",
  },
  {
    geneId: "ENSG00000135679.22_MDM2",
    geneSymbol: "MDM2",
    controlExpression: 1.4576,
    predictedExpression: 1.3077,
    logFoldChange: -0.15,
    stage1Rank: 2,
    origin: "predicted",
  },
  {
    geneId: "ENSG00000104419.16_NDRG1",
    geneSymbol: "NDRG1",
    controlExpression: 1.5421,
    predictedExpression: 1.3724,
    logFoldChange: -0.1697,
    stage1Rank: 10,
    origin: "predicted",
  },
  {
    geneId: "ENSG00000000000_MISSING_OBSERVATION_CHECK",
    geneSymbol: "MISSING_NA",
    controlExpression: null,
    predictedExpression: null,
    logFoldChange: null,
    stage1Rank: null,
    origin: "synthetic",
  },
  ...Array.from({ length: 99_994 }, (_, i) => ({
    geneId: `SYNTHETIC_STRESS_ENSG${String(i + 1).padStart(11, "0")}`,
    geneSymbol: `SYN_${i + 1}`,
    controlExpression: Number(((i % 15) * 0.12).toFixed(3)),
    predictedExpression: Number(((i % 15) * 0.12 + 0.04).toFixed(3)),
    logFoldChange: 0.04,
    stage1Rank: null,
    origin: "synthetic" as const,
  })),
];

const EVIDENCE_NODES: DagNodeSpec[] = [
  {
    nodeId: "ds_tahoe",
    kind: "input",
    label: "tahoe_controls.json",
    subtitle: "reference example · checksum fixture",
    state: "completed",
    x: 16,
    y: 44,
    inputPorts: [],
    outputPorts: [{ portId: "ctrl", semanticType: "ControlExpression" }],
  },
  {
    nodeId: "run_cg",
    kind: "adapter_inference",
    label: "CellGemma E4B (MLX)",
    subtitle: "tahoe decoder · bf16",
    state: "completed",
    x: 248,
    y: 44,
    inputPorts: [{ portId: "ctrl", semanticType: "ControlExpression" }],
    outputPorts: [{ portId: "lfc", semanticType: "PredictedLFC" }],
  },
  {
    nodeId: "assert_lfc",
    kind: "assertion",
    label: "Compare Baseline Δr",
    subtitle: "threshold edited · stale",
    state: "stale",
    x: 484,
    y: 44,
    inputPorts: [{ portId: "lfc", semanticType: "PredictedLFC" }],
    outputPorts: [],
  },
];

const EVIDENCE_EDGES: DagEdgeSpec[] = [
  { edgeId: "e1", sourceNodeId: "ds_tahoe", sourcePortId: "ctrl", targetNodeId: "run_cg", targetPortId: "ctrl" },
  { edgeId: "e2", sourceNodeId: "run_cg", sourcePortId: "lfc", targetNodeId: "assert_lfc", targetPortId: "lfc", stale: true },
];

const AGENT_PROVIDERS: AgentProviderItem[] = [
  {
    pickerKind: "agent_provider",
    providerId: "codex_cli",
    displayName: "Codex CLI (v0.171.0)",
    transportKind: "authenticated_cli",
    authStatus: "authenticated",
    verificationStatus: "unverified_no_credentials",
  },
  {
    pickerKind: "agent_provider",
    providerId: "anthropic_api",
    displayName: "Anthropic API",
    transportKind: "direct_api",
    authStatus: "not_configured",
    verificationStatus: "unverified_no_credentials",
    supportsCustomModelId: true,
  },
];

const AGENT_MODELS: AgentModelItem[] = [
  {
    modelId: "codex-default",
    displayName: "Codex CLI Managed",
    providerId: "codex_cli",
    capabilities: { tools: true, streaming: true, resume: true, reasoningConfig: true },
  },
];

function ShellFrame({
  theme,
  activeTabId,
  activeTabLabel,
  showAssistant = false,
  children,
}: {
  theme: "light" | "dark";
  activeTabId: string;
  activeTabLabel: string;
  showAssistant?: boolean;
  children: React.ReactNode;
}) {
  const sidebarTree = [
    {
      id: "grp-data",
      label: "Data",
      kind: "group" as const,
      icon: <Database size={12} />,
      badge: "2",
      children: [
        { id: "d1", label: "controls_sample.json", kind: "data" as const, badge: "json" },
        { id: "d2", label: "tahoe_panobinostat.h5ad", kind: "data" as const, badge: "h5ad" },
      ],
    },
    {
      id: "grp-experiments",
      label: "Experiments",
      kind: "group" as const,
      icon: <FlaskConical size={12} />,
      children: [
        { id: "e1", label: "Panobinostat 0.5 µM (Tahoe)", kind: "experiment" as const },
        { id: "e2", label: "MYC Knockdown (K562)", kind: "experiment" as const },
      ],
    },
    {
      id: "grp-workflows",
      label: "Workflows",
      kind: "group" as const,
      icon: <Workflow size={12} />,
      children: [{ id: "w1", label: "Two-Stage Parity DAG", kind: "workflow" as const }],
    },
    {
      id: "grp-assertions",
      label: "Assertions & Evidence",
      kind: "group" as const,
      icon: <CheckSquare size={12} />,
      badge: "1 stale",
      children: [{ id: "a1", label: "compare-baseline", kind: "assertion" as const }],
    },
    {
      id: "grp-notes",
      label: "Notes & References",
      kind: "group" as const,
      icon: <BookMarked size={12} />,
      badge: "4",
      children: [{ id: "n1", label: "CellGemma & ESM-2 Citations", kind: "note" as const }],
    },
    {
      id: "grp-outputs",
      label: "Outputs",
      kind: "group" as const,
      icon: <BarChart3 size={12} />,
      children: [{ id: "o1", label: "Tahoe Stage 1/2 Results", kind: "output" as const }],
    },
  ];

  return (
    <div className="sk-ide-root" data-theme-resolved={theme}>
      <header className="sk-ide-titlebar" data-tauri-drag-region="">
        <div className="sk-ide-titlebar-group">
          <SilicoKitMark variant={theme} size={18} />
          <strong style={{ fontSize: "var(--sk-text-sm)", letterSpacing: "-0.01em" }}>SilicoKit</strong>
          <span
            className="sk-ide-chip-btn"
            style={{ fontSize: "var(--sk-text-xs)", cursor: "default", pointerEvents: "none" }}
            aria-label="Screenshot preview fixture. Displayed content is for UI demonstration, not scientific output."
          >
            Preview fixture only
          </span>
        </div>

        <div className="sk-ide-titlebar-group">
          <button type="button" className="sk-ide-chip-btn">
            <Boxes size={12} />
            <span>CellGemma E4B</span>
          </button>
          <button type="button" className="sk-ide-chip-btn">
            <Cpu size={12} />
            <span>MLX Metal bf16</span>
          </button>
          <button type="button" className="sk-ide-chip-btn">
            <ShieldCheck size={12} />
            <span>Validate</span>
          </button>
          <button type="button" className="sk-ide-chip-btn sk-ide-chip-btn-primary">
            <Play size={12} />
            <span>Run</span>
          </button>
        </div>

        <div className="sk-ide-titlebar-group">
          <button type="button" className="sk-ide-chip-btn">
            <Wifi size={12} />
            <span>Online</span>
          </button>
          <button type="button" className="sk-ide-chip-btn">
            <Search size={12} />
            <span>⌘K</span>
          </button>
          <button type="button" className="sk-ide-chip-btn">
            <Terminal size={12} />
          </button>
          <button type="button" aria-pressed={showAssistant} className="sk-ide-chip-btn">
            <Bot size={12} />
            <span>Assistant</span>
          </button>
        </div>
      </header>

      <div className="sk-ide-body">
        <div style={{ flex: 1, minWidth: 0, minHeight: 0 }}>
          <SplitPane
            direction="horizontal"
            initialSize={228}
            minSize={180}
            maxSize={340}
            primaryLabel="Project sidebar"
            primary={
              <nav aria-label="Workspace sidebar" className="sk-ide-sidebar">
                <div className="sk-ide-sidebar-scroll">
                  <TreeView
                    nodes={sidebarTree}
                    defaultExpandedIds={[
                      "grp-data",
                      "grp-experiments",
                      "grp-workflows",
                      "grp-assertions",
                      "grp-notes",
                      "grp-outputs",
                    ]}
                    onSelect={noop}
                  />
                </div>
                <div className="sk-ide-sidebar-footer">
                  {[
                    { id: "welcome", label: "Welcome", icon: <Home size={13} /> },
                    { id: "models", label: "Model Library", icon: <Boxes size={13} /> },
                    { id: "notebook", label: "Notebooks & Terminal", icon: <Terminal size={13} /> },
                    { id: "extensions", label: "Extensions & MCP", icon: <Puzzle size={13} /> },
                    { id: "settings", label: "Settings & Security", icon: <Settings size={13} /> },
                  ].map((item) => (
                    <button
                      key={item.id}
                      type="button"
                      aria-current={activeTabId === item.id ? "page" : undefined}
                      className="sk-ide-sidebar-nav-btn"
                    >
                      <span style={{ display: "inline-flex", alignItems: "center", gap: "6px" }}>
                        {item.icon}
                        <span>{item.label}</span>
                      </span>
                    </button>
                  ))}
                </div>
              </nav>
            }
            secondary={
              <div className="sk-ide-center">
                <TabBar
                  activeId={activeTabId}
                  onSelect={noop}
                  tabs={[
                    { id: "welcome", label: "Welcome" },
                    { id: activeTabId, label: activeTabLabel, closable: activeTabId !== "welcome" },
                  ].filter((t, i, arr) => arr.findIndex((x) => x.id === t.id) === i)}
                />
                <div className="sk-ide-viewport">{children}</div>
              </div>
            }
          />
        </div>

        {showAssistant && (
          <div className="sk-ide-right-pane">
            <AgentAssistantPane
              visible={true}
              providers={AGENT_PROVIDERS}
              models={AGENT_MODELS}
              selectedProviderId="codex_cli"
              selectedModelId="codex-default"
              mode="plan"
              sessionStatus="awaiting_approval"
              messages={[
                {
                  id: "m1",
                  role: "user",
                  content: "Check preflight rules before running Panobinostat on the tahoe decoder.",
                  timestamp: "08:15:10",
                },
                {
                  id: "m2",
                  role: "assistant",
                  content: "Proposed calling `validate` (read-only) on the Tahoe draft. Requires explicit approval below before executing.",
                  timestamp: "08:15:12",
                  citations: ["runs/cellgemma_mlx_bf16_tahoe"],
                },
              ]}
              pendingApprovals={[
                {
                  approvalId: "appr_01",
                  toolName: "experiment_run_start",
                  serverId: "silicokit_core",
                  riskLevel: "heavy_compute",
                  summary: "Execute CellGemma E4B locally on the selected backend; memory depends on host and model files.",
                  argsRedacted: {
                    adapter_id: "cellgemma-e4b",
                    decoder: "tahoe",
                    perturbation: "Panobinostat 0.5 uM",
                    seed: 42,
                  },
                },
              ]}
              onHidePane={noop}
              onSwitchToManual={noop}
              onSelectProvider={noop}
              onSelectModel={noop}
              onChangeMode={noop}
              onSendMessage={noop}
              onInterrupt={noop}
              onApproveTool={noop}
              onDenyTool={noop}
            />
          </div>
        )}
      </div>

      <footer className="sk-ide-statusbar">
        <div style={{ display: "flex", alignItems: "center", gap: "12px" }}>
          <span>SilicoKit v0.1.0 · Research Only</span>
          <span>Mode: {showAssistant ? "Manual + Optional Assistant" : "Manual (No Agent)"}</span>
          <span>Local Engine Ready · Schema v{SCHEMA_VERSION}</span>
        </div>
        <div style={{ display: "flex", alignItems: "center", gap: "12px" }}>
          <span style={{ display: "inline-flex", alignItems: "center", gap: "4px" }}>
            <Activity size={11} />
            Unified 68.7 GB · Idle RSS 168.4 MB
          </span>
          <span>Theme: {theme}</span>
        </div>
      </footer>
    </div>
  );
}

const params = new URLSearchParams(window.location.search);
const scene = params.get("scene") ?? "welcome";
const theme = params.get("theme") === "dark" ? "dark" : "light";
document.documentElement.setAttribute("data-theme", theme);

function renderScene() {
  switch (scene) {
    case "welcome":
      return (
        <ShellFrame theme={theme} activeTabId="welcome" activeTabLabel="Welcome">
          <WelcomeScreen
            themeVariant={theme}
            preflight={PREVIEW_PREFLIGHT}
            recentProjects={[
              {
                id: "p1",
                name: "cellgemma-tahoe-panobinostat",
                rootPath: "~/SilicoKitProjects/cellgemma-tahoe-panobinostat",
                updatedAt: "2026-12-06",
                tags: ["cellgemma", "tahoe"],
              },
              {
                id: "p2",
                name: "esm2-ubiquitin-insulin",
                rootPath: "~/SilicoKitProjects/esm2-ubiquitin-insulin",
                updatedAt: "2026-12-06",
                tags: ["esm2", "proteins"],
              },
            ]}
            examples={[
              {
                id: "cg",
                title: "CellGemma E4B · Tahoe Panobinostat",
                modelName: "CellGemma E4B",
                taskLabel: "Perturbation Prediction",
                description: "Official two-stage pipeline.",
                requiresInstall: true,
                licenseSpdx: "Apache-2.0",
              },
              {
                id: "esm2",
                title: "ESM-2 8M · Protein Embeddings",
                modelName: "ESM-2 8M",
                taskLabel: "Protein Embeddings",
                description: "MIT ungated embedding reference.",
                requiresInstall: false,
                licenseSpdx: "MIT",
              },
            ]}
            installedModelCount={2}
            agentConfigured={false}
            onOpenExample={noop}
            onNewProject={noop}
            onOpenProject={noop}
            onOpenRecentProject={noop}
            onOpenModelLibrary={noop}
            onOpenComputeSettings={noop}
            onOpenAgentSettings={noop}
          />
        </ShellFrame>
      );

    case "models-sheet":
      return (
        <ShellFrame theme={theme} activeTabId="models" activeTabLabel="Model Library">
          <ModelLibraryScreen
            models={PREVIEW_SCIENTIFIC_MODELS}
            activeInstallPlan={PREVIEW_CELLGEMMA_INSTALL_PLAN}
            onRefreshRegistry={noop}
            onSelectModelForInstall={noop}
            onUseModel={noop}
            onCloseInstallSheet={noop}
            onStartInstall={noop}
            onInstallCustomAdapter={noop}
          />
        </ShellFrame>
      );

    case "experiment":
      return (
        <ShellFrame theme={theme} activeTabId="experiment" activeTabLabel="Manual Experiment">
          <ManualExperimentScreen
            draft={{
              name: "Panobinostat 0.5 µM — Tahoe Reference",
              adapterId: "cellgemma-e4b",
              variantId: "official-bf16",
              taskId: "perturbation_prediction",
              computeTargetId: "local-mlx",
              datasetRevisionId: "rev_tahoe_ctrl",
              decoderId: "tahoe",
              precision: "bfloat16",
              seed: 42,
              params: {
                decoder: "tahoe",
                perturbation: "Panobinostat 0.5 uM",
                max_new_tokens: 8192,
                temperature: 0.7,
              },
            }}
            models={PREVIEW_SCIENTIFIC_MODELS.map((m) =>
              m.adapterId === "cellgemma-e4b" ? { ...m, installState: "ready" } : m,
            )}
            computeTargets={PREVIEW_COMPUTE_TARGETS}
            schemaFields={[
              { key: "decoder", label: "Expression Decoder", type: "select", options: ["tahoe", "k562", "l1000", "norman"], required: true },
              { key: "perturbation", label: "Perturbation Specification", type: "string", required: true },
              { key: "max_new_tokens", label: "Stage 1 Max Tokens", type: "number", unit: "tokens" },
              { key: "temperature", label: "Sampling Temperature", type: "number", advanced: true },
            ]}
            preflightFindings={[
              {
                ruleId: "M06-003-DECODER",
                ruleVersion: "1.0",
                severity: "warning",
                message: "Confirm Tahoe control cell baseline matches CP10K + log1p scale.",
                evidence: "dataset=controls_sample.json · decoder=tahoe",
                remediation: "Record normalization verification before running.",
              },
            ]}
            onChangeDraft={noop}
            onInlineInstallModel={noop}
            onValidate={noop}
            onRun={noop}
            onCancelRun={noop}
            onForkRun={noop}
            onCompareRuns={noop}
            onOpenManualTutorial={noop}
          />
        </ShellFrame>
      );

    case "results-tokens":
      return (
        <ShellFrame theme={theme} activeTabId="results" activeTabLabel="Results Inspector">
          <ResultsInspectorScreen
            runId="run_mlx_bf16_tahoe"
            runLabel="CellGemma E4B · Tahoe Panobinostat reference example"
            decoderLabel="tahoe (19,720 genes)"
            lfcUnit="log1p_delta"
            tableRows={REFERENCE_PLUS_STRESS_TABLE_ROWS}
            rankedTokens={REFERENCE_STAGE1_STAGE2_TOKENS}
            scatterSeries={[
              {
                id: "pred",
                label: "CellGemma E4B (Tahoe spike)",
                origin: "predicted",
                points: REFERENCE_STAGE1_STAGE2_TOKENS.map((t, i) => ({
                  id: t.geneSymbol,
                  label: t.geneSymbol,
                  x: 0.2 + i * 0.14,
                  y: 0.2 + i * 0.14 + (t.stage2LogFoldChange ?? 0),
                })),
              },
            ]}
            distributionSeries={[]}
            onExportReport={noop}
            onExportTableCsv={noop}
          />
        </ShellFrame>
      );

    case "results-table":
      return (
        <ShellFrame theme={theme} activeTabId="results" activeTabLabel="Results Table (100k rows)">
          <main style={{ padding: "16px 20px", display: "flex", flexDirection: "column", gap: "12px" }}>
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: "8px" }}>
              <div>
                <h1 style={{ margin: 0, fontSize: "var(--sk-text-lg)", fontWeight: 600 }}>
                  Expression &amp; Log-Fold Change Table (100,000 Virtualized Rows)
                </h1>
                <p style={{ margin: "2px 0 0 0", fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>
                  Reference model outputs and Synthetic stress rows are shown for UI layout only, not as scientific evidence.
                </p>
              </div>
              <div style={{ display: "flex", gap: "6px" }}>
                <DataOriginTag origin="predicted" compact />
                <DataOriginTag origin="synthetic" compact />
              </div>
            </div>
            <VirtualTable<ExpressionTableRow>
              ariaLabel="100k virtualized gene expression table"
              rows={REFERENCE_PLUS_STRESS_TABLE_ROWS}
              getRowKey={(r) => r.geneId}
              height={480}
              onExportCsv={noop}
              columns={[
                { key: "geneId", header: "Ensembl Feature ID", mono: true, sortable: true, width: 220, getValue: (r) => r.geneId },
                { key: "symbol", header: "Symbol", mono: true, sortable: true, width: 110, getValue: (r) => r.geneSymbol },
                {
                  key: "origin",
                  header: "Data Origin",
                  width: 115,
                  getValue: (r) => r.origin,
                  renderCell: (r) => <DataOriginTag origin={r.origin} compact />,
                },
                { key: "rank", header: "Stage 1 Rank", align: "right", sortable: true, width: 100, getValue: (r) => r.stage1Rank },
                { key: "ctrl", header: "Control", unit: "log1p", align: "right", sortable: true, getValue: (r) => r.controlExpression },
                { key: "pred", header: "Predicted", unit: "log1p", align: "right", sortable: true, getValue: (r) => r.predictedExpression },
                { key: "lfc", header: "LFC", unit: "log1p_delta", align: "right", sortable: true, getValue: (r) => r.logFoldChange },
              ]}
            />
          </main>
        </ShellFrame>
      );

    case "assertions-dag":
      return (
        <ShellFrame theme={theme} activeTabId="assertions" activeTabLabel="Assertions & DAG">
          <div style={{ display: "flex", flexDirection: "column", gap: "16px" }}>
            <AssertionsEvidenceScreen
              activeDraft={{
                id: "compare-baseline",
                claimText: "CellGemma MLX bf16 logits maintain cosine parity >= 0.9999 vs PyTorch CPU float32 reference.",
                metricRef: "metrics/logits_cosine_mlx_vs_cpu",
                baselineRef: "metrics/parity_threshold",
                operator: "gte",
                threshold: 0.9999,
                evaluationSplit: "prefix-128-ref",
                aggregation: "282240_vocab_logits",
                rationale: "Example numerical-parity criterion; not independent biology review.",
              }}
              activeStatus="stale"
              staleAssertionCount={1}
              history={[
                {
                  evaluationId: "ev_01",
                  revisionNum: 1,
                  status: "criterion_met",
                  observedValue: "0.99999856",
                  evaluatedAt: "2026-12-06T08:01:06Z",
                  staleReason: "Threshold updated in draft; re-evaluate against cached artifact without rerunning inference.",
                  caveats: ["Executable criterion satisfied on inspected artifacts — not automatic proof."],
                },
              ]}
              evidenceNodes={EVIDENCE_NODES}
              evidenceEdges={EVIDENCE_EDGES}
              onChangeDraft={noop}
              onEvaluateThresholdOnly={noop}
              onRecomputeAllStale={noop}
            />
            <WorkflowDagScreen
              workflowName="W1 · CellGemma Two-Stage Reference"
              revisionNum={2}
              nodes={EVIDENCE_NODES}
              edges={EVIDENCE_EDGES}
              validationErrors={[]}
              templates={[]}
              onSelectNode={noop}
              onValidateDag={noop}
              onRunSelectedSubgraph={noop}
              onApplyTemplate={noop}
              onCompareBranchDiff={noop}
              onExportPortableBundle={noop}
              onInspectBundleImport={noop}
              onConfirmBundleImport={noop}
            />
          </div>
        </ShellFrame>
      );

    case "assistant-settings":
      return (
        <ShellFrame theme={theme} activeTabId="settings" activeTabLabel="Settings & Security" showAssistant={true}>
          <SettingsSecurityScreen
            theme={theme}
            uiFontScale="default"
            cacheDir="~/Library/Caches/org.silicokit.desktop"
            telemetryDisabled={true}
            secrets={[
              { accountId: "hf_token", label: "Hugging Face Token (Gated Models e.g. TxGemma)", storage: "none" },
              { accountId: "anthropic_api_key", label: "Anthropic API Key (Optional Reasoning Agent)", storage: "keychain", lastTestStatus: "criterion_met" },
              { accountId: "openai_api_key", label: "OpenAI API Key (Optional Reasoning Agent)", storage: "session_only" },
            ]}
            onChangeTheme={noop}
            onChangeFontScale={noop}
            onSaveSecret={noop}
            onDeleteSecret={noop}
            onTestSecretConnection={noop}
            onExportSafeSettings={noop}
            onImportSafeSettings={noop}
          />
        </ShellFrame>
      );

    default:
      return null;
  }
}

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(renderScene());
  // Expose layout audit metrics on documentElement for automated overflow inspection
  setTimeout(() => {
    document.documentElement.dataset.scrollWidth = String(document.documentElement.scrollWidth);
    document.documentElement.dataset.innerWidth = String(window.innerWidth);
    document.documentElement.dataset.ready = "true";
  }, 150);
}
