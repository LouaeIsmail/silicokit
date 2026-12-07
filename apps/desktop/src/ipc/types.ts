import type {
  AdapterManifest,
  AgentProviderId,
  AgentSession,
  Artifact,
  AssertionRevision,
  BundleManifest,
  ByteCount,
  Citation,
  ComputeBackend,
  CoverageEntry,
  CriterionNode,
  Dataset,
  DatasetRevision,
  EntityId,
  EnvironmentLock,
  EvidenceEdge,
  ExtendedDataOrigin,
  HardwarePreflight,
  InstallStage,
  LicenseGate,
  MetricRecord,
  ModelInstallQuote,
  ModelRevision,
  RelativePath,
  Run,
  Sha256Hex,
  StructuredError,
  TimestampUtc,
  TransformStep,
  ValidationStatus,
  WorkflowEdge,
  WorkflowNode,
} from "@silicokit/contracts";

export type ThemeMode = "system" | "light" | "dark";

export type SecretStorageMode = "keychain" | "session_only" | "none";

export type SecretAccount =
  | "hf_token"
  | "openai_api_key"
  | "anthropic_api_key"
  | "gemini_api_key"
  | "alphagenome_api_key"
  | `mcp:${string}`
  | `remote:${string}`;

export interface SecretStatus {
  account: SecretAccount;
  configured: boolean;
  storage: SecretStorageMode;
  updated_at?: TimestampUtc | null;
}

export interface SecretTestResult {
  account: SecretAccount;
  ok: boolean;
  message: string;
  checked_at: TimestampUtc;
}

export interface AppSettings {
  theme: ThemeMode;
  font_ui: string;
  font_mono: string;
  offline_mode: boolean;
  projects_root_dir: string;
  models_cache_dir: string;
  max_concurrent_heavy_jobs: number;
  idle_worker_unload_seconds: number;
  check_github_updates_opt_in: boolean;
  computer_use_enabled: boolean;
}

export type AppSettingsPatch = Partial<AppSettings>;

export interface ExportResult {
  output_path: string;
  sha256: Sha256Hex;
  byte_size: ByteCount;
}

export interface RuntimeDiagnostics {
  app_version: string;
  schema_version: number;
  preflight: HardwarePreflight;
  offline_mode: boolean;
  active_workers: number;
  keychain_available: boolean;
}

// M01 Model Registry & Installer
export interface ModelCatalogItem {
  manifest: AdapterManifest;
  revisions: ModelRevision[];
  install_quote: ModelInstallQuote;
  compatible_with_task: boolean;
  compatibility_reason?: string | null;
  validation_status: ValidationStatus;
}

export interface ResolvedInstallPlan {
  plan_id: EntityId;
  adapter_id: string;
  variant_id: string;
  upstream_commit_sha: string;
  quote: ModelInstallQuote;
  license_gate: LicenseGate;
  license_url: string;
  insufficient_disk: boolean;
  optional_assets_selected: string[];
  resolved_at: TimestampUtc;
}

export interface DownloadJobHandle {
  job_id: EntityId;
  adapter_id: string;
  variant_id: string;
  stage: InstallStage;
  started_at: TimestampUtc;
}

export interface UninstallImpact {
  model_revision_id: EntityId;
  reclaimable_bytes: ByteCount;
  shared_bytes_retained: ByteCount;
  referenced_run_ids: EntityId[];
  can_safe_uninstall: boolean;
}

export interface ReclaimedBytes {
  reclaimed_bytes: ByteCount;
  removed_files: number;
}

// M02 Projects & Workspace
export interface ProjectSummary {
  id: EntityId;
  name: string;
  slug: string;
  root_path: string;
  tags: string[];
  updated_at: TimestampUtc;
  archived: boolean;
}

export interface CreateProjectRequest {
  name: string;
  root_path: string;
  description?: string;
  tags?: string[];
}

export type ProjectTreeSection =
  | "data"
  | "experiments"
  | "workflows"
  | "assertions"
  | "notes"
  | "outputs";

export interface ProjectTreeNode {
  id: string;
  section: ProjectTreeSection;
  label: string;
  relative_path?: RelativePath | null;
  entity_id?: EntityId | null;
  is_dir: boolean;
  children?: ProjectTreeNode[];
}

export interface FileContent {
  relative_path: RelativePath;
  content: string;
  truncated: boolean;
  byte_size: ByteCount;
  sha256: Sha256Hex;
}

export interface FileMeta {
  relative_path: RelativePath;
  byte_size: ByteCount;
  sha256: Sha256Hex;
  updated_at: TimestampUtc;
}

export interface ReindexReport {
  project_id: EntityId;
  records_reindexed: number;
  warnings: string[];
  reindexed_at: TimestampUtc;
}

export interface SavedProjectLayout {
  open_tab_ids: string[];
  active_tab_id?: string | null;
  sidebar_width?: number;
  scroll_positions?: Record<string, number>;
}

// M04 Datasets
export type PublicDatasetSource = "geo" | "cellxgene" | "arc_vca" | "scperturb" | "biomcp";

export interface PublicDatasetHit {
  source: PublicDatasetSource;
  accession: string;
  title: string;
  organism?: string | null;
  assay?: string | null;
  cell_context?: string | null;
  license: string;
  estimated_bytes?: ByteCount | null;
  source_url: string;
  publication_doi?: string | null;
}

export interface DatasetImportMeta {
  name: string;
  description?: string;
  data_origin: ExtendedDataOrigin;
  license: string;
  redistribution_allowed: boolean;
  organism?: string;
  assay?: string;
  accession?: string;
  source_url?: string;
}

export interface PageRequest {
  offset: number;
  limit: number;
  filter?: Record<string, unknown>;
  sort_column?: string;
  sort_direction?: "asc" | "desc";
}

export interface DatasetPreview {
  dataset: Dataset;
  revision: DatasetRevision;
  columns: string[];
  rows: unknown[][];
  total_rows: number;
  missing_by_column: Record<string, number>;
  obs_summary?: Record<string, unknown>;
  var_summary?: Record<string, unknown>;
}

export interface TransformStepSpec {
  op: TransformStep["op"];
  params: Record<string, unknown>;
}

// M03 / M05 / M15 Runs, Artifacts & Reports
export interface RunFilter {
  adapter_id?: string;
  status?: Run["status"];
  limit?: number;
  offset?: number;
}

export interface RunSummary {
  id: EntityId;
  adapter_id: string;
  task_id: string;
  status: Run["status"];
  origin_kind: Run["origin_kind"];
  backend_actual?: ComputeBackend | null;
  started_at?: TimestampUtc | null;
  finished_at?: TimestampUtc | null;
}

export interface RunDetail {
  run: Run;
  artifacts: Artifact[];
  metrics: MetricRecord[];
}

export interface RunComparison {
  run_a_id: EntityId;
  run_b_id: EntityId;
  param_diffs: { key: string; a: unknown; b: unknown }[];
  metric_diffs: { metric_key: string; unit: string; a?: number | null; b?: number | null; delta?: number | null }[];
}

export interface QueueSnapshot {
  running_job_ids: EntityId[];
  queued_job_ids: EntityId[];
  max_concurrent_heavy_jobs: number;
  available_memory_bytes?: ByteCount | null;
  loaded_models: { adapter_id: string; rss_bytes: ByteCount; idle_seconds: number }[];
}

export interface UnloadReport {
  unloaded_adapters: string[];
  estimated_freed_bytes: ByteCount;
}

export interface InspectQuery {
  page?: PageRequest;
  downsample_max_points?: number;
  view_kind?: "table" | "scatter" | "heatmap" | "ranked_tokens" | "distribution" | "embeddings" | "sequence" | "structure_pdb" | "genomic_tracks";
}

export interface InspectResult {
  artifact: Artifact;
  columns?: string[];
  rows?: unknown[][];
  total_rows?: number;
  plot_series?: Record<string, unknown>[];
  downsampled: boolean;
  downsampling_method?: string | null;
  metadata: Record<string, unknown>;
}

export interface ReportRequest {
  title: string;
  format: "markdown" | "html" | "pdf";
  run_ids: EntityId[];
  assertion_ids?: EntityId[];
  include_plots?: boolean;
  output_relative_path?: RelativePath;
}

// M07 / M08 / M09 / M10 Validation, Assertions, Coverage, Sensitivity
export interface BlindedSplitSpec {
  dataset_revision_id: EntityId;
  split_name: string;
  fit_perturbation_ids: string[];
  eval_perturbation_ids: string[];
  replicate_unit: NonNullable<DatasetRevision["replicate_unit"]>;
  metrics_predeclared: string[];
}

export interface BlindedCommitment {
  commitment_id: EntityId;
  split_name: string;
  commitment_sha256: Sha256Hex;
  committed_at: TimestampUtc;
  unblinded_at?: TimestampUtc | null;
}

export interface EvaluationRequest {
  pred_run_id: EntityId;
  obs_dataset_revision_id: EntityId;
  blinded_commitment_id?: EntityId | null;
  compute_zero_baseline: boolean;
  compute_mean_delta_baseline: boolean;
  top_k_degs?: number[];
}

export interface EvaluationSummary {
  run_id: EntityId;
  metrics: MetricRecord[];
  baseline_metrics: MetricRecord[];
  leakage_passed: boolean;
  leakage_findings: string[];
  caveats: string[];
  artifacts: Artifact[];
}

export interface AssertionUpsertRequest {
  assertion_id?: EntityId | null;
  claim_text: string;
  metric_ref: string;
  baseline_ref?: string | null;
  criterion_ast: CriterionNode;
  scope: AssertionRevision["scope"];
  rationale: string;
  evaluator_id?: string | null;
}

export interface EvidenceNode {
  id: EntityId;
  kind: EvidenceEdge["source_kind"] | EvidenceEdge["target_kind"];
  label: string;
  status?: string | null;
  stale?: boolean;
}

export interface EvidenceGraphSnapshot {
  nodes: EvidenceNode[];
  edges: EvidenceEdge[];
}

export interface SensitivityPlanPreview {
  total_branches: number;
  capped: boolean;
  estimated_cache_hits: number;
  preflight_failures: { branch_index: number; reason: string }[];
}

export interface SensitivityJobHandle {
  sensitivity_id: EntityId;
  branch_run_ids: EntityId[];
}

export interface SensitivityComparison {
  sensitivity_id: EntityId;
  branches: {
    branch_index: number;
    run_id: EntityId;
    status: Run["status"];
    axis_values: Record<string, unknown>;
    metrics: Record<string, number | null>;
    error_message?: string | null;
  }[];
  shared_denominators: Record<string, number>;
}

export interface CoverageSearchResult {
  entries: CoverageEntry[];
  source_revisions: Record<string, string>;
  disclaimer: string;
}

export interface CoverageIndexMeta {
  source_id: string;
  source_revision: string;
  entry_count: number;
  refreshed_at: TimestampUtc;
}

// M11 Workflows & Portable Bundles
export interface WorkflowRevisionDraft {
  workflow_id?: EntityId | null;
  name: string;
  description?: string | null;
  nodes: WorkflowNode[];
  edges: WorkflowEdge[];
}

export interface BundleExportOptions {
  output_path: string;
  include_licensed_datasets: boolean;
  include_weights: boolean; // default false
}

export interface BundleExportResult {
  archive_path: string;
  sha256: Sha256Hex;
  byte_size: ByteCount;
  manifest: BundleManifest;
}

export interface BundleInspectionReport {
  manifest: BundleManifest;
  checksums_valid: boolean;
  missing_model_refs: string[];
  security_warnings: string[];
}

// M12 Agent Harness (strictly separate from scientific models)
export interface AgentProviderStatus {
  provider_id: AgentProviderId;
  display_name: string;
  transport_kind: AgentSession["transport_kind"];
  auth_configured: boolean;
  cli_binary_found?: boolean | null;
  live_verified: boolean;
  status_message: string;
  capabilities: AgentSession["capabilities"];
}

export interface AgentModelInfo {
  model_id: string;
  display_name: string;
  provider_id: AgentProviderId;
  source: "live_enumerated" | "documented_fallback" | "cli_managed";
  capabilities: Partial<AgentSession["capabilities"]>;
}

export interface CreateAgentSessionRequest {
  provider_id: AgentProviderId;
  model_id: string;
  mode: AgentSession["mode"];
  title?: string;
}

// M13 MCP, Plugins, Skills, Terminal, Notebooks, Computer Use
export interface McpServerConfig {
  server_id: string;
  display_name: string;
  transport: "stdio" | "streamable_http";
  command?: string | null;
  args?: string[];
  endpoint_url?: string | null;
  enabled: boolean;
  allowed_scopes: ("read_only" | "local_write" | "network_egress")[];
  upstream_terms_note?: string | null;
}

export interface McpCapabilitiesReport {
  server_id: string;
  connected: boolean;
  protocol_version?: string | null;
  tools: { name: string; description: string; input_schema: Record<string, unknown> }[];
  error?: string | null;
}

export interface PluginRecord {
  plugin_id: string;
  version: string;
  display_name: string;
  trust_level: AdapterManifest["trust_level"];
  license_spdx: string;
  env_lock?: EnvironmentLock | null;
  enabled: boolean;
  installed_at: TimestampUtc;
}

export interface SkillRecord {
  skill_id: string;
  name: string;
  version: string;
  scope: "project" | "user";
  description: string;
  relative_path: RelativePath;
  reviewed_by_user: boolean;
}

export interface CitationCandidate {
  doi?: string | null;
  pmid?: string | null;
  arxiv_id?: string | null;
  title: string;
  authors: string[];
  venue?: string | null;
  year?: number | null;
  url?: string | null;
  source_api: Citation["source_api"];
  abstract_excerpt?: string | null;
  license?: string | null;
}

export interface CitationDraft {
  doi?: string | null;
  pmid?: string | null;
  arxiv_id?: string | null;
  title: string;
  authors: string[];
  venue?: string | null;
  year?: number | null;
  url?: string | null;
  source_api: Citation["source_api"];
  license?: string | null;
  notes?: string | null;
  linked_entity_ids?: EntityId[];
}

export interface ComputerUsePermissionStatus {
  enabled: boolean;
  screen_recording_granted: boolean;
  accessibility_granted: boolean;
  active: boolean;
  allowed_target_app?: string | null;
}

export interface RemoteWorkerConfig {
  name: string;
  transport: "ssh" | "mtls";
  host: string;
  port?: number | null;
  username?: string | null;
  workspace_jail_path: string;
}

export interface RemoteHandshakeReport {
  target_id: EntityId;
  reachable: boolean;
  protocol_version?: string | null;
  remote_devices?: string[];
  available_memory_bytes?: ByteCount | null;
  error?: string | null;
}

// Streaming Tauri Event Payloads
export interface InstallProgressEvent {
  job_id: EntityId;
  adapter_id: string;
  stage: InstallStage;
  bytes_done: ByteCount;
  bytes_total?: ByteCount | null;
  rate_bps?: number | null;
  eta_sec?: number | null;
  file_path?: string | null;
}

export interface RunStreamEvent {
  job_id: EntityId;
  seq: number;
  phase: string;
  progress?: number | null;
  status: Run["status"];
  message?: string | null;
  resource_sample?: { rss_bytes: ByteCount; gpu_memory_bytes?: ByteCount | null } | null;
}

export interface RunLogBatchEvent {
  job_id: EntityId;
  lines: { seq: number; ts: TimestampUtc; stream: "stdout" | "stderr"; text: string }[];
}

export interface EvidenceStaleEvent {
  project_id: EntityId;
  affected_assertion_ids: EntityId[];
  reason: string;
}

export interface AgentStreamEvent {
  session_id: EntityId;
  seq: number;
  event_kind: "text_delta" | "tool_call" | "approval_needed" | "done" | "error";
  payload: Record<string, unknown>;
}

export interface TerminalDataEvent {
  session_id: string;
  chunk_b64: string;
}

export interface NotebookOutputEvent {
  kernel_id: string;
  cell_exec_id: string;
  msg_type: "stream" | "execute_result" | "display_data" | "error" | "status";
  payload: Record<string, unknown>;
}

export interface ResourceMetricsEvent {
  app_rss_bytes: ByteCount;
  worker_rss_bytes: ByteCount;
  available_memory_bytes: ByteCount;
  active_jobs: number;
}

export interface IpcClientError extends StructuredError {
  command?: string;
}
