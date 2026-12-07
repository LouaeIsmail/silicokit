import {
  ALL_ASSERTION_STATUSES,
  ALL_COMPUTE_BACKENDS,
  ALL_DATA_ORIGINS,
  SCHEMA_VERSION,
  RPC_PROTOCOL_VERSION,
  type EntityId,
  type TimestampUtc,
} from "./primitives.js";
import type {
  AdapterManifest,
  AgentSession,
  Approval,
  Artifact,
  AssertionEvaluation,
  AssertionRevision,
  Citation,
  ComputeTarget,
  Dataset,
  DatasetRevision,
  EnvironmentLock,
  EvidenceEdge,
  MetricRecord,
  ModelRevision,
  Project,
  Run,
  ToolInvocation,
  WorkflowRevision,
} from "./entities.js";
import { validateCriterionAst, type CriterionNode } from "./assertion.js";
import { validateWorkflowDag } from "./workflow.js";
import {
  RPC_METHODS,
  type JsonRpcRequest,
  type JsonRpcResponse,
  type JsonRpcStreamNotification,
  type ProjectScope,
  type RpcMethod,
} from "./rpc.js";
import type {
  BundleManifest,
  DataManifest,
  ExperimentDraft,
  ModelRegistryManifest,
  PreflightReport,
} from "./manifests.js";

export interface ValidationIssue {
  path: string;
  message: string;
}

export interface ValidationResult<T = unknown> {
  valid: boolean;
  value?: T;
  issues: ValidationIssue[];
}

const ENTITY_ID_RE = /^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$/;
const SHA256_RE = /^[a-f0-9]{64}$/;
const ISO_TS_RE = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$/;
const ADAPTER_ID_RE = /^[a-z0-9][a-z0-9-]{1,48}$/;
const SLUG_RE = /^[a-z0-9][a-z0-9-]{0,127}$/;

const DATA_ORIGIN_SET = new Set<string>(ALL_DATA_ORIGINS);
const ASSERTION_STATUS_SET = new Set<string>(ALL_ASSERTION_STATUSES);
const COMPUTE_BACKEND_SET = new Set<string>(ALL_COMPUTE_BACKENDS);
const RPC_METHOD_SET = new Set<string>(RPC_METHODS);

function isObj(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

export function isValidEntityId(v: unknown): v is EntityId {
  return typeof v === "string" && ENTITY_ID_RE.test(v);
}

export function isValidSha256Hex(v: unknown): v is string {
  return typeof v === "string" && SHA256_RE.test(v);
}

export function isValidTimestampUtc(v: unknown): v is TimestampUtc {
  return typeof v === "string" && ISO_TS_RE.test(v) && !Number.isNaN(Date.parse(v));
}

export function isSafeRelativePath(v: unknown): v is string {
  if (typeof v !== "string" || v.length === 0 || v.length > 1024) return false;
  if (v.startsWith("/") || v.includes("\\") || v.includes("\0")) return false;
  const segments = v.split("/");
  return !segments.some((seg) => seg === "..");
}

function check(cond: boolean, path: string, message: string, issues: ValidationIssue[]): void {
  if (!cond) issues.push({ path, message });
}

function checkCommonHeader(obj: Record<string, unknown>, issues: ValidationIssue[], idField = "id"): void {
  check(obj["schema_version"] === SCHEMA_VERSION, "schema_version", `schema_version must equal ${SCHEMA_VERSION}.`, issues);
  check(isValidEntityId(obj[idField]), idField, `${idField} must be a valid EntityId.`, issues);
}

function finish<T>(input: unknown, issues: ValidationIssue[]): ValidationResult<T> {
  return issues.length === 0 ? { valid: true, value: input as T, issues: [] } : { valid: false, issues };
}

export function validateProject(input: unknown): ValidationResult<Project> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "Project must be an object." }]);
  checkCommonHeader(input, issues);
  check(typeof input["name"] === "string" && input["name"].trim().length > 0, "name", "Project name must be non-empty.", issues);
  check(typeof input["slug"] === "string" && SLUG_RE.test(input["slug"]), "slug", "Project slug must match ^[a-z0-9][a-z0-9-]{0,127}$.", issues);
  check(typeof input["description"] === "string", "description", "description must be a string.", issues);
  check(typeof input["root_path"] === "string" && input["root_path"].length > 0, "root_path", "root_path must be non-empty.", issues);
  check(Array.isArray(input["tags"]) && input["tags"].every((t) => typeof t === "string"), "tags", "tags must be string[].", issues);
  check(isValidTimestampUtc(input["created_at"]), "created_at", "created_at must be ISO-8601 UTC.", issues);
  check(isValidTimestampUtc(input["updated_at"]), "updated_at", "updated_at must be ISO-8601 UTC.", issues);
  return finish<Project>(input, issues);
}

export function validateDataset(input: unknown): ValidationResult<Dataset> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "Dataset must be an object." }]);
  checkCommonHeader(input, issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id must be a valid EntityId.", issues);
  check(typeof input["name"] === "string" && input["name"].length > 0, "name", "name must be non-empty.", issues);
  check(typeof input["license"] === "string" && input["license"].length > 0, "license", "license must be non-empty.", issues);
  check(typeof input["redistribution_allowed"] === "boolean", "redistribution_allowed", "redistribution_allowed must be boolean.", issues);
  check(typeof input["data_origin"] === "string" && DATA_ORIGIN_SET.has(input["data_origin"]), "data_origin", "Invalid data_origin.", issues);
  check(isValidTimestampUtc(input["created_at"]), "created_at", "created_at must be ISO-8601 UTC.", issues);
  return finish<Dataset>(input, issues);
}

export function validateDatasetRevision(input: unknown): ValidationResult<DatasetRevision> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "DatasetRevision must be an object." }]);
  checkCommonHeader(input, issues);
  check(isValidEntityId(input["dataset_id"]), "dataset_id", "dataset_id must be a valid EntityId.", issues);
  check(typeof input["version_num"] === "number" && Number.isInteger(input["version_num"]) && input["version_num"] >= 1, "version_num", "version_num must be integer >= 1.", issues);
  check(isValidEntityId(input["artifact_id"]), "artifact_id", "artifact_id must be a valid EntityId.", issues);
  check(typeof input["row_count"] === "number" && input["row_count"] >= 0, "row_count", "row_count must be >= 0.", issues);
  check(typeof input["col_count"] === "number" && input["col_count"] >= 0, "col_count", "col_count must be >= 0.", issues);
  check(typeof input["is_sparse"] === "boolean", "is_sparse", "is_sparse must be boolean.", issues);
  check(Array.isArray(input["transform_recipe"]), "transform_recipe", "transform_recipe must be an array.", issues);
  check(isValidSha256Hex(input["checksum_sha256"]), "checksum_sha256", "checksum_sha256 must be 64-char lowercase hex.", issues);
  check(isValidTimestampUtc(input["created_at"]), "created_at", "created_at must be ISO-8601 UTC.", issues);
  return finish<DatasetRevision>(input, issues);
}

export function validateAdapterManifest(input: unknown): ValidationResult<AdapterManifest> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "AdapterManifest must be an object." }]);
  check(input["schema_version"] === SCHEMA_VERSION, "schema_version", `schema_version must equal ${SCHEMA_VERSION}.`, issues);
  check(typeof input["id"] === "string" && ADAPTER_ID_RE.test(input["id"]), "id", "Adapter id must match ^[a-z0-9][a-z0-9-]{1,48}$.", issues);
  check(typeof input["display_name"] === "string" && input["display_name"].length > 0, "display_name", "display_name required.", issues);
  check(typeof input["adapter_version"] === "string" && input["adapter_version"].length > 0, "adapter_version", "adapter_version required.", issues);
  check(typeof input["publisher"] === "string" && input["publisher"].length > 0, "publisher", "publisher required.", issues);
  check(typeof input["license_spdx"] === "string" && input["license_spdx"].length > 0, "license_spdx", "license_spdx required.", issues);
  check(Array.isArray(input["supported_backends"]) && input["supported_backends"].length > 0 && input["supported_backends"].every((b) => typeof b === "string" && COMPUTE_BACKEND_SET.has(b)), "supported_backends", "supported_backends must be non-empty ComputeBackend[].", issues);
  check(Array.isArray(input["tasks"]) && input["tasks"].length > 0, "tasks", "tasks must have at least 1 entry.", issues);
  check(Array.isArray(input["limitations"]) && input["limitations"].length > 0, "limitations", "limitations must disclose at least 1 scientific limitation.", issues);
  return finish<AdapterManifest>(input, issues);
}

export function validateModelRevision(input: unknown): ValidationResult<ModelRevision> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "ModelRevision must be an object." }]);
  checkCommonHeader(input, issues);
  check(typeof input["adapter_id"] === "string" && input["adapter_id"].length > 0, "adapter_id", "adapter_id required.", issues);
  check(typeof input["variant_id"] === "string" && input["variant_id"].length > 0, "variant_id", "variant_id required.", issues);
  check(typeof input["upstream_commit_sha"] === "string" && input["upstream_commit_sha"].length >= 7, "upstream_commit_sha", "upstream_commit_sha must be pinned (>=7 chars).", issues);
  check(isValidTimestampUtc(input["resolved_at"]), "resolved_at", "resolved_at must be ISO-8601 UTC.", issues);
  check(Array.isArray(input["files"]), "files", "files must be an array.", issues);
  check(Array.isArray(input["optional_assets"]), "optional_assets", "optional_assets must be an array.", issues);
  return finish<ModelRevision>(input, issues);
}

export function validateEnvironmentLock(input: unknown): ValidationResult<EnvironmentLock> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "EnvironmentLock must be an object." }]);
  checkCommonHeader(input, issues);
  check(typeof input["name"] === "string" && input["name"].length > 0, "name", "name required.", issues);
  check(typeof input["python_version"] === "string" && input["python_version"].length > 0, "python_version", "python_version required.", issues);
  check(typeof input["platform_triple"] === "string" && input["platform_triple"].length > 0, "platform_triple", "platform_triple required.", issues);
  check(isValidSha256Hex(input["uv_lock_sha256"]), "uv_lock_sha256", "uv_lock_sha256 must be valid SHA-256.", issues);
  check(isSafeRelativePath(input["lockfile_relative_path"]), "lockfile_relative_path", "lockfile_relative_path must be a safe relative path.", issues);
  check(Array.isArray(input["packages"]), "packages", "packages must be an array.", issues);
  check(isValidTimestampUtc(input["created_at"]), "created_at", "created_at must be ISO-8601 UTC.", issues);
  return finish<EnvironmentLock>(input, issues);
}

export function validateComputeTarget(input: unknown): ValidationResult<ComputeTarget> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "ComputeTarget must be an object." }]);
  checkCommonHeader(input, issues);
  check(typeof input["name"] === "string" && input["name"].length > 0, "name", "name required.", issues);
  check(typeof input["backend"] === "string" && COMPUTE_BACKEND_SET.has(input["backend"]), "backend", "Invalid ComputeBackend.", issues);
  check(typeof input["max_concurrent_heavy_jobs"] === "number" && input["max_concurrent_heavy_jobs"] >= 1, "max_concurrent_heavy_jobs", "max_concurrent_heavy_jobs must be >= 1.", issues);
  check(typeof input["requires_network"] === "boolean", "requires_network", "requires_network must be boolean.", issues);
  check(typeof input["device_label"] === "string" && input["device_label"].length > 0, "device_label", "device_label required.", issues);
  check(typeof input["data_destination_label"] === "string" && input["data_destination_label"].length > 0, "data_destination_label", "data_destination_label required.", issues);
  return finish<ComputeTarget>(input, issues);
}

export function validateWorkflowRevision(input: unknown): ValidationResult<WorkflowRevision> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "WorkflowRevision must be an object." }]);
  checkCommonHeader(input, issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id required.", issues);
  check(isValidEntityId(input["workflow_id"]), "workflow_id", "workflow_id required.", issues);
  check(typeof input["version_num"] === "number" && input["version_num"] >= 1, "version_num", "version_num must be >= 1.", issues);
  check(typeof input["name"] === "string" && input["name"].length > 0, "name", "name required.", issues);
  check(isValidSha256Hex(input["canonical_hash"]), "canonical_hash", "canonical_hash must be valid SHA-256.", issues);
  check(isValidTimestampUtc(input["created_at"]), "created_at", "created_at must be ISO-8601 UTC.", issues);
  if (Array.isArray(input["nodes"]) && Array.isArray(input["edges"])) {
    const dag = validateWorkflowDag(input["nodes"], input["edges"]);
    for (const issue of dag.issues) {
      issues.push({ path: issue.edge_id ?? issue.node_id ?? "dag", message: `[${issue.code}] ${issue.message}` });
    }
  } else {
    issues.push({ path: "nodes", message: "nodes and edges must be arrays." });
  }
  return finish<WorkflowRevision>(input, issues);
}

export function validateRun(input: unknown): ValidationResult<Run> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "Run must be an object." }]);
  checkCommonHeader(input, issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id required.", issues);
  check(typeof input["adapter_id"] === "string" && input["adapter_id"].length > 0, "adapter_id", "adapter_id required.", issues);
  check(isValidEntityId(input["compute_target_id"]), "compute_target_id", "compute_target_id required.", issues);
  check(typeof input["task_id"] === "string" && input["task_id"].length > 0, "task_id", "task_id required.", issues);
  check(typeof input["backend_requested"] === "string" && COMPUTE_BACKEND_SET.has(input["backend_requested"]), "backend_requested", "Invalid backend_requested.", issues);
  check(isValidSha256Hex(input["cache_key"]), "cache_key", "cache_key must be valid SHA-256.", issues);
  check(typeof input["is_stochastic"] === "boolean", "is_stochastic", "is_stochastic must be boolean.", issues);
  check(isObj(input["params"]), "params", "params must be an object.", issues);
  check(isObj(input["device_info"]), "device_info", "device_info must be an object.", issues);
  return finish<Run>(input, issues);
}

export function validateArtifact(input: unknown): ValidationResult<Artifact> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "Artifact must be an object." }]);
  checkCommonHeader(input, issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id required.", issues);
  check(typeof input["kind"] === "string" && input["kind"].length > 0, "kind", "kind required.", issues);
  check(typeof input["media_type"] === "string" && input["media_type"].length > 0, "media_type", "media_type required.", issues);
  check(typeof input["data_origin"] === "string" && DATA_ORIGIN_SET.has(input["data_origin"]), "data_origin", "Invalid data_origin.", issues);
  check(isSafeRelativePath(input["relative_path"]), "relative_path", "relative_path must be a safe relative path.", issues);
  check(isValidSha256Hex(input["cas_sha256"]), "cas_sha256", "cas_sha256 must be valid SHA-256.", issues);
  check(typeof input["byte_size"] === "number" && input["byte_size"] >= 0, "byte_size", "byte_size must be >= 0.", issues);
  check(isValidTimestampUtc(input["created_at"]), "created_at", "created_at must be ISO-8601 UTC.", issues);
  return finish<Artifact>(input, issues);
}

export function validateMetricRecord(input: unknown): ValidationResult<MetricRecord> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "MetricRecord must be an object." }]);
  checkCommonHeader(input, issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id required.", issues);
  check(isValidEntityId(input["run_id"]), "run_id", "run_id required.", issues);
  check(typeof input["metric_key"] === "string" && input["metric_key"].length > 0, "metric_key", "metric_key required.", issues);
  check(typeof input["display_name"] === "string" && input["display_name"].length > 0, "display_name", "display_name required.", issues);
  check(typeof input["is_finite"] === "boolean", "is_finite", "is_finite must be boolean.", issues);
  if (input["is_finite"] === true && typeof input["value_num"] === "number") {
    check(Number.isFinite(input["value_num"]), "value_num", "value_num must be finite when is_finite is true.", issues);
  }
  check(typeof input["unit"] === "string" && input["unit"].length > 0, "unit", "unit required.", issues);
  check(typeof input["formula"] === "string" && input["formula"].length > 0, "formula", "formula required.", issues);
  check(typeof input["denominator_n"] === "number" && input["denominator_n"] >= 0, "denominator_n", "denominator_n must be >= 0.", issues);
  check(typeof input["missing_n"] === "number" && input["missing_n"] >= 0, "missing_n", "missing_n must be >= 0.", issues);
  check(typeof input["replicate_unit"] === "string" && input["replicate_unit"].length > 0, "replicate_unit", "replicate_unit required.", issues);
  check(Array.isArray(input["caveats"]), "caveats", "caveats must be string[].", issues);
  check(isValidTimestampUtc(input["created_at"]), "created_at", "created_at must be ISO-8601 UTC.", issues);
  return finish<MetricRecord>(input, issues);
}

export function validateAssertionRevision(input: unknown): ValidationResult<AssertionRevision> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "AssertionRevision must be an object." }]);
  checkCommonHeader(input, issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id required.", issues);
  check(isValidEntityId(input["assertion_id"]), "assertion_id", "assertion_id required.", issues);
  check(typeof input["version_num"] === "number" && input["version_num"] >= 1, "version_num", "version_num must be >= 1.", issues);
  check(typeof input["claim_text"] === "string" && input["claim_text"].trim().length > 0, "claim_text", "claim_text must be non-empty.", issues);
  check(typeof input["metric_ref"] === "string" && input["metric_ref"].trim().length > 0, "metric_ref", "metric_ref must be non-empty.", issues);
  check(typeof input["rationale"] === "string" && input["rationale"].trim().length > 0, "rationale", "rationale must be non-empty.", issues);
  check(isObj(input["scope"]), "scope", "scope must be an object.", issues);
  check(isValidTimestampUtc(input["created_at"]), "created_at", "created_at must be ISO-8601 UTC.", issues);
  const ast = validateCriterionAst(input["criterion_ast"]);
  for (const issue of ast.issues) {
    issues.push({ path: `criterion_ast.${issue.path}`, message: issue.message });
  }
  return finish<AssertionRevision>(input, issues);
}

export function validateAssertionEvaluation(input: unknown): ValidationResult<AssertionEvaluation> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "AssertionEvaluation must be an object." }]);
  checkCommonHeader(input, issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id required.", issues);
  check(isValidEntityId(input["assertion_revision_id"]), "assertion_revision_id", "assertion_revision_id required.", issues);
  check(typeof input["status"] === "string" && ASSERTION_STATUS_SET.has(input["status"]), "status", "Invalid AssertionStatus.", issues);
  check(Array.isArray(input["caveats"]), "caveats", "caveats must be string[].", issues);
  check(isObj(input["dependency_digests"]), "dependency_digests", "dependency_digests must be an object.", issues);
  if (isObj(input["dependency_digests"])) {
    for (const [k, digest] of Object.entries(input["dependency_digests"])) {
      check(isValidSha256Hex(digest), `dependency_digests.${k}`, "dependency digest must be valid SHA-256.", issues);
    }
  }
  check(isValidTimestampUtc(input["evaluated_at"]), "evaluated_at", "evaluated_at must be ISO-8601 UTC.", issues);
  return finish<AssertionEvaluation>(input, issues);
}

export function validateEvidenceEdge(input: unknown): ValidationResult<EvidenceEdge> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "EvidenceEdge must be an object." }]);
  checkCommonHeader(input, issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id required.", issues);
  check(isValidEntityId(input["source_id"]), "source_id", "source_id required.", issues);
  check(isValidEntityId(input["target_id"]), "target_id", "target_id required.", issues);
  check(typeof input["source_kind"] === "string", "source_kind", "source_kind required.", issues);
  check(typeof input["target_kind"] === "string", "target_kind", "target_kind required.", issues);
  check(typeof input["edge_type"] === "string", "edge_type", "edge_type required.", issues);
  check(isValidTimestampUtc(input["created_at"]), "created_at", "created_at must be ISO-8601 UTC.", issues);
  return finish<EvidenceEdge>(input, issues);
}

export function validateAgentSession(input: unknown): ValidationResult<AgentSession> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "AgentSession must be an object." }]);
  checkCommonHeader(input, issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id required.", issues);
  check(typeof input["provider_id"] === "string" && input["provider_id"].length > 0, "provider_id", "provider_id required.", issues);
  check(typeof input["model_id"] === "string" && input["model_id"].length > 0, "model_id", "model_id required.", issues);
  check(typeof input["title"] === "string" && input["title"].length > 0, "title", "title required.", issues);
  check(isObj(input["capabilities"]), "capabilities", "capabilities object required.", issues);
  check(isValidTimestampUtc(input["created_at"]), "created_at", "created_at must be ISO-8601 UTC.", issues);
  check(isValidTimestampUtc(input["updated_at"]), "updated_at", "updated_at must be ISO-8601 UTC.", issues);
  return finish<AgentSession>(input, issues);
}

export function validateToolInvocation(input: unknown): ValidationResult<ToolInvocation> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "ToolInvocation must be an object." }]);
  checkCommonHeader(input, issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id required.", issues);
  check(isValidEntityId(input["session_id"]), "session_id", "session_id required.", issues);
  check(typeof input["tool_name"] === "string" && input["tool_name"].length > 0, "tool_name", "tool_name required.", issues);
  check(typeof input["server_id"] === "string" && input["server_id"].length > 0, "server_id", "server_id required.", issues);
  check(isObj(input["args_redacted"]), "args_redacted", "args_redacted must be an object.", issues);
  check(Array.isArray(input["artifact_refs"]), "artifact_refs", "artifact_refs must be EntityId[].", issues);
  check(isValidTimestampUtc(input["started_at"]), "started_at", "started_at must be ISO-8601 UTC.", issues);
  return finish<ToolInvocation>(input, issues);
}

export function validateApproval(input: unknown): ValidationResult<Approval> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "Approval must be an object." }]);
  checkCommonHeader(input, issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id required.", issues);
  check(isValidEntityId(input["subject_id"]), "subject_id", "subject_id required.", issues);
  check(input["decided_by"] === "user", "decided_by", "Approval must be decided_by 'user'.", issues);
  check(isObj(input["payload_preview"]), "payload_preview", "payload_preview object required.", issues);
  check(isValidTimestampUtc(input["created_at"]), "created_at", "created_at must be ISO-8601 UTC.", issues);
  return finish<Approval>(input, issues);
}

export function validateCitation(input: unknown): ValidationResult<Citation> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "Citation must be an object." }]);
  checkCommonHeader(input, issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id required.", issues);
  check(typeof input["title"] === "string" && input["title"].trim().length > 0, "title", "title required.", issues);
  check(Array.isArray(input["authors"]), "authors", "authors must be string[].", issues);
  check(isValidTimestampUtc(input["retrieved_at"]), "retrieved_at", "retrieved_at must be ISO-8601 UTC.", issues);
  check(Array.isArray(input["linked_entity_ids"]), "linked_entity_ids", "linked_entity_ids must be EntityId[].", issues);
  return finish<Citation>(input, issues);
}

export function validateModelRegistryManifest(input: unknown): ValidationResult<ModelRegistryManifest> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "ModelRegistryManifest must be an object." }]);
  const base = validateAdapterManifest({
    ...input,
    upstream_repo_url: input["upstream_repo_url"] ?? input["model_card_url"],
    usage_restrictions: input["usage_restrictions"] ?? [],
    trust_level: input["trust_level"] ?? "builtin_verified",
  });
  issues.push(...base.issues);
  check(Array.isArray(input["revisions"]) && input["revisions"].length > 0, "revisions", "At least 1 revision is required.", issues);
  if (Array.isArray(input["revisions"])) {
    input["revisions"].forEach((rev, idx) => {
      if (!isObj(rev)) {
        issues.push({ path: `revisions[${idx}]`, message: "Revision must be an object." });
        return;
      }
      check(typeof rev["variant_id"] === "string" && rev["variant_id"].length > 0, `revisions[${idx}].variant_id`, "variant_id required.", issues);
      check(typeof rev["upstream_ref"] === "string" && rev["upstream_ref"].length > 0, `revisions[${idx}].upstream_ref`, "upstream_ref required.", issues);
      check(isSafeRelativePath(rev["env_lock_file"]), `revisions[${idx}].env_lock_file`, "env_lock_file must be a safe relative path.", issues);
      check(Array.isArray(rev["files"]), `revisions[${idx}].files`, "files must be an array.", issues);
    });
  }
  return finish<ModelRegistryManifest>(input, issues);
}

export function validateBundleManifest(input: unknown): ValidationResult<BundleManifest> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "BundleManifest must be an object." }]);
  check(input["schema_version"] === SCHEMA_VERSION, "schema_version", `schema_version must equal ${SCHEMA_VERSION}.`, issues);
  check(isValidEntityId(input["bundle_id"]), "bundle_id", "bundle_id required.", issues);
  check(isValidTimestampUtc(input["created_at"]), "created_at", "created_at must be ISO-8601 UTC.", issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id required.", issues);
  check(typeof input["project_name"] === "string" && input["project_name"].length > 0, "project_name", "project_name required.", issues);
  check(input["contains_secrets"] === false, "contains_secrets", "Portable bundles MUST have contains_secrets === false.", issues);
  check(typeof input["contains_weights"] === "boolean", "contains_weights", "contains_weights must be boolean.", issues);
  check(Array.isArray(input["files"]), "files", "files inventory must be an array.", issues);
  if (Array.isArray(input["files"])) {
    input["files"].forEach((f, idx) => {
      if (!isObj(f)) {
        issues.push({ path: `files[${idx}]`, message: "Bundle file entry must be an object." });
        return;
      }
      check(isSafeRelativePath(f["relative_path"]), `files[${idx}].relative_path`, "Unsafe or absolute bundle path rejected.", issues);
      check(isValidSha256Hex(f["sha256"]), `files[${idx}].sha256`, "Bundle file sha256 must be valid.", issues);
      check(typeof f["byte_size"] === "number" && f["byte_size"] >= 0, `files[${idx}].byte_size`, "byte_size must be >= 0.", issues);
    });
  }
  return finish<BundleManifest>(input, issues);
}

export function validateExperimentDraft(input: unknown): ValidationResult<ExperimentDraft> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "ExperimentDraft must be an object." }]);
  check(input["schema_version"] === SCHEMA_VERSION, "schema_version", `schema_version must equal ${SCHEMA_VERSION}.`, issues);
  check(isValidEntityId(input["project_id"]), "project_id", "project_id required.", issues);
  check(typeof input["name"] === "string" && input["name"].trim().length > 0, "name", "name required.", issues);
  check(typeof input["adapter_id"] === "string" && input["adapter_id"].length > 0, "adapter_id", "adapter_id required.", issues);
  check(typeof input["task_id"] === "string" && input["task_id"].length > 0, "task_id", "task_id required.", issues);
  check(isValidEntityId(input["compute_target_id"]), "compute_target_id", "compute_target_id required.", issues);
  check(typeof input["backend_requested"] === "string" && COMPUTE_BACKEND_SET.has(input["backend_requested"]), "backend_requested", "Invalid backend_requested.", issues);
  check(isObj(input["params"]), "params", "params must be an object.", issues);
  return finish<ExperimentDraft>(input, issues);
}

export function validatePreflightReport(input: unknown): ValidationResult<PreflightReport> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "PreflightReport must be an object." }]);
  check(input["schema_version"] === SCHEMA_VERSION, "schema_version", `schema_version must equal ${SCHEMA_VERSION}.`, issues);
  check(typeof input["passed"] === "boolean", "passed", "passed must be boolean.", issues);
  check(typeof input["blocking_error_count"] === "number" && input["blocking_error_count"] >= 0, "blocking_error_count", "blocking_error_count must be >= 0.", issues);
  if (input["blocking_error_count"] !== undefined && typeof input["blocking_error_count"] === "number" && input["blocking_error_count"] > 0) {
    check(input["passed"] === false, "passed", "PreflightReport cannot have passed=true when blocking_error_count > 0.", issues);
  }
  check(Array.isArray(input["diagnostics"]), "diagnostics", "diagnostics must be an array.", issues);
  check(isValidTimestampUtc(input["checked_at"]), "checked_at", "checked_at must be ISO-8601 UTC.", issues);
  return finish<PreflightReport>(input, issues);
}

export function validateDataManifest(input: unknown): ValidationResult<DataManifest> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "DataManifest must be an object." }]);
  check(input["schema_version"] === SCHEMA_VERSION, "schema_version", `schema_version must equal ${SCHEMA_VERSION}.`, issues);
  check(typeof input["manifest_id"] === "string" && input["manifest_id"].length > 0, "manifest_id", "manifest_id required.", issues);
  check(isValidTimestampUtc(input["updated_at"]), "updated_at", "updated_at must be ISO-8601 UTC.", issues);
  check(Array.isArray(input["entries"]), "entries", "entries must be an array.", issues);
  if (Array.isArray(input["entries"])) {
    input["entries"].forEach((entry, idx) => {
      if (!isObj(entry)) {
        issues.push({ path: `entries[${idx}]`, message: "Entry must be an object." });
        return;
      }
      check(isValidEntityId(entry["id"]), `entries[${idx}].id`, "id required.", issues);
      check(typeof entry["data_origin"] === "string" && DATA_ORIGIN_SET.has(entry["data_origin"]), `entries[${idx}].data_origin`, "Invalid data_origin.", issues);
      if (entry["data_origin"] === "synthetic" || entry["data_origin"] === "synthetic_fixture") {
        check(
          typeof entry["synthetic_label"] === "string" && entry["synthetic_label"].trim().length > 0,
          `entries[${idx}].synthetic_label`,
          "Synthetic fixtures MUST carry an explicit non-empty synthetic_label.",
          issues,
        );
      }
      check(typeof entry["license"] === "string" && entry["license"].length > 0, `entries[${idx}].license`, "license required.", issues);
      check(typeof entry["redistribution_allowed"] === "boolean", `entries[${idx}].redistribution_allowed`, "redistribution_allowed must be boolean.", issues);
      check(isSafeRelativePath(entry["relative_path"]), `entries[${idx}].relative_path`, "relative_path must be safe.", issues);
      check(isValidSha256Hex(entry["sha256"]), `entries[${idx}].sha256`, "sha256 must be valid.", issues);
    });
  }
  return finish<DataManifest>(input, issues);
}

export function validateJsonRpcRequest(input: unknown): ValidationResult<JsonRpcRequest> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "JsonRpcRequest must be an object." }]);
  check(input["jsonrpc"] === "2.0", "jsonrpc", "jsonrpc must be '2.0'.", issues);
  check(input["protocol_version"] === RPC_PROTOCOL_VERSION, "protocol_version", `protocol_version must be '${RPC_PROTOCOL_VERSION}'.`, issues);
  check(typeof input["id"] === "string" && input["id"].length > 0, "id", "id must be a non-empty string.", issues);
  check(typeof input["method"] === "string" && RPC_METHOD_SET.has(input["method"]), "method", `method must be one of ${RPC_METHODS.join(", ")}.`, issues);
  check(isObj(input["params"]), "params", "params must be an object.", issues);
  return finish<JsonRpcRequest>(input, issues);
}

export function validateJsonRpcResponse(input: unknown): ValidationResult<JsonRpcResponse> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "JsonRpcResponse must be an object." }]);
  check(input["jsonrpc"] === "2.0", "jsonrpc", "jsonrpc must be '2.0'.", issues);
  check(input["protocol_version"] === RPC_PROTOCOL_VERSION, "protocol_version", `protocol_version must be '${RPC_PROTOCOL_VERSION}'.`, issues);
  check(typeof input["id"] === "string" && input["id"].length > 0, "id", "id must be non-empty.", issues);
  const hasResult = "result" in input && input["result"] !== undefined;
  const hasError = "error" in input && input["error"] !== undefined;
  check(hasResult !== hasError, "$", "JsonRpcResponse must have exactly one of result or error.", issues);
  return finish<JsonRpcResponse>(input, issues);
}

export function validateJsonRpcStreamNotification(input: unknown): ValidationResult<JsonRpcStreamNotification> {
  const issues: ValidationIssue[] = [];
  if (!isObj(input)) return finish(input, [{ path: "$", message: "Notification must be an object." }]);
  check(input["jsonrpc"] === "2.0", "jsonrpc", "jsonrpc must be '2.0'.", issues);
  check(input["protocol_version"] === RPC_PROTOCOL_VERSION, "protocol_version", `protocol_version must be '${RPC_PROTOCOL_VERSION}'.`, issues);
  check(input["method"] === "event", "method", "Stream notification method must be 'event'.", issues);
  const p = input["params"];
  if (!isObj(p)) {
    issues.push({ path: "params", message: "params must be an object." });
  } else {
    check(typeof p["seq"] === "number" && Number.isInteger(p["seq"]) && p["seq"] >= 0, "params.seq", "seq must be integer >= 0.", issues);
    check(isValidEntityId(p["job_id"]), "params.job_id", "job_id must be valid EntityId.", issues);
    check(typeof p["phase"] === "string" && p["phase"].length > 0, "params.phase", "phase required.", issues);
    if (p["progress"] !== undefined && p["progress"] !== null) {
      check(typeof p["progress"] === "number" && p["progress"] >= 0 && p["progress"] <= 1, "params.progress", "progress must be in [0, 1].", issues);
    }
    check(isValidTimestampUtc(p["timestamp"]), "params.timestamp", "timestamp must be ISO-8601 UTC.", issues);
  }
  return finish<JsonRpcStreamNotification>(input, issues);
}

// Helper Constructors (schema_version & timestamps defaulted safely)
export function createProject(params: {
  id: EntityId;
  name: string;
  slug: string;
  root_path: string;
  description?: string;
  tags?: string[];
  now?: TimestampUtc;
}): Project {
  const ts = params.now ?? new Date().toISOString();
  return {
    id: params.id,
    schema_version: SCHEMA_VERSION,
    name: params.name,
    slug: params.slug,
    description: params.description ?? "",
    root_path: params.root_path,
    tags: params.tags ?? [],
    default_compute_target_id: null,
    created_at: ts,
    updated_at: ts,
    archived_at: null,
  };
}

export function createAssertionRevision(params: {
  id: EntityId;
  project_id: EntityId;
  assertion_id: EntityId;
  version_num: number;
  claim_text: string;
  metric_ref: string;
  criterion_ast: CriterionNode;
  rationale: string;
  baseline_ref?: string | null;
  parent_revision_id?: EntityId | null;
  scope?: AssertionRevision["scope"];
  now?: TimestampUtc;
}): AssertionRevision {
  return {
    id: params.id,
    schema_version: SCHEMA_VERSION,
    project_id: params.project_id,
    assertion_id: params.assertion_id,
    version_num: params.version_num,
    parent_revision_id: params.parent_revision_id ?? null,
    claim_text: params.claim_text,
    metric_ref: params.metric_ref,
    baseline_ref: params.baseline_ref ?? null,
    criterion_ast: params.criterion_ast,
    scope: params.scope ?? {},
    rationale: params.rationale,
    evaluator_id: null,
    created_at: params.now ?? new Date().toISOString(),
  };
}

export function createEvidenceEdge(params: {
  id: EntityId;
  project_id: EntityId;
  source_kind: EvidenceEdge["source_kind"];
  source_id: EntityId;
  target_kind: EvidenceEdge["target_kind"];
  target_id: EntityId;
  edge_type: EvidenceEdge["edge_type"];
  metadata?: Record<string, unknown> | null;
  now?: TimestampUtc;
}): EvidenceEdge {
  return {
    id: params.id,
    schema_version: SCHEMA_VERSION,
    project_id: params.project_id,
    source_kind: params.source_kind,
    source_id: params.source_id,
    target_kind: params.target_kind,
    target_id: params.target_id,
    edge_type: params.edge_type,
    metadata: params.metadata ?? null,
    created_at: params.now ?? new Date().toISOString(),
  };
}

export function createJsonRpcRequest<TParams extends Record<string, unknown>>(params: {
  id: string;
  method: RpcMethod;
  params: TParams;
  project_scope?: ProjectScope | null;
}): JsonRpcRequest<TParams> {
  return {
    jsonrpc: "2.0",
    protocol_version: RPC_PROTOCOL_VERSION,
    id: params.id,
    method: params.method,
    project_scope: params.project_scope ?? null,
    params: params.params,
  };
}

export function createBundleManifest(params: {
  bundle_id: EntityId;
  project_id: EntityId;
  project_name: string;
  silicokit_version: string;
  contains_weights?: boolean;
  model_references?: BundleManifest["model_references"];
  environment_locks?: BundleManifest["environment_locks"];
  datasets?: BundleManifest["datasets"];
  files?: BundleManifest["files"];
  now?: TimestampUtc;
}): BundleManifest {
  return {
    schema_version: SCHEMA_VERSION,
    bundle_id: params.bundle_id,
    created_at: params.now ?? new Date().toISOString(),
    silicokit_version: params.silicokit_version,
    project_id: params.project_id,
    project_name: params.project_name,
    description: null,
    contains_weights: params.contains_weights ?? false,
    contains_secrets: false,
    reproducibility_tolerance: null,
    model_references: params.model_references ?? [],
    environment_locks: params.environment_locks ?? [],
    datasets: params.datasets ?? [],
    files: params.files ?? [],
  };
}
