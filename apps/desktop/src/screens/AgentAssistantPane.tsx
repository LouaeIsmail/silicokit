import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Bot,
  Check,
  ChevronDown,
  History,
  Info,
  PanelRightClose,
  Pencil,
  Play,
  Plus,
  RotateCcw,
  Send,
  Settings2,
  ShieldAlert,
  Square,
  Trash2,
  Wrench,
  X,
} from "lucide-react";
import type { AgentProviderId, AgentSession } from "@silicokit/contracts";
import {
  AgentProviderPicker,
  ApprovalCard,
  EmptyState,
  StatusBadge,
} from "@silicokit/ui";
import type {
  AgentModelItem,
  AgentProviderItem,
  ApprovalEgressPreview,
  ApprovalRiskLevel,
} from "@silicokit/ui";
import {
  agentHarnessIpc,
  computeAgentSendState,
  formatProviderCompactStatus,
  type AgentModeKind,
  type AgentTokenUsage,
  type AgentWorkspaceContext,
  type PersistedAgentMessage,
  type ReasoningEffortLevel,
} from "../ipc/agentTypes.js";
import { buttonStyle, ScreenErrorRegion } from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export interface AgentMessageItem {
  id: string;
  role: "user" | "assistant" | "tool" | "system";
  content: string;
  timestamp: string;
  mode?: AgentModeKind;
  toolName?: string;
  usage?: AgentTokenUsage;
  citations?: readonly string[];
  diffPreview?: string;
  planPendingApproval?: boolean;
  interrupted?: boolean;
  streaming?: boolean;
}

export interface PendingApprovalItem {
  approvalId: string;
  toolName: string;
  serverId: string;
  riskLevel: ApprovalRiskLevel;
  summary: string;
  argsRedacted: Record<string, unknown>;
  egressPreview?: ApprovalEgressPreview;
}

export interface AgentAssistantPaneProps {
  visible: boolean;
  providers: readonly AgentProviderItem[];
  models: readonly AgentModelItem[];
  selectedProviderId?: AgentProviderItem["providerId"];
  selectedModelId?: string;
  mode: AgentModeKind;
  sessionStatus: "idle" | "streaming" | "awaiting_approval" | "error" | "closed";
  messages: readonly AgentMessageItem[];
  pendingApprovals: readonly PendingApprovalItem[];
  offlineMode?: boolean;
  error?: ScreenErrorState | null;
  activeProjectId?: string | null;
  activeProjectName?: string | null;
  activeProjectRoot?: string | null;
  onHidePane: () => void;
  onSwitchToManual: () => void;
  onSelectProvider: (provider: AgentProviderItem) => void;
  onSelectModel: (modelId: string) => void;
  onRefreshModels?: (providerId: AgentProviderItem["providerId"]) => void;
  onChangeMode: (mode: AgentModeKind) => void;
  onSendMessage: (text: string) => void;
  onInterrupt: () => void;
  onApproveTool: (approvalId: string, justification?: string) => void;
  onDenyTool: (approvalId: string, justification?: string) => void;
}

const MODE_META: Record<AgentModeKind, { label: string; hint: string }> = {
  ask: {
    label: "Ask",
    hint: "Read-only Q&A — inspects context without modifying files or starting runs.",
  },
  plan: {
    label: "Plan",
    hint: "Read-only structured research plan — requires your approval before execution.",
  },
  agent: {
    label: "Agent",
    hint: "Project-scoped execution — working directory locked to project root with approval cards.",
  },
};

const REASONING_SHORT: readonly { value: ReasoningEffortLevel; label: string }[] = [
  { value: "default", label: "Auto" },
  { value: "low", label: "Low" },
  { value: "medium", label: "Med" },
  { value: "high", label: "High" },
  { value: "xhigh", label: "Max" },
];

function persistedToUiMessage(m: PersistedAgentMessage): AgentMessageItem {
  return {
    id: m.id,
    role: m.role,
    content: m.content,
    timestamp: m.timestamp,
    mode: m.mode ?? undefined,
    toolName: m.tool_name ?? undefined,
    usage: m.usage ?? undefined,
    planPendingApproval: Boolean(m.plan_pending_approval),
    interrupted: Boolean(m.interrupted),
  };
}

/**
 * M12 Optional Collapsible Right Assistant Pane (hidden by default for manual-first workbench):
 * Sleek coding-agent UI with compact top header + collapsible provider/model/reasoning settings popover,
 * persistent multi-session history (New, Switch, Rename, Delete, Resume), Ask/Plan/Agent behavioral modes,
 * real streaming events (`silicokit://agent-event`), clean cancellation, recoverable errors with retry,
 * workspace/MCP context, and Rust-enforced ApprovalCards.
 */
export function AgentAssistantPane({
  visible,
  providers,
  models,
  selectedProviderId,
  selectedModelId,
  mode,
  sessionStatus,
  messages,
  pendingApprovals,
  offlineMode = false,
  error,
  activeProjectId,
  activeProjectName,
  activeProjectRoot,
  onHidePane,
  onSwitchToManual,
  onSelectProvider,
  onSelectModel,
  onRefreshModels,
  onChangeMode,
  onSendMessage,
  onInterrupt,
  onApproveTool,
  onDenyTool,
}: AgentAssistantPaneProps) {
  const [draftMsg, setDraftMsg] = useState("");
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [sessionsOpen, setSessionsOpen] = useState(false);
  const [reasoningEffort, setReasoningEffort] = useState<ReasoningEffortLevel>("default");

  // Local Tauri-managed harness state (used seamlessly when native backend is attached)
  const nativeBackend = agentHarnessIpc.isAvailable();
  const [resolvedProjectId, setResolvedProjectId] = useState<string | null>(activeProjectId ?? null);
  const [sessions, setSessions] = useState<AgentSession[]>([]);
  const [activeSessionId, setActiveSessionId] = useState<string | null>(null);
  const [renamingSessionId, setRenamingSessionId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [localMessages, setLocalMessages] = useState<AgentMessageItem[]>([]);
  const [localApprovals, setLocalApprovals] = useState<PendingApprovalItem[]>([]);
  const [localStatus, setLocalStatus] = useState<AgentAssistantPaneProps["sessionStatus"]>("idle");
  const [localError, setLocalError] = useState<ScreenErrorState | null>(null);
  const [lastPrompt, setLastPrompt] = useState<string | null>(null);
  const [workspaceCtx, setWorkspaceCtx] = useState<AgentWorkspaceContext | null>(null);

  const transcriptRef = useRef<HTMLDivElement | null>(null);
  const seenSeqRef = useRef<Set<string>>(new Set());
  const activeSessionRef = useRef<string | null>(null);
  activeSessionRef.current = activeSessionId;

  // Keep project ID synced with App shell when provided
  useEffect(() => {
    if (activeProjectId) {
      setResolvedProjectId(activeProjectId);
    }
  }, [activeProjectId]);

  // Auto-select best available authenticated provider if none is selected yet
  useEffect(() => {
    if (!visible || selectedProviderId || providers.length === 0) return;
    const preferred =
      providers.find((p) => p.providerId === "codex_cli" && p.authStatus === "authenticated") ??
      providers.find((p) => p.authStatus === "authenticated" && !(offlineMode && p.transportKind !== "local_endpoint")) ??
      providers.find((p) => p.authStatus !== "cli_missing");
    if (preferred) {
      onSelectProvider(preferred);
    }
  }, [visible, selectedProviderId, providers, offlineMode, onSelectProvider]);

  // Auto-sync default model when provider models load and selectedModelId is unset or belongs to another provider
  const providerModels = useMemo(
    () => models.filter((m) => m.providerId === selectedProviderId),
    [models, selectedProviderId],
  );
  useEffect(() => {
    if (!visible || !selectedProviderId) return;
    if (providerModels.length > 0) {
      const validCurrent = selectedModelId && providerModels.some((m) => m.modelId === selectedModelId);
      const isDefaultPlaceholderFromOtherProvider =
        selectedModelId === "cli-default" || selectedModelId === "local-default";
      if (!selectedModelId || (!validCurrent && isDefaultPlaceholderFromOtherProvider)) {
        onSelectModel(providerModels[0]!.modelId);
      }
    } else if (
      !selectedModelId &&
      providers.find((p) => p.providerId === selectedProviderId)?.transportKind === "authenticated_cli"
    ) {
      onSelectModel("cli-default");
    } else if (
      !selectedModelId &&
      providers.find((p) => p.providerId === selectedProviderId)?.transportKind === "local_endpoint"
    ) {
      onSelectModel("local-default");
    }
  }, [visible, selectedProviderId, selectedModelId, providerModels, providers, onSelectModel]);

  // Load persisted sessions & workspace context when pane opens in native desktop app
  const refreshSessionsAndContext = useCallback(async (projId: string) => {
    try {
      const [sessList, ctx] = await Promise.all([
        agentHarnessIpc.listSessions(projId).catch(() => []),
        agentHarnessIpc.getWorkspaceContext(projId).catch(() => null),
      ]);
      setSessions(sessList);
      if (ctx) {
        setWorkspaceCtx(ctx);
        if (ctx.pending_approvals.length > 0) {
          setLocalApprovals(
            ctx.pending_approvals.map((a) => ({
              approvalId: a.id,
              toolName: a.action_kind,
              serverId: "silicokit_core",
              riskLevel: a.risk_level as ApprovalRiskLevel,
              summary: `Pending approval for ${a.action_kind}`,
              argsRedacted: a.payload_preview,
            })),
          );
        }
      }
      if (!activeSessionRef.current && sessList.length > 0) {
        const latest = sessList[0]!;
        setActiveSessionId(latest.id);
        const msgs = await agentHarnessIpc.getSessionMessages(projId, latest.id).catch(() => []);
        setLocalMessages(msgs.map(persistedToUiMessage));
      }
    } catch {
      // Non-fatal: new session will be created cleanly on send
    }
  }, []);

  useEffect(() => {
    if (!visible || !nativeBackend) return;
    let cancelled = false;
    void (async () => {
      const pid = activeProjectId ?? resolvedProjectId ?? (await agentHarnessIpc.ensureProjectId().catch(() => null));
      if (!pid || cancelled) return;
      setResolvedProjectId(pid);
      await refreshSessionsAndContext(pid);
    })();
    return () => {
      cancelled = true;
    };
  }, [visible, nativeBackend, activeProjectId, resolvedProjectId, refreshSessionsAndContext]);

  // Subscribe directly to real streaming events (`silicokit://agent-event`) in Tauri runtime
  useEffect(() => {
    if (!visible || !nativeBackend) return;
    let active = true;
    let unlisten: (() => void) | null = null;

    void agentHarnessIpc
      .onAgentEvent((ev) => {
        if (!active) return;
        if (activeSessionRef.current && ev.session_id !== activeSessionRef.current) return;
        const dedupKey = `${ev.session_id}:${ev.seq}:${ev.event_kind}`;
        if (seenSeqRef.current.has(dedupKey)) return;
        seenSeqRef.current.add(dedupKey);
        if (seenSeqRef.current.size > 4000) seenSeqRef.current.clear();

        if (ev.event_kind === "text_delta" && typeof ev.payload["text"] === "string") {
          const chunk = ev.payload["text"];
          setLocalStatus("streaming");
          setLocalMessages((prev) => {
            const last = prev[prev.length - 1];
            if (last && last.role === "assistant" && last.streaming) {
              return [...prev.slice(0, -1), { ...last, content: last.content + chunk }];
            }
            return [
              ...prev,
              {
                id: `asst-${ev.session_id}-${ev.seq}`,
                role: "assistant",
                content: chunk,
                timestamp: new Date().toISOString().slice(11, 19),
                streaming: true,
              },
            ];
          });
        } else if (ev.event_kind === "tool_call" && ev.payload["call"] && typeof ev.payload["call"] === "object") {
          const call = ev.payload["call"] as { call_id?: string; name?: string; arguments?: Record<string, unknown> };
          const toolName = call.name ?? "tool";
          const argsText = call.arguments ? JSON.stringify(call.arguments) : "{}";
          setLocalMessages((prev) => [
            ...prev,
            {
              id: `tool-${call.call_id ?? ev.seq}`,
              role: "tool",
              toolName,
              content: `${toolName}: ${argsText.slice(0, 280)}`,
              timestamp: new Date().toISOString().slice(11, 19),
            },
          ]);
        } else if (ev.event_kind === "approval_needed") {
          const approvalId = String(ev.payload["approval_id"] ?? `appr-${ev.seq}`);
          setLocalStatus("awaiting_approval");
          setLocalApprovals((prev) => {
            if (prev.some((a) => a.approvalId === approvalId)) return prev;
            return [
              ...prev,
              {
                approvalId,
                toolName: String(ev.payload["tool_name"] ?? "tool"),
                serverId: String(ev.payload["server_id"] ?? "silicokit_core"),
                riskLevel: (ev.payload["risk_level"] as ApprovalRiskLevel) ?? "local_write",
                summary: String(ev.payload["summary"] ?? "Tool execution requires approval"),
                argsRedacted: (ev.payload["args_redacted"] as Record<string, unknown>) ?? {},
              },
            ];
          });
        } else if (ev.event_kind === "usage" && ev.payload["usage"] && typeof ev.payload["usage"] === "object") {
          const usage = ev.payload["usage"] as AgentTokenUsage;
          setLocalMessages((prev) => {
            const last = prev[prev.length - 1];
            if (last && last.role === "assistant") {
              return [...prev.slice(0, -1), { ...last, usage }];
            }
            return prev;
          });
        } else if (ev.event_kind === "done") {
          const planPending = Boolean(ev.payload["plan_pending_approval"]);
          const wasCancelled = Boolean(ev.payload["cancelled"]);
          setLocalStatus("idle");
          setLocalMessages((prev) => {
            const last = prev[prev.length - 1];
            if (last && last.role === "assistant") {
              return [
                ...prev.slice(0, -1),
                {
                  ...last,
                  streaming: false,
                  planPendingApproval: planPending || last.planPendingApproval,
                  interrupted: wasCancelled || last.interrupted,
                },
              ];
            }
            return prev;
          });
          if (resolvedProjectId) {
            void refreshSessionsAndContext(resolvedProjectId);
          }
        } else if (ev.event_kind === "error") {
          const message = String(ev.payload["message"] ?? "Assistant turn failed.");
          const code = String(ev.payload["code"] ?? "AGENT_ERROR");
          const remediation =
            typeof ev.payload["remediation"] === "string" ? ev.payload["remediation"] : undefined;
          setLocalStatus("error");
          setLocalError({ code, message, remediation, recoverable: true });
          setLocalMessages((prev) =>
            prev.map((m) => (m.streaming ? { ...m, streaming: false } : m)),
          );
        }
      })
      .then((fn) => {
        if (!active) fn();
        else unlisten = fn;
      })
      .catch(() => {});

    return () => {
      active = false;
      if (unlisten) unlisten();
    };
  }, [visible, nativeBackend, resolvedProjectId, refreshSessionsAndContext]);

  // Auto-scroll transcript as new messages/deltas arrive
  const displayMessages = nativeBackend ? localMessages : messages;
  const displayApprovals = nativeBackend
    ? [...pendingApprovals, ...localApprovals.filter((la) => !pendingApprovals.some((pa) => pa.approvalId === la.approvalId))]
    : pendingApprovals;
  const effectiveStatus = nativeBackend
    ? displayApprovals.length > 0
      ? "awaiting_approval"
      : localStatus
    : sessionStatus;
  const effectiveError = nativeBackend ? localError ?? error ?? null : error ?? null;

  const lastMessageContent = displayMessages[displayMessages.length - 1]?.content;

  useEffect(() => {
    const el = transcriptRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
    }
  }, [displayMessages.length, lastMessageContent]);

  if (!visible) return null;

  const activeProvider = providers.find((p) => p.providerId === selectedProviderId);
  const compactStatus = formatProviderCompactStatus(activeProvider, offlineMode);
  const isStreaming = effectiveStatus === "streaming";
  const sendState = computeAgentSendState({
    draftText: draftMsg,
    isStreaming,
    offlineMode,
    activeProvider,
    selectedModelId,
    availableModelIds: providerModels.map((m) => m.modelId),
  });
  const activeSession = sessions.find((s) => s.id === activeSessionId);
  const supportsReasoning = Boolean(
    activeProvider?.providerId === "codex_cli" ||
      activeProvider?.providerId === "claude_code_cli" ||
      activeProvider?.providerId === "openai_api" ||
      activeProvider?.providerId === "anthropic_api" ||
      activeProvider?.providerId === "gemini_api",
  );

  const fallbackProviderId = (activeProvider?.providerId ??
    providers.find((p) => p.authStatus === "authenticated")?.providerId ??
    providers[0]?.providerId ??
    "local_openai_compat") as AgentProviderId;

  const handleNewSession = async () => {
    setSessionsOpen(false);
    setLocalError(null);
    setLocalMessages([]);
    setLocalApprovals([]);
    setLocalStatus("idle");
    if (!nativeBackend) {
      setActiveSessionId(null);
      return;
    }
    try {
      const pid = resolvedProjectId ?? (await agentHarnessIpc.ensureProjectId());
      setResolvedProjectId(pid);
      const created = await agentHarnessIpc.createSession(pid, {
        provider_id: fallbackProviderId,
        model_id: sendState.effectiveModelId ?? "cli-default",
        mode,
      });
      setActiveSessionId(created.id);
      await refreshSessionsAndContext(pid);
    } catch (err) {
      setLocalError({
        code: "SESSION_CREATE_FAILED",
        message: err instanceof Error ? err.message : String(err),
        recoverable: true,
      });
    }
  };

  const handleSwitchSession = async (sess: AgentSession) => {
    setSessionsOpen(false);
    setLocalError(null);
    setActiveSessionId(sess.id);
    onChangeMode(sess.mode);
    const matchingProvider = providers.find((p) => p.providerId === sess.provider_id);
    if (matchingProvider && matchingProvider.providerId !== selectedProviderId) {
      onSelectProvider(matchingProvider);
    }
    if (sess.model_id) {
      onSelectModel(sess.model_id);
    }
    if (nativeBackend && resolvedProjectId) {
      const msgs = await agentHarnessIpc.getSessionMessages(resolvedProjectId, sess.id).catch(() => []);
      setLocalMessages(msgs.map(persistedToUiMessage));
    }
  };

  const handleRenameSubmit = async (sessionId: string) => {
    const trimmed = renameDraft.trim();
    setRenamingSessionId(null);
    if (!trimmed || !nativeBackend || !resolvedProjectId) return;
    try {
      await agentHarnessIpc.renameSession(resolvedProjectId, sessionId, trimmed);
      await refreshSessionsAndContext(resolvedProjectId);
    } catch (err) {
      setLocalError({
        code: "SESSION_RENAME_FAILED",
        message: err instanceof Error ? err.message : String(err),
        recoverable: true,
      });
    }
  };

  const handleDeleteSession = async (sessionId: string) => {
    if (!nativeBackend || !resolvedProjectId) return;
    try {
      await agentHarnessIpc.deleteSession(resolvedProjectId, sessionId);
      if (activeSessionId === sessionId) {
        setActiveSessionId(null);
        setLocalMessages([]);
      }
      await refreshSessionsAndContext(resolvedProjectId);
    } catch (err) {
      setLocalError({
        code: "SESSION_DELETE_FAILED",
        message: err instanceof Error ? err.message : String(err),
        recoverable: true,
      });
    }
  };

  const dispatchPrompt = async (rawText: string, overrideMode?: AgentModeKind) => {
    const text = rawText.trim();
    if (!text) return;
    const effectiveMode = overrideMode ?? mode;
    setLastPrompt(text);
    setLocalError(null);

    if (!nativeBackend) {
      onSendMessage(text);
      return;
    }

    const userItem: AgentMessageItem = {
      id: `u-${Date.now()}`,
      role: "user",
      content: text,
      timestamp: new Date().toISOString().slice(11, 19),
      mode: effectiveMode,
    };
    setLocalMessages((prev) => [...prev, userItem]);
    setLocalStatus("streaming");

    try {
      const pid = resolvedProjectId ?? (await agentHarnessIpc.ensureProjectId());
      setResolvedProjectId(pid);
      let sid = activeSessionId;
      if (!sid) {
        const created = await agentHarnessIpc.createSession(pid, {
          provider_id: fallbackProviderId,
          model_id: sendState.effectiveModelId ?? "cli-default",
          mode: effectiveMode,
        });
        sid = created.id;
        setActiveSessionId(sid);
      }
      await agentHarnessIpc.sendMessage(pid, sid, text, {
        mode: effectiveMode,
        model_id: sendState.effectiveModelId,
        reasoning_effort: reasoningEffort,
      });
    } catch (err) {
      setLocalStatus("error");
      setLocalError({
        code: "AGENT_SEND_FAILED",
        message: err instanceof Error ? err.message : String(err),
        recoverable: true,
      });
    }
  };

  const handleSend = () => {
    if (!sendState.canSend) return;
    const text = draftMsg.trim();
    setDraftMsg("");
    void dispatchPrompt(text);
  };

  const handleStop = () => {
    if (nativeBackend && activeSessionId) {
      void agentHarnessIpc.interrupt(activeSessionId).catch(() => {});
    }
    setLocalStatus("idle");
    onInterrupt();
  };

  const handleModeChange = (nextMode: AgentModeKind) => {
    onChangeMode(nextMode);
    if (nativeBackend && resolvedProjectId && activeSessionId) {
      void agentHarnessIpc
        .updateSessionConfig(resolvedProjectId, activeSessionId, { mode: nextMode })
        .catch(() => {});
    }
  };

  const handleApprovePlan = () => {
    handleModeChange("agent");
    setLocalMessages((prev) =>
      prev.map((m) => (m.planPendingApproval ? { ...m, planPendingApproval: false } : m)),
    );
    void dispatchPrompt(
      "Plan approved by researcher. Proceed carefully in project-scoped Agent mode and request explicit approval before any file write or heavy scientific run.",
      "agent",
    );
  };

  const shortProviderLabel = activeProvider
    ? activeProvider.providerId === "codex_cli"
      ? "Codex CLI"
      : activeProvider.providerId === "claude_code_cli"
        ? "Claude CLI"
        : activeProvider.providerId === "gemini_cli"
          ? "Gemini CLI"
          : activeProvider.displayName.split(" ")[0]
    : "Provider";

  const shortModelLabel =
    sendState.effectiveModelId === "cli-default"
      ? "default"
      : sendState.effectiveModelId ?? "no model";

  const projectRootDisplay = workspaceCtx?.project_root ?? activeProjectRoot ?? null;
  const enabledMcpCount = workspaceCtx?.mcp_servers.filter((m) => m.enabled).length ?? 0;

  return (
    <aside
      aria-label="Optional reasoning assistant pane"
      style={{
        display: "flex",
        flexDirection: "column",
        height: "100%",
        minHeight: 0,
        position: "relative",
        borderLeft: "1px solid var(--sk-border-default)",
        backgroundColor: "var(--sk-bg-sidebar)",
        fontFamily: "var(--sk-font-sans)",
        overflow: "hidden",
      }}
    >
      {/* Compact Top Bar (~36px) */}
      <div
        data-picker-kind="agent_provider"
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: "4px",
          padding: "6px 8px",
          borderBottom: "1px solid var(--sk-border-subtle)",
          backgroundColor: "var(--sk-bg-surface)",
          flexShrink: 0,
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: "4px", minWidth: 0, flex: 1 }}>
          <Bot size={14} aria-hidden="true" style={{ color: "var(--sk-accent-text)", flexShrink: 0 }} />
          <button
            type="button"
            onClick={() => {
              setSessionsOpen((v) => !v);
              setSettingsOpen(false);
            }}
            title="Switch, rename, or delete saved assistant sessions"
            aria-expanded={sessionsOpen}
            className="sk-focusable"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: "4px",
              minWidth: 0,
              maxWidth: "150px",
              height: "24px",
              padding: "0 6px",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid transparent",
              backgroundColor: sessionsOpen ? "var(--sk-bg-selected)" : "transparent",
              color: "var(--sk-text-primary)",
              fontSize: "var(--sk-text-xs)",
              fontWeight: 600,
              cursor: "pointer",
            }}
          >
            <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
              {activeSession?.title ?? "Assistant"}
            </span>
            <ChevronDown size={11} aria-hidden="true" style={{ flexShrink: 0, color: "var(--sk-text-muted)" }} />
          </button>
          <button
            type="button"
            onClick={() => void handleNewSession()}
            title="New conversation"
            aria-label="New conversation"
            className="sk-focusable"
            style={{ ...buttonStyle("default"), height: "22px", width: "22px", padding: 0, justifyContent: "center" }}
          >
            <Plus size={12} aria-hidden="true" />
          </button>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: "4px", flexShrink: 0 }}>
          <button
            type="button"
            onClick={() => {
              setSettingsOpen((v) => !v);
              setSessionsOpen(false);
            }}
            aria-expanded={settingsOpen}
            aria-label="Assistant provider and model settings"
            title={`${activeProvider?.displayName ?? "No provider"} · ${shortModelLabel} · ${compactStatus.label}${activeProvider?.note ? ` (${activeProvider.note})` : ""}`}
            className="sk-focusable"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: "5px",
              height: "22px",
              padding: "0 7px",
              borderRadius: "var(--sk-radius-xs)",
              border: `1px solid ${settingsOpen ? "var(--sk-border-selected)" : "var(--sk-border-default)"}`,
              backgroundColor: settingsOpen ? "var(--sk-bg-selected)" : "var(--sk-bg-surface-subtle)",
              color: "var(--sk-text-primary)",
              fontSize: "var(--sk-text-2xs)",
              cursor: "pointer",
              maxWidth: "155px",
            }}
          >
            <span
              aria-hidden="true"
              style={{
                width: "6px",
                height: "6px",
                borderRadius: "50%",
                flexShrink: 0,
                backgroundColor: compactStatus.ready ? "var(--sk-accent-text)" : "var(--sk-status-warn, #d97706)",
              }}
            />
            <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
              {shortProviderLabel} · {shortModelLabel}
            </span>
            <Settings2 size={11} aria-hidden="true" style={{ flexShrink: 0, color: "var(--sk-text-muted)" }} />
          </button>

          <button
            type="button"
            onClick={onSwitchToManual}
            title="Switch to Manual Mode (no LLM required)"
            className="sk-focusable"
            style={{ ...buttonStyle("default"), height: "22px", padding: "0 6px", fontSize: "var(--sk-text-2xs)" }}
          >
            Switch to Manual
          </button>
          <button
            type="button"
            onClick={onHidePane}
            aria-label="Hide assistant pane"
            title="Hide assistant pane"
            className="sk-focusable"
            style={{ ...buttonStyle("default"), height: "22px", width: "22px", padding: 0, justifyContent: "center" }}
          >
            <PanelRightClose size={12} aria-hidden="true" />
          </button>
        </div>
      </div>

      {/* Collapsible Provider / Model / Reasoning Settings Popover */}
      {settingsOpen && (
        <div
          role="dialog"
          aria-label="Assistant provider settings"
          style={{
            padding: "8px",
            borderBottom: "1px solid var(--sk-border-default)",
            backgroundColor: "var(--sk-bg-canvas)",
            display: "flex",
            flexDirection: "column",
            gap: "6px",
            flexShrink: 0,
          }}
        >
          <AgentProviderPicker
            compact
            providers={providers}
            models={models}
            selectedProviderId={selectedProviderId}
            selectedModelId={sendState.effectiveModelId}
            reasoningEffort={reasoningEffort}
            offlineMode={offlineMode}
            onSelectProvider={(p) => {
              onSelectProvider(p);
              // Changing provider starts a clean session thread
              setActiveSessionId(null);
              setLocalMessages([]);
              setLocalApprovals([]);
              setLocalError(null);
              setLocalStatus("idle");
            }}
            onSelectModel={(m) => {
              onSelectModel(m);
              if (nativeBackend && resolvedProjectId && activeSessionId) {
                void agentHarnessIpc
                  .updateSessionConfig(resolvedProjectId, activeSessionId, { model_id: m })
                  .catch(() => {});
              }
            }}
            onSelectReasoningEffort={(eff) => {
              setReasoningEffort(eff);
              if (nativeBackend && resolvedProjectId && activeSessionId) {
                void agentHarnessIpc
                  .updateSessionConfig(resolvedProjectId, activeSessionId, { reasoning_effort: eff })
                  .catch(() => {});
              }
            }}
            onRefreshModels={onRefreshModels}
          />
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: "6px",
              fontSize: "var(--sk-text-2xs)",
              color: "var(--sk-text-muted)",
              padding: "0 2px",
            }}
          >
            <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
              Project: {workspaceCtx?.project_name ?? activeProjectName ?? "Assistant Workspace"} ·{" "}
              {workspaceCtx?.installed_models.length ?? 0} models · {enabledMcpCount} MCP enabled
            </span>
            <button
              type="button"
              onClick={() => setSettingsOpen(false)}
              className="sk-focusable"
              style={{
                border: "none",
                background: "transparent",
                color: "var(--sk-accent-text)",
                fontSize: "var(--sk-text-2xs)",
                cursor: "pointer",
                padding: "0 4px",
              }}
            >
              Done
            </button>
          </div>
        </div>
      )}

      {/* Collapsible Persistent Sessions Drawer */}
      {sessionsOpen && (
        <div
          role="region"
          aria-label="Saved assistant conversations"
          style={{
            padding: "8px",
            borderBottom: "1px solid var(--sk-border-default)",
            backgroundColor: "var(--sk-bg-canvas)",
            display: "flex",
            flexDirection: "column",
            gap: "6px",
            maxHeight: "220px",
            overflowY: "auto",
            flexShrink: 0,
          }}
        >
          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
            <span
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: "4px",
                fontSize: "var(--sk-text-2xs)",
                fontWeight: 600,
                color: "var(--sk-text-secondary)",
              }}
            >
              <History size={11} aria-hidden="true" />
              Conversations ({sessions.length})
            </span>
            <button
              type="button"
              onClick={() => void handleNewSession()}
              className="sk-focusable"
              style={{ ...buttonStyle("default"), height: "20px", padding: "0 6px", fontSize: "var(--sk-text-2xs)" }}
            >
              <Plus size={10} aria-hidden="true" />
              New
            </button>
          </div>
          {sessions.length === 0 ? (
            <div style={{ fontSize: "var(--sk-text-2xs)", color: "var(--sk-text-muted)", padding: "4px 2px" }}>
              No saved conversations yet. Send a message to create one automatically.
            </div>
          ) : (
            sessions.map((sess) => {
              const isCurrent = sess.id === activeSessionId;
              const isRenaming = renamingSessionId === sess.id;
              return (
                <div
                  key={sess.id}
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: "4px",
                    padding: "4px 6px",
                    borderRadius: "var(--sk-radius-xs)",
                    border: `1px solid ${isCurrent ? "var(--sk-border-selected)" : "var(--sk-border-subtle)"}`,
                    backgroundColor: isCurrent ? "var(--sk-bg-selected)" : "var(--sk-bg-surface)",
                  }}
                >
                  {isRenaming ? (
                    <input
                      type="text"
                      aria-label="Rename conversation"
                      value={renameDraft}
                      onChange={(e) => setRenameDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") void handleRenameSubmit(sess.id);
                        if (e.key === "Escape") setRenamingSessionId(null);
                      }}
                      autoFocus
                      style={{
                        flex: 1,
                        minWidth: 0,
                        height: "20px",
                        padding: "0 4px",
                        fontSize: "var(--sk-text-2xs)",
                        border: "1px solid var(--sk-border-selected)",
                        borderRadius: "var(--sk-radius-xs)",
                        backgroundColor: "var(--sk-bg-surface)",
                        color: "var(--sk-text-primary)",
                      }}
                    />
                  ) : (
                    <button
                      type="button"
                      onClick={() => void handleSwitchSession(sess)}
                      style={{
                        flex: 1,
                        minWidth: 0,
                        textAlign: "left",
                        border: "none",
                        background: "transparent",
                        color: "var(--sk-text-primary)",
                        fontSize: "var(--sk-text-2xs)",
                        cursor: "pointer",
                        overflow: "hidden",
                        textOverflow: "ellipsis",
                        whiteSpace: "nowrap",
                        padding: 0,
                      }}
                    >
                      <strong>{sess.title}</strong>
                      <span style={{ color: "var(--sk-text-muted)", marginLeft: "6px" }}>
                        {sess.mode} · {sess.external_thread_id ? "resumable" : "new"}
                      </span>
                    </button>
                  )}
                  {isRenaming ? (
                    <button
                      type="button"
                      aria-label="Save conversation name"
                      onClick={() => void handleRenameSubmit(sess.id)}
                      style={{ border: "none", background: "transparent", cursor: "pointer", color: "var(--sk-accent-text)", padding: "2px" }}
                    >
                      <Check size={11} aria-hidden="true" />
                    </button>
                  ) : (
                    <button
                      type="button"
                      aria-label={`Rename ${sess.title}`}
                      title="Rename conversation"
                      onClick={() => {
                        setRenamingSessionId(sess.id);
                        setRenameDraft(sess.title);
                      }}
                      style={{ border: "none", background: "transparent", cursor: "pointer", color: "var(--sk-text-muted)", padding: "2px" }}
                    >
                      <Pencil size={11} aria-hidden="true" />
                    </button>
                  )}
                  <button
                    type="button"
                    aria-label={`Delete ${sess.title}`}
                    title="Delete conversation"
                    onClick={() => void handleDeleteSession(sess.id)}
                    style={{ border: "none", background: "transparent", cursor: "pointer", color: "var(--sk-text-muted)", padding: "2px" }}
                  >
                    <Trash2 size={11} aria-hidden="true" />
                  </button>
                </div>
              );
            })
          )}
        </div>
      )}

      {/* Recoverable Error Banner with Retry */}
      {effectiveError && (
        <div
          style={{
            padding: "6px 8px",
            borderBottom: "1px solid var(--sk-border-subtle)",
            backgroundColor: "var(--sk-bg-surface)",
            display: "flex",
            flexDirection: "column",
            gap: "6px",
            flexShrink: 0,
          }}
        >
          <ScreenErrorRegion error={effectiveError} />
          <div style={{ display: "flex", gap: "6px", justifyContent: "flex-end" }}>
            {lastPrompt && (
              <button
                type="button"
                onClick={() => void dispatchPrompt(lastPrompt)}
                className="sk-focusable"
                style={{ ...buttonStyle("default"), height: "22px", padding: "0 8px", fontSize: "var(--sk-text-2xs)" }}
              >
                <RotateCcw size={10} aria-hidden="true" />
                Retry
              </button>
            )}
            <button
              type="button"
              onClick={() => setLocalError(null)}
              className="sk-focusable"
              style={{ ...buttonStyle("default"), height: "22px", padding: "0 6px", fontSize: "var(--sk-text-2xs)" }}
            >
              <X size={10} aria-hidden="true" />
              Dismiss
            </button>
          </div>
        </div>
      )}

      {/* Primary Scrollable Chat Transcript (85%+ of panel height!) */}
      <div
        ref={transcriptRef}
        role="log"
        aria-live="polite"
        aria-label="Assistant conversation transcript"
        style={{
          flex: 1,
          minHeight: 0,
          overflowY: "auto",
          padding: "10px",
          display: "flex",
          flexDirection: "column",
          gap: "8px",
        }}
      >
        {displayMessages.length === 0 ? (
          <div style={{ margin: "auto 0" }}>
            <EmptyState
              title="Ready to assist"
              description={
                compactStatus.ready
                  ? `${activeProvider?.displayName ?? "Assistant"} (${compactStatus.label}) · ${MODE_META[mode].hint}`
                  : "Open settings above to select an authenticated CLI or API provider. Manual workflows never require an LLM."
              }
            />
          </div>
        ) : (
          displayMessages.map((msg) => {
            if (msg.role === "tool") {
              return (
                <div
                  key={msg.id}
                  style={{
                    padding: "5px 8px",
                    borderRadius: "var(--sk-radius-xs)",
                    border: "1px solid var(--sk-border-subtle)",
                    backgroundColor: "var(--sk-bg-surface-subtle)",
                    fontSize: "var(--sk-text-2xs)",
                    color: "var(--sk-text-secondary)",
                    fontFamily: "var(--sk-font-mono)",
                    display: "flex",
                    alignItems: "flex-start",
                    gap: "6px",
                  }}
                >
                  <Wrench size={11} aria-hidden="true" style={{ marginTop: "2px", flexShrink: 0 }} />
                  <span style={{ whiteSpace: "pre-wrap", wordBreak: "break-word" }}>{msg.content}</span>
                </div>
              );
            }

            const isUser = msg.role === "user";
            return (
              <div
                key={msg.id}
                style={{
                  display: "flex",
                  flexDirection: "column",
                  gap: "4px",
                  padding: "8px 10px",
                  borderRadius: "var(--sk-radius-md)",
                  border: `1px solid ${isUser ? "var(--sk-border-selected)" : "var(--sk-border-subtle)"}`,
                  backgroundColor: isUser ? "var(--sk-bg-selected)" : "var(--sk-bg-surface)",
                  fontSize: "var(--sk-text-xs)",
                }}
              >
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: "6px",
                    color: "var(--sk-text-muted)",
                    fontSize: "var(--sk-text-2xs)",
                  }}
                >
                  <span style={{ display: "inline-flex", alignItems: "center", gap: "5px", fontWeight: 600 }}>
                    <span style={{ textTransform: "capitalize", color: "var(--sk-text-secondary)" }}>
                      {isUser ? "You" : "Assistant"}
                    </span>
                    {msg.mode && (
                      <span
                        className="sk-mono"
                        style={{
                          padding: "0 4px",
                          borderRadius: "3px",
                          border: "1px solid var(--sk-border-subtle)",
                          textTransform: "uppercase",
                        }}
                      >
                        {msg.mode}
                      </span>
                    )}
                    {msg.streaming && <StatusBadge compact status="running" label="streaming" />}
                    {msg.interrupted && <StatusBadge compact status="stale" label="stopped" />}
                  </span>
                  <span className="sk-mono">
                    {msg.usage?.total_tokens != null ? `${msg.usage.total_tokens} tok · ` : ""}
                    {msg.timestamp}
                  </span>
                </div>

                <div
                  style={{
                    whiteSpace: "pre-wrap",
                    wordBreak: "break-word",
                    color: "var(--sk-text-primary)",
                    lineHeight: 1.5,
                  }}
                >
                  {msg.content}
                </div>

                {msg.diffPreview && (
                  <pre
                    style={{
                      margin: "4px 0 0 0",
                      padding: "6px",
                      borderRadius: "var(--sk-radius-xs)",
                      backgroundColor: "var(--sk-bg-canvas)",
                      color: "var(--sk-text-primary)",
                      fontFamily: "var(--sk-font-mono)",
                      fontSize: "var(--sk-text-2xs)",
                      overflowX: "auto",
                    }}
                  >
                    {msg.diffPreview}
                  </pre>
                )}

                {msg.citations && msg.citations.length > 0 && (
                  <div className="sk-mono" style={{ color: "var(--sk-accent-text)", fontSize: "var(--sk-text-2xs)" }}>
                    Artifact refs: {msg.citations.join(", ")}
                  </div>
                )}

                {msg.planPendingApproval && !isStreaming && (
                  <div
                    style={{
                      marginTop: "6px",
                      paddingTop: "6px",
                      borderTop: "1px solid var(--sk-border-subtle)",
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: "6px",
                    }}
                  >
                    <span style={{ fontSize: "var(--sk-text-2xs)", color: "var(--sk-text-secondary)" }}>
                      Plan mode (read-only) — approve to execute in Agent mode:
                    </span>
                    <button
                      type="button"
                      onClick={handleApprovePlan}
                      className="sk-focusable"
                      style={{ ...buttonStyle("primary"), height: "22px", padding: "0 8px", fontSize: "var(--sk-text-2xs)" }}
                    >
                      <Play size={10} aria-hidden="true" />
                      Approve &amp; Execute
                    </button>
                  </div>
                )}
              </div>
            );
          })
        )}

        {/* Pending Rust-Enforced Tool Approvals */}
        {displayApprovals.length > 0 && (
          <div style={{ display: "flex", flexDirection: "column", gap: "6px", marginTop: "4px" }}>
            <div
              style={{
                display: "flex",
                alignItems: "center",
                gap: "4px",
                fontSize: "var(--sk-text-2xs)",
                fontWeight: 600,
                color: "var(--sk-text-secondary)",
              }}
            >
              <ShieldAlert size={12} aria-hidden="true" />
              Pending Tool Approvals ({displayApprovals.length})
            </div>
            {displayApprovals.map((appr) => (
              <ApprovalCard
                key={appr.approvalId}
                approvalId={appr.approvalId}
                toolName={appr.toolName}
                serverId={appr.serverId}
                riskLevel={appr.riskLevel}
                summary={appr.summary}
                argsRedacted={appr.argsRedacted}
                egressPreview={appr.egressPreview}
                onApprove={(id, justification) => {
                  setLocalApprovals((prev) => prev.filter((a) => a.approvalId !== id));
                  onApproveTool(id, justification);
                }}
                onDeny={(id, justification) => {
                  setLocalApprovals((prev) => prev.filter((a) => a.approvalId !== id));
                  onDenyTool(id, justification);
                }}
              />
            ))}
          </div>
        )}
      </div>

      {/* Compact Composer + Inline Mode / Effort Strip */}
      <div
        style={{
          padding: "8px",
          borderTop: "1px solid var(--sk-border-default)",
          backgroundColor: "var(--sk-bg-surface)",
          display: "flex",
          flexDirection: "column",
          gap: "6px",
          flexShrink: 0,
        }}
      >
        {/* Slim Mode + Reasoning Effort + Context Strip */}
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "6px" }}>
          <div
            role="radiogroup"
            aria-label="Agent mode"
            style={{
              display: "inline-flex",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              overflow: "hidden",
              backgroundColor: "var(--sk-bg-surface-subtle)",
            }}
          >
            {(["ask", "plan", "agent"] as const).map((m) => (
              <button
                key={m}
                type="button"
                role="radio"
                aria-checked={mode === m}
                title={MODE_META[m].hint}
                onClick={() => handleModeChange(m)}
                className="sk-focusable"
                style={{
                  height: "20px",
                  padding: "0 8px",
                  border: "none",
                  borderRight: m !== "agent" ? "1px solid var(--sk-border-subtle)" : "none",
                  backgroundColor: mode === m ? "var(--sk-bg-selected)" : "transparent",
                  color: mode === m ? "var(--sk-text-primary)" : "var(--sk-text-secondary)",
                  fontSize: "var(--sk-text-2xs)",
                  fontWeight: mode === m ? 600 : 400,
                  cursor: "pointer",
                }}
              >
                {MODE_META[m].label}
              </button>
            ))}
          </div>

          <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
            {supportsReasoning && (
              <select
                aria-label="Reasoning effort quick selector"
                title="Reasoning effort for active provider"
                value={reasoningEffort}
                onChange={(e) => {
                  const eff = e.target.value as ReasoningEffortLevel;
                  setReasoningEffort(eff);
                  if (nativeBackend && resolvedProjectId && activeSessionId) {
                    void agentHarnessIpc
                      .updateSessionConfig(resolvedProjectId, activeSessionId, { reasoning_effort: eff })
                      .catch(() => {});
                  }
                }}
                className="sk-focusable"
                style={{
                  height: "20px",
                  padding: "0 4px",
                  borderRadius: "var(--sk-radius-xs)",
                  border: "1px solid var(--sk-border-subtle)",
                  backgroundColor: "var(--sk-bg-surface-subtle)",
                  color: "var(--sk-text-secondary)",
                  fontSize: "var(--sk-text-2xs)",
                }}
              >
                {REASONING_SHORT.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    Effort: {opt.label}
                  </option>
                ))}
              </select>
            )}
            <span
              title={
                projectRootDisplay
                  ? `Workspace: ${projectRootDisplay} · ${workspaceCtx?.installed_models.length ?? 0} installed models · ${enabledMcpCount} MCP enabled`
                  : "Assistant runs scoped to your active project workspace. Never required for manual runs."
              }
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: "3px",
                fontSize: "var(--sk-text-2xs)",
                color: "var(--sk-text-muted)",
                cursor: "help",
              }}
            >
              <Info size={11} aria-hidden="true" />
              {compactStatus.label}
            </span>
          </div>
        </div>

        {/* Multi-line Composer (`Enter` sends, `Shift+Enter` newline) */}
        <div style={{ display: "flex", alignItems: "flex-end", gap: "6px" }}>
          <textarea
            aria-label="Assistant prompt input"
            rows={2}
            value={draftMsg}
            onChange={(e) => setDraftMsg(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                handleSend();
              }
            }}
            placeholder={
              mode === "ask"
                ? "Ask a question (Enter to send, Shift+Enter newline)…"
                : mode === "plan"
                  ? "Describe a research goal to draft an approval-gated plan…"
                  : "Ask Agent to inspect or draft an experiment in this project…"
            }
            className="sk-focusable"
            style={{
              flex: 1,
              minHeight: "48px",
              maxHeight: "140px",
              resize: "vertical",
              padding: "6px 8px",
              borderRadius: "var(--sk-radius-sm)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-canvas)",
              color: "var(--sk-text-primary)",
              fontFamily: "var(--sk-font-sans)",
              fontSize: "var(--sk-text-xs)",
              lineHeight: 1.4,
            }}
          />
          {isStreaming ? (
            <button
              type="button"
              onClick={handleStop}
              title="Stop streaming and interrupt active assistant turn"
              className="sk-focusable"
              style={{ ...buttonStyle("danger"), height: "30px", padding: "0 10px", flexShrink: 0 }}
            >
              <Square size={11} aria-hidden="true" />
              Stop
            </button>
          ) : (
            <button
              type="button"
              disabled={!sendState.canSend}
              title={sendState.disabledReason ?? "Send message (Enter)"}
              onClick={handleSend}
              className="sk-focusable"
              style={{
                ...buttonStyle("primary", !sendState.canSend),
                height: "30px",
                padding: "0 10px",
                flexShrink: 0,
              }}
            >
              <Send size={11} aria-hidden="true" />
              Send
            </button>
          )}
        </div>
      </div>
    </aside>
  );
}
