import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen, type UnlistenFn } from "@tauri-apps/api/event";
import type { AgentProviderId, AgentSession, Approval, EntityId } from "@silicokit/contracts";
import type { AgentProviderItem } from "@silicokit/ui";
import { isTauriRuntime } from "./tauriClient.js";

export type AgentModeKind = "plan" | "ask" | "agent";
export type ReasoningEffortLevel = "default" | "low" | "medium" | "high" | "xhigh";

export const AGENT_EVENT_CHANNEL = "silicokit://agent-event";

export interface AgentTokenUsage {
  input_tokens?: number | null;
  output_tokens?: number | null;
  total_tokens?: number | null;
}

export interface PersistedAgentMessage {
  id: string;
  role: "user" | "assistant" | "tool" | "system";
  content: string;
  timestamp: string;
  mode?: AgentModeKind | null;
  tool_name?: string | null;
  tool_args?: Record<string, unknown> | null;
  usage?: AgentTokenUsage | null;
  plan_pending_approval?: boolean | null;
  interrupted?: boolean | null;
}

export interface AgentMcpServerSummary {
  server_id: string;
  display_name: string;
  transport: string;
  enabled: boolean;
  allowed_scopes: string[];
}

export interface AgentWorkspaceContext {
  project_id: EntityId;
  project_name: string;
  project_root: string;
  installed_models: string[];
  recent_run_count: number;
  mcp_servers: AgentMcpServerSummary[];
  skills: string[];
  pending_approvals: Approval[];
}

export interface AgentEventEnvelope {
  session_id: EntityId;
  seq: number;
  event_kind: "text_delta" | "tool_call" | "approval_needed" | "usage" | "session_id" | "done" | "error";
  payload: Record<string, unknown>;
}

export interface SendReadinessResult {
  canSend: boolean;
  disabledReason: string | null;
  effectiveModelId: string | undefined;
}

/**
 * Pure, testable send-button readiness check.
 * Guarantees Send is NEVER stuck disabled when text is entered and an authenticated CLI/API
 * provider is selected, even if the model dropdown hasn't been manually re-selected.
 */
export function computeAgentSendState(input: {
  draftText: string;
  isStreaming: boolean;
  offlineMode: boolean;
  activeProvider?: AgentProviderItem | null;
  selectedModelId?: string | null;
  availableModelIds?: readonly string[];
}): SendReadinessResult {
  const { draftText, isStreaming, offlineMode, activeProvider, selectedModelId, availableModelIds = [] } = input;

  const effectiveModelId =
    (selectedModelId && selectedModelId.trim()) ||
    availableModelIds[0] ||
    (activeProvider?.transportKind === "authenticated_cli"
      ? "cli-default"
      : activeProvider?.transportKind === "local_endpoint"
        ? "local-default"
        : undefined);

  if (isStreaming) {
    return {
      canSend: false,
      disabledReason: "Response is streaming — press Stop to interrupt",
      effectiveModelId,
    };
  }
  if (!activeProvider) {
    return {
      canSend: false,
      disabledReason: "Select a reasoning provider in Assistant settings",
      effectiveModelId,
    };
  }
  if (offlineMode && activeProvider.transportKind !== "local_endpoint") {
    return {
      canSend: false,
      disabledReason: `${activeProvider.displayName} is unavailable while Offline Mode is enabled`,
      effectiveModelId,
    };
  }
  if (activeProvider.authStatus === "cli_missing") {
    return {
      canSend: false,
      disabledReason: `${activeProvider.displayName} binary was not found on this Mac`,
      effectiveModelId,
    };
  }
  if (activeProvider.authStatus !== "authenticated") {
    return {
      canSend: false,
      disabledReason:
        activeProvider.transportKind === "authenticated_cli"
          ? `${activeProvider.displayName} is not signed in — run its CLI login in Terminal`
          : `Configure ${activeProvider.displayName} credentials in Settings -> Security`,
      effectiveModelId,
    };
  }
  if (!effectiveModelId) {
    return {
      canSend: false,
      disabledReason: "Select or enter a model ID in Assistant settings",
      effectiveModelId,
    };
  }
  if (!draftText.trim()) {
    return {
      canSend: false,
      disabledReason: "Enter a message to send (Enter to send, Shift+Enter for newline)",
      effectiveModelId,
    };
  }
  return {
    canSend: true,
    disabledReason: null,
    effectiveModelId,
  };
}

export function formatProviderCompactStatus(
  provider: AgentProviderItem | undefined,
  offlineMode: boolean,
): { label: string; ready: boolean } {
  if (!provider) return { label: "No provider", ready: false };
  if (offlineMode && provider.transportKind !== "local_endpoint") {
    return { label: "Offline", ready: false };
  }
  if (provider.authStatus === "cli_missing") {
    return { label: "CLI missing", ready: false };
  }
  if (provider.authStatus === "authenticated") {
    if (provider.transportKind === "authenticated_cli") {
      return {
        label: provider.verificationStatus === "live_verified" ? "CLI Verified" : "CLI Ready",
        ready: true,
      };
    }
    return {
      label: provider.verificationStatus === "live_verified" ? "Verified" : "Ready",
      ready: true,
    };
  }
  return { label: "Not signed in", ready: false };
}

export const agentHarnessIpc = {
  isAvailable: isTauriRuntime,

  async listSessions(projectId: EntityId): Promise<AgentSession[]> {
    if (!isTauriRuntime()) return [];
    return tauriInvoke<AgentSession[]>("agent_session_list", { project_id: projectId });
  },

  async createSession(
    projectId: EntityId,
    req: { provider_id: AgentProviderId; model_id: string; mode: AgentModeKind; title?: string },
  ): Promise<AgentSession> {
    return tauriInvoke<AgentSession>("agent_session_create", { project_id: projectId, req });
  },

  async getSessionMessages(projectId: EntityId, sessionId: EntityId): Promise<PersistedAgentMessage[]> {
    if (!isTauriRuntime()) return [];
    return tauriInvoke<PersistedAgentMessage[]>("agent_session_get_messages", {
      project_id: projectId,
      session_id: sessionId,
    });
  },

  async renameSession(projectId: EntityId, sessionId: EntityId, title: string): Promise<AgentSession> {
    return tauriInvoke<AgentSession>("agent_session_rename", {
      project_id: projectId,
      session_id: sessionId,
      title,
    });
  },

  async deleteSession(projectId: EntityId, sessionId: EntityId): Promise<void> {
    return tauriInvoke<void>("agent_session_delete", {
      project_id: projectId,
      session_id: sessionId,
    });
  },

  async updateSessionConfig(
    projectId: EntityId,
    sessionId: EntityId,
    opts: { mode?: AgentModeKind; model_id?: string; reasoning_effort?: ReasoningEffortLevel },
  ): Promise<AgentSession> {
    return tauriInvoke<AgentSession>("agent_session_update_config", {
      project_id: projectId,
      session_id: sessionId,
      mode: opts.mode ?? null,
      model_id: opts.model_id ?? null,
      reasoning_effort: opts.reasoning_effort ?? null,
    });
  },

  async sendMessage(
    projectId: EntityId,
    sessionId: EntityId,
    message: string,
    opts?: {
      attachments?: string[];
      mode?: AgentModeKind;
      model_id?: string;
      reasoning_effort?: ReasoningEffortLevel;
    },
  ): Promise<void> {
    return tauriInvoke<void>("agent_session_send", {
      project_id: projectId,
      session_id: sessionId,
      message,
      attachments: opts?.attachments ?? [],
      mode: opts?.mode ?? null,
      model_id: opts?.model_id ?? null,
      reasoning_effort: opts?.reasoning_effort ?? null,
    });
  },

  async interrupt(sessionId: EntityId): Promise<void> {
    return tauriInvoke<void>("agent_session_interrupt", { session_id: sessionId });
  },

  async getWorkspaceContext(projectId: EntityId): Promise<AgentWorkspaceContext | null> {
    if (!isTauriRuntime()) return null;
    return tauriInvoke<AgentWorkspaceContext>("agent_workspace_context", { project_id: projectId });
  },

  async ensureProjectId(): Promise<EntityId> {
    const recents = await tauriInvoke<{ id: string }[]>("project_list_recent").catch(() => []);
    if (recents.length > 0 && recents[0]?.id) {
      return recents[0].id;
    }
    const created = await tauriInvoke<{ id: string }>("project_create", {
      req: {
        name: "Assistant Workspace",
        root_path: "~/SilicoKitProjects/assistant-workspace",
      },
    });
    return created.id;
  },

  async onAgentEvent(handler: (ev: AgentEventEnvelope) => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return () => {};
    return tauriListen<AgentEventEnvelope>(AGENT_EVENT_CHANNEL, (ev) => {
      handler(ev.payload);
    });
  },
};
