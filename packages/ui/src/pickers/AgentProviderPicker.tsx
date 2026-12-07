import { useState } from "react";
import type { CSSProperties } from "react";
import { CheckCircle2, Info, RefreshCw, ShieldCheck, Terminal, WifiOff } from "lucide-react";
import type { AgentModelItem, AgentProviderItem } from "./types.js";

export type ReasoningEffortLevel = "default" | "low" | "medium" | "high" | "xhigh";

export const REASONING_EFFORT_OPTIONS: readonly { value: ReasoningEffortLevel; label: string }[] = [
  { value: "default", label: "CLI / Model Default" },
  { value: "low", label: "Low (Fast)" },
  { value: "medium", label: "Medium (Balanced)" },
  { value: "high", label: "High (Thorough)" },
  { value: "xhigh", label: "Extra High" },
];

export interface AgentProviderPickerProps {
  providers: readonly AgentProviderItem[];
  models: readonly AgentModelItem[];
  selectedProviderId?: AgentProviderItem["providerId"];
  selectedModelId?: string;
  reasoningEffort?: ReasoningEffortLevel;
  offlineMode?: boolean;
  compact?: boolean;
  onSelectProvider: (provider: AgentProviderItem) => void;
  onSelectModel: (modelId: string) => void;
  onSelectReasoningEffort?: (effort: ReasoningEffortLevel) => void;
  onRefreshModels?: (providerId: AgentProviderItem["providerId"]) => void;
  className?: string;
  style?: CSSProperties;
}

export function formatProviderReadinessLabel(
  provider: AgentProviderItem,
  offlineMode: boolean,
): { label: string; ready: boolean; tone: "ok" | "warn" | "muted" } {
  const isLocal = provider.transportKind === "local_endpoint";
  if (offlineMode && !isLocal) {
    return { label: "Offline blocked", ready: false, tone: "muted" };
  }
  if (provider.authStatus === "cli_missing") {
    return { label: "CLI not installed", ready: false, tone: "muted" };
  }
  if (provider.authStatus === "offline_blocked") {
    return { label: "Offline blocked", ready: false, tone: "muted" };
  }
  if (provider.authStatus === "authenticated") {
    if (provider.transportKind === "authenticated_cli") {
      return {
        label: provider.verificationStatus === "live_verified" ? "Authenticated · CLI Verified" : "Ready (CLI-managed)",
        ready: true,
        tone: "ok",
      };
    }
    if (isLocal) {
      return { label: "Local endpoint ready", ready: true, tone: "ok" };
    }
    return {
      label: provider.verificationStatus === "live_verified" ? "Live verified" : "Ready (API key configured)",
      ready: true,
      tone: "ok",
    };
  }
  const cliLoginHint =
    provider.providerId === "codex_cli"
      ? "Sign in via CLI (`codex login`)"
      : provider.providerId === "claude_code_cli"
        ? "Sign in via CLI (`claude auth login`)"
        : "Sign in via official CLI";
  return {
    label:
      provider.transportKind === "authenticated_cli"
        ? cliLoginHint
        : "No credentials configured",
    ready: false,
    tone: "warn",
  };
}

/**
 * Reasoning Agent Provider & Model Picker (strictly isolated to the optional assistant pane —
 * NEVER combined with the ScientificModelPicker!).
 * Shows discovered CLI/API providers, honest auth & CLI verification status, model & reasoning
 * effort selectors, and known capability flags.
 */
export function AgentProviderPicker({
  providers,
  models,
  selectedProviderId,
  selectedModelId,
  reasoningEffort = "default",
  offlineMode = false,
  compact = false,
  onSelectProvider,
  onSelectModel,
  onSelectReasoningEffort,
  onRefreshModels,
  className,
  style,
}: AgentProviderPickerProps) {
  const [customModelId, setCustomModelId] = useState("");
  const activeProvider = providers.find((p) => p.providerId === selectedProviderId);
  const providerModels = models.filter((m) => m.providerId === selectedProviderId);
  const effectiveModelId =
    selectedModelId ??
    providerModels[0]?.modelId ??
    (activeProvider?.transportKind === "authenticated_cli" ? "cli-default" : "");
  const selectedModel = providerModels.find((m) => m.modelId === effectiveModelId) ?? providerModels[0];
  const readiness = activeProvider ? formatProviderReadinessLabel(activeProvider, offlineMode) : null;
  const supportsReasoning = Boolean(
    selectedModel?.capabilities?.reasoningConfig ??
      (activeProvider?.providerId === "codex_cli" ||
        activeProvider?.providerId === "claude_code_cli" ||
        activeProvider?.providerId === "openai_api" ||
        activeProvider?.providerId === "anthropic_api" ||
        activeProvider?.providerId === "gemini_api"),
  );
  const allowCustomModel = Boolean(
    activeProvider &&
      (activeProvider.supportsCustomModelId || activeProvider.transportKind === "authenticated_cli"),
  );

  return (
    <section
      aria-label="Reasoning agent provider picker"
      data-picker-kind="agent_provider"
      className={className}
      style={{
        display: "flex",
        flexDirection: "column",
        gap: compact ? "8px" : "10px",
        padding: compact ? "10px" : "12px",
        borderRadius: "var(--sk-radius-md)",
        border: "1px solid var(--sk-border-default)",
        backgroundColor: "var(--sk-bg-surface)",
        fontFamily: "var(--sk-font-sans)",
        ...style,
      }}
    >
      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "6px" }}>
        <div style={{ display: "inline-flex", alignItems: "center", gap: "5px", minWidth: 0 }}>
          <span style={{ fontSize: "var(--sk-text-xs)", fontWeight: 600, color: "var(--sk-text-primary)" }}>
            Reasoning Provider
          </span>
          <span
            title="For assistant chat only — separate from scientific models. Changing provider starts a new thread."
            aria-label="For assistant chat only — separate from scientific models."
            style={{
              display: "inline-flex",
              alignItems: "center",
              color: "var(--sk-text-muted)",
              cursor: "help",
            }}
          >
            <Info size={12} aria-hidden="true" />
          </span>
        </div>
        {activeProvider && onRefreshModels && (
          <button
            type="button"
            onClick={() => onRefreshModels(activeProvider.providerId)}
            disabled={offlineMode && activeProvider.transportKind !== "local_endpoint"}
            className="sk-focusable"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: "4px",
              height: "22px",
              padding: "0 7px",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-secondary)",
              fontSize: "var(--sk-text-2xs)",
              cursor: "pointer",
            }}
          >
            <RefreshCw size={10} aria-hidden="true" />
            Refresh
          </button>
        )}
      </div>

      {/* Step 1: Provider selector */}
      <div style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
        <label htmlFor="sk-agent-provider-select" style={{ fontSize: "var(--sk-text-2xs)", fontWeight: 500, color: "var(--sk-text-secondary)" }}>
          Provider
        </label>
        <select
          id="sk-agent-provider-select"
          aria-label="Reasoning agent provider"
          value={selectedProviderId ?? ""}
          onChange={(e) => {
            const p = providers.find((item) => item.providerId === e.target.value);
            if (p) onSelectProvider(p);
          }}
          className="sk-focusable"
          style={{
            height: "26px",
            padding: "0 8px",
            borderRadius: "var(--sk-radius-sm)",
            border: "1px solid var(--sk-border-default)",
            backgroundColor: "var(--sk-bg-surface)",
            color: "var(--sk-text-primary)",
            fontSize: "var(--sk-text-xs)",
          }}
        >
          <option value="" disabled>
            Select a reasoning provider…
          </option>
          {providers.map((p) => {
            const isLocal = p.transportKind === "local_endpoint";
            const blocked = offlineMode && !isLocal;
            const st = formatProviderReadinessLabel(p, offlineMode);
            return (
              <option key={p.providerId} value={p.providerId} disabled={blocked || p.authStatus === "cli_missing"}>
                {p.displayName} ({st.label})
              </option>
            );
          })}
        </select>

        {activeProvider && readiness && (
          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: "6px",
              flexWrap: "wrap",
              fontSize: "var(--sk-text-2xs)",
              color: readiness.tone === "ok" ? "var(--sk-accent-text)" : "var(--sk-text-secondary)",
            }}
          >
            <span style={{ display: "inline-flex", alignItems: "center", gap: "4px" }}>
              {readiness.ready ? (
                <CheckCircle2 size={11} aria-hidden="true" />
              ) : activeProvider.transportKind === "authenticated_cli" ? (
                <Terminal size={11} aria-hidden="true" />
              ) : offlineMode && activeProvider.transportKind !== "local_endpoint" ? (
                <WifiOff size={11} aria-hidden="true" />
              ) : (
                <ShieldCheck size={11} aria-hidden="true" />
              )}
              <strong>{readiness.label}</strong>
            </span>
            {activeProvider.note && (
              <span
                title={activeProvider.note}
                style={{
                  color: "var(--sk-text-muted)",
                  overflow: "hidden",
                  textOverflow: "ellipsis",
                  whiteSpace: "nowrap",
                  maxWidth: "100%",
                }}
              >
                · {activeProvider.note}
              </span>
            )}
          </div>
        )}
      </div>

      {/* Step 2: Model selector */}
      {activeProvider && (
        <div style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
          <label htmlFor="sk-agent-model-select" style={{ fontSize: "var(--sk-text-2xs)", fontWeight: 500, color: "var(--sk-text-secondary)" }}>
            Model
          </label>
          <select
            id="sk-agent-model-select"
            aria-label="Reasoning agent model"
            value={effectiveModelId}
            onChange={(e) => onSelectModel(e.target.value)}
            disabled={providerModels.length === 0 && activeProvider.transportKind !== "authenticated_cli"}
            className="sk-focusable"
            style={{
              height: "26px",
              padding: "0 8px",
              borderRadius: "var(--sk-radius-sm)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-primary)",
              fontSize: "var(--sk-text-xs)",
            }}
          >
            {providerModels.length === 0 ? (
              activeProvider.transportKind === "authenticated_cli" ? (
                <option value="cli-default">CLI-Managed Default (cli-default)</option>
              ) : (
                <option value="">No models discovered — configure credentials or refresh</option>
              )
            ) : (
              providerModels.map((m) => (
                <option key={m.modelId} value={m.modelId}>
                  {m.displayName} ({m.modelId})
                </option>
              ))
            )}
            {effectiveModelId &&
              providerModels.length > 0 &&
              !providerModels.some((m) => m.modelId === effectiveModelId) && (
                <option value={effectiveModelId}>{effectiveModelId} (custom)</option>
              )}
          </select>

          {allowCustomModel && (
            <div style={{ display: "flex", gap: "4px", marginTop: "2px" }}>
              <input
                type="text"
                aria-label="Custom model identifier"
                value={customModelId}
                onChange={(e) => setCustomModelId(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && customModelId.trim()) {
                    e.preventDefault();
                    onSelectModel(customModelId.trim());
                    setCustomModelId("");
                  }
                }}
                placeholder="Override model ID (e.g. o3)…"
                className="sk-focusable"
                style={{
                  flex: 1,
                  height: "24px",
                  padding: "0 6px",
                  borderRadius: "var(--sk-radius-xs)",
                  border: "1px solid var(--sk-border-default)",
                  backgroundColor: "var(--sk-bg-surface)",
                  color: "var(--sk-text-primary)",
                  fontFamily: "var(--sk-font-mono)",
                  fontSize: "var(--sk-text-2xs)",
                }}
              />
              <button
                type="button"
                disabled={!customModelId.trim()}
                onClick={() => {
                  onSelectModel(customModelId.trim());
                  setCustomModelId("");
                }}
                className="sk-focusable"
                style={{
                  height: "24px",
                  padding: "0 8px",
                  borderRadius: "var(--sk-radius-xs)",
                  border: "1px solid var(--sk-border-default)",
                  backgroundColor: "var(--sk-bg-surface)",
                  color: "var(--sk-text-primary)",
                  fontSize: "var(--sk-text-2xs)",
                  cursor: customModelId.trim() ? "pointer" : "not-allowed",
                }}
              >
                Use
              </button>
            </div>
          )}

          {/* Step 3: Reasoning effort selector (only when supported by provider/CLI) */}
          {supportsReasoning && onSelectReasoningEffort && (
            <div style={{ display: "flex", flexDirection: "column", gap: "3px", marginTop: "4px" }}>
              <label
                htmlFor="sk-agent-reasoning-select"
                style={{ fontSize: "var(--sk-text-2xs)", fontWeight: 500, color: "var(--sk-text-secondary)" }}
              >
                Reasoning Effort
              </label>
              <select
                id="sk-agent-reasoning-select"
                aria-label="Reasoning effort"
                value={reasoningEffort}
                onChange={(e) => onSelectReasoningEffort(e.target.value as ReasoningEffortLevel)}
                className="sk-focusable"
                style={{
                  height: "26px",
                  padding: "0 8px",
                  borderRadius: "var(--sk-radius-sm)",
                  border: "1px solid var(--sk-border-default)",
                  backgroundColor: "var(--sk-bg-surface)",
                  color: "var(--sk-text-primary)",
                  fontSize: "var(--sk-text-xs)",
                }}
              >
                {REASONING_EFFORT_OPTIONS.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label}
                  </option>
                ))}
              </select>
            </div>
          )}

          {!compact && selectedModel?.capabilities && (
            <div style={{ display: "flex", gap: "4px", flexWrap: "wrap", marginTop: "4px" }}>
              {[
                { key: "Tools", val: selectedModel.capabilities.tools },
                { key: "Vision", val: selectedModel.capabilities.vision },
                { key: "Streaming", val: selectedModel.capabilities.streaming },
                { key: "Resume", val: selectedModel.capabilities.resume },
                { key: "Reasoning config", val: selectedModel.capabilities.reasoningConfig },
              ]
                .filter((cap) => cap.val !== undefined)
                .map((cap) => (
                  <span
                    key={cap.key}
                    style={{
                      padding: "1px 5px",
                      borderRadius: "var(--sk-radius-xs)",
                      border: "1px solid var(--sk-border-subtle)",
                      backgroundColor: cap.val ? "var(--sk-accent-subtle-bg)" : "var(--sk-bg-surface-subtle)",
                      color: cap.val ? "var(--sk-accent-text)" : "var(--sk-text-muted)",
                      fontSize: "var(--sk-text-2xs)",
                      fontFamily: "var(--sk-font-mono)",
                    }}
                  >
                    {cap.key}: {cap.val ? "yes" : "no"}
                  </span>
                ))}
              {selectedModel.capabilities.contextWindowTokens != null && (
                <span
                  className="sk-mono"
                  style={{
                    padding: "1px 5px",
                    borderRadius: "var(--sk-radius-xs)",
                    border: "1px solid var(--sk-border-subtle)",
                    fontSize: "var(--sk-text-2xs)",
                    color: "var(--sk-text-secondary)",
                  }}
                >
                  ctx: {selectedModel.capabilities.contextWindowTokens.toLocaleString("en-US")}
                </span>
              )}
            </div>
          )}
        </div>
      )}
    </section>
  );
}
