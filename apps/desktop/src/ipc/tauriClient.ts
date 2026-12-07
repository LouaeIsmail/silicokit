import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  TAURI_EVENT_CHANNELS,
  type AgentSession,
  type Approval,
  type ApprovalDecision,
  type Artifact,
  type AssertionEvaluation,
  type AssertionRevision,
  type Citation,
  type ComputeTarget,
  type CoverageQuery,
  type DatasetRevision,
  type EntityId,
  type ExperimentDraft,
  type HardwarePreflight,
  type PreflightReport,
  type Project,
  type RelativePath,
  type Run,
  type SensitivityMatrixSpec,
  type StructuredError,
  type WarningOverride,
  type WorkflowRevision,
  type WorkflowValidationReport,
} from "@silicokit/contracts";
import type {
  AgentModelInfo,
  AgentProviderStatus,
  AgentStreamEvent,
  AppSettings,
  AppSettingsPatch,
  BlindedCommitment,
  BlindedSplitSpec,
  BundleExportOptions,
  BundleExportResult,
  BundleInspectionReport,
  CitationCandidate,
  CitationDraft,
  ComputerUsePermissionStatus,
  CoverageIndexMeta,
  CoverageSearchResult,
  CreateAgentSessionRequest,
  CreateProjectRequest,
  DatasetImportMeta,
  DatasetPreview,
  DownloadJobHandle,
  EvaluationRequest,
  EvaluationSummary,
  EvidenceGraphSnapshot,
  EvidenceStaleEvent,
  ExportResult,
  FileContent,
  FileMeta,
  InspectQuery,
  InspectResult,
  InstallProgressEvent,
  McpCapabilitiesReport,
  McpServerConfig,
  ModelCatalogItem,
  NotebookOutputEvent,
  PageRequest,
  PluginRecord,
  ProjectSummary,
  ProjectTreeNode,
  PublicDatasetHit,
  PublicDatasetSource,
  QueueSnapshot,
  ReclaimedBytes,
  ReindexReport,
  RemoteHandshakeReport,
  RemoteWorkerConfig,
  ReportRequest,
  ResolvedInstallPlan,
  ResourceMetricsEvent,
  RunComparison,
  RunDetail,
  RunFilter,
  RunLogBatchEvent,
  RunStreamEvent,
  RunSummary,
  RuntimeDiagnostics,
  SavedProjectLayout,
  SecretAccount,
  SecretStatus,
  SecretStorageMode,
  SecretTestResult,
  SensitivityComparison,
  SensitivityJobHandle,
  SensitivityPlanPreview,
  SkillRecord,
  TerminalDataEvent,
  TransformStepSpec,
  UninstallImpact,
  UnloadReport,
  WorkflowRevisionDraft,
  AssertionUpsertRequest,
} from "./types.js";

export type { UnlistenFn };

export interface IpcTransport {
  isAvailable(): boolean;
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  listen<T>(eventName: string, handler: (payload: T) => void): Promise<UnlistenFn>;
}

export class BackendUnavailableError extends Error {
  public readonly structured: StructuredError;
  public readonly command: string;

  public constructor(command: string) {
    super(
      `SilicoKit native desktop backend is unavailable in browser preview (command '${command}'). Launch via the macOS Tauri app or inject a test transport.`,
    );
    this.name = "BackendUnavailableError";
    this.command = command;
    this.structured = {
      code: "INTERNAL_ERROR",
      message: this.message,
      recoverable: true,
      remediation: "Run SilicoKit through the native macOS desktop app (`SilicoKit.app`) rather than a standalone browser tab.",
      details: { command, tauri_runtime_present: false },
    };
  }
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function createNativeTauriTransport(): IpcTransport {
  return {
    isAvailable: isTauriRuntime,
    async invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
      if (!isTauriRuntime()) {
        throw new BackendUnavailableError(command);
      }
      return tauriInvoke<T>(command, args);
    },
    async listen<T>(eventName: string, handler: (payload: T) => void): Promise<UnlistenFn> {
      if (!isTauriRuntime()) {
        // Honest no-op unlisten in standalone browser preview; never emits fake events.
        return () => {};
      }
      return tauriListen<T>(eventName, (event) => {
        handler(event.payload);
      });
    },
  };
}

export interface SilicoKitIpcClient {
  readonly isBackendAvailable: () => boolean;

  readonly system: {
    preflight(): Promise<HardwarePreflight>;
    diagnostics(): Promise<RuntimeDiagnostics>;
    getSettings(): Promise<AppSettings>;
    updateSettings(patch: AppSettingsPatch): Promise<AppSettings>;
    exportSafeSettings(destPath: string): Promise<ExportResult>;
    importSafeSettings(srcPath: string): Promise<AppSettings>;
    setOfflineMode(enabled: boolean): Promise<boolean>;
  };

  /**
   * Keychain / session-only secret metadata operations.
   * Raw secret strings are sent one-way to Rust and NEVER returned or stored in localStorage.
   */
  readonly secrets: {
    set(account: SecretAccount, value: string, mode: Exclude<SecretStorageMode, "none">): Promise<SecretStatus>;
    delete(account: SecretAccount): Promise<SecretStatus>;
    status(): Promise<Record<string, SecretStatus>>;
    testConnection(account: SecretAccount): Promise<SecretTestResult>;
  };

  readonly models: {
    list(filter?: { task_id?: string; include_incompatible?: boolean }): Promise<ModelCatalogItem[]>;
    resolveSize(adapterId: string, variantId: string, optionalAssets?: string[]): Promise<ResolvedInstallPlan>;
    installStart(
      planId: EntityId,
      acceptedLicense: boolean,
      approvedPickleSha256s?: string[],
    ): Promise<DownloadJobHandle>;
    installPauseOrCancel(jobId: EntityId): Promise<void>;
    installResume(jobId: EntityId): Promise<DownloadJobHandle>;
    repair(modelRevisionId: EntityId): Promise<DownloadJobHandle>;
    uninstallPreview(modelRevisionId: EntityId): Promise<UninstallImpact>;
    uninstallConfirm(modelRevisionId: EntityId, force: boolean): Promise<ReclaimedBytes>;
  };

  readonly projects: {
    listRecent(): Promise<ProjectSummary[]>;
    create(req: CreateProjectRequest): Promise<Project>;
    open(path: string): Promise<Project>;
    openExample(exampleId: string, destDir: string): Promise<Project>;
    duplicate(projectId: EntityId, newName: string, destDir: string): Promise<Project>;
    archive(projectId: EntityId): Promise<Project>;
    listTree(projectId: EntityId): Promise<ProjectTreeNode[]>;
    readFile(projectId: EntityId, relPath: RelativePath, byteLimit?: number): Promise<FileContent>;
    writeFile(projectId: EntityId, relPath: RelativePath, content: string): Promise<FileMeta>;
    saveLayout(projectId: EntityId, layout: SavedProjectLayout): Promise<void>;
    loadLayout(projectId: EntityId): Promise<SavedProjectLayout | null>;
    reindex(projectId: EntityId): Promise<ReindexReport>;
  };

  readonly datasets: {
    searchPublic(source: PublicDatasetSource, query: string, limit?: number): Promise<PublicDatasetHit[]>;
    downloadPublic(projectId: EntityId, hit: PublicDatasetHit, confirmed: boolean): Promise<DownloadJobHandle>;
    importLocal(projectId: EntityId, srcPath: string, metadata: DatasetImportMeta): Promise<DatasetRevision>;
    preview(projectId: EntityId, datasetRevisionId: EntityId, page: PageRequest): Promise<DatasetPreview>;
    prepare(projectId: EntityId, datasetRevisionId: EntityId, steps: TransformStepSpec[]): Promise<DatasetRevision>;
    exportDataset(projectId: EntityId, datasetRevisionId: EntityId, format: string, destPath: string): Promise<Artifact>;
  };

  readonly experiments: {
    preflight(projectId: EntityId, draft: ExperimentDraft): Promise<PreflightReport>;
    runStart(projectId: EntityId, draft: ExperimentDraft, warningOverrides?: WarningOverride[]): Promise<Run>;
    listRuns(projectId: EntityId, filter?: RunFilter): Promise<RunSummary[]>;
    getRun(projectId: EntityId, runId: EntityId): Promise<RunDetail>;
    cancelRun(projectId: EntityId, runId: EntityId): Promise<void>;
    forkDraft(projectId: EntityId, runId: EntityId): Promise<ExperimentDraft>;
    compareRuns(projectId: EntityId, runAId: EntityId, runBId: EntityId): Promise<RunComparison>;
  };

  readonly artifacts: {
    inspect(projectId: EntityId, artifactId: EntityId, query: InspectQuery): Promise<InspectResult>;
    generateReport(projectId: EntityId, req: ReportRequest): Promise<Artifact>;
  };

  readonly validation: {
    commitBlindedSplit(projectId: EntityId, spec: BlindedSplitSpec): Promise<BlindedCommitment>;
    evaluate(projectId: EntityId, req: EvaluationRequest): Promise<EvaluationSummary>;
  };

  readonly assertions: {
    upsert(projectId: EntityId, req: AssertionUpsertRequest): Promise<AssertionRevision>;
    evaluate(projectId: EntityId, assertionRevisionId: EntityId): Promise<AssertionEvaluation>;
    history(projectId: EntityId, assertionId: EntityId): Promise<AssertionEvaluation[]>;
    evidenceGraph(projectId: EntityId): Promise<EvidenceGraphSnapshot>;
  };

  readonly coverage: {
    search(query: CoverageQuery): Promise<CoverageSearchResult>;
    refreshIndex(sourceId: string): Promise<CoverageIndexMeta>;
    createDraftFromEntry(projectId: EntityId, entryId: EntityId): Promise<ExperimentDraft>;
  };

  readonly sensitivity: {
    preview(projectId: EntityId, spec: SensitivityMatrixSpec): Promise<SensitivityPlanPreview>;
    run(projectId: EntityId, spec: SensitivityMatrixSpec): Promise<SensitivityJobHandle>;
    compare(projectId: EntityId, sensitivityId: EntityId): Promise<SensitivityComparison>;
  };

  readonly workflows: {
    validate(projectId: EntityId, dag: WorkflowRevisionDraft): Promise<WorkflowValidationReport>;
    save(projectId: EntityId, dag: WorkflowRevisionDraft): Promise<WorkflowRevision>;
    run(projectId: EntityId, workflowRevisionId: EntityId, targetNodeIds?: string[]): Promise<Run[]>;
  };

  readonly bundles: {
    exportBundle(projectId: EntityId, options: BundleExportOptions): Promise<BundleExportResult>;
    inspectBundle(archivePath: string): Promise<BundleInspectionReport>;
    importBundle(archivePath: string, destDir: string, trustApproved: boolean): Promise<Project>;
  };

  readonly literature: {
    search(source: Citation["source_api"], query: string, limit?: number): Promise<CitationCandidate[]>;
    saveCitation(projectId: EntityId, citation: CitationDraft): Promise<Citation>;
    listCitations(projectId: EntityId): Promise<Citation[]>;
  };

  readonly agent: {
    discoverProviders(): Promise<AgentProviderStatus[]>;
    listModels(providerId: AgentProviderStatus["provider_id"]): Promise<AgentModelInfo[]>;
    createSession(projectId: EntityId, req: CreateAgentSessionRequest): Promise<AgentSession>;
    sendMessage(projectId: EntityId, sessionId: EntityId, message: string, attachments?: EntityId[]): Promise<void>;
    interrupt(sessionId: EntityId): Promise<void>;
    respondApproval(
      projectId: EntityId,
      approvalId: EntityId,
      decision: Extract<ApprovalDecision, "approved" | "denied">,
      justification?: string,
    ): Promise<Approval>;
  };

  readonly extensions: {
    listMcpServers(): Promise<McpServerConfig[]>;
    configureMcpServer(cfg: McpServerConfig): Promise<McpServerConfig>;
    testMcpServer(serverId: string): Promise<McpCapabilitiesReport>;
    listPlugins(): Promise<PluginRecord[]>;
    installLocalPlugin(dirPath: string, trustApproved: boolean): Promise<PluginRecord>;
    listSkills(projectId: EntityId): Promise<SkillRecord[]>;
  };

  readonly terminal: {
    spawn(projectId: EntityId, cols: number, rows: number): Promise<string>;
    write(sessionId: string, dataB64: string): Promise<void>;
    resize(sessionId: string, cols: number, rows: number): Promise<void>;
    kill(sessionId: string): Promise<void>;
  };

  readonly notebooks: {
    startKernel(projectId: EntityId, envLockId: EntityId): Promise<string>;
    executeCell(kernelId: string, code: string): Promise<string>;
    interruptKernel(kernelId: string): Promise<void>;
    shutdownKernel(kernelId: string): Promise<void>;
  };

  readonly computerUse: {
    status(): Promise<ComputerUsePermissionStatus>;
    stopAll(): Promise<void>;
  };

  readonly compute: {
    listTargets(): Promise<ComputeTarget[]>;
    queueStatus(): Promise<QueueSnapshot>;
    unloadIdleWorkers(adapterId?: string): Promise<UnloadReport>;
    addRemoteWorker(cfg: RemoteWorkerConfig): Promise<ComputeTarget>;
    testRemoteWorker(targetId: EntityId): Promise<RemoteHandshakeReport>;
  };

  readonly events: {
    onInstallProgress(handler: (e: InstallProgressEvent) => void): Promise<UnlistenFn>;
    onRunEvent(handler: (e: RunStreamEvent) => void): Promise<UnlistenFn>;
    onRunLogBatch(handler: (e: RunLogBatchEvent) => void): Promise<UnlistenFn>;
    onEvidenceStale(handler: (e: EvidenceStaleEvent) => void): Promise<UnlistenFn>;
    onAgentStream(handler: (e: AgentStreamEvent) => void): Promise<UnlistenFn>;
    onTerminalData(handler: (e: TerminalDataEvent) => void): Promise<UnlistenFn>;
    onNotebookOutput(handler: (e: NotebookOutputEvent) => void): Promise<UnlistenFn>;
    onResourceMetrics(handler: (e: ResourceMetricsEvent) => void): Promise<UnlistenFn>;
  };
}

export function createSilicoKitClient(transport: IpcTransport = createNativeTauriTransport()): SilicoKitIpcClient {
  return {
    isBackendAvailable: () => transport.isAvailable(),

    system: {
      preflight: () => transport.invoke<HardwarePreflight>("system_preflight"),
      diagnostics: () => transport.invoke<RuntimeDiagnostics>("runtime_status"),
      getSettings: () => transport.invoke<AppSettings>("settings_get"),
      updateSettings: (patch) => transport.invoke<AppSettings>("settings_update", { patch }),
      exportSafeSettings: (destPath) => transport.invoke<ExportResult>("settings_export_safe", { dest_path: destPath }),
      importSafeSettings: (srcPath) => transport.invoke<AppSettings>("settings_import_safe", { src_path: srcPath }),
      setOfflineMode: (enabled) => transport.invoke<boolean>("offline_mode_set", { enabled }),
    },

    secrets: {
      set: (account, value, mode) =>
        transport.invoke<SecretStatus>("secret_store_set", { account, value, mode }),
      delete: (account) =>
        transport.invoke<SecretStatus>("secret_store_delete", { account }),
      status: () => transport.invoke<Record<string, SecretStatus>>("secret_store_status"),
      testConnection: (account) =>
        transport.invoke<SecretTestResult>("secret_store_test", { account }),
    },

    models: {
      list: (filter) => transport.invoke<ModelCatalogItem[]>("models_list", { filter: filter ?? null }),
      resolveSize: (adapterId, variantId, optionalAssets = []) =>
        transport.invoke<ResolvedInstallPlan>("model_resolve_size", {
          adapter_id: adapterId,
          variant_id: variantId,
          optional_assets: optionalAssets,
        }),
      installStart: (planId, acceptedLicense, approvedPickleSha256s) =>
        transport.invoke<DownloadJobHandle>("model_install_start", {
          plan_id: planId,
          accepted_license: acceptedLicense,
          ...(approvedPickleSha256s && approvedPickleSha256s.length > 0
            ? { approved_pickle_sha256s: approvedPickleSha256s }
            : {}),
        }),
      installPauseOrCancel: (jobId) =>
        transport.invoke<void>("model_install_pause_or_cancel", { job_id: jobId }),
      installResume: (jobId) =>
        transport.invoke<DownloadJobHandle>("model_install_resume", { job_id: jobId }),
      repair: (modelRevisionId) =>
        transport.invoke<DownloadJobHandle>("model_repair", { model_revision_id: modelRevisionId }),
      uninstallPreview: (modelRevisionId) =>
        transport.invoke<UninstallImpact>("model_uninstall_preview", { model_revision_id: modelRevisionId }),
      uninstallConfirm: (modelRevisionId, force) =>
        transport.invoke<ReclaimedBytes>("model_uninstall_confirm", {
          model_revision_id: modelRevisionId,
          force,
        }),
    },

    projects: {
      listRecent: () => transport.invoke<ProjectSummary[]>("project_list_recent"),
      create: (req) => transport.invoke<Project>("project_create", { req }),
      open: (path) => transport.invoke<Project>("project_open", { path }),
      openExample: (exampleId, destDir) =>
        transport.invoke<Project>("project_open_example", { example_id: exampleId, dest_dir: destDir }),
      duplicate: (projectId, newName, destDir) =>
        transport.invoke<Project>("project_duplicate", {
          project_id: projectId,
          new_name: newName,
          dest_dir: destDir,
        }),
      archive: (projectId) => transport.invoke<Project>("project_archive", { project_id: projectId }),
      listTree: (projectId) => transport.invoke<ProjectTreeNode[]>("project_tree_list", { project_id: projectId }),
      readFile: (projectId, relPath, byteLimit) =>
        transport.invoke<FileContent>("project_file_read", {
          project_id: projectId,
          rel_path: relPath,
          byte_limit: byteLimit ?? null,
        }),
      writeFile: (projectId, relPath, content) =>
        transport.invoke<FileMeta>("project_file_write", {
          project_id: projectId,
          rel_path: relPath,
          content,
        }),
      saveLayout: (projectId, layout) =>
        transport.invoke<void>("project_layout_save", { project_id: projectId, layout }),
      loadLayout: (projectId) =>
        transport.invoke<SavedProjectLayout | null>("project_layout_load", { project_id: projectId }),
      reindex: (projectId) => transport.invoke<ReindexReport>("project_reindex", { project_id: projectId }),
    },

    datasets: {
      searchPublic: (source, query, limit = 25) =>
        transport.invoke<PublicDatasetHit[]>("dataset_search_public", { source, query, limit }),
      downloadPublic: (projectId, hit, confirmed) =>
        transport.invoke<DownloadJobHandle>("dataset_download_public", {
          project_id: projectId,
          hit,
          confirmed,
        }),
      importLocal: (projectId, srcPath, metadata) =>
        transport.invoke<DatasetRevision>("dataset_import_local", {
          project_id: projectId,
          src_path: srcPath,
          metadata,
        }),
      preview: (projectId, datasetRevisionId, page) =>
        transport.invoke<DatasetPreview>("dataset_preview", {
          project_id: projectId,
          dataset_revision_id: datasetRevisionId,
          page,
        }),
      prepare: (projectId, datasetRevisionId, steps) =>
        transport.invoke<DatasetRevision>("dataset_prepare", {
          project_id: projectId,
          dataset_revision_id: datasetRevisionId,
          steps,
        }),
      exportDataset: (projectId, datasetRevisionId, format, destPath) =>
        transport.invoke<Artifact>("dataset_export", {
          project_id: projectId,
          dataset_revision_id: datasetRevisionId,
          format,
          dest_path: destPath,
        }),
    },

    experiments: {
      preflight: (projectId, draft) =>
        transport.invoke<PreflightReport>("experiment_preflight", { project_id: projectId, draft }),
      runStart: (projectId, draft, warningOverrides = []) =>
        transport.invoke<Run>("experiment_run_start", {
          project_id: projectId,
          draft,
          warning_overrides: warningOverrides,
        }),
      listRuns: (projectId, filter) =>
        transport.invoke<RunSummary[]>("run_list", { project_id: projectId, filter: filter ?? null }),
      getRun: (projectId, runId) =>
        transport.invoke<RunDetail>("run_get", { project_id: projectId, run_id: runId }),
      cancelRun: (projectId, runId) =>
        transport.invoke<void>("run_cancel", { project_id: projectId, run_id: runId }),
      forkDraft: (projectId, runId) =>
        transport.invoke<ExperimentDraft>("run_fork_draft", { project_id: projectId, run_id: runId }),
      compareRuns: (projectId, runAId, runBId) =>
        transport.invoke<RunComparison>("run_compare", {
          project_id: projectId,
          run_a_id: runAId,
          run_b_id: runBId,
        }),
    },

    artifacts: {
      inspect: (projectId, artifactId, query) =>
        transport.invoke<InspectResult>("artifact_inspect", {
          project_id: projectId,
          artifact_id: artifactId,
          query,
        }),
      generateReport: (projectId, req) =>
        transport.invoke<Artifact>("report_generate", { project_id: projectId, req }),
    },

    validation: {
      commitBlindedSplit: (projectId, spec) =>
        transport.invoke<BlindedCommitment>("validation_commit_blinded_split", {
          project_id: projectId,
          spec,
        }),
      evaluate: (projectId, req) =>
        transport.invoke<EvaluationSummary>("validation_evaluate", { project_id: projectId, req }),
    },

    assertions: {
      upsert: (projectId, req) =>
        transport.invoke<AssertionRevision>("assertion_upsert", { project_id: projectId, req }),
      evaluate: (projectId, assertionRevisionId) =>
        transport.invoke<AssertionEvaluation>("assertion_evaluate", {
          project_id: projectId,
          assertion_revision_id: assertionRevisionId,
        }),
      history: (projectId, assertionId) =>
        transport.invoke<AssertionEvaluation[]>("assertion_history", {
          project_id: projectId,
          assertion_id: assertionId,
        }),
      evidenceGraph: (projectId) =>
        transport.invoke<EvidenceGraphSnapshot>("evidence_graph_get", { project_id: projectId }),
    },

    coverage: {
      search: (query) => transport.invoke<CoverageSearchResult>("coverage_search", { query }),
      refreshIndex: (sourceId) =>
        transport.invoke<CoverageIndexMeta>("coverage_refresh_index", { source_id: sourceId }),
      createDraftFromEntry: (projectId, entryId) =>
        transport.invoke<ExperimentDraft>("coverage_create_draft", {
          project_id: projectId,
          entry_id: entryId,
        }),
    },

    sensitivity: {
      preview: (projectId, spec) =>
        transport.invoke<SensitivityPlanPreview>("sensitivity_preview", { project_id: projectId, spec }),
      run: (projectId, spec) =>
        transport.invoke<SensitivityJobHandle>("sensitivity_run", { project_id: projectId, spec }),
      compare: (projectId, sensitivityId) =>
        transport.invoke<SensitivityComparison>("sensitivity_compare", {
          project_id: projectId,
          sensitivity_id: sensitivityId,
        }),
    },

    workflows: {
      validate: (projectId, dag) =>
        transport.invoke<WorkflowValidationReport>("workflow_validate", { project_id: projectId, dag }),
      save: (projectId, dag) =>
        transport.invoke<WorkflowRevision>("workflow_save", { project_id: projectId, dag }),
      run: (projectId, workflowRevisionId, targetNodeIds) =>
        transport.invoke<Run[]>("workflow_run", {
          project_id: projectId,
          workflow_revision_id: workflowRevisionId,
          target_node_ids: targetNodeIds ?? null,
        }),
    },

    bundles: {
      exportBundle: (projectId, options) =>
        transport.invoke<BundleExportResult>("bundle_export", { project_id: projectId, options }),
      inspectBundle: (archivePath) =>
        transport.invoke<BundleInspectionReport>("bundle_inspect", { archive_path: archivePath }),
      importBundle: (archivePath, destDir, trustApproved) =>
        transport.invoke<Project>("bundle_import", {
          archive_path: archivePath,
          dest_dir: destDir,
          trust_approved: trustApproved,
        }),
    },

    literature: {
      search: (source, query, limit = 25) =>
        transport.invoke<CitationCandidate[]>("literature_search", { source, query, limit }),
      saveCitation: (projectId, citation) =>
        transport.invoke<Citation>("citation_save", { project_id: projectId, citation }),
      listCitations: (projectId) =>
        transport.invoke<Citation[]>("citation_list", { project_id: projectId }),
    },

    agent: {
      discoverProviders: () => transport.invoke<AgentProviderStatus[]>("agent_providers_discover"),
      listModels: (providerId) =>
        transport.invoke<AgentModelInfo[]>("agent_provider_list_models", { provider_id: providerId }),
      createSession: (projectId, req) =>
        transport.invoke<AgentSession>("agent_session_create", { project_id: projectId, req }),
      sendMessage: (projectId, sessionId, message, attachments = []) =>
        transport.invoke<void>("agent_session_send", {
          project_id: projectId,
          session_id: sessionId,
          message,
          attachments,
        }),
      interrupt: (sessionId) =>
        transport.invoke<void>("agent_session_interrupt", { session_id: sessionId }),
      respondApproval: (projectId, approvalId, decision, justification) =>
        transport.invoke<Approval>("approval_respond", {
          project_id: projectId,
          approval_id: approvalId,
          decision,
          justification: justification ?? null,
        }),
    },

    extensions: {
      listMcpServers: () => transport.invoke<McpServerConfig[]>("mcp_servers_list"),
      configureMcpServer: (cfg) => transport.invoke<McpServerConfig>("mcp_server_configure", { cfg }),
      testMcpServer: (serverId) =>
        transport.invoke<McpCapabilitiesReport>("mcp_server_test", { server_id: serverId }),
      listPlugins: () => transport.invoke<PluginRecord[]>("plugins_list"),
      installLocalPlugin: (dirPath, trustApproved) =>
        transport.invoke<PluginRecord>("plugin_install_local", {
          dir_path: dirPath,
          trust_approved: trustApproved,
        }),
      listSkills: (projectId) =>
        transport.invoke<SkillRecord[]>("skills_list", { project_id: projectId }),
    },

    terminal: {
      spawn: (projectId, cols, rows) =>
        transport.invoke<string>("terminal_spawn", { project_id: projectId, cols, rows }),
      write: (sessionId, dataB64) =>
        transport.invoke<void>("terminal_write", { session_id: sessionId, data_b64: dataB64 }),
      resize: (sessionId, cols, rows) =>
        transport.invoke<void>("terminal_resize", { session_id: sessionId, cols, rows }),
      kill: (sessionId) => transport.invoke<void>("terminal_kill", { session_id: sessionId }),
    },

    notebooks: {
      startKernel: (projectId, envLockId) =>
        transport.invoke<string>("notebook_kernel_start", {
          project_id: projectId,
          env_lock_id: envLockId,
        }),
      executeCell: (kernelId, code) =>
        transport.invoke<string>("notebook_cell_execute", { kernel_id: kernelId, code }),
      interruptKernel: (kernelId) =>
        transport.invoke<void>("notebook_kernel_interrupt", { kernel_id: kernelId }),
      shutdownKernel: (kernelId) =>
        transport.invoke<void>("notebook_kernel_shutdown", { kernel_id: kernelId }),
    },

    computerUse: {
      status: () => transport.invoke<ComputerUsePermissionStatus>("computer_use_status"),
      stopAll: () => transport.invoke<void>("computer_use_stop_all"),
    },

    compute: {
      listTargets: () => transport.invoke<ComputeTarget[]>("compute_targets_list"),
      queueStatus: () => transport.invoke<QueueSnapshot>("compute_queue_status"),
      unloadIdleWorkers: (adapterId) =>
        transport.invoke<UnloadReport>("worker_unload_idle", { adapter_id: adapterId ?? null }),
      addRemoteWorker: (cfg) => transport.invoke<ComputeTarget>("remote_worker_add", { cfg }),
      testRemoteWorker: (targetId) =>
        transport.invoke<RemoteHandshakeReport>("remote_worker_test", { target_id: targetId }),
    },

    events: {
      onInstallProgress: (handler) =>
        transport.listen<InstallProgressEvent>(TAURI_EVENT_CHANNELS.INSTALL_PROGRESS, handler),
      onRunEvent: (handler) =>
        transport.listen<RunStreamEvent>(TAURI_EVENT_CHANNELS.RUN_EVENT, handler),
      onRunLogBatch: (handler) =>
        transport.listen<RunLogBatchEvent>(TAURI_EVENT_CHANNELS.RUN_LOG_BATCH, handler),
      onEvidenceStale: (handler) =>
        transport.listen<EvidenceStaleEvent>(TAURI_EVENT_CHANNELS.EVIDENCE_STALE, handler),
      onAgentStream: (handler) =>
        transport.listen<AgentStreamEvent>(TAURI_EVENT_CHANNELS.AGENT_STREAM, handler),
      onTerminalData: (handler) =>
        transport.listen<TerminalDataEvent>(TAURI_EVENT_CHANNELS.TERMINAL_DATA, handler),
      onNotebookOutput: (handler) =>
        transport.listen<NotebookOutputEvent>(TAURI_EVENT_CHANNELS.NOTEBOOK_OUTPUT, handler),
      onResourceMetrics: (handler) =>
        transport.listen<ResourceMetricsEvent>(TAURI_EVENT_CHANNELS.RESOURCE_METRICS, handler),
    },
  };
}

export const defaultSilicoKitClient: SilicoKitIpcClient = createSilicoKitClient();
