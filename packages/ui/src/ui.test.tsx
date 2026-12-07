import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import {
  AgentProviderPicker,
  ApprovalCard,
  AssertionBuilder,
  CommandPalette,
  ComputeTargetPicker,
  DagGraphCanvas,
  DataOriginTag,
  DistributionPlot,
  EmptyState,
  ErrorBanner,
  ExpressionHeatmap,
  ModalSheet,
  ModelInstallSheet,
  RankedTokenChart,
  ScatterPlot,
  ScientificModelPicker,
  SequenceViewer,
  ShortcutsModal,
  SilicoKitLockup,
  SilicoKitMark,
  SplitPane,
  StatusBadge,
  TabBar,
  Toolbar,
  TreeView,
  VirtualLogStream,
  VirtualTable,
  computeVirtualWindow,
  decimateSeriesLttb,
  formatDecimalBytes,
  formatInstallActionLabel,
  nextListFocusIndex,
  serializeAssertionToYaml,
} from "./index.js";
import type {
  AgentModelItem,
  AgentProviderItem,
  ComputeTargetItem,
  LogLineEntry,
  ModelInstallPlan,
  ScientificModelItem,
  SilicoKitStatus,
} from "./index.js";

describe("Brand marks and canonical design tokens", () => {
  it("keeps packages/ui/src/tokens.css byte-for-byte identical to assets/brand/tokens.css", () => {
    const uiUrl = new URL("./tokens.css", import.meta.url);
    const brandUrl = new URL("../../../assets/brand/tokens.css", import.meta.url);
    const proc = (globalThis as unknown as {
      process: { getBuiltinModule: (id: string) => { readFileSync: (p: URL, enc: string) => string } };
    }).process;
    const fsMod = proc.getBuiltinModule("node:fs");
    const uiTokens = fsMod.readFileSync(uiUrl, "utf8");
    const brandTokens = fsMod.readFileSync(brandUrl, "utf8");
    expect(uiTokens).toBe(brandTokens);
    expect(uiTokens).toContain("#1F2328");
    expect(uiTokens).toContain("#2F9484");
    expect(uiTokens).toContain("#8A949E");
    expect(uiTokens).toContain("#F7F8F9");
    expect(uiTokens).toContain("prefers-reduced-motion: reduce");
  });

  it("renders light, dark, monochrome S/K marks and horizontal lockups with unique gradient IDs", () => {
    const html = renderToStaticMarkup(
      <div>
        <SilicoKitMark variant="light" size={32} />
        <SilicoKitMark variant="dark" size={32} />
        <SilicoKitMark variant="mono" size={24} />
        <SilicoKitLockup variant="light" height={28} />
        <SilicoKitLockup variant="dark" height={28} />
      </div>,
    );
    expect(html).toContain('fill="currentColor"');
    expect(html).toContain(">SilicoKit</text>");
    expect(html).not.toContain("<filter");
    // Ensure distinct gradient IDs across instances
    const ids = Array.from(html.matchAll(/id="([^"]+s-top)"/g)).map((m) => m[1]);
    expect(ids.length).toBe(4);
    expect(new Set(ids).size).toBe(4);
  });
});

describe("Install label formatting and decimal GB policy", () => {
  it("formats decimal GB strictly (1 GB = 1e9 bytes) and never binary GiB", () => {
    expect(formatDecimalBytes(15_605_677_626)).toBe("15.6 GB");
    expect(formatDecimalBytes(31_385_380)).toBe("31.4 MB");
    expect(formatDecimalBytes(0)).toBe("0 B");
    expect(formatDecimalBytes(null)).toBe("Unknown");
  });

  it("produces exact action labels for resolved, cached, partial, unknown, API-only, and ready models", () => {
    expect(
      formatInstallActionLabel({
        displayName: "CellGemma E4B",
        executionMode: "local_weights",
        installState: "not_installed",
        remainingDownloadBytes: 15_605_677_626,
      }),
    ).toBe("Install CellGemma E4B · 15.6 GB");

    expect(
      formatInstallActionLabel({
        displayName: "CellGemma E4B",
        executionMode: "local_weights",
        installState: "partial",
        remainingDownloadBytes: 4_200_000_000,
        cachedBytes: 11_400_000_000,
      }),
    ).toBe("Resume · 4.2 GB remaining");

    expect(
      formatInstallActionLabel({
        displayName: "TxGemma 2B Predict",
        executionMode: "local_weights",
        installState: "not_installed",
        remainingDownloadBytes: null,
      }),
    ).toBe("Calculate download size");

    expect(
      formatInstallActionLabel({
        displayName: "ESM-2 8M",
        executionMode: "local_weights",
        installState: "not_installed",
        remainingDownloadBytes: 0,
        cachedBytes: 31_385_380,
      }),
    ).toBe("Install ESM-2 8M · 0 B (cached)");

    expect(
      formatInstallActionLabel({
        displayName: "AlphaGenome API",
        executionMode: "hosted_api",
        installState: "not_installed",
        apiConnected: false,
      }),
    ).toBe("Connect");

    expect(
      formatInstallActionLabel({
        displayName: "ESM-2 8M",
        executionMode: "local_weights",
        installState: "ready",
      }),
    ).toBe("Use");
  });
});

describe("Three strictly separated pickers and ModelInstallSheet", () => {
  const scientificModels: ScientificModelItem[] = [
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
      backendLabel: "PyTorch MPS",
      remainingDownloadBytes: 15_605_677_626,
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
      installState: "partial",
      validationStatus: "blocked_gate",
      licenseSpdx: "HAI-DEF",
      licenseGate: "hf_gated",
      precision: "bfloat16",
      backendLabel: "PyTorch MPS",
      remainingDownloadBytes: 3_400_000_000,
      cachedBytes: 7_080_000_000,
      compatible: true,
    },
    {
      pickerKind: "scientific_model",
      adapterId: "alphagenome-api",
      displayName: "AlphaGenome",
      variantId: "hosted-v1",
      versionLabel: "v1",
      publisher: "Google DeepMind",
      taskId: "genomic_track_prediction",
      taskLabel: "Genomic Tracks",
      executionMode: "hosted_api",
      installState: "not_installed",
      validationStatus: "not_installed",
      licenseSpdx: "Non-Commercial",
      licenseGate: "external_api_key",
      precision: "mixed",
      backendLabel: "Hosted API",
      apiConnected: false,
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
      installState: "not_installed",
      validationStatus: "smoke_tested",
      licenseSpdx: "MIT",
      licenseGate: "open",
      precision: "float32",
      backendLabel: "PyTorch MPS",
      remainingDownloadBytes: null,
      compatible: false,
      incompatibilityReason: "Requires FASTA amino-acid sequence input",
    },
  ];

  const computeTargets: ComputeTargetItem[] = [
    {
      pickerKind: "compute_target",
      id: "local-mps",
      name: "Local Apple Silicon (MPS)",
      kind: "local_apple_silicon",
      backend: "pytorch_mps",
      deviceLabel: "Apple M1 Max (64 GB Unified Memory)",
      dataDestinationLabel: "Local device only",
      availableMemoryBytes: 64_000_000_000,
      maxConcurrentHeavyJobs: 1,
      requiresNetwork: false,
      compatible: true,
    },
    {
      pickerKind: "compute_target",
      id: "remote-gpu",
      name: "Lab SSH Worker",
      kind: "remote_ssh_worker",
      backend: "remote_cuda",
      deviceLabel: "ssh://gpu-box.lab",
      dataDestinationLabel: "ssh://gpu-box.lab",
      maxConcurrentHeavyJobs: 1,
      requiresNetwork: true,
      compatible: true,
    },
  ];

  const agentProviders: AgentProviderItem[] = [
    {
      pickerKind: "agent_provider",
      providerId: "anthropic_api",
      displayName: "Anthropic API",
      transportKind: "direct_api",
      authStatus: "authenticated",
      verificationStatus: "live_verified",
      supportsCustomModelId: true,
    },
    {
      pickerKind: "agent_provider",
      providerId: "codex_cli",
      displayName: "Codex CLI",
      transportKind: "authenticated_cli",
      authStatus: "not_configured",
      verificationStatus: "unverified_no_credentials",
    },
  ];

  const agentModels: AgentModelItem[] = [
    {
      modelId: "claude-sonnet-4-5",
      displayName: "Claude Sonnet 4.5",
      providerId: "anthropic_api",
      capabilities: { tools: true, vision: true, streaming: true, resume: true, contextWindowTokens: 200_000 },
    },
  ];

  it("renders strictly isolated picker kinds and exact scientific model install actions", () => {
    const sciHtml = renderToStaticMarkup(
      <ScientificModelPicker
        models={scientificModels}
        onSelectReadyModel={() => {}}
        onRequestInstall={() => {}}
      />,
    );
    expect(sciHtml).toContain('data-picker-kind="scientific_model"');
    expect(sciHtml).toContain("Install CellGemma E4B · 15.6 GB");
    expect(sciHtml).toContain("Resume · 3.4 GB remaining");
    expect(sciHtml).toContain("Connect");
    expect(sciHtml).toContain("Show incompatible (1)");
    // Incompatible ESM-2 hidden by default and no LLM provider mixed in
    expect(sciHtml).not.toContain("ESM-2 8M");
    expect(sciHtml).not.toContain("Anthropic API");

    const computeHtml = renderToStaticMarkup(
      <ComputeTargetPicker
        targets={computeTargets}
        selectedTargetId="local-mps"
        offlineMode={true}
        onSelect={() => {}}
      />,
    );
    expect(computeHtml).toContain('data-picker-kind="compute_target"');
    expect(computeHtml).toContain("Local device only");
    expect(computeHtml).toContain("Unavailable while Offline Mode is enabled.");

    const agentHtml = renderToStaticMarkup(
      <AgentProviderPicker
        providers={agentProviders}
        models={agentModels}
        selectedProviderId="anthropic_api"
        selectedModelId="claude-sonnet-4-5"
        onSelectProvider={() => {}}
        onSelectModel={() => {}}
      />,
    );
    expect(agentHtml).toContain('data-picker-kind="agent_provider"');
    expect(agentHtml).toContain("separate from scientific models");
    expect(agentHtml).toContain("Tools: yes");
    expect(agentHtml).not.toContain("CellGemma");
  });

  it("renders separated storage, cached bytes, runtime, disk, memory, and insufficient-disk guard in ModelInstallSheet", () => {
    const plan: ModelInstallPlan = {
      adapterId: "cellgemma-e4b",
      displayName: "CellGemma E4B",
      variantId: "official-bf16",
      publisher: "Google DeepMind",
      upstreamRepoId: "google/cellgemma-e4b",
      upstreamCommitSha: "6212145e0131d3744171739ea5232afc6aaa7c76",
      executionMode: "local_weights",
      precision: "bfloat16",
      backendLabel: "PyTorch MPS",
      licenseSpdx: "Apache-2.0",
      licenseUrl: "https://www.apache.org/licenses/LICENSE-2.0",
      licenseGate: "open",
      usageRestrictions: ["research_only"],
      installState: "not_installed",
      networkDownloadBytes: 15_605_677_626,
      cachedBytesReused: 0,
      additionalInstalledBytes: 15_605_677_626,
      tempPeakDiskBytes: 20_000_000_000,
      availableDiskBytes: 12_000_000_000,
      runtimeDownloadBytes: 1_800_000_000,
      estimatedPeakMemory: {
        minBytes: 15_600_000_000,
        maxBytes: 18_000_000_000,
        provenance: "measured_m1_max",
      },
    };
    const html = renderToStaticMarkup(
      <ModelInstallSheet open={true} plan={plan} onClose={() => {}} onStartInstall={() => {}} />,
    );
    expect(html).toContain("Network download");
    expect(html).toContain("Cached bytes excluded");
    expect(html).toContain("Runtime environment (uv)");
    expect(html).toContain("Additional installed footprint");
    expect(html).toContain("Temporary peak disk");
    expect(html).toContain("Available disk space");
    expect(html).toContain("Estimated peak unified memory");
    expect(html).toContain("INSUFFICIENT_DISK");
    expect(html).toContain("15.6 GB");
    expect(html).toContain("var(--sk-accent-btn-fg, #FFFFFF)");

    // Verify busy install stage shows active stage label instead of static install text
    const busyHtml = renderToStaticMarkup(
      <ModelInstallSheet
        open={true}
        plan={{ ...plan, availableDiskBytes: 200_000_000_000 }}
        progress={{ stage: "verify", bytesDone: 31_385_380, bytesTotal: 31_385_380 }}
        onClose={() => {}}
        onStartInstall={() => {}}
        onCancelInstall={() => {}}
      />,
    );
    expect(busyHtml).toContain("Cancel install");
    expect(busyHtml).toContain("Verifying…");
  });
});

describe("Virtualization over 10k-100k rows and keyboard navigation", () => {
  it("computes O(1) virtual windows cleanly for 100,000 rows", () => {
    const win = computeVirtualWindow({
      totalCount: 100_000,
      rowHeight: 26,
      scrollTop: 520_000,
      viewportHeight: 360,
      overscan: 6,
    });
    expect(win.totalHeight).toBe(2_600_000);
    expect(win.startIndex).toBe(19_994);
    expect(win.endIndex).toBe(20_020);
    expect(win.visibleCount).toBe(26);
    expect(win.offsetY).toBe(19_994 * 26);
  });

  it("renders only a small DOM slice for 10,000 VirtualTable rows and preserves long gene ID tooltips", () => {
    const rows = Array.from({ length: 10_000 }, (_, i) => ({
      gene: i === 0 ? "ENSG00000141510_TP53_EXTENDED_TRANSCRIPT_VARIANT_001" : `GENE_${i}`,
      lfc: i === 1 ? null : Number(((i % 20) * 0.1 - 1).toFixed(3)),
    }));
    const html = renderToStaticMarkup(
      <VirtualTable
        rows={rows}
        getRowKey={(r) => r.gene}
        height={260}
        rowHeight={26}
        columns={[
          { key: "gene", header: "Gene ID", mono: true, sortable: true, getValue: (r) => r.gene },
          { key: "lfc", header: "Log2 FC", unit: "log2_fc", align: "right", sortable: true, getValue: (r) => r.lfc },
        ]}
      />,
    );
    expect(html).toContain('data-total-rows="10000"');
    const renderedMatch = html.match(/data-rendered-rows="(\d+)"/);
    expect(renderedMatch).not.toBeNull();
    expect(Number(renderedMatch?.[1])).toBeLessThan(35);
    expect(html).toContain('title="ENSG00000141510_TP53_EXTENDED_TRANSCRIPT_VARIANT_001"');
    expect(html).toContain(">—<");
  });

  it("caps and virtualizes 12,000 VirtualLogStream lines", () => {
    const lines: LogLineEntry[] = Array.from({ length: 12_000 }, (_, i) => ({
      seq: i + 1,
      stream: i % 10 === 0 ? "stderr" : "stdout",
      text: `Worker step ${i + 1}`,
    }));
    const html = renderToStaticMarkup(<VirtualLogStream lines={lines} maxBufferedLines={10_000} height={200} />);
    expect(html).toContain('data-total-lines="10000"');
    expect(html).toContain("capped at 10,000");
    const renderedMatch = html.match(/data-rendered-lines="(\d+)"/);
    expect(Number(renderedMatch?.[1])).toBeLessThan(40);
  });

  it("navigates list indices with Arrow, Home, End, and Page keys", () => {
    expect(nextListFocusIndex(0, "ArrowDown", 5)).toBe(1);
    expect(nextListFocusIndex(4, "ArrowDown", 5)).toBe(0);
    expect(nextListFocusIndex(0, "ArrowUp", 5)).toBe(4);
    expect(nextListFocusIndex(2, "Home", 5)).toBe(0);
    expect(nextListFocusIndex(2, "End", 5)).toBe(4);
    expect(nextListFocusIndex(0, "PageDown", 25, 10)).toBe(10);
    expect(nextListFocusIndex(5, "PageUp", 25, 10)).toBe(0);
  });
});

describe("Dense IDE primitives, scientific charts, and domain widgets", () => {
  it("renders all honest StatusBadge values, DataOriginTags, and IDE shell primitives", () => {
    const statuses: SilicoKitStatus[] = [
      "draft",
      "pending",
      "running",
      "criterion_met",
      "criterion_not_met",
      "inconclusive",
      "stale",
      "error",
      "installed",
      "not_installed",
    ];
    const html = renderToStaticMarkup(
      <div>
        {statuses.map((s) => (
          <StatusBadge key={s} status={s} />
        ))}
        <DataOriginTag origin="measured" />
        <DataOriginTag origin="predicted" />
        <DataOriginTag origin="computed" />
        <DataOriginTag origin="synthetic" />
        <SplitPane primary={<div>Sidebar</div>} secondary={<div>Canvas</div>} />
        <TabBar
          tabs={[
            { id: "t0", label: "Pinned View", pinned: true, closable: true },
            { id: "t1", label: "Experiment", dirty: true, closable: true },
          ]}
          activeId="t1"
          onSelect={() => {}}
          onClose={() => {}}
          onNewTab={() => {}}
        />
        <ShortcutsModal open={true} onClose={() => {}} />
        <TreeView
          nodes={[{ id: "data", label: "Data", kind: "group", children: [{ id: "d1", label: "tahoe_subset.h5ad" }] }]}
          defaultExpandedIds={["data"]}
          onSelect={() => {}}
        />
        <Toolbar actions={[{ id: "run", label: "Run", variant: "primary", shortcut: "⌘R", onClick: () => {} }]} />
        <CommandPalette open={true} items={[{ id: "c1", label: "New Experiment", group: "Experiments", onExecute: () => {} }]} onClose={() => {}} />
        <ModalSheet open={true} title="Sheet" onClose={() => {}}>Body</ModalSheet>
        <EmptyState title="No runs yet" description="Configure a manual experiment to begin." />
        <ErrorBanner code="PREFLIGHT_BLOCKED" message="Decoder mismatch." remediation="Select matching decoder." onRetry={() => {}} />
      </div>,
    );
    expect(html).toContain("Criterion met");
    expect(html).toContain("Criterion not met");
    expect(html).toContain('data-origin="measured"');
    expect(html).toContain('data-shape="diamond"');
    expect(html).toContain('role="separator"');
    expect(html).toContain('role="tablist"');
    expect(html).toContain("sk-tabbar-strip");
    expect(html).toContain('data-tab-pinned="true"');
    expect(html).toContain('data-tab-dirty="true"');
    expect(html).toContain('aria-label="New tab"');
    expect(html).toContain('aria-label="Open tabs menu"');
    expect(html).toContain("Keyboard Shortcuts");
    expect(html).toContain("⌘W");
    expect(html).toContain("⇧⌘W");
    expect(html).toContain("⌘/");
    expect(html).toContain('role="tree"');
    expect(html).toContain('role="toolbar"');
    expect(html).toContain("PREFLIGHT_BLOCKED");
  });

  it("decimates large scatter plots with explicit downsampling badge and renders all scientific charts", () => {
    const bigPoints = Array.from({ length: 3000 }, (_, i) => ({
      id: `g${i}`,
      x: i * 0.01,
      y: Math.sin(i * 0.05),
    }));
    const dec = decimateSeriesLttb(bigPoints, 200);
    expect(dec.downsampled).toBe(true);
    expect(dec.points.length).toBe(200);

    const html = renderToStaticMarkup(
      <div>
        <ScatterPlot
          title="Observed vs Predicted Delta"
          xLabel="Measured delta"
          xUnit="log2_fc"
          yLabel="Predicted delta"
          yUnit="log2_fc"
          showIdentityLine
          maxPointsPerSeries={200}
          series={[
            { id: "pred", label: "CellGemma E4B", origin: "predicted", points: bigPoints },
            { id: "obs", label: "Held-out observed", origin: "measured", points: [{ id: "m1", x: 0.2, y: 0.25 }, { id: "m2", x: Number.NaN, y: 0.1 }] },
          ]}
        />
        <ExpressionHeatmap
          title="Perturbation LFC Matrix"
          unit="log2_fc"
          origin="predicted"
          rowLabels={["ENSG00000136997_MYC_LONG_ID", "TP53"]}
          colLabels={["Panobinostat", "MYC_KD"]}
          values={[[-1.4, null], [0.8, 0.2]]}
        />
        <RankedTokenChart
          decoderLabel="tahoe"
          entries={[
            { rank: 1, geneSymbol: "CDKN1A", stage1Token: "RES_POS_001", stage2LogFoldChange: 2.15 },
            { rank: 2, geneSymbol: "MYC", stage1Token: "RES_NEG_002", stage2LogFoldChange: -1.82 },
          ]}
        />
        <DistributionPlot
          title="Predicted vs Measured LFC Distribution"
          xLabel="Log2 fold change"
          unit="log2_fc"
          series={[
            { id: "m", label: "Measured", origin: "measured", values: [-1, -0.5, 0, 0.5, 1, null] },
            { id: "p", label: "Predicted", origin: "predicted", values: [-0.8, -0.3, 0.1, 0.4, 0.9] },
          ]}
        />
      </div>,
    );
    expect(html).toContain('data-downsampled="true"');
    expect(html).toContain("missing = 1");
    expect(html).toContain("Export Observed vs Predicted Delta as SVG");
    expect(html).toContain("sk-na-hatch");
    expect(html).toContain("Stage 1 · Ranked Residual Tokens");
    expect(html).toContain("Stage 2 · Decoded LFC");
  });

  it("renders SequenceViewer with non-structure disclaimer, DagGraphCanvas, AssertionBuilder, and ApprovalCard", () => {
    const draft = {
      id: "compare-baseline",
      claimText: "CellGemma improves Pearson correlation over zero-change baseline.",
      metricRef: "metrics/delta_pearson",
      baselineRef: "metrics/baseline_pearson",
      operator: "difference_gte" as const,
      threshold: 0.05,
      evaluationSplit: "heldout-v1",
      aggregation: "per_condition_mean",
      rationale: "Minimum practical delta improvement.",
    };
    const yaml = serializeAssertionToYaml(draft);
    expect(yaml).toContain("operator: difference_gte");
    expect(yaml).toContain("threshold: 0.05");

    const html = renderToStaticMarkup(
      <div>
        <SequenceViewer
          sequenceId="P04637"
          sequence="MEEPQSDPSVEPPLSQETFSDLWKLLPENNVLSPLPSQAM"
          perResidueNorms={Array.from({ length: 40 }, (_, i) => 1.2 + (i % 5) * 0.2)}
          importedStructure={{
            sourceFileName: "1tup.pdb",
            format: "pdb",
            caAtoms: [
              { chain: "A", residueIndex: 1, residueName: "MET", x: 0, y: 0, z: 0 },
              { chain: "A", residueIndex: 2, residueName: "GLU", x: 3.8, y: 1.2, z: 0.5 },
            ],
          }}
        />
        <DagGraphCanvas
          nodes={[
            {
              nodeId: "n1",
              kind: "adapter_inference",
              label: "CellGemma E4B",
              state: "completed",
              x: 20,
              y: 40,
              inputPorts: [{ portId: "in", semanticType: "AnnDataPerturbation" }],
              outputPorts: [{ portId: "out", semanticType: "PredictedExpression" }],
            },
            {
              nodeId: "n2",
              kind: "assertion",
              label: "Compare Baseline",
              state: "stale",
              x: 280,
              y: 40,
              inputPorts: [{ portId: "in", semanticType: "MetricRecord" }],
              outputPorts: [],
            },
          ]}
          edges={[
            {
              edgeId: "e1",
              sourceNodeId: "n1",
              sourcePortId: "out",
              targetNodeId: "n2",
              targetPortId: "in",
              stale: true,
            },
          ]}
        />
        <AssertionBuilder value={draft} status="criterion_met" onChange={() => {}} />
        <ApprovalCard
          approvalId="appr_01"
          toolName="remote_worker_upload"
          serverId="silicokit_core"
          riskLevel="network_egress"
          summary="Upload prepared perturbation subset to user-owned SSH worker."
          argsRedacted={{ target: "ssh://gpu-box.lab", token: "[REDACTED]" }}
          egressPreview={{ destinationHost: "ssh://gpu-box.lab", byteCount: 4_500_000, files: ["subset.h5ad"] }}
          onApprove={() => {}}
          onDeny={() => {}}
        />
      </div>,
    );
    expect(html).toContain('data-non-structure-disclaimer="true"');
    expect(html).toContain("not 3D atomic protein structures");
    expect(html).toContain("Imported Structure Cα Backbone — 1tup.pdb");
    expect(html).toContain('data-edge-stale="true"');
    expect(html).toContain("not automatic proof");
    expect(html).toContain('data-egress-preview="true"');
    expect(html).toContain("4.5 MB");
  });
});
