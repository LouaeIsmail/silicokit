import { describe, expect, it, vi } from "vitest";
import { SCHEMA_VERSION, TAURI_EVENT_CHANNELS } from "@silicokit/contracts";
import {
  BackendUnavailableError,
  createNativeTauriTransport,
  createSilicoKitClient,
  type IpcTransport,
  type InstallProgressEvent,
} from "../index.js";

function createMockTransport() {
  const calls: { command: string; args?: Record<string, unknown> }[] = [];
  const listeners = new Map<string, ((payload: unknown) => void)[]>();

  const transport: IpcTransport = {
    isAvailable: () => true,
    async invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
      calls.push({ command, args });
      if (command === "secret_store_set") {
        // Rust backend returns metadata ONLY — never echoes plaintext secret!
        return {
          account: args?.["account"],
          configured: true,
          storage: args?.["mode"],
        } as T;
      }
      if (command === "offline_mode_set") {
        return Boolean(args?.["enabled"]) as T;
      }
      return { ok: true, command } as T;
    },
    async listen<T>(eventName: string, handler: (payload: T) => void) {
      const list = listeners.get(eventName) ?? [];
      list.push(handler as (payload: unknown) => void);
      listeners.set(eventName, list);
      return () => {
        const cur = listeners.get(eventName) ?? [];
        listeners.set(
          eventName,
          cur.filter((fn) => fn !== handler),
        );
      };
    },
  };

  const emit = (eventName: string, payload: unknown) => {
    for (const fn of listeners.get(eventName) ?? []) {
      fn(payload);
    }
  };

  return { transport, calls, emit };
}

describe("SilicoKit typed Tauri 2 IPC client", () => {
  it("honestly surfaces BackendUnavailableError in non-Tauri browser preview without fabricating data", async () => {
    const nativeClient = createSilicoKitClient(createNativeTauriTransport());
    expect(nativeClient.isBackendAvailable()).toBe(false);

    await expect(nativeClient.system.preflight()).rejects.toBeInstanceOf(BackendUnavailableError);
    await expect(nativeClient.models.list()).rejects.toThrow(/unavailable in browser preview/i);

    const unlisten = await nativeClient.events.onInstallProgress(vi.fn());
    expect(typeof unlisten).toBe("function");
    unlisten();
  });

  it("dispatches strongly typed commands across M01–M16 domains", async () => {
    const { transport, calls } = createMockTransport();
    const client = createSilicoKitClient(transport);

    expect(client.isBackendAvailable()).toBe(true);

    await client.system.preflight();
    await client.models.resolveSize("cellgemma-e4b", "official-bf16", ["decoders/tahoe"]);
    await client.models.installStart("plan_1", true);
    await client.projects.openExample("esm2-reference", "/tmp/proj");
    await client.datasets.searchPublic("geo", "K562 CRISPRi", 10);
    await client.experiments.preflight("proj_1", {
      schema_version: SCHEMA_VERSION,
      project_id: "proj_1",
      name: "ESM-2 Smoke",
      adapter_id: "esm2-t6-8m-ur50d",
      task_id: "protein_embedding",
      compute_target_id: "ct_local_mps",
      backend_requested: "pytorch_mps",
      precision: "float32",
      params: { pooling: "residue_mean" },
    });
    await client.artifacts.generateReport("proj_1", {
      title: "Methods Report",
      format: "pdf",
      run_ids: ["run_1"],
    });
    await client.assertions.evidenceGraph("proj_1");
    await client.coverage.search({ cell_context: "K562", perturbation: "MYC" });
    await client.bundles.exportBundle("proj_1", {
      output_path: "/tmp/out.silicokit.tar.zst",
      include_licensed_datasets: false,
      include_weights: false,
    });
    await client.agent.discoverProviders();
    await client.extensions.listMcpServers();
    await client.terminal.spawn("proj_1", 100, 30);
    await client.computerUse.stopAll();
    await client.compute.listTargets();
    const offline = await client.system.setOfflineMode(true);
    expect(offline).toBe(true);

    const invokedCommands = calls.map((c) => c.command);
    expect(invokedCommands).toEqual([
      "system_preflight",
      "model_resolve_size",
      "model_install_start",
      "project_open_example",
      "dataset_search_public",
      "experiment_preflight",
      "report_generate",
      "evidence_graph_get",
      "coverage_search",
      "bundle_export",
      "agent_providers_discover",
      "mcp_servers_list",
      "terminal_spawn",
      "computer_use_stop_all",
      "compute_targets_list",
      "offline_mode_set",
    ]);
  });

  it("never echoes plaintext secret back from secrets.set", async () => {
    const { transport } = createMockTransport();
    const client = createSilicoKitClient(transport);

    const status = await client.secrets.set("hf_token", "hf_test_secret_1234567890", "keychain");
    expect(status.configured).toBe(true);
    expect(status.storage).toBe("keychain");
    expect(JSON.stringify(status)).not.toContain("hf_test_secret_1234567890");
  });

  it("subscribes and unlistens cleanly on typed Tauri event channels", async () => {
    const { transport, emit } = createMockTransport();
    const client = createSilicoKitClient(transport);

    const received: InstallProgressEvent[] = [];
    const unlisten = await client.events.onInstallProgress((e) => received.push(e));

    emit(TAURI_EVENT_CHANNELS.INSTALL_PROGRESS, {
      job_id: "job_1",
      adapter_id: "esm2-t6-8m-ur50d",
      stage: "download",
      bytes_done: 15_000_000,
      bytes_total: 31_385_380,
    });
    expect(received).toHaveLength(1);
    expect(received[0]?.bytes_done).toBe(15_000_000);

    unlisten();
    emit(TAURI_EVENT_CHANNELS.INSTALL_PROGRESS, {
      job_id: "job_1",
      adapter_id: "esm2-t6-8m-ur50d",
      stage: "verify",
      bytes_done: 31_385_380,
      bytes_total: 31_385_380,
    });
    expect(received).toHaveLength(1);
  });
});
