import { useMemo, useState } from "react";
import type { CSSProperties } from "react";
import { Check, Cpu, Download, Link2, Lock, Search, ShieldAlert } from "lucide-react";
import { StatusBadge } from "../components/StatusBadge.js";
import type { SilicoKitStatus } from "../components/StatusBadge.js";
import { formatExactBytes, formatInstallActionLabel } from "../utils/formatters.js";
import type { ScientificModelItem } from "./types.js";

export interface ScientificModelPickerProps {
  models: readonly ScientificModelItem[];
  selectedAdapterId?: string;
  selectedVariantId?: string;
  activeTaskFilter?: string;
  onSelectReadyModel: (model: ScientificModelItem) => void;
  onRequestInstall: (model: ScientificModelItem) => void;
  onOpenDetails?: (model: ScientificModelItem) => void;
  className?: string;
  style?: CSSProperties;
}

const VALIDATION_LABELS: Record<ScientificModelItem["validationStatus"], string> = {
  reference_parity_verified: "Reference parity verified",
  smoke_tested: "Smoke tested",
  installed_unverified: "Installed (unverified)",
  not_installed: "Not installed",
  blocked_gate: "Access gate required",
  unsupported: "Unsupported",
};

/**
 * Scientific Model Picker (strictly typed to scientific adapters — NEVER mixes LLM agent providers).
 * Responsive stacked row layout guarantees zero button-over-badge overlap and zero 1-word column
 * squishing at narrow split widths (360px–500px+).
 */
export function ScientificModelPicker({
  models,
  selectedAdapterId,
  selectedVariantId,
  activeTaskFilter,
  onSelectReadyModel,
  onRequestInstall,
  onOpenDetails,
  className,
  style,
}: ScientificModelPickerProps) {
  const [query, setQuery] = useState("");
  const [showIncompatible, setShowIncompatible] = useState(false);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return models.filter((m) => {
      if (!showIncompatible && !m.compatible) return false;
      if (activeTaskFilter && !showIncompatible && m.taskId !== activeTaskFilter) return false;
      if (!q) return true;
      return (
        m.displayName.toLowerCase().includes(q) ||
        m.publisher.toLowerCase().includes(q) ||
        m.taskLabel.toLowerCase().includes(q) ||
        m.adapterId.toLowerCase().includes(q) ||
        m.backendLabel.toLowerCase().includes(q)
      );
    });
  }, [models, query, showIncompatible, activeTaskFilter]);

  const grouped = useMemo(() => {
    const map = new Map<string, ScientificModelItem[]>();
    for (const item of filtered) {
      const existing = map.get(item.taskLabel) ?? [];
      existing.push(item);
      map.set(item.taskLabel, existing);
    }
    return Array.from(map.entries());
  }, [filtered]);

  const incompatibleCount = useMemo(
    () =>
      models.filter(
        (m) => !m.compatible || (activeTaskFilter != null && m.taskId !== activeTaskFilter),
      ).length,
    [models, activeTaskFilter],
  );

  return (
    <section
      aria-label="Scientific model picker"
      data-picker-kind="scientific_model"
      className={className}
      style={{
        display: "flex",
        flexDirection: "column",
        minWidth: 0,
        border: "1px solid var(--sk-border-default)",
        borderRadius: "var(--sk-radius-md)",
        backgroundColor: "var(--sk-bg-surface)",
        fontFamily: "var(--sk-font-sans)",
        overflow: "hidden",
        ...style,
      }}
    >
      <div
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          flexWrap: "wrap",
          gap: "8px",
          padding: "8px 10px",
          borderBottom: "1px solid var(--sk-border-subtle)",
          backgroundColor: "var(--sk-bg-surface-subtle)",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: "6px", flex: "1 1 180px", minWidth: 0 }}>
          <Search size={13} aria-hidden="true" style={{ color: "var(--sk-text-muted)", flexShrink: 0 }} />
          <input
            type="search"
            aria-label="Search scientific models"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Search scientific models by name, task, or publisher…"
            className="sk-focusable"
            style={{
              flex: 1,
              minWidth: 0,
              height: "24px",
              padding: "0 6px",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-primary)",
              fontSize: "var(--sk-text-xs)",
            }}
          />
        </div>

        {incompatibleCount > 0 && (
          <label
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: "5px",
              fontSize: "var(--sk-text-xs)",
              color: "var(--sk-text-secondary)",
              cursor: "pointer",
              whiteSpace: "nowrap",
              flexShrink: 0,
            }}
          >
            <input
              type="checkbox"
              checked={showIncompatible}
              onChange={(e) => setShowIncompatible(e.target.checked)}
            />
            Show incompatible ({incompatibleCount})
          </label>
        )}
      </div>

      <div style={{ maxHeight: "440px", overflowY: "auto" }}>
        {grouped.length === 0 ? (
          <div
            style={{
              padding: "var(--sk-space-8)",
              textAlign: "center",
              fontSize: "var(--sk-text-sm)",
              color: "var(--sk-text-muted)",
            }}
          >
            No compatible scientific models match your filter.
          </div>
        ) : (
          grouped.map(([taskLabel, items]) => (
            <div key={taskLabel}>
              <div
                style={{
                  padding: "5px 10px",
                  fontSize: "var(--sk-text-xs)",
                  fontWeight: 600,
                  textTransform: "uppercase",
                  letterSpacing: "var(--sk-tracking-wide)",
                  color: "var(--sk-text-muted)",
                  backgroundColor: "var(--sk-bg-surface-subtle)",
                  borderBottom: "1px solid var(--sk-border-subtle)",
                }}
              >
                {taskLabel}
              </div>

              {items.map((model) => {
                const isSelected =
                  selectedAdapterId === model.adapterId &&
                  (!selectedVariantId || selectedVariantId === model.variantId);

                const isHostedApi = model.executionMode === "hosted_api";
                const isApiReady =
                  isHostedApi &&
                  (model.installState === "ready" || Boolean(model.apiConnected));
                const isReady = isHostedApi ? isApiReady : model.installState === "ready";

                const actionLabel = formatInstallActionLabel({
                  displayName: model.displayName,
                  executionMode: model.executionMode,
                  installState: model.installState,
                  remainingDownloadBytes: model.remainingDownloadBytes,
                  cachedBytes: model.cachedBytes,
                  apiConnected: isApiReady,
                });

                const statusBadgeStatus: SilicoKitStatus = isReady
                  ? "installed"
                  : model.installState === "partial"
                    ? "pending"
                    : model.installState === "corrupted" || model.installState === "failed"
                      ? "error"
                      : "not_installed";

                const statusBadgeLabel = isHostedApi
                  ? isApiReady
                    ? "Connected"
                    : "Not configured"
                  : isReady
                    ? "Installed"
                    : model.installState === "partial"
                      ? "Partial"
                      : model.installState === "corrupted"
                        ? "Needs repair"
                        : "Not installed";

                const validationLabel = isHostedApi
                  ? isApiReady
                    ? "API key configured"
                    : "API key required"
                  : VALIDATION_LABELS[model.validationStatus];

                const actionDisabled = !model.compatible;
                const actionTitle = !model.compatible
                  ? model.incompatibilityReason ?? "Incompatible with the current experiment draft"
                  : model.remainingDownloadBytes != null && !isHostedApi
                    ? formatExactBytes(model.remainingDownloadBytes)
                    : actionLabel;

                return (
                  <div
                    key={`${model.adapterId}:${model.variantId}`}
                    data-adapter-id={model.adapterId}
                    data-compatible={String(model.compatible)}
                    data-model-ready={String(isReady)}
                    style={{
                      display: "flex",
                      flexDirection: "column",
                      gap: "6px",
                      minWidth: 0,
                      padding: "9px 10px",
                      borderBottom: "1px solid var(--sk-border-subtle)",
                      backgroundColor: isSelected ? "var(--sk-bg-selected)" : "var(--sk-bg-surface)",
                      opacity: model.compatible ? 1 : 0.72,
                    }}
                  >
                    {/* Header row: Title + Version/Precision + Status Badge */}
                    <div
                      style={{
                        display: "flex",
                        alignItems: "center",
                        justifyContent: "space-between",
                        flexWrap: "wrap",
                        gap: "6px",
                        minWidth: 0,
                      }}
                    >
                      <div
                        style={{
                          display: "flex",
                          alignItems: "baseline",
                          flexWrap: "wrap",
                          gap: "6px",
                          minWidth: 0,
                        }}
                      >
                        <strong
                          style={{
                            fontSize: "var(--sk-text-base)",
                            color: "var(--sk-text-primary)",
                            lineHeight: 1.25,
                          }}
                        >
                          {model.displayName}
                        </strong>
                        <span
                          style={{
                            fontFamily: "var(--sk-font-mono)",
                            fontSize: "var(--sk-text-xs)",
                            color: "var(--sk-text-muted)",
                            whiteSpace: "nowrap",
                          }}
                        >
                          {model.versionLabel} · {model.precision}
                          {model.quantizationLabel ? ` (${model.quantizationLabel})` : ""}
                        </span>
                      </div>

                      <div
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: "6px",
                          flexWrap: "wrap",
                          flexShrink: 0,
                        }}
                      >
                        <StatusBadge
                          compact
                          status={statusBadgeStatus}
                          label={statusBadgeLabel}
                        />
                        {model.licenseGate !== "open" && !isApiReady && (
                          <span
                            title={`License gate: ${model.licenseGate}`}
                            style={{
                              display: "inline-flex",
                              alignItems: "center",
                              gap: "3px",
                              fontSize: "var(--sk-text-2xs)",
                              color: "var(--sk-status-inconclusive-fg)",
                              whiteSpace: "nowrap",
                            }}
                          >
                            <Lock size={10} aria-hidden="true" />
                            {model.licenseGate === "hf_gated"
                              ? "HF access gate"
                              : model.licenseGate === "external_api_key"
                                ? "API key"
                                : "Terms"}
                          </span>
                        )}
                      </div>
                    </div>

                    {/* Metadata row: Publisher, Backend, Validation Status, License */}
                    <div
                      style={{
                        display: "flex",
                        alignItems: "center",
                        gap: "4px 10px",
                        flexWrap: "wrap",
                        minWidth: 0,
                        fontSize: "var(--sk-text-xs)",
                        color: "var(--sk-text-secondary)",
                      }}
                    >
                      <span>{model.publisher}</span>
                      <span style={{ display: "inline-flex", alignItems: "center", gap: "3px", whiteSpace: "nowrap" }}>
                        <Cpu size={11} aria-hidden="true" />
                        {model.backendLabel}
                      </span>
                      <span>{validationLabel}</span>
                      <span style={{ color: "var(--sk-text-muted)" }}>{model.licenseSpdx}</span>
                    </div>

                    {!model.compatible && model.incompatibilityReason && (
                      <div
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: "4px",
                          fontSize: "var(--sk-text-xs)",
                          color: "var(--sk-status-error-fg)",
                        }}
                      >
                        <ShieldAlert size={12} aria-hidden="true" style={{ flexShrink: 0 }} />
                        <span>Incompatible: {model.incompatibilityReason}</span>
                      </div>
                    )}

                    {/* Dedicated Action Footer: never overlaps badges or squeezes publisher text */}
                    <div
                      style={{
                        display: "flex",
                        alignItems: "center",
                        justifyContent: "flex-end",
                        flexWrap: "wrap",
                        gap: "6px",
                        paddingTop: "2px",
                        minWidth: 0,
                      }}
                    >
                      {onOpenDetails && (
                        <button
                          type="button"
                          onClick={() => onOpenDetails(model)}
                          className="sk-focusable"
                          style={{
                            height: "var(--sk-control-height-sm)",
                            padding: "0 9px",
                            borderRadius: "var(--sk-radius-sm)",
                            border: "1px solid var(--sk-border-default)",
                            backgroundColor: "var(--sk-bg-surface)",
                            color: "var(--sk-text-primary)",
                            WebkitTextFillColor: "var(--sk-text-primary)",
                            WebkitAppearance: "none",
                            appearance: "none",
                            fontSize: "var(--sk-text-xs)",
                            cursor: "pointer",
                          }}
                        >
                          Details
                        </button>
                      )}
                      <button
                        type="button"
                        disabled={actionDisabled}
                        title={actionTitle}
                        onClick={() => {
                          if (!model.compatible) return;
                          if (isReady) onSelectReadyModel(model);
                          else onRequestInstall(model);
                        }}
                        className="sk-focusable"
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: "5px",
                          maxWidth: "100%",
                          height: "var(--sk-control-height-sm)",
                          padding: "0 10px",
                          borderRadius: "var(--sk-radius-sm)",
                          border: `1px solid ${isReady ? "var(--sk-border-selected)" : "var(--sk-accent-btn-bg)"}`,
                          backgroundColor: isReady
                            ? isSelected
                              ? "var(--sk-accent-btn-bg)"
                              : "var(--sk-bg-surface)"
                            : "var(--sk-accent-btn-bg)",
                          color: isReady
                            ? isSelected
                              ? "var(--sk-accent-btn-fg, #FFFFFF)"
                              : "var(--sk-accent-text)"
                            : "var(--sk-accent-btn-fg, #FFFFFF)",
                          WebkitTextFillColor: isReady
                            ? isSelected
                              ? "var(--sk-accent-btn-fg, #FFFFFF)"
                              : "var(--sk-accent-text)"
                            : "var(--sk-accent-btn-fg, #FFFFFF)",
                          WebkitAppearance: "none",
                          appearance: "none",
                          fontSize: "var(--sk-text-xs)",
                          fontWeight: 600,
                          whiteSpace: "nowrap",
                          overflow: "hidden",
                          textOverflow: "ellipsis",
                          cursor: actionDisabled ? "not-allowed" : "pointer",
                        }}
                      >
                        {isReady ? (
                          <Check size={12} aria-hidden="true" style={{ flexShrink: 0 }} />
                        ) : isHostedApi ? (
                          <Link2 size={12} aria-hidden="true" style={{ flexShrink: 0 }} />
                        ) : (
                          <Download size={12} aria-hidden="true" style={{ flexShrink: 0 }} />
                        )}
                        <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>
                          {isSelected && isReady ? "Selected" : actionLabel}
                        </span>
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          ))
        )}
      </div>
    </section>
  );
}
