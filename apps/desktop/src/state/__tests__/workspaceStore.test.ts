import { describe, expect, it } from "vitest";
import { SCHEMA_VERSION, type ExperimentDraft } from "@silicokit/contracts";
import {
  createInitialWorkspaceState,
  deserializeSafeWorkspaceLayout,
  matchKeyboardShortcut,
  serializeSafeWorkspaceLayout,
  workspaceReducer,
} from "../workspaceStore.js";

describe("WorkspaceStore reducer & invariants", () => {
  it("starts in manual-first mode with optional Agent Pane hidden by default", () => {
    const initial = createInitialWorkspaceState({ backendAvailable: true });
    expect(initial.agentPane.open).toBe(false);
    expect(initial.agentPane.selected_provider_id).toBeNull();
    expect(initial.offlineMode).toBe(false);
    expect(initial.tabs[0]?.kind).toBe("welcome");
  });

  it("preserves experiment draft state intact across inline model installation", () => {
    let state = createInitialWorkspaceState({ backendAvailable: true });
    const draft: ExperimentDraft = {
      schema_version: SCHEMA_VERSION,
      draft_id: "draft_k562",
      project_id: "proj_1",
      name: "K562 Panobinostat Perturbation",
      adapter_id: "cellgemma-e4b",
      model_revision_id: null,
      decoder_id: "tahoe",
      task_id: "perturbation_prediction",
      compute_target_id: "ct_local_mps",
      backend_requested: "pytorch_mps",
      precision: "bfloat16",
      seed: 42,
      params: { perturbation: "Panobinostat", max_new_tokens: 256 },
      notes: "Preserve my carefully configured draft parameters.",
    };

    state = workspaceReducer(state, {
      type: "UPSERT_EXPERIMENT_DRAFT",
      draftId: "draft_k562",
      draft,
    });
    state = workspaceReducer(state, {
      type: "OPEN_INLINE_INSTALL",
      adapterId: "cellgemma-e4b",
      variantId: "official-bf16",
      returnDraftId: "draft_k562",
    });

    expect(state.inlineInstallModal.open).toBe(true);
    expect(state.experimentDrafts["draft_k562"]?.params).toEqual(draft.params);
    expect(state.experimentDrafts["draft_k562"]?.notes).toBe(draft.notes);

    state = workspaceReducer(state, {
      type: "UPSERT_INSTALL_PROGRESS",
      event: {
        job_id: "dl_1",
        adapter_id: "cellgemma-e4b",
        stage: "smoke_test",
        bytes_done: 15_605_677_626,
        bytes_total: 15_605_677_626,
      },
    });
    state = workspaceReducer(state, {
      type: "COMPLETE_INLINE_INSTALL",
      adapterId: "cellgemma-e4b",
      modelRevisionId: "mrev_6212145e",
    });

    expect(state.inlineInstallModal.open).toBe(false);
    expect(state.experimentDrafts["draft_k562"]?.model_revision_id).toBe("mrev_6212145e");
    expect(state.experimentDrafts["draft_k562"]?.seed).toBe(42);
    expect(state.experimentDrafts["draft_k562"]?.params).toEqual(draft.params);
  });

  it("strictly separates agent provider switches from scientific draft & compute target state", () => {
    let state = createInitialWorkspaceState({ backendAvailable: true });
    state = workspaceReducer(state, { type: "SELECT_COMPUTE_TARGET", targetId: "ct_local_mps" });
    state = workspaceReducer(state, {
      type: "SELECT_AGENT_PROVIDER",
      providerId: "anthropic_api",
      modelId: "claude-sonnet-4-5",
    });
    state = workspaceReducer(state, { type: "SET_AGENT_SESSION", sessionId: "sess_1" });

    // Switching provider resets agent session without touching compute target
    state = workspaceReducer(state, {
      type: "SELECT_AGENT_PROVIDER",
      providerId: "codex_cli",
      modelId: "gpt-5",
    });
    expect(state.agentPane.active_session_id).toBeNull();
    expect(state.selectedComputeTargetId).toBe("ct_local_mps");
  });

  it("serializes strictly secret-free UI layout and rejects tampered secret keys/tokens", () => {
    let state = createInitialWorkspaceState({ backendAvailable: true });
    state = workspaceReducer(state, { type: "SET_THEME", theme: "dark" });
    state = workspaceReducer(state, { type: "SET_OFFLINE_MODE", enabled: true });
    state = workspaceReducer(state, {
      type: "OPEN_TAB",
      tab: { id: "exp_1", kind: "experiment", title: "Experiment hf_secretToken1234567890" },
    });

    const json = serializeSafeWorkspaceLayout(state);
    expect(json).not.toContain("hf_secretToken1234567890");
    expect(json).toContain("[redacted]");

    const hydrated = deserializeSafeWorkspaceLayout(json);
    expect(hydrated?.theme).toBe("dark");
    expect(hydrated?.offlineMode).toBe(true);

    // Tampered payload containing secret keys is rejected completely
    const poisoned = JSON.stringify({ version: 1, apiKey: "sk-123456789012345", theme: "dark" });
    expect(deserializeSafeWorkspaceLayout(poisoned)).toBeNull();
  });

  it("handles theme appearance, reduced-motion, and canonical macOS keyboard shortcuts", () => {
    let state = createInitialWorkspaceState({ systemPrefersDark: false, reducedMotion: false });
    state = workspaceReducer(state, {
      type: "SET_SYSTEM_APPEARANCE",
      prefersDark: true,
      reducedMotion: true,
    });
    expect(state.resolvedTheme).toBe("dark");
    expect(state.reducedMotion).toBe(true);

    expect(matchKeyboardShortcut({ key: "k", metaKey: true })).toBe("command_palette");
    expect(matchKeyboardShortcut({ key: "p", metaKey: true, shiftKey: true })).toBe("command_palette");
    expect(matchKeyboardShortcut({ key: "A", metaKey: true, shiftKey: true })).toBe("toggle_agent_pane");
    expect(matchKeyboardShortcut({ key: "Enter", metaKey: true })).toBe("run_experiment");
    expect(matchKeyboardShortcut({ key: ".", metaKey: true })).toBe("cancel_or_stop");
    expect(matchKeyboardShortcut({ key: "w", metaKey: true })).toBe("close_tab");
    expect(matchKeyboardShortcut({ key: "w", metaKey: true, shiftKey: true })).toBe("close_window");
    expect(matchKeyboardShortcut({ key: "t", metaKey: true })).toBe("new_tab");
    expect(matchKeyboardShortcut({ key: "t", metaKey: true, shiftKey: true })).toBe("reopen_closed_tab");
    expect(matchKeyboardShortcut({ key: "ArrowLeft", metaKey: true, altKey: true })).toBe("prev_tab");
    expect(matchKeyboardShortcut({ key: "ArrowRight", metaKey: true, altKey: true })).toBe("next_tab");
    expect(matchKeyboardShortcut({ key: "1", metaKey: true })).toBe("select_tab_1");
    expect(matchKeyboardShortcut({ key: "9", metaKey: true })).toBe("select_tab_9");
    expect(matchKeyboardShortcut({ key: "n", metaKey: true })).toBe("new_experiment");
    expect(matchKeyboardShortcut({ key: "o", metaKey: true })).toBe("open_project");
    expect(matchKeyboardShortcut({ key: "s", metaKey: true })).toBe("save");
    expect(matchKeyboardShortcut({ key: "s", metaKey: true, shiftKey: true })).toBe("save_as");
    expect(matchKeyboardShortcut({ key: "f", metaKey: true })).toBe("find_in_view");
    expect(matchKeyboardShortcut({ key: "f", metaKey: true, shiftKey: true })).toBe("find_in_project");
    expect(matchKeyboardShortcut({ key: "/", metaKey: true })).toBe("keyboard_shortcuts");
    expect(matchKeyboardShortcut({ key: "Escape", metaKey: false })).toBe("dismiss_overlay");
    expect(matchKeyboardShortcut({ key: "k", metaKey: false })).toBeNull();
  });

  it("manages pinned tabs, dirty dots, close/reopen stack, adjacent/index switching, and pinned persistence", () => {
    let state = createInitialWorkspaceState({ backendAvailable: true });
    state = workspaceReducer(state, {
      type: "OPEN_TAB",
      tab: { id: "experiment", kind: "experiment", title: "Manual Experiment" },
    });
    state = workspaceReducer(state, {
      type: "OPEN_TAB",
      tab: { id: "literature", kind: "literature", title: "Literature Library" },
    });
    state = workspaceReducer(state, { type: "SET_TAB_DIRTY", tabId: "experiment", dirty: true });
    expect(state.tabs.find((t) => t.id === "experiment")?.dirty).toBe(true);

    // Pinning moves the tab to the front and protects it from CLOSE_TAB & CLOSE_ALL_TABS
    state = workspaceReducer(state, { type: "TOGGLE_PIN_TAB", tabId: "literature" });
    expect(state.tabs[0]?.id).toBe("literature");
    expect(state.tabs[0]?.pinned).toBe(true);

    state = workspaceReducer(state, { type: "CLOSE_TAB", tabId: "literature" });
    expect(state.tabs.some((t) => t.id === "literature")).toBe(true);

    // Adjacent and index switching
    state = workspaceReducer(state, { type: "SELECT_TAB_BY_INDEX", index: 0 });
    expect(state.activeTabId).toBe("literature");
    state = workspaceReducer(state, { type: "SELECT_ADJACENT_TAB", direction: "next" });
    expect(state.activeTabId).toBe("welcome");
    state = workspaceReducer(state, { type: "SELECT_ADJACENT_TAB", direction: "prev" });
    expect(state.activeTabId).toBe("literature");

    // Closing non-pinned tab pushes to recentlyClosedTabs; REOPEN_CLOSED_TAB restores it
    state = workspaceReducer(state, { type: "CLOSE_TAB", tabId: "experiment" });
    expect(state.tabs.some((t) => t.id === "experiment")).toBe(false);
    expect(state.recentlyClosedTabs.map((t) => t.id)).toContain("experiment");

    state = workspaceReducer(state, { type: "REOPEN_CLOSED_TAB" });
    expect(state.tabs.some((t) => t.id === "experiment")).toBe(true);
    expect(state.activeTabId).toBe("experiment");

    // CLOSE_OTHER_TABS keeps pinned + target tab
    state = workspaceReducer(state, { type: "CLOSE_OTHER_TABS", tabId: "experiment" });
    expect(state.tabs.map((t) => t.id)).toEqual(["literature", "experiment"]);

    // Session serialization preserves pinned flag cleanly
    const serialized = serializeSafeWorkspaceLayout(state);
    const hydrated = deserializeSafeWorkspaceLayout(serialized);
    expect(hydrated?.tabs.find((t) => t.id === "literature")?.pinned).toBe(true);
    expect(hydrated?.tabs.find((t) => t.id === "experiment")?.pinned).toBe(false);
  });
});
