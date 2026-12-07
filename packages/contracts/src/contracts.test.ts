import { readFileSync } from "node:fs";
import { resolve, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  CORE_ENTITY_NAMES,
  RPC_METHODS,
  RPC_PROTOCOL_VERSION,
  SCHEMA_VERSION,
  createAssertionRevision,
  createBundleManifest,
  createEvidenceEdge,
  createJsonRpcRequest,
  createProject,
  evaluateCriterionAst,
  formatInstallActionLabel,
  isSafeRelativePath,
  isValidSha256Hex,
  normalizeAssertionStatus,
  normalizeDataOrigin,
  validateAdapterManifest,
  validateAgentSession,
  validateApproval,
  validateArtifact,
  validateAssertionEvaluation,
  validateAssertionRevision,
  validateBundleManifest,
  validateCitation,
  validateComputeTarget,
  validateCriterionAst,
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
  validateWorkflowDag,
  validateWorkflowRevision,
  type CriterionNode,
  type WorkflowEdge,
  type WorkflowNode,
} from "./index.js";

const HERE = dirname(fileURLToPath(import.meta.url));
const SCHEMAS_DIR = resolve(HERE, "../../../schemas");
const SAMPLE_SHA = "a".repeat(64);
const NOW = "2026-12-06T07:15:00.000Z";

const EXPECTED_SCHEMA_FILES = [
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

function collectRefs(node: unknown, out: string[] = []): string[] {
  if (Array.isArray(node)) {
    for (const item of node) collectRefs(item, out);
  } else if (typeof node === "object" && node !== null) {
    for (const [k, v] of Object.entries(node)) {
      if (k === "$ref" && typeof v === "string") {
        out.push(v);
      } else {
        collectRefs(v, out);
      }
    }
  }
  return out;
}

describe("JSON Schema Draft 2020-12 files under schemas/", () => {
  const loaded = new Map<string, Record<string, unknown>>();
  for (const file of EXPECTED_SCHEMA_FILES) {
    const raw = readFileSync(resolve(SCHEMAS_DIR, file), "utf-8");
    loaded.set(file, JSON.parse(raw) as Record<string, unknown>);
  }

  it("parses all 9 schema files with Draft 2020-12 $schema and $id", () => {
    for (const [file, doc] of loaded.entries()) {
      expect(doc["$schema"], file).toBe("https://json-schema.org/draft/2020-12/schema");
      expect(doc["$id"], file).toBe(`https://silicokit.org/schemas/v1/${file}`);
    }
  });

  it("resolves every local and cross-file $ref target across all schemas", () => {
    for (const [file, doc] of loaded.entries()) {
      const refs = collectRefs(doc);
      for (const ref of refs) {
        const [targetFilePart, pointerPart] = ref.split("#");
        const targetFile = targetFilePart && targetFilePart.length > 0 ? targetFilePart : file;
        const targetDoc = loaded.get(targetFile);
        expect(targetDoc, `Unresolved $ref file '${targetFile}' from '${file}'`).toBeDefined();
        if (pointerPart && pointerPart.length > 0 && targetDoc) {
          const segments = pointerPart.replace(/^\//, "").split("/");
          let cur: unknown = targetDoc;
          for (const seg of segments) {
            expect(typeof cur === "object" && cur !== null && seg in cur, `Unresolved $ref '${ref}' from '${file}'`).toBe(true);
            cur = (cur as Record<string, unknown>)[seg];
          }
        }
      }
    }
  });

  it("defines all 18 core entities in core-entities.schema.json and all 11 RPC methods in rpc-protocol.schema.json", () => {
    const core = loaded.get("core-entities.schema.json");
    const defs = (core?.["$defs"] ?? {}) as Record<string, unknown>;
    expect(CORE_ENTITY_NAMES).toHaveLength(18);
    for (const entity of CORE_ENTITY_NAMES) {
      expect(defs[entity], `Missing core entity schema: ${entity}`).toBeDefined();
    }

    const rpc = loaded.get("rpc-protocol.schema.json");
    const rpcDefs = (rpc?.["$defs"] ?? {}) as Record<string, Record<string, unknown>>;
    const methodEnum = rpcDefs["RpcMethod"]?.["enum"] as string[];
    expect(methodEnum).toEqual([...RPC_METHODS]);
  });
});

describe("All 18 core entity validators & constructors", () => {
  it("validates valid instances of all 18 entities", () => {
    const project = createProject({
      id: "proj_01J0001",
      name: "K562 Perturbation Validation",
      slug: "k562-perturbation-validation",
      root_path: "/tmp/silicokit/k562",
      tags: ["perturbation", "validation"],
      now: NOW,
    });
    expect(validateProject(project).valid).toBe(true);

    expect(
      validateDataset({
        id: "ds_01J0001",
        schema_version: SCHEMA_VERSION,
        project_id: project.id,
        name: "Replogle K562 subset",
        source_kind: "scperturb",
        accession: "SCP-K562",
        license: "CC-BY-4.0",
        redistribution_allowed: true,
        data_origin: "measured",
        created_at: NOW,
      }).valid,
    ).toBe(true);

    expect(
      validateDatasetRevision({
        id: "dsrev_01J0001",
        schema_version: SCHEMA_VERSION,
        dataset_id: "ds_01J0001",
        parent_revision_id: null,
        version_num: 1,
        format: "h5ad",
        artifact_id: "art_01J0001",
        row_count: 1024,
        col_count: 2000,
        is_sparse: true,
        normalization_state: "cp10k_log1p",
        transform_recipe: [],
        metadata_summary: {},
        checksum_sha256: SAMPLE_SHA,
        created_at: NOW,
      }).valid,
    ).toBe(true);

    expect(
      validateAdapterManifest({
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
            description: "Two-stage residual token + decoder expression prediction",
            input_port_type: "AnnDataPerturbationMatrix",
            output_port_types: ["ResidualTokenRanking", "ContinuousExpressionPrediction"],
            parameters_json_schema: { type: "object" },
            example_params: { decoder_id: "tahoe" },
          },
        ],
        limitations: ["Research-only; requires dataset-matched ExpressionDecoder."],
        validation_status: "not_installed",
      }).valid,
    ).toBe(true);

    expect(
      validateModelRevision({
        id: "mrev_01J0001",
        schema_version: SCHEMA_VERSION,
        adapter_id: "cellgemma-e4b",
        variant_id: "official-bf16",
        precision: "bfloat16",
        upstream_repo_id: "google/cellgemma-e4b",
        upstream_commit_sha: "abcdef1234567",
        resolved_at: NOW,
        files: [],
        optional_assets: [],
        estimated_peak_memory_bytes_by_backend: {},
        install_state: "not_installed",
        validation_status: "not_installed",
      }).valid,
    ).toBe(true);

    expect(
      validateEnvironmentLock({
        id: "env_01J0001",
        schema_version: SCHEMA_VERSION,
        name: "esm2-arm64-py312",
        python_version: "3.12.8",
        platform_triple: "aarch64-apple-darwin",
        uv_lock_sha256: SAMPLE_SHA,
        lockfile_relative_path: "adapters/esm2/uv.lock",
        packages: [{ name: "torch", version: "2.6.0", license: "BSD-3-Clause" }],
        created_at: NOW,
      }).valid,
    ).toBe(true);

    expect(
      validateComputeTarget({
        id: "ct_local_mps",
        schema_version: SCHEMA_VERSION,
        name: "Local Apple Silicon MPS",
        kind: "local_apple_silicon",
        backend: "pytorch_mps",
        max_concurrent_heavy_jobs: 1,
        device_label: "Apple M1 Max (64 GB)",
        requires_network: false,
        data_destination_label: "Local device only",
      }).valid,
    ).toBe(true);

    const wfNodes: WorkflowNode[] = [
      {
        node_id: "n_in",
        kind: "input",
        label: "Control Profile",
        config: {},
        input_ports: [],
        output_ports: [{ port_id: "out", semantic_type: "AnnDataPerturbationMatrix" }],
        position: { x: 0, y: 0 },
      },
      {
        node_id: "n_inf",
        kind: "adapter_inference",
        label: "CellGemma Inference",
        adapter_id: "cellgemma-e4b",
        config: { decoder_id: "tahoe" },
        input_ports: [{ port_id: "in", semantic_type: "AnnDataPerturbationMatrix", required: true }],
        output_ports: [{ port_id: "expr", semantic_type: "ContinuousExpressionPrediction" }],
        position: { x: 240, y: 0 },
      },
    ];
    const wfEdges: WorkflowEdge[] = [
      {
        edge_id: "e1",
        source_node_id: "n_in",
        source_port_id: "out",
        target_node_id: "n_inf",
        target_port_id: "in",
      },
    ];
    expect(
      validateWorkflowRevision({
        id: "wfrev_01J0001",
        schema_version: SCHEMA_VERSION,
        project_id: project.id,
        workflow_id: "wf_01J0001",
        version_num: 1,
        name: "CellGemma Reference Pipeline",
        nodes: wfNodes,
        edges: wfEdges,
        canonical_hash: SAMPLE_SHA,
        created_at: NOW,
      }).valid,
    ).toBe(true);

    expect(
      validateRun({
        id: "run_01J0001",
        schema_version: SCHEMA_VERSION,
        project_id: project.id,
        adapter_id: "esm2-t6-8m-ur50d",
        compute_target_id: "ct_local_mps",
        task_id: "protein_embedding",
        origin_kind: "manual_ui",
        status: "completed",
        params: { pooling: "residue_mean" },
        is_stochastic: false,
        precision: "float32",
        backend_requested: "pytorch_mps",
        backend_actual: "pytorch_mps",
        cache_key: SAMPLE_SHA,
        input_digests: { fasta: SAMPLE_SHA },
        output_digests: { embeddings: SAMPLE_SHA },
        dependency_versions: { torch: "2.6.0" },
        device_info: { os: "macOS 27.2", arch: "arm64", cpu: "Apple M1 Max" },
        timings_ms: { total: 420 },
        resource_usage: { peak_rss_bytes: 512_000_000 },
        preflight_overrides: [],
      }).valid,
    ).toBe(true);

    expect(
      validateArtifact({
        id: "art_01J0001",
        schema_version: SCHEMA_VERSION,
        project_id: project.id,
        kind: "embeddings",
        media_type: "application/octet-stream",
        data_origin: "predicted",
        relative_path: "outputs/run_01J0001/embeddings.parquet",
        cas_sha256: SAMPLE_SHA,
        byte_size: 4096,
        metadata: { hidden_dim: 320 },
        created_at: NOW,
      }).valid,
    ).toBe(true);

    expect(
      validateMetricRecord({
        id: "met_01J0001",
        schema_version: SCHEMA_VERSION,
        project_id: project.id,
        run_id: "run_01J0001",
        metric_key: "metrics/delta_pearson_top50_deg",
        display_name: "Delta Pearson (Top-50 DEGs)",
        value_num: 0.42,
        is_finite: true,
        unit: "pearson_r",
        formula: "pearsonr(pred_delta, obs_delta)",
        library_name: "scipy",
        library_version: "1.15.0",
        training_exposure: "verified_disjoint_split",
        denominator_n: 50,
        missing_n: 0,
        replicate_unit: "condition",
        caveats: ["Research evaluation only."],
        created_at: NOW,
      }).valid,
    ).toBe(true);

    const assertionRev = createAssertionRevision({
      id: "arev_01J0001",
      project_id: project.id,
      assertion_id: "assert_01J0001",
      version_num: 1,
      claim_text: "Model delta Pearson improves over training-split mean baseline by >= 0.05.",
      metric_ref: "metrics/delta_pearson_top50_deg",
      baseline_ref: "metrics/baseline_delta_pearson_top50_deg",
      criterion_ast: {
        op: "difference_gte",
        left: { kind: "metric_ref", ref: "metrics/delta_pearson_top50_deg" },
        right: { kind: "baseline_ref", ref: "metrics/baseline_delta_pearson_top50_deg" },
        threshold: 0.05,
      },
      rationale: "Researcher-defined minimum practical margin over simple baseline.",
      scope: { evaluation_split: "heldout-v1", min_denominator_n: 20 },
      now: NOW,
    });
    expect(validateAssertionRevision(assertionRev).valid).toBe(true);

    expect(
      validateAssertionEvaluation({
        id: "aeval_01J0001",
        schema_version: SCHEMA_VERSION,
        project_id: project.id,
        assertion_revision_id: assertionRev.id,
        status: "criterion-met",
        caveats: ["Not statistical proof."],
        dependency_digests: { run: SAMPLE_SHA },
        evaluated_at: NOW,
      }).valid,
    ).toBe(true);

    const edge = createEvidenceEdge({
      id: "edge_01J0001",
      project_id: project.id,
      source_kind: "run",
      source_id: "run_01J0001",
      target_kind: "metric_record",
      target_id: "met_01J0001",
      edge_type: "produced",
      now: NOW,
    });
    expect(validateEvidenceEdge(edge).valid).toBe(true);

    expect(
      validateAgentSession({
        id: "sess_01J0001",
        schema_version: SCHEMA_VERSION,
        project_id: project.id,
        provider_id: "anthropic_api",
        transport_kind: "direct_http_sse",
        model_id: "claude-sonnet-4-5",
        mode: "plan",
        title: "Explore K562 sensitivity",
        status: "idle",
        capabilities: {
          tools: true,
          vision: true,
          streaming: true,
          resume: false,
          reasoning_config: true,
        },
        created_at: NOW,
        updated_at: NOW,
      }).valid,
    ).toBe(true);

    expect(
      validateToolInvocation({
        id: "tinv_01J0001",
        schema_version: SCHEMA_VERSION,
        project_id: project.id,
        session_id: "sess_01J0001",
        tool_name: "experiment_preflight",
        server_id: "silicokit_core",
        risk_level: "read_only",
        args_redacted: { adapter_id: "esm2-t6-8m-ur50d" },
        status: "completed",
        artifact_refs: [],
        started_at: NOW,
      }).valid,
    ).toBe(true);

    expect(
      validateApproval({
        id: "appr_01J0001",
        schema_version: SCHEMA_VERSION,
        project_id: project.id,
        subject_kind: "tool_invocation",
        subject_id: "tinv_01J0001",
        action_kind: "execute_local_run",
        risk_level: "heavy_compute",
        payload_preview: { adapter_id: "cellgemma-e4b", estimated_memory_gb: 17 },
        decision: "approved",
        decided_by: "user",
        created_at: NOW,
        decided_at: NOW,
      }).valid,
    ).toBe(true);

    expect(
      validateCitation({
        id: "cit_01J0001",
        schema_version: SCHEMA_VERSION,
        project_id: project.id,
        doi: "10.1038/s41592-023-02144-y",
        title: "scPerturb: harmonized single-cell perturbation data",
        authors: ["Peidli, S.", "Green, T. D."],
        year: 2024,
        source_api: "crossref",
        retrieved_at: NOW,
        linked_entity_ids: ["ds_01J0001"],
      }).valid,
    ).toBe(true);
  });

  it("rejects malformed entities (bad schema_version, path traversal, non-user approval)", () => {
    expect(validateProject({ id: "p1", schema_version: 2 }).valid).toBe(false);
    expect(
      validateArtifact({
        id: "art_bad",
        schema_version: SCHEMA_VERSION,
        project_id: "proj_1",
        kind: "embeddings",
        media_type: "application/octet-stream",
        data_origin: "predicted",
        relative_path: "../../etc/passwd",
        cas_sha256: SAMPLE_SHA,
        byte_size: 10,
        metadata: {},
        created_at: NOW,
      }).valid,
    ).toBe(false);
    expect(
      validateApproval({
        id: "appr_bad",
        schema_version: SCHEMA_VERSION,
        project_id: "proj_1",
        subject_kind: "tool_invocation",
        subject_id: "tinv_1",
        action_kind: "run",
        risk_level: "heavy_compute",
        payload_preview: {},
        decision: "approved",
        decided_by: "agent",
        created_at: NOW,
      }).valid,
    ).toBe(false);
  });
});

describe("Assertion AST validation & deterministic evaluation", () => {
  it("rejects arbitrary code keys, NaN constants, empty compound nodes, and excessive nesting", () => {
    expect(
      validateCriterionAst({
        op: "gt",
        left: { kind: "metric_ref", ref: "m1" },
        right: { kind: "constant", value: 0.5 },
        eval: "process.exit(1)",
      }).valid,
    ).toBe(false);

    expect(
      validateCriterionAst({
        op: "gt",
        left: { kind: "metric_ref", ref: "m1" },
        right: { kind: "constant", value: Number.NaN },
      }).valid,
    ).toBe(false);

    expect(validateCriterionAst({ op: "all", children: [] }).valid).toBe(false);

    let deep: CriterionNode = { op: "is_finite", value: { kind: "metric_ref", ref: "m" } };
    for (let i = 0; i < 20; i += 1) {
      deep = { op: "not", child: deep };
    }
    expect(validateCriterionAst(deep).valid).toBe(false);
  });

  it("evaluates difference_gte, set_overlap_gte, and inconclusive NaN/split mismatch honestly", () => {
    const diffAst: CriterionNode = {
      op: "difference_gte",
      left: { kind: "metric_ref", ref: "pred_r" },
      right: { kind: "baseline_ref", ref: "base_r" },
      threshold: 0.05,
    };

    const met = evaluateCriterionAst(diffAst, {
      metrics: { pred_r: { value: 0.41, split_id: "heldout-v1", denominator_n: 50 } },
      baselines: { base_r: { value: 0.30, split_id: "heldout-v1", denominator_n: 50 } },
      requiredSplitId: "heldout-v1",
      minDenominatorN: 20,
    });
    expect(met.status).toBe("criterion-met");
    expect(met.computed_delta).toBeCloseTo(0.11, 6);
    expect(met.caveats[0]).toContain("not statistical proof");

    const notMet = evaluateCriterionAst(diffAst, {
      metrics: { pred_r: { value: 0.31, split_id: "heldout-v1", denominator_n: 50 } },
      baselines: { base_r: { value: 0.30, split_id: "heldout-v1", denominator_n: 50 } },
    });
    expect(notMet.status).toBe("criterion-not-met");

    const nanInconclusive = evaluateCriterionAst(diffAst, {
      metrics: { pred_r: { value: Number.NaN, split_id: "heldout-v1" } },
      baselines: { base_r: { value: 0.30, split_id: "heldout-v1" } },
    });
    expect(nanInconclusive.status).toBe("inconclusive");

    const splitMismatch = evaluateCriterionAst(diffAst, {
      metrics: { pred_r: { value: 0.9, split_id: "train-v1" } },
      baselines: { base_r: { value: 0.1, split_id: "heldout-v1" } },
      requiredSplitId: "heldout-v1",
    });
    expect(splitMismatch.status).toBe("inconclusive");

    const jaccardAst: CriterionNode = {
      op: "jaccard_gte",
      left: { kind: "metric_set_ref", ref: "pred_degs" },
      right: { kind: "baseline_set_ref", ref: "obs_degs" },
      threshold: 0.5,
    };
    const jaccardMet = evaluateCriterionAst(jaccardAst, {
      metrics: {},
      metricSets: { pred_degs: ["TP53", "CDKN1A", "MDM2"] },
      baselineSets: { obs_degs: ["TP53", "CDKN1A", "BAX"] },
    });
    expect(jaccardMet.status).toBe("criterion-met");
    expect(jaccardMet.computed_delta).toBeCloseTo(0.5, 6);
  });
});

describe("Workflow DAG validation (cycles & semantic ports)", () => {
  it("rejects incompatible semantic ports and cycles", () => {
    const nodes: WorkflowNode[] = [
      {
        node_id: "esm",
        kind: "adapter_inference",
        label: "ESM-2",
        config: {},
        input_ports: [],
        output_ports: [{ port_id: "emb", semantic_type: "EmbeddingMatrix" }],
        position: { x: 0, y: 0 },
      },
      {
        node_id: "eval",
        kind: "evaluation",
        label: "Perturbation Eval",
        config: {},
        input_ports: [{ port_id: "expr", semantic_type: "ContinuousExpressionPrediction", required: true }],
        output_ports: [],
        position: { x: 200, y: 0 },
      },
    ];
    const badPortEdge: WorkflowEdge[] = [
      {
        edge_id: "e_bad",
        source_node_id: "esm",
        source_port_id: "emb",
        target_node_id: "eval",
        target_port_id: "expr",
      },
    ];
    const portRes = validateWorkflowDag(nodes, badPortEdge);
    expect(portRes.valid).toBe(false);
    expect(portRes.issues.some((i) => i.code === "PORT_TYPE_MISMATCH")).toBe(true);

    const cyclicNodes: WorkflowNode[] = [
      {
        node_id: "a",
        kind: "transform",
        label: "A",
        config: {},
        input_ports: [{ port_id: "in", semantic_type: "GenericTable" }],
        output_ports: [{ port_id: "out", semantic_type: "GenericTable" }],
        position: { x: 0, y: 0 },
      },
      {
        node_id: "b",
        kind: "transform",
        label: "B",
        config: {},
        input_ports: [{ port_id: "in", semantic_type: "GenericTable" }],
        output_ports: [{ port_id: "out", semantic_type: "GenericTable" }],
        position: { x: 100, y: 0 },
      },
    ];
    const cyclicEdges: WorkflowEdge[] = [
      { edge_id: "e1", source_node_id: "a", source_port_id: "out", target_node_id: "b", target_port_id: "in" },
      { edge_id: "e2", source_node_id: "b", source_port_id: "out", target_node_id: "a", target_port_id: "in" },
    ];
    const cycleRes = validateWorkflowDag(cyclicNodes, cyclicEdges);
    expect(cycleRes.valid).toBe(false);
    expect(cycleRes.issues.some((i) => i.code === "CYCLE_DETECTED")).toBe(true);
  });
});

describe("Manifests, security invariants, JSON-RPC 2.0, and normalizers", () => {
  it("enforces secret exclusion & safe paths in BundleManifest and synthetic labels in DataManifest", () => {
    const validBundle = createBundleManifest({
      bundle_id: "bun_01J0001",
      project_id: "proj_01J0001",
      project_name: "Demo",
      silicokit_version: "0.1.0",
      files: [{ relative_path: "project.silicokit.json", sha256: SAMPLE_SHA, byte_size: 256 }],
      now: NOW,
    });
    expect(validateBundleManifest(validBundle).valid).toBe(true);

    expect(
      validateBundleManifest({
        ...validBundle,
        contains_secrets: true,
      }).valid,
    ).toBe(false);

    expect(
      validateBundleManifest({
        ...validBundle,
        files: [{ relative_path: "../escape.json", sha256: SAMPLE_SHA, byte_size: 12 }],
      }).valid,
    ).toBe(false);

    expect(
      validateDataManifest({
        schema_version: SCHEMA_VERSION,
        manifest_id: "fixtures-v1",
        updated_at: NOW,
        entries: [
          {
            id: "fix_1",
            name: "Tiny synthetic matrix",
            data_origin: "synthetic_fixture",
            synthetic_label: "",
            license: "MIT",
            redistribution_allowed: true,
            format: "csv",
            relative_path: "fixtures/synthetic/tiny.csv",
            sha256: SAMPLE_SHA,
            byte_size: 128,
          },
        ],
      }).valid,
    ).toBe(false);
  });

  it("validates ModelRegistryManifest, ExperimentDraft, PreflightReport, and JSON-RPC envelopes", () => {
    expect(
      validateModelRegistryManifest({
        schema_version: SCHEMA_VERSION,
        id: "esm2-t6-8m-ur50d",
        display_name: "ESM-2 8M",
        adapter_version: "1.0.0",
        publisher: "Meta AI",
        model_card_url: "https://huggingface.co/facebook/esm2_t6_8M_UR50D",
        license_spdx: "MIT",
        license_url: "https://opensource.org/licenses/MIT",
        license_gate: "open",
        execution_mode: "local_weights",
        supported_platforms: ["macos-arm64"],
        supported_backends: ["pytorch_mps", "pytorch_cpu"],
        revisions: [
          {
            variant_id: "fp32",
            precision: "float32",
            upstream_ref: "main",
            env_lock_file: "adapters/esm2/uv.lock",
            files: [],
          },
        ],
        tasks: [
          {
            task_id: "protein_embedding",
            display_name: "Protein Sequence Embeddings",
            description: "Per-residue and residue-mean 320-dim embeddings.",
            input_port_type: "ProteinSequenceSet",
            output_port_types: ["EmbeddingMatrix"],
            parameters_json_schema: { type: "object" },
            example_params: { pooling: "residue_mean" },
          },
        ],
        limitations: ["Sequence embeddings only; NOT 3D protein structure prediction."],
        validation_status: "not_installed",
      }).valid,
    ).toBe(true);

    expect(
      validateExperimentDraft({
        schema_version: SCHEMA_VERSION,
        project_id: "proj_1",
        name: "ESM-2 Smoke",
        adapter_id: "esm2-t6-8m-ur50d",
        task_id: "protein_embedding",
        compute_target_id: "ct_local_mps",
        backend_requested: "pytorch_mps",
        precision: "float32",
        params: { pooling: "residue_mean" },
      }).valid,
    ).toBe(true);

    expect(
      validatePreflightReport({
        schema_version: SCHEMA_VERSION,
        passed: true,
        blocking_error_count: 1,
        warning_count: 0,
        unknown_count: 0,
        diagnostics: [],
        external_data_transfer: { required: false },
        checked_at: NOW,
      }).valid,
    ).toBe(false);

    const req = createJsonRpcRequest({
      id: "req_1",
      method: "handshake",
      params: { client_version: "0.1.0" },
    });
    expect(validateJsonRpcRequest(req).valid).toBe(true);
    expect(validateJsonRpcRequest({ ...req, method: "shell_exec" }).valid).toBe(false);

    expect(
      validateJsonRpcResponse({
        jsonrpc: "2.0",
        protocol_version: RPC_PROTOCOL_VERSION,
        id: "req_1",
        result: { alive: true },
      }).valid,
    ).toBe(true);

    expect(
      validateJsonRpcResponse({
        jsonrpc: "2.0",
        protocol_version: RPC_PROTOCOL_VERSION,
        id: "req_1",
        result: {},
        error: { code: -32000, message: "both present is invalid" },
      }).valid,
    ).toBe(false);

    expect(
      validateJsonRpcStreamNotification({
        jsonrpc: "2.0",
        protocol_version: RPC_PROTOCOL_VERSION,
        method: "event",
        params: {
          seq: 1,
          job_id: "run_01J0001",
          phase: "stage1_generate",
          progress: 0.5,
          timestamp: NOW,
        },
      }).valid,
    ).toBe(true);
  });

  it("normalizes assertion status, data origin, path checks, and install labels", () => {
    expect(normalizeAssertionStatus("criterion_met")).toBe("criterion-met");
    expect(normalizeAssertionStatus("criterion_not_met")).toBe("criterion-not-met");
    expect(normalizeDataOrigin("synthetic")).toBe("synthetic_fixture");
    expect(isSafeRelativePath("outputs/run1/data.parquet")).toBe(true);
    expect(isSafeRelativePath("/etc/passwd")).toBe(false);
    expect(isSafeRelativePath("a/../../b")).toBe(false);
    expect(isValidSha256Hex(SAMPLE_SHA)).toBe(true);
    expect(isValidSha256Hex("not-a-hash")).toBe(false);
    expect(
      formatInstallActionLabel({
        model_name: "ESM-2 8M",
        upstream_revision: "abc1234",
        is_api_only: false,
        size_verified: true,
        total_download_bytes: 31_400_000,
        cached_bytes: 0,
        runtime_dependency_bytes: null,
        installed_footprint_bytes: null,
        temporary_peak_bytes: null,
        available_disk_bytes: null,
        estimated_peak_memory_min_bytes: null,
        estimated_peak_memory_max_bytes: null,
        gated_access_required: false,
        license: "MIT",
      }),
    ).toBe("Install ESM-2 8M · 31.4 MB");
  });
});
