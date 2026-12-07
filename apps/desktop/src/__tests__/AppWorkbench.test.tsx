import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { SCHEMA_VERSION } from "@silicokit/contracts";
import { createSilicoKitClient, type IpcTransport } from "../ipc/index.js";
import {
  createInitialWorkspaceState,
  matchKeyboardShortcut,
  serializeSafeWorkspaceLayout,
  workspaceReducer,
} from "../state/index.js";
import { App, createExampleManualDraft, formatProjectTitle } from "../App.js";

function createTestTransport(log: { command: string; args?: Record<string, unknown> }[]): IpcTransport {
  return {
    isAvailable: () => true,
    async invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
      log.push({ command, args });
      switch (command) {
        case "system_preflight":
          return {
            os: "macOS 27.2",
            arch: "aarch64",
            is_apple_silicon: true,
            unified_memory_bytes: 64_000_000_000,
            available_disk_bytes: 250_000_000_000,
            mps_available: true,
            mlx_available: true,
            uv_available: true,
          } as T;
        case "models_list":
          return [
            {
              manifest: {
                id: "cellgemma-e4b",
                schema_version: SCHEMA_VERSION,
                display_name: "CellGemma E4B",
                adapter_version: "0.1.0",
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
                supported_backends: ["pytorch_mps", "mlx_bf16"],
                tasks: [
                  {
                    task_id: "perturbation_prediction",
                    display_name: "Perturbation Prediction",
                    description: "Two-stage residual token + ExpressionDecoder",
                    input_port_type: "AnnDataPerturbation",
                    output_port_types: ["ResidualTokens", "ContinuousExpression"],
                    parameters_json_schema: {},
                    example_params: { decoder: "tahoe" },
                  },
                ],
                limitations: ["Research use only"],
                validation_status: "reference_parity_verified",
              },
              revisions: [],
              install_quote: {
                model_name: "CellGemma E4B",
                upstream_revision: "6212145e0131d3744171739ea5232afc6aaa7c76",
                is_api_only: false,
                size_verified: true,
                total_download_bytes: 15_605_677_626,
                cached_bytes: 0,
                runtime_dependency_bytes: 1_500_000_000,
                installed_footprint_bytes: 15_605_677_626,
                temporary_peak_bytes: 18_000_000_000,
                available_disk_bytes: 250_000_000_000,
                estimated_peak_memory_min_bytes: 15_600_000_000,
                estimated_peak_memory_max_bytes: 17_000_000_000,
                gated_access_required: false,
                license: "Apache-2.0",
              },
              compatible_with_task: true,
              validation_status: "reference_parity_verified",
            },
          ] as T;
        case "model_resolve_size":
          return {
            plan_id: "plan_01",
            adapter_id: String(args?.["adapter_id"] ?? "cellgemma-e4b"),
            variant_id: String(args?.["variant_id"] ?? "official-bf16"),
            upstream_commit_sha: "6212145e0131d3744171739ea5232afc6aaa7c76",
            quote: {
              model_name: "CellGemma E4B",
              upstream_revision: "6212145e0131d3744171739ea5232afc6aaa7c76",
              is_api_only: false,
              size_verified: true,
              total_download_bytes: 15_605_677_626,
              cached_bytes: 0,
              runtime_dependency_bytes: 1_500_000_000,
              installed_footprint_bytes: 15_605_677_626,
              temporary_peak_bytes: 18_000_000_000,
              available_disk_bytes: 250_000_000_000,
              estimated_peak_memory_min_bytes: 15_600_000_000,
              estimated_peak_memory_max_bytes: 17_000_000_000,
              gated_access_required: false,
              license: "Apache-2.0",
            },
            license_gate: "open",
            license_url: "https://www.apache.org/licenses/LICENSE-2.0",
            insufficient_disk: false,
            optional_assets_selected: [],
            resolved_at: "2026-12-06T07:00:00Z",
          } as T;
        case "compute_targets_list":
          return [
            {
              id: "local-mps",
              schema_version: SCHEMA_VERSION,
              name: "Local Apple Silicon",
              kind: "local_apple_silicon",
              backend: "pytorch_mps",
              max_concurrent_heavy_jobs: 1,
              available_memory_bytes: 64_000_000_000,
              device_label: "Apple M1 Max (64 GB Unified Memory)",
              requires_network: false,
              data_destination_label: "Local device only",
            },
          ] as T;
        case "experiment_preflight":
          return {
            schema_version: SCHEMA_VERSION,
            passed: true,
            blocking_error_count: 0,
            warning_count: 0,
            unknown_count: 0,
            diagnostics: [],
          } as T;
        case "coverage_search":
          return {
            entries: [],
            source_revisions: { scperturb: "2025-01" },
            disclaimer: "Missing indexed match does not imply novelty.",
          } as T;
        default:
          return [] as T;
      }
    },
    async listen() {
      return () => {};
    },
  };
}

describe("SilicoKit Desktop Shell end-to-end T10 manual workbench", () => {
  it("renders manual-first macOS IDE shell with honest non-Tauri notice, all 6 project tree groups, and hidden assistant pane", () => {
    const html = renderToStaticMarkup(<App />);
    // macOS native titlebar drag region + clean traffic light breathing room (no brand lockup next to traffic lights)
    expect(html).toContain("data-tauri-drag-region");
    expect(html).toContain('aria-label="Toggle Sidebar"');
    const titlebarMatch = html.match(/<header class="sk-ide-titlebar"[\s\S]*?<\/header>/);
    expect(titlebarMatch?.[0]).toBeTruthy();
    expect(titlebarMatch?.[0]).not.toContain('aria-label="SilicoKit"');
    // Welcome screen preserves SilicoKit brand lockup
    expect(html).toContain('aria-label="SilicoKit"');
    // Honest standalone preview notice without fabricating scientific data
    expect(html).toContain('data-backend-unavailable="true"');
    expect(html).toContain("Zero fabricated outputs");
    // Manual-first default: assistant pane hidden
    expect(html).toContain("Mode: Manual (No Agent)");
    expect(html).not.toContain('aria-label="Optional reasoning assistant pane"');
    // All 6 canonical project tree groups present
    expect(html).toContain("Data");
    expect(html).toContain("Experiments");
    expect(html).toContain("Workflows");
    expect(html).toContain("Assertions &amp; Evidence");
    expect(html).toContain("Notes &amp; References");
    expect(html).toContain("Outputs");
    // Sidebar footer rail links present
    expect(html).toContain("Model Library");
    expect(html).toContain("Notebooks &amp; Terminal");
    expect(html).toContain("Extensions &amp; MCP");
    expect(html).toContain("Compute Queue");
    expect(html).toContain("Settings &amp; Security");
  });

  it("renders cleanly with an injected available backend client without browser-preview warning", () => {
    const log: { command: string; args?: Record<string, unknown> }[] = [];
    const client = createSilicoKitClient(createTestTransport(log));
    const html = renderToStaticMarkup(<App client={client} />);
    expect(html).not.toContain('data-backend-unavailable="true"');
    expect(html).toContain("Local Engine Ready");
    expect(html).toContain("Open Example");
  });

  it("executes manual W1-W3 IPC flows without any LLM API key and preserves draft across inline install", async () => {
    const log: { command: string; args?: Record<string, unknown> }[] = [];
    const client = createSilicoKitClient(createTestTransport(log));

    // Step 1: Hardware preflight + model registry + size resolution (W1)
    const hw = await client.system.preflight();
    expect(hw.is_apple_silicon).toBe(true);
    const catalog = await client.models.list({ include_incompatible: true });
    expect(catalog[0]?.manifest.id).toBe("cellgemma-e4b");
    const plan = await client.models.resolveSize("cellgemma-e4b", "official-bf16");
    expect(plan.quote.total_download_bytes).toBe(15_605_677_626);

    // Step 2: Preserve manual experiment draft across inline install flow
    let state = createInitialWorkspaceState({ backendAvailable: true });
    state = workspaceReducer(state, {
      type: "UPSERT_EXPERIMENT_DRAFT",
      draftId: "draft_w1",
      draft: {
        schema_version: SCHEMA_VERSION,
        project_id: "proj_01",
        name: "Panobinostat Reference",
        adapter_id: "cellgemma-e4b",
        task_id: "perturbation_prediction",
        compute_target_id: "local-mps",
        backend_requested: "pytorch_mps",
        precision: "bfloat16",
        decoder_id: "tahoe",
        seed: 42,
        params: { perturbation: "Panobinostat", dose_um: 0.5 },
      },
    });
    state = workspaceReducer(state, {
      type: "OPEN_INLINE_INSTALL",
      adapterId: "cellgemma-e4b",
      variantId: "official-bf16",
      returnDraftId: "draft_w1",
    });
    expect(state.inlineInstallModal.open).toBe(true);
    expect(state.experimentDrafts["draft_w1"]?.params).toEqual({ perturbation: "Panobinostat", dose_um: 0.5 });

    state = workspaceReducer(state, {
      type: "COMPLETE_INLINE_INSTALL",
      adapterId: "cellgemma-e4b",
      modelRevisionId: "rev_cellgemma_bf16",
    });
    expect(state.inlineInstallModal.open).toBe(false);
    expect(state.experimentDrafts["draft_w1"]?.model_revision_id).toBe("rev_cellgemma_bf16");
    expect(state.experimentDrafts["draft_w1"]?.decoder_id).toBe("tahoe");
    expect(state.experimentDrafts["draft_w1"]?.seed).toBe(42);

    // Step 3: M06 preflight validation & M09 coverage search (no API keys required)
    const preflightReport = await client.experiments.preflight(
      "proj_01",
      state.experimentDrafts["draft_w1"]!,
    );
    expect(preflightReport.passed).toBe(true);
    const cov = await client.coverage.search({ cell_context: "A549", perturbation: "Panobinostat" });
    expect(cov.disclaimer).toContain("novelty");

    // Verify no agent/secret IPC commands were invoked during manual W1 flow
    expect(log.some((entry) => entry.command.startsWith("agent_"))).toBe(false);
  });

  it("wires canonical macOS keyboard shortcuts (⌘K, ⇧⌘A, ⌘B, ⌘J, ⇧⌘V, ⌘↵, ⌘., ⌘,) and light/dark theme persistence", () => {
    expect(matchKeyboardShortcut({ key: "k", metaKey: true })).toBe("command_palette");
    expect(matchKeyboardShortcut({ key: "a", metaKey: true, shiftKey: true })).toBe("toggle_agent_pane");
    expect(matchKeyboardShortcut({ key: "b", metaKey: true })).toBe("toggle_sidebar");
    expect(matchKeyboardShortcut({ key: "j", metaKey: true })).toBe("toggle_bottom_drawer");
    expect(matchKeyboardShortcut({ key: "v", metaKey: true, shiftKey: true })).toBe("validate_experiment");
    expect(matchKeyboardShortcut({ key: "Enter", metaKey: true })).toBe("run_experiment");
    expect(matchKeyboardShortcut({ key: ".", metaKey: true })).toBe("cancel_or_stop");
    expect(matchKeyboardShortcut({ key: ",", metaKey: true })).toBe("open_settings");

    let st = createInitialWorkspaceState({ systemPrefersDark: false });
    st = workspaceReducer(st, { type: "TOGGLE_COMMAND_PALETTE", open: true });
    expect(st.commandPaletteOpen).toBe(true);
    st = workspaceReducer(st, { type: "TOGGLE_AGENT_PANE" });
    expect(st.agentPane.open).toBe(true);
    st = workspaceReducer(st, { type: "SET_THEME", theme: "dark" });
    expect(st.resolvedTheme).toBe("dark");
    st = workspaceReducer(st, { type: "SET_THEME", theme: "light" });
    expect(st.resolvedTheme).toBe("light");

    const persisted = serializeSafeWorkspaceLayout(st);
    expect(persisted).toContain('"theme":"light"');
    expect(persisted).not.toContain("api_key");
  });

  it("pre-populates schema-matching reference example parameters and formats clean project titles", () => {
    const cellGemmaDraft = createExampleManualDraft("cellgemma-tahoe-panobinostat");
    expect(cellGemmaDraft).not.toBeNull();
    expect(cellGemmaDraft?.params["decoder_id"]).toBe("tahoe");
    expect(cellGemmaDraft?.params["perturbation_type"]).toBe("drug");
    expect(cellGemmaDraft?.params["drug_name"]).toBe("Panobinostat");
    expect(cellGemmaDraft?.params["concentration_um"]).toBe(0.5);
    expect(cellGemmaDraft?.params["cell_idx"]).toBe(0);
    expect(cellGemmaDraft?.params["max_new_tokens"]).toBe(50);

    const chemDraft = createExampleManualDraft("chemberta-molecular-embeddings");
    expect(chemDraft?.params["pooling"]).toBe("mean");
    expect(chemDraft?.params["compute_projection"]).toBe("pca");
    expect(chemDraft?.params["include_mtr_head"]).toBe(true);

    expect(formatProjectTitle("Example — cellgemma-tahoe-panobinostat")).toBe(
      "CellGemma Tahoe Panobinostat",
    );
    expect(formatProjectTitle("My Custom Experiment")).toBe("My Custom Experiment");
    expect(formatProjectTitle(null)).toBe("No Project");
  });
});
