import { useState } from "react";
import {
  AlertTriangle,
  BookOpen,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  FlaskConical,
  GitFork,
  Info,
  Play,
  ShieldCheck,
  Square,
} from "lucide-react";
import {
  ComputeTargetPicker,
  EmptyState,
  ScientificModelPicker,
  StatusBadge,
  Toolbar,
} from "@silicokit/ui";
import type { ComputeTargetItem, ScientificModelItem } from "@silicokit/ui";
import {
  buttonStyle,
  cardStyle,
  inputStyle,
  monoInputStyle,
  screenContainerStyle,
  ScreenErrorRegion,
  ScreenLoadingSkeleton,
  sectionLabelStyle,
  subtleCardStyle,
} from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export interface SchemaFieldSpec {
  key: string;
  label: string;
  type: "string" | "number" | "select" | "boolean";
  unit?: string;
  required?: boolean;
  advanced?: boolean;
  description?: string;
  options?: readonly string[];
  min?: number;
  max?: number;
  error?: string;
}

export interface PreflightFinding {
  ruleId: string;
  ruleVersion: string;
  severity: "error" | "warning" | "unknown";
  message: string;
  evidence: string;
  remediation: string;
  citation?: string;
}

export interface ManualExperimentDraft {
  name: string;
  adapterId: string;
  variantId: string;
  taskId: string;
  computeTargetId: string;
  backendRequested?: string;
  datasetRevisionId: string;
  decoderId?: string;
  seed?: number;
  precision: string;
  params: Record<string, string | number | boolean>;
}

export interface ManualExperimentScreenProps {
  draft: ManualExperimentDraft;
  models: readonly ScientificModelItem[];
  computeTargets: readonly ComputeTargetItem[];
  schemaFields: readonly SchemaFieldSpec[];
  preflightFindings: readonly PreflightFinding[];
  isRunning?: boolean;
  offlineMode?: boolean;
  loading?: boolean;
  error?: ScreenErrorState | null;
  onChangeDraft: (next: ManualExperimentDraft) => void;
  onInlineInstallModel: (model: ScientificModelItem) => void;
  onValidate: () => void;
  onRun: (warningOverrides: Record<string, string>) => void;
  onCancelRun: () => void;
  onForkRun: () => void;
  onCompareRuns: () => void;
  onOpenManualTutorial: () => void;
}

/**
 * M03 + M06 Manual Experiment Editor:
 * First-class manual scientific execution (peer of agent mode, zero LLM picker here!).
 * Responsive two-column layout with `min-width: 0` discipline (zero horizontal clipping at 960/1280/1440px),
 * strictly separated ScientificModelPicker & ComputeTargetPicker, inline install preserving draft state,
 * and deterministic M06 preflight findings with warning justification overrides.
 */
export function ManualExperimentScreen({
  draft,
  models,
  computeTargets,
  schemaFields,
  preflightFindings,
  isRunning = false,
  offlineMode = false,
  loading = false,
  error,
  onChangeDraft,
  onInlineInstallModel,
  onValidate,
  onRun,
  onCancelRun,
  onForkRun,
  onCompareRuns,
  onOpenManualTutorial,
}: ManualExperimentScreenProps) {
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [overrides, setOverrides] = useState<Record<string, string>>({});

  const blockingErrors = preflightFindings.filter((f) => f.severity === "error");
  const warnings = preflightFindings.filter((f) => f.severity === "warning");
  const unacknowledgedWarnings = warnings.filter((w) => !(overrides[w.ruleId] ?? "").trim());
  const selectedModel = models.find((m) => m.adapterId === draft.adapterId);
  const selectedTarget = computeTargets.find((t) => t.id === draft.computeTargetId);
  const targetIncompatible = selectedTarget != null && !selectedTarget.compatible;
  const modelReady =
    selectedModel != null &&
    (selectedModel.installState === "ready" ||
      (selectedModel.executionMode === "hosted_api" && Boolean(selectedModel.apiConnected)));

  const canRun =
    !isRunning &&
    modelReady &&
    !targetIncompatible &&
    blockingErrors.length === 0 &&
    unacknowledgedWarnings.length === 0;
  const runDisabledReason = !selectedModel
    ? "Select a compatible model first."
    : !modelReady
      ? `Install or connect ${selectedModel.displayName} before running.`
      : targetIncompatible
        ? selectedTarget.incompatibilityReason ?? "Selected compute target is incompatible with this model."
        : blockingErrors.length > 0
          ? `Resolve ${blockingErrors.length} blocking error(s) before running.`
          : unacknowledgedWarnings.length > 0
            ? "Add a justification for each warning before running."
            : undefined;

  const coreFields = schemaFields.filter((f) => !f.advanced);
  const advancedFields = schemaFields.filter((f) => f.advanced);

  const updateParam = (key: string, val: string | number | boolean) => {
    onChangeDraft({ ...draft, params: { ...draft.params, [key]: val } });
  };

  return (
    <main
      aria-label="Manual experiment editor"
      style={{
        display: "flex",
        flexDirection: "column",
        minHeight: 0,
        minWidth: 0,
        width: "100%",
      }}
    >
      <Toolbar
        ariaLabel="Experiment execution controls"
        left={
          <div style={{ display: "flex", alignItems: "center", gap: "6px", minWidth: 0 }}>
            <FlaskConical size={14} aria-hidden="true" style={{ color: "var(--sk-accent-text)", flexShrink: 0 }} />
            <strong
              style={{
                fontSize: "var(--sk-text-sm)",
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
              }}
            >
              {draft.name || "Untitled Experiment Draft"}
            </strong>
            <StatusBadge compact status={isRunning ? "running" : "draft"} />
          </div>
        }
        actions={[
          {
            id: "validate",
            label: "Validate",
            icon: <ShieldCheck size={12} aria-hidden="true" />,
            shortcut: "⇧⌘V",
            disabled: isRunning,
            onClick: onValidate,
          },
          {
            id: "run",
            label: "Run",
            variant: "primary",
            icon: <Play size={12} aria-hidden="true" />,
            shortcut: "⌘↵",
            disabled: !canRun,
            disabledReason: runDisabledReason,
            onClick: () => onRun(overrides),
          },
          {
            id: "cancel",
            label: "Cancel",
            variant: "danger",
            icon: <Square size={11} aria-hidden="true" />,
            shortcut: "⌘.",
            disabled: !isRunning,
            disabledReason: "No active run to cancel",
            onClick: onCancelRun,
          },
          {
            id: "fork",
            label: "Fork",
            icon: <GitFork size={12} aria-hidden="true" />,
            onClick: onForkRun,
          },
          {
            id: "compare",
            label: "Compare",
            onClick: onCompareRuns,
          },
        ]}
        right={
          <button
            type="button"
            onClick={onOpenManualTutorial}
            className="sk-focusable"
            style={{ ...buttonStyle("default"), height: "var(--sk-control-height-sm)", padding: "0 8px", fontSize: "var(--sk-text-xs)" }}
          >
            <BookOpen size={12} aria-hidden="true" />
            Examples
          </button>
        }
      />

      <div style={screenContainerStyle}>
        <ScreenErrorRegion error={error} onRetry={onValidate} />

        {/* Concise inline readiness & next-step cue so disabled Run always explains why */}
        <div
          role="status"
          aria-live="polite"
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: "8px",
            flexWrap: "wrap",
            padding: "6px 10px",
            borderRadius: "var(--sk-radius-sm)",
            border: `1px solid ${canRun ? "var(--sk-status-met-border)" : "var(--sk-border-subtle)"}`,
            backgroundColor: canRun ? "var(--sk-status-met-bg)" : "var(--sk-bg-surface-subtle)",
            color: canRun ? "var(--sk-status-met-fg)" : "var(--sk-text-secondary)",
            fontSize: "var(--sk-text-xs)",
          }}
        >
          <span style={{ display: "inline-flex", alignItems: "center", gap: "6px", minWidth: 0 }}>
            {canRun ? (
              <>
                <CheckCircle2 size={13} aria-hidden="true" style={{ flexShrink: 0 }} />
                <span>
                  Ready to run <strong>{selectedModel?.displayName}</strong> on{" "}
                  <strong>{selectedTarget?.name ?? "selected target"}</strong> — click{" "}
                  <strong>Validate</strong> (⇧⌘V) or <strong>Run</strong> (⌘↵).
                </span>
              </>
            ) : isRunning ? (
              <span>Experiment running — inspect progress in the bottom log drawer or press ⌘. to cancel.</span>
            ) : (
              <>
                <AlertTriangle size={13} aria-hidden="true" style={{ flexShrink: 0, color: "var(--sk-status-inconclusive-fg)" }} />
                <span>
                  <strong>Next step:</strong> {runDisabledReason ?? "Complete model and compute selection to run."}
                </span>
              </>
            )}
          </span>
          {selectedTarget && (
            <span className="sk-mono" style={{ fontSize: "var(--sk-text-2xs)", color: "var(--sk-text-muted)", whiteSpace: "nowrap" }}>
              backend: {draft.backendRequested || selectedTarget.backend}
            </span>
          )}
        </div>

        {loading ? (
          <ScreenLoadingSkeleton label="Loading adapter schema and preflight rules…" rows={4} />
        ) : (
          <>
            {/* Strictly separated Scientific Model Picker & Compute Target Picker */}
            <div
              style={{
                display: "grid",
                gridTemplateColumns: "repeat(auto-fit, minmax(min(100%, 340px), 1fr))",
                gap: "10px",
                minWidth: 0,
                width: "100%",
              }}
            >
              <section
                aria-label="Select scientific model"
                style={{ ...cardStyle, minWidth: 0, overflow: "hidden" }}
              >
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "6px" }}>
                  <div style={{ display: "flex", alignItems: "center", gap: "6px", minWidth: 0 }}>
                    <h2 style={sectionLabelStyle}>1. Scientific Model</h2>
                    <span
                      className="sk-mono"
                      style={{
                        fontSize: "var(--sk-text-2xs)",
                        color: modelReady ? "var(--sk-status-met-fg)" : "var(--sk-text-muted)",
                        overflow: "hidden",
                        textOverflow: "ellipsis",
                        whiteSpace: "nowrap",
                      }}
                    >
                      {selectedModel ? (modelReady ? `✓ ${selectedModel.displayName}` : `${selectedModel.displayName} (install needed)`) : "Required"}
                    </span>
                  </div>
                  <span
                    title="Select or install a local or hosted scientific model adapter. Separate from optional reasoning assistant providers."
                    style={{ color: "var(--sk-text-muted)", display: "inline-flex", flexShrink: 0 }}
                  >
                    <Info size={12} aria-hidden="true" />
                  </span>
                </div>
                <ScientificModelPicker
                  models={models}
                  selectedAdapterId={draft.adapterId}
                  selectedVariantId={draft.variantId}
                  activeTaskFilter={draft.taskId || undefined}
                  onSelectReadyModel={(m) =>
                    onChangeDraft({
                      ...draft,
                      adapterId: m.adapterId,
                      variantId: m.variantId,
                      taskId: m.taskId,
                      precision: m.precision || draft.precision,
                    })
                  }
                  onRequestInstall={onInlineInstallModel}
                />
              </section>

              <section
                aria-label="Select compute target"
                style={{ ...cardStyle, minWidth: 0, overflow: "hidden" }}
              >
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "6px" }}>
                  <div style={{ display: "flex", alignItems: "center", gap: "6px", minWidth: 0 }}>
                    <h2 style={sectionLabelStyle}>2. Compute Target</h2>
                    {selectedTarget && (
                      <span
                        className="sk-mono"
                        style={{
                          fontSize: "var(--sk-text-2xs)",
                          color: targetIncompatible ? "var(--sk-status-error-fg)" : "var(--sk-accent-text)",
                          overflow: "hidden",
                          textOverflow: "ellipsis",
                          whiteSpace: "nowrap",
                        }}
                      >
                        {targetIncompatible ? "Incompatible" : `Active: ${selectedTarget.backend}`}
                      </span>
                    )}
                  </div>
                  <span
                    title="Choose where inference executes (local Apple Silicon MLX/MPS/CPU, remote SSH worker, or hosted API). Hover any target's info icon for hardware and data-destination details."
                    style={{ color: "var(--sk-text-muted)", display: "inline-flex", flexShrink: 0 }}
                  >
                    <Info size={12} aria-hidden="true" />
                  </span>
                </div>
                {computeTargets.length === 0 ? (
                  <EmptyState
                    title="No compute targets"
                    description="Run system check to detect local Apple Silicon compute."
                  />
                ) : (
                  <ComputeTargetPicker
                    targets={computeTargets}
                    selectedTargetId={draft.computeTargetId}
                    offlineMode={offlineMode}
                    onSelect={(target) =>
                      onChangeDraft({
                        ...draft,
                        computeTargetId: target.id,
                        backendRequested: target.backend,
                      })
                    }
                  />
                )}
              </section>
            </div>

            {/* Schema-driven Parameters Form */}
            <section
              aria-label="Experiment parameters"
              style={{ ...cardStyle, minWidth: 0, overflow: "hidden" }}
            >
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: "8px",
                  flexWrap: "wrap",
                  minWidth: 0,
                }}
              >
                <h2 style={sectionLabelStyle}>3. Parameters</h2>
                <div
                  style={{
                    display: "flex",
                    gap: "10px",
                    alignItems: "center",
                    flexWrap: "wrap",
                    fontSize: "var(--sk-text-xs)",
                    minWidth: 0,
                  }}
                >
                  <label style={{ display: "inline-flex", alignItems: "center", gap: "5px" }}>
                    <span style={{ color: "var(--sk-text-secondary)" }}>Seed</span>
                    <input
                      type="number"
                      aria-label="Random seed"
                      value={draft.seed ?? ""}
                      onChange={(e) =>
                        onChangeDraft({
                          ...draft,
                          seed: e.target.value === "" ? undefined : Number(e.target.value),
                        })
                      }
                      className="sk-focusable"
                      style={{ ...monoInputStyle, width: "78px", height: "24px" }}
                    />
                  </label>
                  <span className="sk-mono" style={{ color: "var(--sk-text-muted)", whiteSpace: "nowrap" }}>
                    precision: {draft.precision}
                  </span>
                </div>
              </div>

              {coreFields.length === 0 ? (
                <div style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-muted)", padding: "4px 0" }}>
                  Select a model above to configure task-specific parameters.
                </div>
              ) : (
                <div
                  style={{
                    display: "grid",
                    gridTemplateColumns: "repeat(auto-fit, minmax(min(100%, 200px), 1fr))",
                    gap: "8px",
                    minWidth: 0,
                  }}
                >
                  {coreFields.map((field) => {
                    const val = draft.params[field.key] ?? "";
                    return (
                      <label
                        key={field.key}
                        style={{
                          display: "flex",
                          flexDirection: "column",
                          gap: "3px",
                          fontSize: "var(--sk-text-xs)",
                          minWidth: 0,
                        }}
                      >
                        <span
                          style={{
                            display: "inline-flex",
                            alignItems: "center",
                            gap: "4px",
                            fontWeight: 500,
                            color: "var(--sk-text-secondary)",
                          }}
                        >
                          <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>
                            {field.label}
                            {field.unit ? ` (${field.unit})` : ""}
                            {field.required ? " *" : ""}
                          </span>
                          {field.description && (
                            <span title={field.description} style={{ color: "var(--sk-text-muted)", display: "inline-flex", flexShrink: 0 }}>
                              <Info size={11} aria-hidden="true" />
                            </span>
                          )}
                        </span>
                        {field.type === "select" ? (
                          <select
                            value={String(val)}
                            onChange={(e) => updateParam(field.key, e.target.value)}
                            className="sk-focusable"
                            style={{ ...inputStyle, width: "100%" }}
                          >
                            {(field.options ?? []).map((opt) => (
                              <option key={opt} value={opt}>
                                {opt}
                              </option>
                            ))}
                          </select>
                        ) : field.type === "boolean" ? (
                          <input
                            type="checkbox"
                            checked={Boolean(val)}
                            onChange={(e) => updateParam(field.key, e.target.checked)}
                            style={{ width: "14px", height: "14px", margin: "4px 0" }}
                          />
                        ) : (
                          <input
                            type={field.type === "number" ? "number" : "text"}
                            min={field.min}
                            max={field.max}
                            value={String(val)}
                            onChange={(e) =>
                              updateParam(
                                field.key,
                                field.type === "number" ? Number(e.target.value) : e.target.value,
                              )
                            }
                            className="sk-focusable"
                            style={{ ...(field.type === "number" ? monoInputStyle : inputStyle), width: "100%" }}
                          />
                        )}
                        {field.error && (
                          <span role="alert" style={{ color: "var(--sk-status-error-fg)" }}>
                            {field.error}
                          </span>
                        )}
                      </label>
                    );
                  })}
                </div>
              )}

              {advancedFields.length > 0 && (
                <div>
                  <button
                    type="button"
                    aria-expanded={showAdvanced}
                    onClick={() => setShowAdvanced((s) => !s)}
                    className="sk-focusable"
                    style={{
                      display: "inline-flex",
                      alignItems: "center",
                      gap: "4px",
                      border: "none",
                      background: "transparent",
                      color: "var(--sk-accent-text)",
                      fontSize: "var(--sk-text-xs)",
                      fontWeight: 600,
                      cursor: "pointer",
                      padding: 0,
                    }}
                  >
                    {showAdvanced ? <ChevronDown size={13} aria-hidden="true" /> : <ChevronRight size={13} aria-hidden="true" />}
                    Advanced parameters ({advancedFields.length})
                  </button>
                  {showAdvanced && (
                    <div
                      style={{
                        marginTop: "6px",
                        display: "grid",
                        gridTemplateColumns: "repeat(auto-fit, minmax(min(100%, 200px), 1fr))",
                        gap: "8px",
                        minWidth: 0,
                      }}
                    >
                      {advancedFields.map((field) => (
                        <label
                          key={field.key}
                          style={{ display: "flex", flexDirection: "column", gap: "3px", fontSize: "var(--sk-text-xs)", minWidth: 0 }}
                        >
                          <span style={{ fontWeight: 500, color: "var(--sk-text-secondary)" }}>
                            {field.label}
                            {field.unit ? ` (${field.unit})` : ""}
                          </span>
                          <input
                            type={field.type === "number" ? "number" : "text"}
                            value={String(draft.params[field.key] ?? "")}
                            onChange={(e) =>
                              updateParam(
                                field.key,
                                field.type === "number" ? Number(e.target.value) : e.target.value,
                              )
                            }
                            className="sk-focusable"
                            style={{ ...monoInputStyle, width: "100%" }}
                          />
                        </label>
                      ))}
                    </div>
                  )}
                </div>
              )}
            </section>

            {/* Preflight Checks */}
            <section
              aria-label="Preflight checks"
              style={{ ...subtleCardStyle, minWidth: 0, overflow: "hidden" }}
            >
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "8px", flexWrap: "wrap" }}>
                <h2 style={sectionLabelStyle}>4. Preflight Checks</h2>
                <span className="sk-mono" style={{ fontSize: "var(--sk-text-2xs)", color: "var(--sk-text-muted)" }}>
                  {blockingErrors.length} error(s) · {warnings.length} warning(s)
                </span>
              </div>

              {preflightFindings.length === 0 ? (
                <div style={{ display: "flex", alignItems: "center", gap: "6px", fontSize: "var(--sk-text-xs)", color: "var(--sk-status-met-fg)" }}>
                  <CheckCircle2 size={13} aria-hidden="true" style={{ flexShrink: 0 }} />
                  <span>No preflight issues. Press Validate (⇧⌘V) after editing parameters.</span>
                </div>
              ) : (
                <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
                  {preflightFindings.map((finding) => {
                    const isErr = finding.severity === "error";
                    const isWarn = finding.severity === "warning";
                    return (
                      <div
                        key={finding.ruleId}
                        data-finding-severity={finding.severity}
                        style={{
                          padding: "7px 9px",
                          borderRadius: "var(--sk-radius-sm)",
                          border: `1px solid ${isErr ? "var(--sk-status-error-border)" : isWarn ? "var(--sk-status-inconclusive-border)" : "var(--sk-border-default)"}`,
                          backgroundColor: isErr ? "var(--sk-status-error-bg)" : isWarn ? "var(--sk-status-inconclusive-bg)" : "var(--sk-bg-surface)",
                          fontSize: "var(--sk-text-xs)",
                        }}
                      >
                        <div style={{ display: "flex", alignItems: "center", gap: "6px", fontWeight: 600, flexWrap: "wrap" }}>
                          <AlertTriangle size={12} aria-hidden="true" style={{ flexShrink: 0 }} />
                          <code className="sk-mono">{finding.ruleId} (v{finding.ruleVersion})</code>
                          <span>— {finding.severity.toUpperCase()}</span>
                        </div>
                        <p style={{ margin: "3px 0 0 0", color: "var(--sk-text-primary)" }}>{finding.message}</p>
                        <div style={{ marginTop: "2px", color: "var(--sk-text-secondary)" }}>
                          Evidence: {finding.evidence} · Remediation: {finding.remediation}
                        </div>
                        {isWarn && (
                          <label style={{ display: "flex", alignItems: "center", gap: "6px", marginTop: "6px", flexWrap: "wrap" }}>
                            <span>Override justification:</span>
                            <input
                              type="text"
                              value={overrides[finding.ruleId] ?? ""}
                              onChange={(e) => setOverrides((prev) => ({ ...prev, [finding.ruleId]: e.target.value }))}
                              placeholder="Reason for overriding warning…"
                              className="sk-focusable"
                              style={{ ...inputStyle, flex: 1, minWidth: "180px", height: "24px", fontSize: "var(--sk-text-xs)" }}
                            />
                          </label>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
            </section>
          </>
        )}
      </div>
    </main>
  );
}
