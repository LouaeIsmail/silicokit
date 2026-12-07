import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import {
  AgentAssistantPane,
  AssertionsEvidenceScreen,
  ComputeQueueScreen,
  CoverageExplorerScreen,
  DataWorkspaceScreen,
  ExtensionsManagerScreen,
  LiteratureLibraryScreen,
  ManualExperimentScreen,
  ModelLibraryScreen,
  NotebooksTerminalScreen,
  ResultsInspectorScreen,
  SensitivityMatrixScreen,
  SettingsSecurityScreen,
  ValidationDebugScreen,
  WelcomeScreen,
  WorkflowDagScreen,
} from "../index.js";

const noop = () => {};

describe("Desktop screens (M01-M16) empty, loading, error, and populated states", () => {
  it("renders WelcomeScreen with zero-login onboarding, preflight, and skippable setup cards", () => {
    const html = renderToStaticMarkup(
      <WelcomeScreen
        preflight={{
          osVersion: "macOS 27.2",
          arch: "aarch64",
          unifiedMemoryBytes: 64_000_000_000,
          availableDiskBytes: 240_000_000_000,
          mpsAvailable: true,
          mlxAvailable: true,
          uvAvailable: true,
          offlineMode: false,
        }}
        recentProjects={[]}
        examples={[
          {
            id: "cellgemma-ref",
            title: "CellGemma E4B Reference Perturbation",
            modelName: "CellGemma E4B",
            taskLabel: "Perturbation Prediction",
            description: "Two-stage residual token + decoder expression example.",
            requiresInstall: true,
            licenseSpdx: "Apache-2.0",
          },
        ]}
        installedModelCount={1}
        agentConfigured={false}
        onOpenExample={noop}
        onNewProject={noop}
        onOpenProject={noop}
        onOpenRecentProject={noop}
        onOpenModelLibrary={noop}
        onOpenComputeSettings={noop}
        onOpenAgentSettings={noop}
      />,
    );
    expect(html).toContain("Open Example");
    expect(html).toContain("New Project");
    expect(html).toContain("Open Project");
    expect(html).toContain("Dismiss");
    expect(html).toContain("64.0 GB");
    expect(html).toContain("Computational biology workbench for Apple Silicon. Research use only.");

    const loadingHtml = renderToStaticMarkup(
      <WelcomeScreen
        loading={true}
        recentProjects={[]}
        examples={[]}
        installedModelCount={0}
        agentConfigured={false}
        onOpenExample={noop}
        onNewProject={noop}
        onOpenProject={noop}
        onOpenRecentProject={noop}
        onOpenModelLibrary={noop}
        onOpenComputeSettings={noop}
        onOpenAgentSettings={noop}
      />,
    );
    expect(loadingHtml).toContain('aria-busy="true"');
  });

  it("renders ModelLibraryScreen with dynamic install labels and error state", () => {
    const html = renderToStaticMarkup(
      <ModelLibraryScreen
        models={[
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
        ]}
        error={{ code: "OFFLINE_MODE_BLOCKED", message: "Manifest refresh blocked offline." }}
        onRefreshRegistry={noop}
        onSelectModelForInstall={noop}
        onUseModel={noop}
        onCloseInstallSheet={noop}
        onStartInstall={noop}
        onInstallCustomAdapter={noop}
      />,
    );
    expect(html).toContain("Install CellGemma E4B · 15.6 GB");
    expect(html).toContain("OFFLINE_MODE_BLOCKED");
    expect(html).toContain("Review &amp; Install Adapter");
  });

  it("renders ManualExperimentScreen with strictly separated pickers and M06 preflight blockers", () => {
    const html = renderToStaticMarkup(
      <ManualExperimentScreen
        draft={{
          name: "Panobinostat K562 Reference",
          adapterId: "cellgemma-e4b",
          variantId: "official-bf16",
          taskId: "perturbation_prediction",
          computeTargetId: "local-mps",
          datasetRevisionId: "ds_01",
          precision: "bfloat16",
          seed: 42,
          params: { decoder: "tahoe", max_new_tokens: 8192 },
        }}
        models={[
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
            installState: "ready",
            validationStatus: "reference_parity_verified",
            licenseSpdx: "Apache-2.0",
            licenseGate: "open",
            precision: "bfloat16",
            backendLabel: "PyTorch MPS",
            compatible: true,
          },
        ]}
        computeTargets={[
          {
            pickerKind: "compute_target",
            id: "local-mps",
            name: "Local Apple Silicon",
            kind: "local_apple_silicon",
            backend: "pytorch_mps",
            deviceLabel: "Apple M1 Max (64 GB)",
            dataDestinationLabel: "Local device only",
            maxConcurrentHeavyJobs: 1,
            requiresNetwork: false,
            compatible: true,
          },
        ]}
        schemaFields={[
          { key: "decoder", label: "Expression Decoder", type: "select", options: ["tahoe", "nadig"], required: true },
          { key: "max_new_tokens", label: "Max New Tokens", type: "number", unit: "tokens", advanced: true },
        ]}
        preflightFindings={[
          {
            ruleId: "M06-DECODER-MATCH",
            ruleVersion: "1.0",
            severity: "error",
            message: "Selected decoder does not match perturbation context.",
            evidence: "context=K562, decoder=tahoe",
            remediation: "Select nadig decoder.",
          },
          {
            ruleId: "M06-NORM-STATE",
            ruleVersion: "1.0",
            severity: "warning",
            message: "Normalization metadata unverified.",
            evidence: "normalization_state=unknown",
            remediation: "Confirm CP10K+log1p.",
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
      />,
    );
    expect(html).toContain('data-picker-kind="scientific_model"');
    expect(html).toContain('data-picker-kind="compute_target"');
    expect(html).not.toContain('data-picker-kind="agent_provider"');
    expect(html).toContain("M06-DECODER-MATCH");
    expect(html).toContain("Override justification:");
    expect(html).toContain("Examples");
  });

  it("renders DataWorkspaceScreen, ResultsInspectorScreen, ValidationDebugScreen, and AssertionsEvidenceScreen", () => {
    const dataHtml = renderToStaticMarkup(
      <DataWorkspaceScreen
        datasets={[
          {
            revisionId: "rev_1",
            name: "tahoe_sample.h5ad",
            format: "h5ad",
            origin: "measured",
            rowCount: 1200,
            colCount: 19968,
            isSparse: true,
            normalizationState: "cp10k_log1p",
            featureNamespace: "hgnc_symbol",
            missingFraction: 0.012,
            transformHistory: ["filter_genes"],
          },
        ]}
        previewRows={[{ gene: "CDKN1A", expr: 2.41 }]}
        previewColumns={["gene", "expr"]}
        publicHits={[]}
        offlineMode={true}
        onSelectDataset={noop}
        onImportLocalFile={noop}
        onSearchPublic={noop}
        onConfirmDownloadPublic={noop}
        onApplyTransform={noop}
        onRevertTransform={noop}
        onExportDataset={noop}
      />,
    );
    expect(dataHtml).toContain("Sparse backed");
    expect(dataHtml).toContain("tahoe_sample.h5ad");

    const resultsHtml = renderToStaticMarkup(
      <ResultsInspectorScreen
        runId="run_01"
        runLabel="CellGemma E4B"
        decoderLabel="tahoe"
        tableRows={[
          {
            geneId: "ENSG00000124762",
            geneSymbol: "CDKN1A",
            controlExpression: 1.1,
            predictedExpression: 3.2,
            logFoldChange: 2.1,
            stage1Rank: 1,
            origin: "predicted",
          },
        ]}
        rankedTokens={[{ rank: 1, geneSymbol: "CDKN1A", stage1Token: "RES_POS_001", stage2LogFoldChange: 2.1 }]}
        scatterSeries={[]}
        distributionSeries={[]}
        onExportReport={noop}
        onExportTableCsv={noop}
      />,
    );
    expect(resultsHtml).toContain("Stage 1 · Ranked Residual Tokens");
    expect(resultsHtml).toContain("Export PDF Report");

    const valHtml = renderToStaticMarkup(
      <ValidationDebugScreen
        splitId="heldout-v1"
        blindedCommitted={true}
        blindedCommitHash="abcdef0123456789abcdef"
        unblinded={false}
        leakageChecks={[{ id: "l1", label: "Disjoint perturbations", passed: true, detail: "0 overlapping IDs" }]}
        metrics={[
          {
            metricKey: "metrics/delta_pearson",
            displayName: "Delta Pearson r",
            unit: "pearson_r",
            modelValue: 0.62,
            baselineName: "zero_change",
            baselineValue: 0.0,
            deltaOverBaseline: 0.62,
            denominatorN: 200,
            missingN: 0,
            replicateUnit: "condition",
            trainingExposure: "domain_overlap_possible",
          },
        ]}
        discrepancies={[]}
        backendParity={[]}
        onCommitBlindedSplit={noop}
        onRevealBlindedEvaluation={noop}
        onRunEvaluation={noop}
      />,
    );
    expect(valHtml).toContain("Unblind &amp; Evaluate Held-Out Split");
    expect(valHtml).toContain("domain_overlap_possible");

    const assertHtml = renderToStaticMarkup(
      <AssertionsEvidenceScreen
        activeDraft={{
          id: "assert-1",
          claimText: "Improves correlation over baseline.",
          metricRef: "metrics/delta_pearson",
          baselineRef: "metrics/baseline_pearson",
          operator: "difference_gte",
          threshold: 0.05,
          rationale: "Practical delta.",
        }}
        activeStatus="stale"
        staleAssertionCount={2}
        history={[]}
        evidenceNodes={[]}
        evidenceEdges={[]}
        onChangeDraft={noop}
        onEvaluateThresholdOnly={noop}
        onRecomputeAllStale={noop}
      />,
    );
    expect(assertHtml).toContain("Re-evaluate Stale (2)");
    expect(assertHtml).toContain("not automatic proof");
  });

  it("renders CoverageExplorer, SensitivityMatrix, WorkflowDag, Literature, and NotebooksTerminal screens", () => {
    const covHtml = renderToStaticMarkup(
      <CoverageExplorerScreen
        indexRevision="scperturb-v1.4"
        indexedRowCount={42}
        rows={[]}
        onSearch={noop}
        onRefreshIndex={noop}
        onCreateDraftFromRow={noop}
      />,
    );
    expect(covHtml).toContain('data-non-novelty-disclaimer="true"');
    expect(covHtml).toContain("does not imply biological novelty");

    const sensHtml = renderToStaticMarkup(
      <SensitivityMatrixScreen
        axes={[
          { paramKey: "norm", label: "Normalization", values: ["cp10k_log1p", "raw"] },
          { paramKey: "threshold", label: "Threshold", values: ["0.05", "0.10"] },
        ]}
        maxBranchesCap={16}
        estimatedNewRuns={3}
        estimatedCachedRuns={1}
        branches={[]}
        onPreviewMatrix={noop}
        onRunMatrix={noop}
        onCancelMatrix={noop}
        onExportMatrix={noop}
      />,
    );
    expect(sensHtml).toContain("Combinations: 4");

    const dagHtml = renderToStaticMarkup(
      <WorkflowDagScreen
        workflowName="CellGemma Validation DAG"
        revisionNum={3}
        nodes={[]}
        edges={[]}
        validationErrors={[]}
        templates={[{ id: "t1", name: "Perturbation Eval", description: "Prepare -> Infer -> Evaluate" }]}
        importPreview={{
          archivePath: "/tmp/proj.silicokit-bundle.tar.gz",
          bundleSchemaVersion: 1,
          projectName: "Demo",
          containsSecrets: false,
          fileCount: 14,
          checksumVerified: true,
          warnings: [],
        }}
        onSelectNode={noop}
        onValidateDag={noop}
        onRunSelectedSubgraph={noop}
        onApplyTemplate={noop}
        onCompareBranchDiff={noop}
        onExportPortableBundle={noop}
        onInspectBundleImport={noop}
        onConfirmBundleImport={noop}
      />,
    );
    expect(dagHtml).toContain("Checksums verified");
    expect(dagHtml).toContain("contains_secrets=false");

    const litHtml = renderToStaticMarkup(
      <LiteratureLibraryScreen
        citations={[]}
        searchCandidates={[]}
        onSearchLiterature={noop}
        onSaveCitation={noop}
        onLinkCitationToNode={noop}
      />,
    );
    expect(litHtml).toContain("Search primary literature and link citations");

    const nbHtml = renderToStaticMarkup(
      <NotebooksTerminalScreen
        workspaceRoot="/Users/researcher/proj"
        environmentLabel="cellgemma-arm64-py312"
        rRuntimeAvailable={false}
        terminalLines={[]}
        terminalRunning={false}
        cells={[]}
        onSendTerminalCommand={noop}
        onStopTerminalProcess={noop}
        onClearTerminal={noop}
        onRunNotebookCell={noop}
        onInterruptKernel={noop}
        onAddCell={noop}
      />,
    );
    expect(nbHtml).toContain("cellgemma-arm64-py312");
    expect(nbHtml).toContain("R runtime: Not installed");
  });

  it("renders AgentAssistantPane (hidden vs visible), ExtensionsManager, ComputeQueue, and SettingsSecurity", () => {
    // Hidden by default for manual-first workflow
    const hiddenAssistant = renderToStaticMarkup(
      <AgentAssistantPane
        visible={false}
        providers={[]}
        models={[]}
        mode="plan"
        sessionStatus="idle"
        messages={[]}
        pendingApprovals={[]}
        onHidePane={noop}
        onSwitchToManual={noop}
        onSelectProvider={noop}
        onSelectModel={noop}
        onChangeMode={noop}
        onSendMessage={noop}
        onInterrupt={noop}
        onApproveTool={noop}
        onDenyTool={noop}
      />,
    );
    expect(hiddenAssistant).toBe("");

    const visibleAssistant = renderToStaticMarkup(
      <AgentAssistantPane
        visible={true}
        providers={[
          {
            pickerKind: "agent_provider",
            providerId: "anthropic_api",
            displayName: "Anthropic API",
            transportKind: "direct_api",
            authStatus: "authenticated",
            verificationStatus: "live_verified",
          },
        ]}
        models={[{ modelId: "claude-sonnet-4-5", displayName: "Claude Sonnet 4.5", providerId: "anthropic_api" }]}
        selectedProviderId="anthropic_api"
        selectedModelId="claude-sonnet-4-5"
        mode="plan"
        sessionStatus="awaiting_approval"
        messages={[]}
        pendingApprovals={[
          {
            approvalId: "appr_1",
            toolName: "run_experiment",
            serverId: "silicokit_core",
            riskLevel: "heavy_compute",
            summary: "Run CellGemma E4B locally on M1 Max.",
            argsRedacted: { adapter_id: "cellgemma-e4b" },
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
      />,
    );
    expect(visibleAssistant).toContain('data-picker-kind="agent_provider"');
    expect(visibleAssistant).toContain("Switch to Manual");
    expect(visibleAssistant).toContain("Approve once");

    const extHtml = renderToStaticMarkup(
      <ExtensionsManagerScreen
        mcpServers={[]}
        localMcpServeActive={false}
        plugins={[]}
        skills={[]}
        computerUse={{
          optInEnabled: false,
          activeSession: false,
          screenRecordingGranted: false,
          accessibilityGranted: false,
        }}
        onToggleMcpServer={noop}
        onTestMcpServer={noop}
        onToggleLocalMcpServe={noop}
        onTogglePlugin={noop}
        onToggleComputerUseOptIn={noop}
        onEmergencyStopComputerUse={noop}
      />,
    );
    expect(extHtml).toContain("Emergency Stop All");
    expect(extHtml).toContain("Status: Off");

    const compHtml = renderToStaticMarkup(
      <ComputeQueueScreen
        targets={[]}
        jobs={[]}
        resources={{
          appRssBytes: 185_000_000,
          workerRssBytes: 0,
          availableMemoryBytes: 42_000_000_000,
          loadedModels: [],
        }}
        offlineMode={true}
        onSelectTarget={noop}
        onToggleOfflineMode={noop}
        onCancelJob={noop}
        onRetryJob={noop}
        onUnloadIdleModels={noop}
        onAddRemoteWorker={noop}
      />,
    );
    expect(compHtml).toContain("Offline Mode: ON");
    expect(compHtml).toContain(">None<");

    const settingsHtml = renderToStaticMarkup(
      <SettingsSecurityScreen
        theme="system"
        uiFontScale="default"
        cacheDir="~/Library/Caches/org.silicokit.desktop"
        telemetryDisabled={true}
        secrets={[
          { accountId: "hf_token", label: "Hugging Face Token (Gated Models)", storage: "keychain" },
          { accountId: "openai_api_key", label: "OpenAI API Key (Optional Agent)", storage: "none" },
        ]}
        onChangeTheme={noop}
        onChangeFontScale={noop}
        onSaveSecret={noop}
        onDeleteSecret={noop}
        onTestSecretConnection={noop}
        onExportSafeSettings={noop}
        onImportSafeSettings={noop}
      />,
    );
    expect(settingsHtml).toContain('type="password"');
    expect(settingsHtml).toContain("org.silicokit.desktop");
    expect(settingsHtml).toContain("<strong>Disabled</strong>");
  });
});
