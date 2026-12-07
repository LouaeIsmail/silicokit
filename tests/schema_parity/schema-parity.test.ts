import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  CORE_ENTITY_NAMES,
  RPC_PROTOCOL_VERSION,
  SCHEMA_VERSION,
  createAssertionRevision,
  createBundleManifest,
  createEvidenceEdge,
  createJsonRpcRequest,
  createProject,
  validateAdapterManifest,
  validateAgentSession,
  validateApproval,
  validateArtifact,
  validateAssertionEvaluation,
  validateAssertionRevision,
  validateBundleManifest,
  validateCitation,
  validateComputeTarget,
  validateDataManifest,
  validateDataset,
  validateDatasetRevision,
  validateEnvironmentLock,
  validateEvidenceEdge,
  validateExperimentDraft,
  validateJsonRpcRequest,
  validateJsonRpcResponse,
  validateJsonRpcStreamNotification,
  validateMetricRecord,
  validateModelRegistryManifest,
  validateModelRevision,
  validatePreflightReport,
  validateProject,
  validateRun,
  validateToolInvocation,
  validateWorkflowRevision,
} from "../../packages/contracts/dist/index.js";

const HERE = dirname(fileURLToPath(import.meta.url));
const SCHEMAS_DIR = resolve(HERE, "../../schemas");
const SHA = "b".repeat(64);
const NOW = "2026-12-06T07:40:00.000Z";

const SCHEMA_FILES = [
  "common.schema.json",
  "core-entities.schema.json",
  "model-registry-manifest.schema.json",
  "workflow-dag.schema.json",
  "assertion-ast.schema.json",
  "bundle-manifest.schema.json",
  "experiment-config.schema.json",
  "rpc-protocol.schema.json",
  "data-manifest.schema.json",
] as const;

type SchemaDoc = Record<string, unknown>;

const schemaStore = new Map<string, SchemaDoc>();
for (const file of SCHEMA_FILES) {
  schemaStore.set(file, JSON.parse(readFileSync(resolve(SCHEMAS_DIR, file), "utf-8")) as SchemaDoc);
}

function resolveRef(currentFile: string, ref: string): { file: string; schema: SchemaDoc } {
  const [filePart, pointerPart] = ref.split("#");
  const targetFile = filePart && filePart.length > 0 ? filePart : currentFile;
  const doc = schemaStore.get(targetFile);
  if (!doc) throw new Error(`Unknown schema file '${targetFile}' referenced from '${currentFile}'`);
  if (!pointerPart || pointerPart === "") return { file: targetFile, schema: doc };
  const parts = pointerPart.replace(/^\//, "").split("/");
  let cur: unknown = doc;
  for (const part of parts) {
    if (typeof cur !== "object" || cur === null || !(part in cur)) {
      throw new Error(`Unresolved JSON pointer '${ref}' in '${targetFile}'`);
    }
    cur = (cur as Record<string, unknown>)[part];
  }
  return { file: targetFile, schema: cur as SchemaDoc };
}

function matchesJsonType(value: unknown, expected: string): boolean {
  switch (expected) {
    case "null":
      return value === null;
    case "boolean":
      return typeof value === "boolean";
    case "string":
      return typeof value === "string";
    case "number":
      return typeof value === "number" && Number.isFinite(value);
    case "integer":
      return typeof value === "number" && Number.isInteger(value);
    case "array":
      return Array.isArray(value);
    case "object":
      return typeof value === "object" && value !== null && !Array.isArray(value);
    default:
      return false;
  }
}

/**
 * Lightweight Draft 2020-12 JSON Schema validator supporting $ref, oneOf, const, enum,
 * type, required, additionalProperties, properties, items, bounds, and pattern.
 */
function validateAgainstSchema(
  value: unknown,
  schema: SchemaDoc,
  currentFile: string,
  path = "$",
): string[] {
  const errors: string[] = [];

  if (typeof schema["$ref"] === "string") {
    const resolved = resolveRef(currentFile, schema["$ref"]);
    return validateAgainstSchema(value, resolved.schema, resolved.file, path);
  }

  if ("const" in schema && value !== schema["const"]) {
    errors.push(`${path}: expected const ${JSON.stringify(schema["const"])}, got ${JSON.stringify(value)}`);
  }

  if (Array.isArray(schema["enum"]) && !schema["enum"].includes(value)) {
    errors.push(`${path}: value ${JSON.stringify(value)} not in enum`);
  }

  if (typeof schema["type"] === "string") {
    if (!matchesJsonType(value, schema["type"])) {
      errors.push(`${path}: expected type '${schema["type"]}'`);
      return errors;
    }
  } else if (Array.isArray(schema["type"])) {
    const allowed = schema["type"] as string[];
    if (!allowed.some((t) => matchesJsonType(value, t))) {
      errors.push(`${path}: expected one of types [${allowed.join(", ")}]`);
      return errors;
    }
  }

  if (Array.isArray(schema["oneOf"])) {
    const variants = schema["oneOf"] as SchemaDoc[];
    const matchCount = variants.filter(
      (variant) => validateAgainstSchema(value, variant, currentFile, path).length === 0,
    ).length;
    if (matchCount !== 1) {
      errors.push(`${path}: expected exactly 1 matching oneOf branch, matched ${matchCount}`);
    }
  }

  if (typeof value === "string") {
    if (typeof schema["minLength"] === "number" && value.length < schema["minLength"]) {
      errors.push(`${path}: string shorter than minLength ${schema["minLength"]}`);
    }
    if (typeof schema["maxLength"] === "number" && value.length > schema["maxLength"]) {
      errors.push(`${path}: string longer than maxLength ${schema["maxLength"]}`);
    }
    if (typeof schema["pattern"] === "string") {
      const re = new RegExp(schema["pattern"]);
      if (!re.test(value)) {
        errors.push(`${path}: string '${value}' failed pattern ${schema["pattern"]}`);
      }
    }
  }

  if (typeof value === "number") {
    if (typeof schema["minimum"] === "number" && value < schema["minimum"]) {
      errors.push(`${path}: ${value} < minimum ${schema["minimum"]}`);
    }
    if (typeof schema["maximum"] === "number" && value > schema["maximum"]) {
      errors.push(`${path}: ${value} > maximum ${schema["maximum"]}`);
    }
    if (typeof schema["exclusiveMinimum"] === "number" && value <= schema["exclusiveMinimum"]) {
      errors.push(`${path}: ${value} <= exclusiveMinimum ${schema["exclusiveMinimum"]}`);
    }
    if (typeof schema["exclusiveMaximum"] === "number" && value >= schema["exclusiveMaximum"]) {
      errors.push(`${path}: ${value} >= exclusiveMaximum ${schema["exclusiveMaximum"]}`);
    }
  }

  if (Array.isArray(value)) {
    if (typeof schema["minItems"] === "number" && value.length < schema["minItems"]) {
      errors.push(`${path}: array shorter than minItems ${schema["minItems"]}`);
    }
    if (typeof schema["maxItems"] === "number" && value.length > schema["maxItems"]) {
      errors.push(`${path}: array longer than maxItems ${schema["maxItems"]}`);
    }
    if (schema["items"] && typeof schema["items"] === "object") {
      const itemSchema = schema["items"] as SchemaDoc;
      value.forEach((item, idx) => {
        errors.push(...validateAgainstSchema(item, itemSchema, currentFile, `${path}[${idx}]`));
      });
    }
  }

  if (typeof value === "object" && value !== null && !Array.isArray(value)) {
    const obj = value as Record<string, unknown>;
    if (Array.isArray(schema["required"])) {
      for (const reqKey of schema["required"] as string[]) {
        if (!(reqKey in obj)) {
          errors.push(`${path}: missing required property '${reqKey}'`);
        }
      }
    }
    const props = (schema["properties"] ?? {}) as Record<string, SchemaDoc>;
    const additional = schema["additionalProperties"];
    for (const [k, v] of Object.entries(obj)) {
      if (k in props) {
        const propSchema = props[k];
        if (propSchema) {
          errors.push(...validateAgainstSchema(v, propSchema, currentFile, `${path}.${k}`));
        }
      } else if (additional === false) {
        errors.push(`${path}.${k}: unexpected additional property`);
      } else if (additional && typeof additional === "object") {
        errors.push(
          ...validateAgainstSchema(v, additional as SchemaDoc, currentFile, `${path}.${k}`),
        );
      }
    }
  }

  return errors;
}

describe("T01 Cross-Layer JSON Schema <-> TypeScript Contracts Parity", () => {
  it("validates all 18 canonical core entity fixtures against both core-entities.schema.json and @silicokit/contracts", () => {
    const project = createProject({
      id: "proj_01JPARITY",
      name: "Parity Validation Project",
      slug: "parity-validation-project",
      root_path: "/tmp/silicokit/parity",
      tags: ["parity", "t01"],
      now: NOW,
    });

    const fixtures: Record<(typeof CORE_ENTITY_NAMES)[number], { value: unknown; tsValid: boolean }> = {
      Project: { value: project, tsValid: validateProject(project).valid },
      Dataset: (() => {
        const value = {
          id: "ds_01JPARITY",
          schema_version: SCHEMA_VERSION,
          project_id: project.id,
          name: "scPerturb K562 Reference",
          source_kind: "scperturb",
          accession: "SCP-K562-01",
          license: "CC-BY-4.0",
          redistribution_allowed: true,
          data_origin: "measured",
          created_at: NOW,
        };
        return { value, tsValid: validateDataset(value).valid };
      })(),
      DatasetRevision: (() => {
        const value = {
          id: "dsrev_01JPARITY",
          schema_version: SCHEMA_VERSION,
          dataset_id: "ds_01JPARITY",
          parent_revision_id: null,
          version_num: 1,
          format: "h5ad",
          artifact_id: "art_01JPARITY",
          row_count: 500,
          col_count: 2000,
          is_sparse: true,
          feature_namespace: "hgnc_symbol",
          normalization_state: "cp10k_log1p",
          replicate_unit: "well",
          transform_recipe: [],
          missing_fraction: 0.01,
          metadata_summary: { assay: "Perturb-seq" },
          checksum_sha256: SHA,
          created_at: NOW,
        };
        return { value, tsValid: validateDatasetRevision(value).valid };
      })(),
      AdapterManifest: (() => {
        const value = {
          id: "cellgemma-e4b",
          schema_version: SCHEMA_VERSION,
          display_name: "CellGemma E4B",
          adapter_version: "1.0.0",
          publisher: "Google DeepMind",
          upstream_repo_url: "https://huggingface.co/google/cellgemma-e4b",
          model_card_url: "https://huggingface.co/google/cellgemma-e4b",
          license_spdx: "Apache-2.0",
          license_url: "https://www.apache.org/licenses/LICENSE-2.0",
          license_gate: "open",
          usage_restrictions: ["research_only"],
          execution_mode: "local_weights",
          trust_level: "builtin_verified",
          supported_platforms: ["macos-arm64"],
          supported_backends: ["pytorch_mps", "pytorch_cpu"],
          tasks: [
            {
              task_id: "perturbation_prediction",
              display_name: "Perturbation Prediction",
              description: "Two-stage residual token + decoder expression reconstruction.",
              input_port_type: "AnnDataPerturbationMatrix",
              output_port_types: ["ResidualTokenRanking", "ContinuousExpressionPrediction"],
              output_units: "log1p_cp10k",
              parameters_json_schema: { type: "object" },
              example_params: { decoder_id: "tahoe" },
            },
          ],
          limitations: ["Research-only; requires matching dataset-specific ExpressionDecoder."],
          validation_status: "smoke_tested",
        };
        return { value, tsValid: validateAdapterManifest(value).valid };
      })(),
      ModelRevision: (() => {
        const value = {
          id: "mrev_01JPARITY",
          schema_version: SCHEMA_VERSION,
          adapter_id: "cellgemma-e4b",
          variant_id: "official-bf16",
          precision: "bfloat16",
          quantization_label: null,
          upstream_repo_id: "google/cellgemma-e4b",
          upstream_commit_sha: "6212145e0131d3744171739ea5232afc6aaa7c76",
          resolved_at: NOW,
          files: [],
          optional_assets: [],
          total_bytes: 15_605_677_626,
          estimated_peak_memory_bytes_by_backend: {
            pytorch_mps: {
              min_bytes: 15_600_000_000,
              max_bytes: 17_500_000_000,
              provenance: "measured_m1_max",
            },
          },
          install_state: "ready",
          validation_status: "smoke_tested",
        };
        return { value, tsValid: validateModelRevision(value).valid };
      })(),
      EnvironmentLock: (() => {
        const value = {
          id: "env_01JPARITY",
          schema_version: SCHEMA_VERSION,
          name: "cellgemma-py312-arm64",
          python_version: "3.12.8",
          platform_triple: "aarch64-apple-darwin",
          uv_lock_sha256: SHA,
          lockfile_relative_path: "adapters/cellgemma/uv.lock",
          packages: [{ name: "torch", version: "2.15.0", license: "BSD-3-Clause" }],
          created_at: NOW,
        };
        return { value, tsValid: validateEnvironmentLock(value).valid };
      })(),
      ComputeTarget: (() => {
        const value = {
          id: "ct_local_mps",
          schema_version: SCHEMA_VERSION,
          name: "Apple M1 Max MPS",
          kind: "local_apple_silicon",
          backend: "pytorch_mps",
          max_concurrent_heavy_jobs: 1,
          available_memory_bytes: 68_719_476_736,
          device_label: "Apple M1 Max (64 GB Unified Memory)",
          requires_network: false,
          data_destination_label: "Local device only",
        };
        return { value, tsValid: validateComputeTarget(value).valid };
      })(),
      WorkflowRevision: (() => {
        const value = {
          id: "wfrev_01JPARITY",
          schema_version: SCHEMA_VERSION,
          project_id: project.id,
          workflow_id: "wf_01JPARITY",
          version_num: 1,
          name: "ESM-2 Embedding DAG",
          nodes: [
            {
              node_id: "n1",
              kind: "input",
              label: "FASTA Input",
              config: {},
              input_ports: [],
              output_ports: [{ port_id: "seq", semantic_type: "ProteinSequenceSet" }],
              position: { x: 0, y: 0 },
            },
            {
              node_id: "n2",
              kind: "adapter_inference",
              label: "ESM-2 8M",
              adapter_id: "esm2-t6-8m-ur50d",
              config: { pooling: "residue_mean" },
              input_ports: [{ port_id: "seq", semantic_type: "ProteinSequenceSet", required: true }],
              output_ports: [{ port_id: "emb", semantic_type: "EmbeddingMatrix" }],
              position: { x: 240, y: 0 },
            },
          ],
          edges: [
            {
              edge_id: "e1",
              source_node_id: "n1",
              source_port_id: "seq",
              target_node_id: "n2",
              target_port_id: "seq",
            },
          ],
          canonical_hash: SHA,
          created_at: NOW,
        };
        return { value, tsValid: validateWorkflowRevision(value).valid };
      })(),
      Run: (() => {
        const value = {
          id: "run_01JPARITY",
          schema_version: SCHEMA_VERSION,
          project_id: project.id,
          adapter_id: "esm2-t6-8m-ur50d",
          compute_target_id: "ct_local_mps",
          task_id: "protein_embedding",
          origin_kind: "manual_ui",
          status: "completed",
          params: { pooling: "residue_mean" },
          seed: 42,
          is_stochastic: false,
          precision: "float32",
          backend_requested: "pytorch_mps",
          backend_actual: "pytorch_mps",
          cache_key: SHA,
          input_digests: { fasta: SHA },
          output_digests: { embeddings: SHA },
          dependency_versions: { torch: "2.15.0" },
          device_info: { os: "macOS 27.2", arch: "arm64", cpu: "Apple M1 Max" },
          timings_ms: { total: 120 },
          resource_usage: { peak_rss_bytes: 400_000_000 },
          preflight_overrides: [],
          exit_code: 0,
          started_at: NOW,
          finished_at: NOW,
          immutable_sealed_at: NOW,
        };
        return { value, tsValid: validateRun(value).valid };
      })(),
      Artifact: (() => {
        const value = {
          id: "art_01JPARITY",
          schema_version: SCHEMA_VERSION,
          project_id: project.id,
          run_id: "run_01JPARITY",
          kind: "embeddings",
          media_type: "application/vnd.apache.parquet",
          data_origin: "predicted",
          relative_path: "outputs/run_01JPARITY/embeddings.parquet",
          cas_sha256: SHA,
          byte_size: 2048,
          metadata: { hidden_dim: 320, pooling: "residue_mean" },
          created_at: NOW,
        };
        return { value, tsValid: validateArtifact(value).valid };
      })(),
      MetricRecord: (() => {
        const value = {
          id: "met_01JPARITY",
          schema_version: SCHEMA_VERSION,
          project_id: project.id,
          run_id: "run_01JPARITY",
          metric_key: "metrics/delta_pearson_top50_deg",
          display_name: "Delta Pearson (Top-50 DEGs)",
          value_num: 0.44,
          is_finite: true,
          unit: "pearson_r",
          formula: "scipy.stats.pearsonr(pred_delta, obs_delta)",
          library_name: "scipy",
          library_version: "1.15.0",
          split_id: "heldout-v1",
          training_exposure: "verified_disjoint_split",
          denominator_n: 50,
          missing_n: 0,
          replicate_unit: "condition",
          caveats: ["Research-only evaluation metric."],
          created_at: NOW,
        };
        return { value, tsValid: validateMetricRecord(value).valid };
      })(),
      AssertionRevision: (() => {
        const value = createAssertionRevision({
          id: "arev_01JPARITY",
          project_id: project.id,
          assertion_id: "assert_01JPARITY",
          version_num: 1,
          claim_text: "Model delta Pearson exceeds mean-delta baseline by >= 0.05.",
          metric_ref: "metrics/delta_pearson_top50_deg",
          baseline_ref: "metrics/baseline_delta_pearson_top50_deg",
          criterion_ast: {
            op: "all",
            children: [
              { op: "is_finite", value: { kind: "metric_ref", ref: "metrics/delta_pearson_top50_deg" } },
              {
                op: "difference_gte",
                left: { kind: "metric_ref", ref: "metrics/delta_pearson_top50_deg" },
                right: { kind: "baseline_ref", ref: "metrics/baseline_delta_pearson_top50_deg" },
                threshold: 0.05,
              },
            ],
          },
          scope: { evaluation_split: "heldout-v1", min_denominator_n: 20 },
          rationale: "Minimum practical gain over matched training-split mean baseline.",
          now: NOW,
        });
        return { value, tsValid: validateAssertionRevision(value).valid };
      })(),
      AssertionEvaluation: (() => {
        const value = {
          id: "aeval_01JPARITY",
          schema_version: SCHEMA_VERSION,
          project_id: project.id,
          assertion_revision_id: "arev_01JPARITY",
          run_id: "run_01JPARITY",
          status: "criterion-met",
          observed_value: 0.44,
          baseline_value: 0.31,
          computed_delta: 0.13,
          caveats: ["Not statistical proof or clinical validation."],
          dependency_digests: { run: SHA },
          evaluated_at: NOW,
        };
        return { value, tsValid: validateAssertionEvaluation(value).valid };
      })(),
      EvidenceEdge: (() => {
        const value = createEvidenceEdge({
          id: "edge_01JPARITY",
          project_id: project.id,
          source_kind: "run",
          source_id: "run_01JPARITY",
          target_kind: "metric_record",
          target_id: "met_01JPARITY",
          edge_type: "produced",
          now: NOW,
        });
        return { value, tsValid: validateEvidenceEdge(value).valid };
      })(),
      AgentSession: (() => {
        const value = {
          id: "sess_01JPARITY",
          schema_version: SCHEMA_VERSION,
          project_id: project.id,
          provider_id: "codex_cli",
          transport_kind: "cli_json_rpc",
          model_id: "gpt-5",
          mode: "plan",
          title: "Plan perturbation sensitivity matrix",
          status: "idle",
          capabilities: {
            tools: true,
            vision: false,
            streaming: true,
            resume: true,
            reasoning_config: true,
          },
          created_at: NOW,
          updated_at: NOW,
        };
        return { value, tsValid: validateAgentSession(value).valid };
      })(),
      ToolInvocation: (() => {
        const value = {
          id: "tinv_01JPARITY",
          schema_version: SCHEMA_VERSION,
          project_id: project.id,
          session_id: "sess_01JPARITY",
          tool_name: "silicokit.validate",
          server_id: "silicokit_core",
          risk_level: "read_only",
          args_redacted: { adapter_id: "cellgemma-e4b" },
          status: "completed",
          artifact_refs: [],
          started_at: NOW,
        };
        return { value, tsValid: validateToolInvocation(value).valid };
      })(),
      Approval: (() => {
        const value = {
          id: "appr_01JPARITY",
          schema_version: SCHEMA_VERSION,
          project_id: project.id,
          subject_kind: "remote_upload",
          subject_id: "run_01JPARITY",
          action_kind: "upload_dataset",
          risk_level: "network_egress",
          payload_preview: { host: "gpu.lab", bytes: 4096 },
          decision: "approved",
          decided_by: "user",
          created_at: NOW,
          decided_at: NOW,
        };
        return { value, tsValid: validateApproval(value).valid };
      })(),
      Citation: (() => {
        const value = {
          id: "cit_01JPARITY",
          schema_version: SCHEMA_VERSION,
          project_id: project.id,
          doi: "10.1126/science.ade2574",
          title: "Evolutionary-scale prediction of atomic-level protein structure with a language model",
          authors: ["Lin, Z."],
          venue: "Science",
          year: 2023,
          source_api: "crossref",
          retrieved_at: NOW,
          linked_entity_ids: ["run_01JPARITY"],
        };
        return { value, tsValid: validateCitation(value).valid };
      })(),
    };

    const coreDoc = schemaStore.get("core-entities.schema.json")!;
    const defs = coreDoc["$defs"] as Record<string, SchemaDoc>;

    for (const entityName of CORE_ENTITY_NAMES) {
      const entry = fixtures[entityName];
      const schemaErrors = validateAgainstSchema(
        entry.value,
        defs[entityName]!,
        "core-entities.schema.json",
        entityName,
      );
      expect(schemaErrors, `JSON Schema errors for ${entityName}`).toEqual([]);
      expect(entry.tsValid, `TS validator failed for ${entityName}`).toBe(true);
    }
  });

  it("validates ModelRegistry, Bundle, Experiment/Preflight, DataManifest, and RPC against JSON Schemas + TS", () => {
    const modelManifest = {
      schema_version: SCHEMA_VERSION,
      id: "alphagenome-api",
      display_name: "AlphaGenome API",
      adapter_version: "1.0.0",
      publisher: "Google DeepMind",
      model_card_url: "https://deepmind.google/science/alphagenome/",
      license_spdx: "Proprietary-NonCommercial",
      license_url: "https://deepmind.google/science/alphagenome/",
      license_gate: "external_api_key",
      usage_restrictions: ["non_commercial", "no_ml_training_on_outputs", "non_clinical"],
      execution_mode: "hosted_api",
      supported_platforms: ["macos-arm64"],
      supported_backends: ["hosted_api"],
      revisions: [
        {
          variant_id: "api-v1",
          precision: "float32",
          upstream_ref: "alphagenome-sdk-v1",
          env_lock_file: "adapters/alphagenome-api/uv.lock",
          files: [],
        },
      ],
      tasks: [
        {
          task_id: "variant_effect_scoring",
          display_name: "Variant Effect Scoring",
          description: "Hosted API 1 Mb sequence variant effect tracks.",
          input_port_type: "GenomicIntervalSet",
          output_port_types: ["ScalarPropertyPrediction"],
          parameters_json_schema: { type: "object" },
          example_params: { assembly: "GRCh38" },
        },
      ],
      limitations: ["Free API is non-commercial and prohibits ML training on outputs."],
      validation_status: "blocked_gate",
    };
    expect(
      validateAgainstSchema(
        modelManifest,
        schemaStore.get("model-registry-manifest.schema.json")!,
        "model-registry-manifest.schema.json",
      ),
    ).toEqual([]);
    expect(validateModelRegistryManifest(modelManifest).valid).toBe(true);

    const bundle = createBundleManifest({
      bundle_id: "bun_01JPARITY",
      project_id: "proj_01JPARITY",
      project_name: "Parity Project",
      silicokit_version: "0.1.0",
      files: [{ relative_path: "project.silicokit.json", sha256: SHA, byte_size: 512 }],
      now: NOW,
    });
    expect(
      validateAgainstSchema(
        bundle,
        schemaStore.get("bundle-manifest.schema.json")!,
        "bundle-manifest.schema.json",
      ),
    ).toEqual([]);
    expect(validateBundleManifest(bundle).valid).toBe(true);

    const draft = {
      schema_version: SCHEMA_VERSION,
      project_id: "proj_01JPARITY",
      name: "ESM-2 Reference Run",
      adapter_id: "esm2-t6-8m-ur50d",
      task_id: "protein_embedding",
      compute_target_id: "ct_local_mps",
      backend_requested: "pytorch_mps",
      precision: "float32",
      params: { pooling: "residue_mean" },
    };
    expect(
      validateAgainstSchema(
        draft,
        schemaStore.get("experiment-config.schema.json")!,
        "experiment-config.schema.json",
      ),
    ).toEqual([]);
    expect(validateExperimentDraft(draft).valid).toBe(true);

    const preflight = {
      schema_version: SCHEMA_VERSION,
      passed: true,
      blocking_error_count: 0,
      warning_count: 0,
      unknown_count: 0,
      diagnostics: [],
      external_data_transfer: { required: false },
      checked_at: NOW,
    };
    expect(
      validateAgainstSchema(
        preflight,
        schemaStore.get("experiment-config.schema.json")!,
        "experiment-config.schema.json",
      ),
    ).toEqual([]);
    expect(validatePreflightReport(preflight).valid).toBe(true);

    const dataManifest = {
      schema_version: SCHEMA_VERSION,
      manifest_id: "ci-fixtures-v1",
      updated_at: NOW,
      entries: [
        {
          id: "syn_01",
          name: "Tiny synthetic perturbation fixture",
          data_origin: "synthetic_fixture",
          synthetic_label: "SYNTHETIC_TEST_FIXTURE — not real biological data",
          license: "MIT",
          redistribution_allowed: true,
          format: "csv",
          relative_path: "fixtures/synthetic/tiny_matrix.csv",
          sha256: SHA,
          byte_size: 1024,
        },
      ],
    };
    expect(
      validateAgainstSchema(
        dataManifest,
        schemaStore.get("data-manifest.schema.json")!,
        "data-manifest.schema.json",
      ),
    ).toEqual([]);
    expect(validateDataManifest(dataManifest).valid).toBe(true);

    const rpcReq = createJsonRpcRequest({
      id: "req_parity_1",
      method: "run",
      params: { job_id: "run_01JPARITY" },
    });
    const rpcRes = {
      jsonrpc: "2.0" as const,
      protocol_version: RPC_PROTOCOL_VERSION,
      id: "req_parity_1",
      result: { status: "completed" },
    };
    const rpcEvt = {
      jsonrpc: "2.0" as const,
      protocol_version: RPC_PROTOCOL_VERSION,
      method: "event" as const,
      params: {
        seq: 1,
        job_id: "run_01JPARITY",
        phase: "stage1_generate",
        progress: 0.75,
        timestamp: NOW,
      },
    };
    const rpcDoc = schemaStore.get("rpc-protocol.schema.json")!;
    expect(validateAgainstSchema(rpcReq, rpcDoc, "rpc-protocol.schema.json")).toEqual([]);
    expect(validateAgainstSchema(rpcRes, rpcDoc, "rpc-protocol.schema.json")).toEqual([]);
    expect(validateAgainstSchema(rpcEvt, rpcDoc, "rpc-protocol.schema.json")).toEqual([]);
    expect(validateJsonRpcRequest(rpcReq).valid).toBe(true);
    expect(validateJsonRpcResponse(rpcRes).valid).toBe(true);
    expect(validateJsonRpcStreamNotification(rpcEvt).valid).toBe(true);
  });

  it("rejects malformed and unsafe payloads identically in JSON Schema and @silicokit/contracts", () => {
    // 1. Bundle with contains_secrets: true
    const badBundle = {
      ...createBundleManifest({
        bundle_id: "bun_bad",
        project_id: "proj_1",
        project_name: "Bad",
        silicokit_version: "0.1.0",
        now: NOW,
      }),
      contains_secrets: true,
    };
    expect(
      validateAgainstSchema(
        badBundle,
        schemaStore.get("bundle-manifest.schema.json")!,
        "bundle-manifest.schema.json",
      ).length,
    ).toBeGreaterThan(0);
    expect(validateBundleManifest(badBundle).valid).toBe(false);

    // 2. Path traversal in BundleManifest file entry
    const traversalBundle = createBundleManifest({
      bundle_id: "bun_trav",
      project_id: "proj_1",
      project_name: "Traversal",
      silicokit_version: "0.1.0",
      files: [{ relative_path: "../../.zshrc", sha256: SHA, byte_size: 16 }],
      now: NOW,
    });
    expect(
      validateAgainstSchema(
        traversalBundle,
        schemaStore.get("bundle-manifest.schema.json")!,
        "bundle-manifest.schema.json",
      ).length,
    ).toBeGreaterThan(0);
    expect(validateBundleManifest(traversalBundle).valid).toBe(false);

    // 3. Assertion AST smuggling arbitrary eval key
    const evilAssertion = {
      id: "arev_evil",
      schema_version: SCHEMA_VERSION,
      project_id: "proj_1",
      assertion_id: "a1",
      version_num: 1,
      claim_text: "Evil",
      metric_ref: "m1",
      criterion_ast: {
        op: "is_finite",
        value: { kind: "metric_ref", ref: "m1" },
        eval: "rm -rf /",
      },
      scope: {},
      rationale: "None",
      created_at: NOW,
    };
    expect(
      validateAgainstSchema(
        evilAssertion,
        schemaStore.get("assertion-ast.schema.json")!,
        "assertion-ast.schema.json",
      ).length,
    ).toBeGreaterThan(0);
    expect(validateAssertionRevision(evilAssertion).valid).toBe(false);

    // 4. JSON-RPC response containing both result and error
    const badRpcRes = {
      jsonrpc: "2.0",
      protocol_version: "1.0",
      id: "req_bad",
      result: { ok: true },
      error: { code: -32000, message: "conflict" },
    };
    expect(
      validateAgainstSchema(
        badRpcRes,
        schemaStore.get("rpc-protocol.schema.json")!,
        "rpc-protocol.schema.json",
      ).length,
    ).toBeGreaterThan(0);
    expect(validateJsonRpcResponse(badRpcRes).valid).toBe(false);
  });
});
