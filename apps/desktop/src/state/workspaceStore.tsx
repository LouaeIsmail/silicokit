import {
  createContext,
  useContext,
  useEffect,
  useMemo,
  useReducer,
  type Dispatch,
  type ReactNode,
} from "react";
import type {
  AgentProviderId,
  ComputeTarget,
  EntityId,
  ExperimentDraft,
  Project,
} from "@silicokit/contracts";
import {
  defaultSilicoKitClient,
  type InstallProgressEvent,
  type ModelCatalogItem,
  type ProjectSummary,
  type ResourceMetricsEvent,
  type RunStreamEvent,
  type SilicoKitIpcClient,
  type ThemeMode,
} from "../ipc/index.js";

export type WorkspaceTabKind =
  | "welcome"
  | "models"
  | "experiment"
  | "dataset"
  | "results"
  | "validation"
  | "assertions"
  | "coverage"
  | "sensitivity"
  | "workflow"
  | "notebook"
  | "literature"
  | "extensions"
  | "settings";

export interface WorkspaceTab {
  id: string;
  kind: WorkspaceTabKind;
  title: string;
  entity_id?: EntityId | null;
  dirty?: boolean;
  pinned?: boolean;
  scroll_top?: number;
}

export type BottomDrawerTab = "queue" | "logs" | "terminal";

export interface InlineInstallModalState {
  open: boolean;
  adapter_id: string | null;
  variant_id: string | null;
  return_draft_id: string | null;
}

export interface AgentPaneState {
  open: boolean; // Always false by default for manual-first experience
  selected_provider_id: AgentProviderId | null;
  selected_model_id: string | null;
  active_session_id: EntityId | null;
}

export interface WorkspaceState {
  activeProject: Project | null;
  recentProjects: ProjectSummary[];

  // Layout & tabs (safe UI state only — zero secrets)
  tabs: WorkspaceTab[];
  recentlyClosedTabs: WorkspaceTab[];
  activeTabId: string;
  sidebarOpen: boolean;
  sidebarWidth: number;
  bottomDrawerOpen: boolean;
  bottomDrawerTab: BottomDrawerTab;
  bottomDrawerHeight: number;
  commandPaletteOpen: boolean;
  shortcutsModalOpen: boolean;

  // Appearance & accessibility
  theme: ThemeMode;
  resolvedTheme: "light" | "dark";
  reducedMotion: boolean;

  // Manual experiments & draft preservation across inline installs
  experimentDrafts: Record<string, ExperimentDraft>;
  activeDraftId: string | null;

  // Scientific models & active install progress queue (strictly separate from agent providers)
  modelCatalog: ModelCatalogItem[];
  activeInstalls: Record<string, InstallProgressEvent>;
  inlineInstallModal: InlineInstallModalState;

  // Compute target & offline mode (strictly separate from models & agent)
  computeTargets: ComputeTarget[];
  selectedComputeTargetId: EntityId | null;
  offlineMode: boolean;
  activeRuns: Record<string, RunStreamEvent>;
  resourceMetrics: ResourceMetricsEvent | null;

  // Optional reasoning assistant pane (hidden by default)
  agentPane: AgentPaneState;

  // Backend availability notice
  backendAvailable: boolean;
  lastError: string | null;
}

export type WorkspaceAction =
  | { type: "SET_ACTIVE_PROJECT"; project: Project | null }
  | { type: "SET_RECENT_PROJECTS"; projects: ProjectSummary[] }
  | { type: "OPEN_TAB"; tab: WorkspaceTab }
  | { type: "CLOSE_TAB"; tabId: string; force?: boolean }
  | { type: "CLOSE_OTHER_TABS"; tabId: string }
  | { type: "CLOSE_ALL_TABS" }
  | { type: "TOGGLE_PIN_TAB"; tabId: string }
  | { type: "SET_TAB_DIRTY"; tabId: string; dirty: boolean }
  | { type: "REOPEN_CLOSED_TAB" }
  | { type: "SELECT_TAB"; tabId: string }
  | { type: "SELECT_ADJACENT_TAB"; direction: "prev" | "next" }
  | { type: "SELECT_TAB_BY_INDEX"; index: number }
  | { type: "UPDATE_TAB_SCROLL"; tabId: string; scrollTop: number }
  | { type: "TOGGLE_SIDEBAR"; open?: boolean }
  | { type: "SET_SIDEBAR_WIDTH"; width: number }
  | { type: "TOGGLE_BOTTOM_DRAWER"; open?: boolean; tab?: BottomDrawerTab }
  | { type: "SET_BOTTOM_DRAWER_HEIGHT"; height: number }
  | { type: "TOGGLE_COMMAND_PALETTE"; open?: boolean }
  | { type: "TOGGLE_SHORTCUTS_MODAL"; open?: boolean }
  | { type: "SET_THEME"; theme: ThemeMode; systemPrefersDark?: boolean }
  | { type: "SET_SYSTEM_APPEARANCE"; prefersDark: boolean; reducedMotion: boolean }
  | { type: "UPSERT_EXPERIMENT_DRAFT"; draftId: string; draft: ExperimentDraft }
  | { type: "SELECT_EXPERIMENT_DRAFT"; draftId: string | null }
  | { type: "OPEN_INLINE_INSTALL"; adapterId: string; variantId?: string | null; returnDraftId?: string | null }
  | { type: "CLOSE_INLINE_INSTALL" }
  | { type: "COMPLETE_INLINE_INSTALL"; adapterId: string; modelRevisionId: EntityId }
  | { type: "SET_MODEL_CATALOG"; items: ModelCatalogItem[] }
  | { type: "UPSERT_INSTALL_PROGRESS"; event: InstallProgressEvent }
  | { type: "REMOVE_INSTALL_PROGRESS"; jobId: EntityId }
  | { type: "SET_COMPUTE_TARGETS"; targets: ComputeTarget[] }
  | { type: "SELECT_COMPUTE_TARGET"; targetId: EntityId | null }
  | { type: "SET_OFFLINE_MODE"; enabled: boolean }
  | { type: "UPSERT_RUN_EVENT"; event: RunStreamEvent }
  | { type: "SET_RESOURCE_METRICS"; metrics: ResourceMetricsEvent }
  | { type: "TOGGLE_AGENT_PANE"; open?: boolean }
  | { type: "SELECT_AGENT_PROVIDER"; providerId: AgentProviderId | null; modelId?: string | null }
  | { type: "SET_AGENT_SESSION"; sessionId: EntityId | null }
  | { type: "SET_BACKEND_AVAILABLE"; available: boolean }
  | { type: "SET_ERROR"; error: string | null }
  | { type: "HYDRATE_SAFE_LAYOUT"; layout: SafePersistedLayout };

export const SAFE_LAYOUT_STORAGE_KEY = "silicokit.ui.layout.v1";

export interface SafePersistedLayout {
  version: 1;
  theme: ThemeMode;
  sidebarOpen: boolean;
  sidebarWidth: number;
  bottomDrawerOpen: boolean;
  bottomDrawerTab: BottomDrawerTab;
  bottomDrawerHeight: number;
  tabs: Pick<WorkspaceTab, "id" | "kind" | "title" | "entity_id" | "pinned" | "scroll_top">[];
  activeTabId: string;
  selectedComputeTargetId?: string | null;
  offlineMode: boolean;
  // Note: agentPane.open is intentionally NOT forced open; optional persistence keeps manual-first default
}

const MAX_RECENTLY_CLOSED_TABS = 20;
const SECRET_KEY_RE = /(secret|token|password|api[_-]?key|auth|credential|bearer|private[_-]?key)/i;
const SECRET_VAL_RE = /(hf_[A-Za-z0-9]{10,}|sk-[A-Za-z0-9_-]{12,}|AIza[0-9A-Za-z_-]{20,}|Bearer\s+[A-Za-z0-9._-]+)/;

export function createInitialWorkspaceState(options?: {
  backendAvailable?: boolean;
  systemPrefersDark?: boolean;
  reducedMotion?: boolean;
}): WorkspaceState {
  const prefersDark = options?.systemPrefersDark ?? false;
  return {
    activeProject: null,
    recentProjects: [],
    tabs: [{ id: "welcome", kind: "welcome", title: "Welcome" }],
    recentlyClosedTabs: [],
    activeTabId: "welcome",
    sidebarOpen: true,
    sidebarWidth: 248,
    bottomDrawerOpen: false,
    bottomDrawerTab: "queue",
    bottomDrawerHeight: 220,
    commandPaletteOpen: false,
    shortcutsModalOpen: false,
    theme: "system",
    resolvedTheme: prefersDark ? "dark" : "light",
    reducedMotion: options?.reducedMotion ?? false,
    experimentDrafts: {},
    activeDraftId: null,
    modelCatalog: [],
    activeInstalls: {},
    inlineInstallModal: {
      open: false,
      adapter_id: null,
      variant_id: null,
      return_draft_id: null,
    },
    computeTargets: [],
    selectedComputeTargetId: null,
    offlineMode: false,
    activeRuns: {},
    resourceMetrics: null,
    agentPane: {
      open: false, // Manual-first workbench: hidden by default
      selected_provider_id: null,
      selected_model_id: null,
      active_session_id: null,
    },
    backendAvailable: options?.backendAvailable ?? false,
    lastError: null,
  };
}

function clamp(n: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, n));
}

function sortPinnedFirst(tabs: WorkspaceTab[]): WorkspaceTab[] {
  const pinned: WorkspaceTab[] = [];
  const regular: WorkspaceTab[] = [];
  for (const tab of tabs) {
    if (tab.pinned) pinned.push(tab);
    else regular.push(tab);
  }
  return [...pinned, ...regular];
}

function pushClosedTabs(stack: WorkspaceTab[], closed: WorkspaceTab[]): WorkspaceTab[] {
  if (closed.length === 0) return stack;
  const closedIds = new Set(closed.map((t) => t.id));
  const cleaned = stack.filter((t) => !closedIds.has(t.id));
  const sanitized = closed.map((t) => ({ ...t, dirty: false, pinned: false }));
  const next = [...cleaned, ...sanitized];
  return next.length > MAX_RECENTLY_CLOSED_TABS
    ? next.slice(next.length - MAX_RECENTLY_CLOSED_TABS)
    : next;
}

export function workspaceReducer(state: WorkspaceState, action: WorkspaceAction): WorkspaceState {
  switch (action.type) {
    case "SET_ACTIVE_PROJECT":
      return { ...state, activeProject: action.project };
    case "SET_RECENT_PROJECTS":
      return { ...state, recentProjects: action.projects };
    case "OPEN_TAB": {
      const exists = state.tabs.some((t) => t.id === action.tab.id);
      const tabs = exists
        ? state.tabs.map((t) => (t.id === action.tab.id ? { ...t, ...action.tab } : t))
        : sortPinnedFirst([...state.tabs, action.tab]);
      const recentlyClosedTabs = state.recentlyClosedTabs.filter((t) => t.id !== action.tab.id);
      return { ...state, tabs, recentlyClosedTabs, activeTabId: action.tab.id };
    }
    case "CLOSE_TAB": {
      const targetIdx = state.tabs.findIndex((t) => t.id === action.tabId);
      if (targetIdx < 0) return state;
      const target = state.tabs[targetIdx]!;
      if (target.pinned && !action.force) {
        return state;
      }
      const remaining = state.tabs.filter((t) => t.id !== action.tabId);
      const nextTabs: WorkspaceTab[] =
        remaining.length > 0 ? remaining : [{ id: "welcome", kind: "welcome", title: "Welcome" }];
      let nextActive = state.activeTabId;
      if (state.activeTabId === action.tabId) {
        const adjacent = remaining[targetIdx] ?? remaining[targetIdx - 1] ?? nextTabs[0];
        nextActive = adjacent?.id ?? "welcome";
      }
      const recentlyClosedTabs =
        target.id === "welcome" && remaining.length === 0
          ? state.recentlyClosedTabs
          : pushClosedTabs(state.recentlyClosedTabs, [target]);
      return { ...state, tabs: nextTabs, recentlyClosedTabs, activeTabId: nextActive };
    }
    case "CLOSE_OTHER_TABS": {
      const keepExists = state.tabs.some((t) => t.id === action.tabId);
      if (!keepExists) return state;
      const closed = state.tabs.filter((t) => t.id !== action.tabId && !t.pinned);
      const remaining = state.tabs.filter((t) => t.id === action.tabId || Boolean(t.pinned));
      return {
        ...state,
        tabs: remaining.length > 0 ? remaining : [{ id: "welcome", kind: "welcome", title: "Welcome" }],
        recentlyClosedTabs: pushClosedTabs(state.recentlyClosedTabs, closed),
        activeTabId: action.tabId,
      };
    }
    case "CLOSE_ALL_TABS": {
      const closed = state.tabs.filter((t) => !t.pinned && !(t.id === "welcome" && state.tabs.length === 1));
      const pinned = state.tabs.filter((t) => Boolean(t.pinned));
      const nextTabs: WorkspaceTab[] =
        pinned.length > 0 ? pinned : [{ id: "welcome", kind: "welcome", title: "Welcome" }];
      const nextActive = nextTabs.some((t) => t.id === state.activeTabId)
        ? state.activeTabId
        : (nextTabs[0]?.id ?? "welcome");
      return {
        ...state,
        tabs: nextTabs,
        recentlyClosedTabs: pushClosedTabs(state.recentlyClosedTabs, closed),
        activeTabId: nextActive,
      };
    }
    case "TOGGLE_PIN_TAB": {
      if (!state.tabs.some((t) => t.id === action.tabId)) return state;
      const updated = state.tabs.map((t) =>
        t.id === action.tabId ? { ...t, pinned: !t.pinned } : t,
      );
      return { ...state, tabs: sortPinnedFirst(updated) };
    }
    case "SET_TAB_DIRTY":
      return {
        ...state,
        tabs: state.tabs.map((t) =>
          t.id === action.tabId ? { ...t, dirty: action.dirty } : t,
        ),
      };
    case "REOPEN_CLOSED_TAB": {
      if (state.recentlyClosedTabs.length === 0) return state;
      const nextStack = [...state.recentlyClosedTabs];
      let popped: WorkspaceTab | undefined;
      while (nextStack.length > 0) {
        const cand = nextStack.pop()!;
        if (!state.tabs.some((t) => t.id === cand.id)) {
          popped = cand;
          break;
        }
      }
      if (!popped) {
        return { ...state, recentlyClosedTabs: nextStack };
      }
      return {
        ...state,
        tabs: sortPinnedFirst([...state.tabs, popped]),
        recentlyClosedTabs: nextStack,
        activeTabId: popped.id,
      };
    }
    case "SELECT_TAB":
      return state.tabs.some((t) => t.id === action.tabId)
        ? { ...state, activeTabId: action.tabId }
        : state;
    case "SELECT_ADJACENT_TAB": {
      if (state.tabs.length <= 1) return state;
      const idx = state.tabs.findIndex((t) => t.id === state.activeTabId);
      const current = idx < 0 ? 0 : idx;
      const delta = action.direction === "next" ? 1 : -1;
      const nextIdx = (current + delta + state.tabs.length) % state.tabs.length;
      const target = state.tabs[nextIdx];
      return target ? { ...state, activeTabId: target.id } : state;
    }
    case "SELECT_TAB_BY_INDEX": {
      if (state.tabs.length === 0 || action.index < 0) return state;
      // Standard macOS Cmd+9 selects the last tab when more than 9 tabs are open
      const resolvedIdx =
        action.index === 8 && state.tabs.length > 9
          ? state.tabs.length - 1
          : action.index;
      const target = state.tabs[resolvedIdx];
      return target ? { ...state, activeTabId: target.id } : state;
    }
    case "UPDATE_TAB_SCROLL":
      return {
        ...state,
        tabs: state.tabs.map((t) =>
          t.id === action.tabId ? { ...t, scroll_top: Math.max(0, action.scrollTop) } : t,
        ),
      };
    case "TOGGLE_SIDEBAR":
      return { ...state, sidebarOpen: action.open ?? !state.sidebarOpen };
    case "SET_SIDEBAR_WIDTH":
      return { ...state, sidebarWidth: clamp(action.width, 180, 420) };
    case "TOGGLE_BOTTOM_DRAWER": {
      const nextOpen = action.open ?? (action.tab && action.tab !== state.bottomDrawerTab ? true : !state.bottomDrawerOpen);
      return {
        ...state,
        bottomDrawerOpen: nextOpen,
        bottomDrawerTab: action.tab ?? state.bottomDrawerTab,
      };
    }
    case "SET_BOTTOM_DRAWER_HEIGHT":
      return { ...state, bottomDrawerHeight: clamp(action.height, 140, 520) };
    case "TOGGLE_COMMAND_PALETTE":
      return { ...state, commandPaletteOpen: action.open ?? !state.commandPaletteOpen };
    case "TOGGLE_SHORTCUTS_MODAL":
      return { ...state, shortcutsModalOpen: action.open ?? !state.shortcutsModalOpen };
    case "SET_THEME": {
      const resolved =
        action.theme === "system"
          ? action.systemPrefersDark
            ? "dark"
            : "light"
          : action.theme;
      return { ...state, theme: action.theme, resolvedTheme: resolved };
    }
    case "SET_SYSTEM_APPEARANCE": {
      const resolved =
        state.theme === "system" ? (action.prefersDark ? "dark" : "light") : state.theme;
      return {
        ...state,
        resolvedTheme: resolved,
        reducedMotion: action.reducedMotion,
      };
    }
    case "UPSERT_EXPERIMENT_DRAFT":
      return {
        ...state,
        experimentDrafts: {
          ...state.experimentDrafts,
          [action.draftId]: action.draft,
        },
        activeDraftId: action.draftId,
      };
    case "SELECT_EXPERIMENT_DRAFT":
      return { ...state, activeDraftId: action.draftId };
    case "OPEN_INLINE_INSTALL":
      // Preserves experimentDrafts intact so user never loses draft fields while installing!
      return {
        ...state,
        inlineInstallModal: {
          open: true,
          adapter_id: action.adapterId,
          variant_id: action.variantId ?? null,
          return_draft_id: action.returnDraftId ?? state.activeDraftId,
        },
      };
    case "CLOSE_INLINE_INSTALL":
      return {
        ...state,
        inlineInstallModal: {
          open: false,
          adapter_id: null,
          variant_id: null,
          return_draft_id: null,
        },
      };
    case "COMPLETE_INLINE_INSTALL": {
      const targetDraftId = state.inlineInstallModal.return_draft_id;
      const existingDraft = targetDraftId ? state.experimentDrafts[targetDraftId] : undefined;
      const updatedDrafts =
        targetDraftId && existingDraft
          ? {
              ...state.experimentDrafts,
              [targetDraftId]: {
                ...existingDraft,
                adapter_id: action.adapterId,
                model_revision_id: action.modelRevisionId,
              },
            }
          : state.experimentDrafts;
      return {
        ...state,
        experimentDrafts: updatedDrafts,
        inlineInstallModal: {
          open: false,
          adapter_id: null,
          variant_id: null,
          return_draft_id: null,
        },
      };
    }
    case "SET_MODEL_CATALOG":
      return { ...state, modelCatalog: action.items };
    case "UPSERT_INSTALL_PROGRESS":
      return {
        ...state,
        activeInstalls: {
          ...state.activeInstalls,
          [action.event.job_id]: action.event,
        },
      };
    case "REMOVE_INSTALL_PROGRESS": {
      const next = { ...state.activeInstalls };
      delete next[action.jobId];
      return { ...state, activeInstalls: next };
    }
    case "SET_COMPUTE_TARGETS":
      return {
        ...state,
        computeTargets: action.targets,
        selectedComputeTargetId:
          state.selectedComputeTargetId ?? action.targets[0]?.id ?? null,
      };
    case "SELECT_COMPUTE_TARGET":
      return { ...state, selectedComputeTargetId: action.targetId };
    case "SET_OFFLINE_MODE":
      return { ...state, offlineMode: action.enabled };
    case "UPSERT_RUN_EVENT":
      return {
        ...state,
        activeRuns: {
          ...state.activeRuns,
          [action.event.job_id]: action.event,
        },
      };
    case "SET_RESOURCE_METRICS":
      return { ...state, resourceMetrics: action.metrics };
    case "TOGGLE_AGENT_PANE":
      return {
        ...state,
        agentPane: {
          ...state.agentPane,
          open: action.open ?? !state.agentPane.open,
        },
      };
    case "SELECT_AGENT_PROVIDER": {
      // Switching provider resets external session unless explicitly preserved; never touches scientific adapter!
      const providerChanged = state.agentPane.selected_provider_id !== action.providerId;
      return {
        ...state,
        agentPane: {
          ...state.agentPane,
          selected_provider_id: action.providerId,
          selected_model_id: action.modelId ?? (providerChanged ? null : state.agentPane.selected_model_id),
          active_session_id: providerChanged ? null : state.agentPane.active_session_id,
        },
      };
    }
    case "SET_AGENT_SESSION":
      return {
        ...state,
        agentPane: {
          ...state.agentPane,
          active_session_id: action.sessionId,
        },
      };
    case "SET_BACKEND_AVAILABLE":
      return { ...state, backendAvailable: action.available };
    case "SET_ERROR":
      return { ...state, lastError: action.error };
    case "HYDRATE_SAFE_LAYOUT": {
      const safeTabs: WorkspaceTab[] =
        action.layout.tabs.length > 0
          ? sortPinnedFirst(
              action.layout.tabs.map((t) => ({
                id: t.id,
                kind: t.kind,
                title: t.title,
                entity_id: t.entity_id ?? null,
                pinned: Boolean(t.pinned),
                scroll_top: t.scroll_top ?? 0,
              })),
            )
          : state.tabs;
      const activeTabId = safeTabs.some((t) => t.id === action.layout.activeTabId)
        ? action.layout.activeTabId
        : (safeTabs[0]?.id ?? "welcome");
      return {
        ...state,
        theme: action.layout.theme,
        resolvedTheme:
          action.layout.theme === "system" ? state.resolvedTheme : action.layout.theme,
        sidebarOpen: action.layout.sidebarOpen,
        sidebarWidth: clamp(action.layout.sidebarWidth, 180, 420),
        bottomDrawerOpen: action.layout.bottomDrawerOpen,
        bottomDrawerTab: action.layout.bottomDrawerTab,
        bottomDrawerHeight: clamp(action.layout.bottomDrawerHeight, 140, 520),
        tabs: safeTabs,
        activeTabId,
        selectedComputeTargetId:
          action.layout.selectedComputeTargetId ?? state.selectedComputeTargetId,
        offlineMode: action.layout.offlineMode,
      };
    }
  }
}

/**
 * Strictly allowlist-serializes ONLY non-secret UI layout state.
 * Actively rejects any accidental token/secret substring before persisting.
 */
export function serializeSafeWorkspaceLayout(
  state: Pick<
    WorkspaceState,
    | "theme"
    | "sidebarOpen"
    | "sidebarWidth"
    | "bottomDrawerOpen"
    | "bottomDrawerTab"
    | "bottomDrawerHeight"
    | "tabs"
    | "activeTabId"
    | "selectedComputeTargetId"
    | "offlineMode"
  >,
): string {
  const payload: SafePersistedLayout = {
    version: 1,
    theme: state.theme,
    sidebarOpen: state.sidebarOpen,
    sidebarWidth: state.sidebarWidth,
    bottomDrawerOpen: state.bottomDrawerOpen,
    bottomDrawerTab: state.bottomDrawerTab,
    bottomDrawerHeight: state.bottomDrawerHeight,
    tabs: state.tabs.map((t) => ({
      id: t.id,
      kind: t.kind,
      title: SECRET_VAL_RE.test(t.title) ? "[redacted]" : t.title,
      entity_id: t.entity_id ?? null,
      pinned: Boolean(t.pinned),
      scroll_top: t.scroll_top ?? 0,
    })),
    activeTabId: state.activeTabId,
    selectedComputeTargetId: state.selectedComputeTargetId ?? null,
    offlineMode: state.offlineMode,
  };
  const serialized = JSON.stringify(payload);
  if (SECRET_VAL_RE.test(serialized)) {
    throw new Error("Refusing to persist layout containing secret-like token pattern.");
  }
  return serialized;
}

export function deserializeSafeWorkspaceLayout(raw: string): SafePersistedLayout | null {
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
      return null;
    }
    const obj = parsed as Record<string, unknown>;
    if (obj["version"] !== 1) return null;

    // Strip/reject if any suspicious secret keys were tampered into stored JSON
    for (const key of Object.keys(obj)) {
      if (SECRET_KEY_RE.test(key)) {
        return null;
      }
    }

    const theme: ThemeMode =
      obj["theme"] === "light" || obj["theme"] === "dark" || obj["theme"] === "system"
        ? obj["theme"]
        : "system";
    const bottomDrawerTab: BottomDrawerTab =
      obj["bottomDrawerTab"] === "queue" ||
      obj["bottomDrawerTab"] === "logs" ||
      obj["bottomDrawerTab"] === "terminal"
        ? obj["bottomDrawerTab"]
        : "queue";

    const rawTabs = Array.isArray(obj["tabs"]) ? obj["tabs"] : [];
    const tabs: SafePersistedLayout["tabs"] = [];
    for (const item of rawTabs) {
      if (typeof item === "object" && item !== null) {
        const rec = item as Record<string, unknown>;
        if (typeof rec["id"] === "string" && typeof rec["kind"] === "string" && typeof rec["title"] === "string") {
          tabs.push({
            id: rec["id"],
            kind: rec["kind"] as WorkspaceTabKind,
            title: rec["title"],
            entity_id: typeof rec["entity_id"] === "string" ? rec["entity_id"] : null,
            pinned: typeof rec["pinned"] === "boolean" ? rec["pinned"] : false,
            scroll_top: typeof rec["scroll_top"] === "number" ? rec["scroll_top"] : 0,
          });
        }
      }
    }

    return {
      version: 1,
      theme,
      sidebarOpen: typeof obj["sidebarOpen"] === "boolean" ? obj["sidebarOpen"] : true,
      sidebarWidth: typeof obj["sidebarWidth"] === "number" ? clamp(obj["sidebarWidth"], 180, 420) : 248,
      bottomDrawerOpen: typeof obj["bottomDrawerOpen"] === "boolean" ? obj["bottomDrawerOpen"] : false,
      bottomDrawerTab,
      bottomDrawerHeight:
        typeof obj["bottomDrawerHeight"] === "number"
          ? clamp(obj["bottomDrawerHeight"], 140, 520)
          : 220,
      tabs,
      activeTabId: typeof obj["activeTabId"] === "string" ? obj["activeTabId"] : "welcome",
      selectedComputeTargetId:
        typeof obj["selectedComputeTargetId"] === "string" ? obj["selectedComputeTargetId"] : null,
      offlineMode: typeof obj["offlineMode"] === "boolean" ? obj["offlineMode"] : false,
    };
  } catch {
    return null;
  }
}

// Canonical macOS keyboard shortcut registry (Section 7)
export type ShortcutActionId =
  | "close_tab"
  | "close_window"
  | "new_tab"
  | "reopen_closed_tab"
  | "prev_tab"
  | "next_tab"
  | "select_tab_1"
  | "select_tab_2"
  | "select_tab_3"
  | "select_tab_4"
  | "select_tab_5"
  | "select_tab_6"
  | "select_tab_7"
  | "select_tab_8"
  | "select_tab_9"
  | "new_experiment"
  | "open_project"
  | "save"
  | "save_as"
  | "find_in_view"
  | "find_in_project"
  | "command_palette"
  | "toggle_sidebar"
  | "toggle_bottom_drawer"
  | "toggle_agent_pane"
  | "validate_experiment"
  | "run_experiment"
  | "cancel_or_stop"
  | "open_settings"
  | "keyboard_shortcuts"
  | "dismiss_overlay";

export type ShortcutCategory =
  | "Tabs & Windows"
  | "Files & Projects"
  | "Navigation & Search"
  | "Workspace Panels"
  | "Experiments & Execution"
  | "Help";

export interface KeyboardShortcutSpec {
  id: ShortcutActionId;
  category: ShortcutCategory;
  label: string;
  key: string;
  meta: boolean;
  shift?: boolean;
  alt?: boolean;
  display: string;
}

export const KEYBOARD_SHORTCUTS: readonly KeyboardShortcutSpec[] = [
  // Tabs & Windows
  { id: "close_tab", category: "Tabs & Windows", label: "Close Active Tab", key: "w", meta: true, display: "⌘W" },
  { id: "close_window", category: "Tabs & Windows", label: "Close Window", key: "w", meta: true, shift: true, display: "⇧⌘W" },
  { id: "new_tab", category: "Tabs & Windows", label: "New Tab / Tab Picker", key: "t", meta: true, display: "⌘T" },
  { id: "reopen_closed_tab", category: "Tabs & Windows", label: "Reopen Last Closed Tab", key: "t", meta: true, shift: true, display: "⇧⌘T" },
  { id: "prev_tab", category: "Tabs & Windows", label: "Previous Tab", key: "arrowleft", meta: true, alt: true, display: "⌥⌘←" },
  { id: "next_tab", category: "Tabs & Windows", label: "Next Tab", key: "arrowright", meta: true, alt: true, display: "⌥⌘→" },
  { id: "select_tab_1", category: "Tabs & Windows", label: "Select Tab 1", key: "1", meta: true, display: "⌘1" },
  { id: "select_tab_2", category: "Tabs & Windows", label: "Select Tab 2", key: "2", meta: true, display: "⌘2" },
  { id: "select_tab_3", category: "Tabs & Windows", label: "Select Tab 3", key: "3", meta: true, display: "⌘3" },
  { id: "select_tab_4", category: "Tabs & Windows", label: "Select Tab 4", key: "4", meta: true, display: "⌘4" },
  { id: "select_tab_5", category: "Tabs & Windows", label: "Select Tab 5", key: "5", meta: true, display: "⌘5" },
  { id: "select_tab_6", category: "Tabs & Windows", label: "Select Tab 6", key: "6", meta: true, display: "⌘6" },
  { id: "select_tab_7", category: "Tabs & Windows", label: "Select Tab 7", key: "7", meta: true, display: "⌘7" },
  { id: "select_tab_8", category: "Tabs & Windows", label: "Select Tab 8", key: "8", meta: true, display: "⌘8" },
  { id: "select_tab_9", category: "Tabs & Windows", label: "Select Last Tab", key: "9", meta: true, display: "⌘9" },

  // Files & Projects
  { id: "new_experiment", category: "Files & Projects", label: "New Experiment", key: "n", meta: true, display: "⌘N" },
  { id: "open_project", category: "Files & Projects", label: "Open Project", key: "o", meta: true, display: "⌘O" },
  { id: "save", category: "Files & Projects", label: "Save Active Draft / Layout", key: "s", meta: true, display: "⌘S" },
  { id: "save_as", category: "Files & Projects", label: "Save As / Duplicate", key: "s", meta: true, shift: true, display: "⇧⌘S" },

  // Navigation & Search
  { id: "command_palette", category: "Navigation & Search", label: "Open Command Palette", key: "k", meta: true, display: "⌘K" },
  { id: "command_palette", category: "Navigation & Search", label: "Show All Commands", key: "p", meta: true, shift: true, display: "⇧⌘P" },
  { id: "find_in_view", category: "Navigation & Search", label: "Search Active View", key: "f", meta: true, display: "⌘F" },
  { id: "find_in_project", category: "Navigation & Search", label: "Search Project", key: "f", meta: true, shift: true, display: "⇧⌘F" },
  { id: "open_settings", category: "Navigation & Search", label: "Open Settings", key: ",", meta: true, display: "⌘," },

  // Workspace Panels
  { id: "toggle_sidebar", category: "Workspace Panels", label: "Toggle Project Sidebar", key: "b", meta: true, display: "⌘B" },
  { id: "toggle_bottom_drawer", category: "Workspace Panels", label: "Toggle Logs & Terminal Drawer", key: "j", meta: true, display: "⌘J" },
  { id: "toggle_agent_pane", category: "Workspace Panels", label: "Toggle Optional Assistant Pane", key: "a", meta: true, shift: true, display: "⇧⌘A" },

  // Experiments & Execution
  { id: "validate_experiment", category: "Experiments & Execution", label: "Validate Experiment Preflight", key: "v", meta: true, shift: true, display: "⇧⌘V" },
  { id: "run_experiment", category: "Experiments & Execution", label: "Run Experiment", key: "enter", meta: true, display: "⌘↵" },
  { id: "cancel_or_stop", category: "Experiments & Execution", label: "Cancel Run / Stop Computer Use", key: ".", meta: true, display: "⌘." },

  // Help & Overlays
  { id: "keyboard_shortcuts", category: "Help", label: "Keyboard Shortcuts Reference", key: "/", meta: true, display: "⌘/" },
  { id: "dismiss_overlay", category: "Help", label: "Dismiss Active Overlay", key: "escape", meta: false, display: "Esc" },
] as const;

export function matchKeyboardShortcut(event: {
  key: string;
  metaKey: boolean;
  ctrlKey?: boolean;
  shiftKey?: boolean;
  altKey?: boolean;
}): ShortcutActionId | null {
  const primaryMod = event.metaKey || Boolean(event.ctrlKey);
  const normalizedKey = event.key.toLowerCase();
  for (const spec of KEYBOARD_SHORTCUTS) {
    if (
      spec.meta === primaryMod &&
      Boolean(spec.shift) === Boolean(event.shiftKey) &&
      Boolean(spec.alt) === Boolean(event.altKey) &&
      spec.key === normalizedKey
    ) {
      return spec.id;
    }
  }
  return null;
}

export interface WorkspaceContextValue {
  state: WorkspaceState;
  dispatch: Dispatch<WorkspaceAction>;
  client: SilicoKitIpcClient;
  setOfflineMode: (enabled: boolean) => Promise<void>;
}

const WorkspaceContext = createContext<WorkspaceContextValue | null>(null);

export interface WorkspaceProviderProps {
  client?: SilicoKitIpcClient;
  children: ReactNode;
}

export function WorkspaceProvider({
  client = defaultSilicoKitClient,
  children,
}: WorkspaceProviderProps) {
  const [state, dispatch] = useReducer(workspaceReducer, undefined, () => {
    const prefersDark =
      typeof window !== "undefined" && typeof window.matchMedia === "function"
        ? window.matchMedia("(prefers-color-scheme: dark)").matches
        : false;
    const reducedMotion =
      typeof window !== "undefined" && typeof window.matchMedia === "function"
        ? window.matchMedia("(prefers-reduced-motion: reduce)").matches
        : false;
    const base = createInitialWorkspaceState({
      backendAvailable: client.isBackendAvailable(),
      systemPrefersDark: prefersDark,
      reducedMotion,
    });
    if (typeof window !== "undefined" && window.localStorage) {
      const saved = window.localStorage.getItem(SAFE_LAYOUT_STORAGE_KEY);
      if (saved) {
        const parsed = deserializeSafeWorkspaceLayout(saved);
        if (parsed) {
          return workspaceReducer(base, { type: "HYDRATE_SAFE_LAYOUT", layout: parsed });
        }
      }
    }
    return base;
  });

  // Sync theme attribute to document root
  useEffect(() => {
    if (typeof document === "undefined") return;
    const root = document.documentElement;
    if (state.theme === "system") {
      root.removeAttribute("data-theme");
    } else {
      root.setAttribute("data-theme", state.theme);
    }
  }, [state.theme]);

  // Listen for OS prefers-color-scheme & prefers-reduced-motion changes
  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return;
    const darkMq = window.matchMedia("(prefers-color-scheme: dark)");
    const motionMq = window.matchMedia("(prefers-reduced-motion: reduce)");
    const sync = () => {
      dispatch({
        type: "SET_SYSTEM_APPEARANCE",
        prefersDark: darkMq.matches,
        reducedMotion: motionMq.matches,
      });
    };
    darkMq.addEventListener("change", sync);
    motionMq.addEventListener("change", sync);
    return () => {
      darkMq.removeEventListener("change", sync);
      motionMq.removeEventListener("change", sync);
    };
  }, []);

  // Persist strictly safe UI layout (zero secrets)
  const {
    theme,
    sidebarOpen,
    sidebarWidth,
    bottomDrawerOpen,
    bottomDrawerTab,
    bottomDrawerHeight,
    tabs,
    activeTabId,
    selectedComputeTargetId,
    offlineMode,
  } = state;
  useEffect(() => {
    if (typeof window === "undefined" || !window.localStorage) return;
    try {
      window.localStorage.setItem(
        SAFE_LAYOUT_STORAGE_KEY,
        serializeSafeWorkspaceLayout({
          theme,
          sidebarOpen,
          sidebarWidth,
          bottomDrawerOpen,
          bottomDrawerTab,
          bottomDrawerHeight,
          tabs,
          activeTabId,
          selectedComputeTargetId,
          offlineMode,
        }),
      );
    } catch {
      // Ignore quota/security refusal without crashing UI
    }
  }, [
    theme,
    sidebarOpen,
    sidebarWidth,
    bottomDrawerOpen,
    bottomDrawerTab,
    bottomDrawerHeight,
    tabs,
    activeTabId,
    selectedComputeTargetId,
    offlineMode,
  ]);

  // Subscribe to Tauri streaming events when backend is available
  useEffect(() => {
    if (!client.isBackendAvailable()) return;
    let active = true;
    const unlisteners: (() => void)[] = [];

    void Promise.all([
      client.events.onInstallProgress((event) => {
        if (active) dispatch({ type: "UPSERT_INSTALL_PROGRESS", event });
      }),
      client.events.onRunEvent((event) => {
        if (active) dispatch({ type: "UPSERT_RUN_EVENT", event });
      }),
      client.events.onResourceMetrics((metrics) => {
        if (active) dispatch({ type: "SET_RESOURCE_METRICS", metrics });
      }),
    ])
      .then((fns) => {
        if (!active) {
          fns.forEach((fn) => fn());
        } else {
          unlisteners.push(...fns);
        }
      })
      .catch(() => {});

    return () => {
      active = false;
      unlisteners.forEach((fn) => fn());
    };
  }, [client]);

  const setOfflineMode = useMemo(
    () => async (enabled: boolean) => {
      dispatch({ type: "SET_OFFLINE_MODE", enabled });
      if (client.isBackendAvailable()) {
        try {
          const confirmed = await client.system.setOfflineMode(enabled);
          dispatch({ type: "SET_OFFLINE_MODE", enabled: confirmed });
        } catch (err: unknown) {
          dispatch({
            type: "SET_ERROR",
            error: err instanceof Error ? err.message : String(err),
          });
        }
      }
    },
    [client],
  );

  const value = useMemo<WorkspaceContextValue>(
    () => ({ state, dispatch, client, setOfflineMode }),
    [state, client, setOfflineMode],
  );

  return <WorkspaceContext.Provider value={value}>{children}</WorkspaceContext.Provider>;
}

export function useWorkspace(): WorkspaceContextValue {
  const ctx = useContext(WorkspaceContext);
  if (!ctx) {
    throw new Error("useWorkspace() must be used inside a <WorkspaceProvider>.");
  }
  return ctx;
}
