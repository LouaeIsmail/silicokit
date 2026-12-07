import { useMemo, useState } from "react";
import type { CSSProperties } from "react";
import { Code2, SlidersHorizontal } from "lucide-react";
import { StatusBadge } from "../components/StatusBadge.js";
import type { SilicoKitStatus } from "../components/StatusBadge.js";

export type AssertionOperator =
  | "gte"
  | "lte"
  | "gt"
  | "lt"
  | "eq"
  | "within_tolerance"
  | "difference_gte"
  | "difference_lte"
  | "in_range"
  | "is_finite"
  | "set_overlap_gte";

export interface AssertionDraft {
  id: string;
  claimText: string;
  metricRef: string;
  baselineRef?: string;
  operator: AssertionOperator;
  threshold?: number;
  tolerance?: number;
  rangeMin?: number;
  rangeMax?: number;
  evaluationSplit?: string;
  aggregation?: string;
  rationale: string;
}

export interface AssertionBuilderProps {
  value: AssertionDraft;
  status?: SilicoKitStatus;
  onChange: (next: AssertionDraft) => void;
  onEvaluate?: (draft: AssertionDraft) => void;
  className?: string;
  style?: CSSProperties;
}

/**
 * Deterministic safe YAML serializer for AssertionDraft (never executes raw YAML as code).
 */
export function serializeAssertionToYaml(draft: AssertionDraft): string {
  const lines = [
    "schema_version: 1",
    `id: ${draft.id}`,
    `claim: ${JSON.stringify(draft.claimText)}`,
    `metric_ref: ${draft.metricRef}`,
  ];
  if (draft.baselineRef) {
    lines.push(`baseline_ref: ${draft.baselineRef}`);
  }
  lines.push("criterion:");
  lines.push(`  operator: ${draft.operator}`);
  if (draft.operator === "in_range") {
    lines.push(`  min: ${draft.rangeMin ?? 0}`);
    lines.push(`  max: ${draft.rangeMax ?? 1}`);
  } else if (draft.operator !== "is_finite") {
    lines.push(`  threshold: ${draft.threshold ?? 0}`);
    if (draft.operator === "within_tolerance") {
      lines.push(`  tolerance: ${draft.tolerance ?? 0.01}`);
    }
  }
  lines.push("scope:");
  if (draft.evaluationSplit) lines.push(`  evaluation_split: ${draft.evaluationSplit}`);
  if (draft.aggregation) lines.push(`  aggregation: ${draft.aggregation}`);
  lines.push(`rationale: ${JSON.stringify(draft.rationale)}`);
  return lines.join("\n");
}

/**
 * Executable Scientific Assertion Builder with synchronized structured AST form and YAML view.
 * Explicitly separates researcher-written claim text from the executable criterion AST and
 * reminds the user that criterion satisfaction is not automatic proof of biological truth.
 */
export function AssertionBuilder({
  value,
  status = "draft",
  onChange,
  onEvaluate,
  className,
  style,
}: AssertionBuilderProps) {
  const [viewMode, setViewMode] = useState<"form" | "yaml">("form");
  const yamlPreview = useMemo(() => serializeAssertionToYaml(value), [value]);

  const patch = (partial: Partial<AssertionDraft>) => onChange({ ...value, ...partial });

  return (
    <section
      aria-label="Executable scientific assertion editor"
      className={className}
      style={{
        display: "flex",
        flexDirection: "column",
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
          gap: "8px",
          padding: "8px 12px",
          borderBottom: "1px solid var(--sk-border-subtle)",
          backgroundColor: "var(--sk-bg-surface-subtle)",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: "8px" }}>
          <strong style={{ fontSize: "var(--sk-text-sm)" }}>Assertion · {value.id}</strong>
          <StatusBadge status={status} compact />
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
          <button
            type="button"
            aria-pressed={viewMode === "form"}
            onClick={() => setViewMode("form")}
            className="sk-focusable"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: "4px",
              height: "24px",
              padding: "0 8px",
              borderRadius: "var(--sk-radius-xs)",
              border: `1px solid ${viewMode === "form" ? "var(--sk-border-selected)" : "var(--sk-border-default)"}`,
              backgroundColor: viewMode === "form" ? "var(--sk-bg-selected)" : "var(--sk-bg-surface)",
              color: "var(--sk-text-primary)",
              fontSize: "var(--sk-text-xs)",
              cursor: "pointer",
            }}
          >
            <SlidersHorizontal size={11} aria-hidden="true" />
            AST Form
          </button>
          <button
            type="button"
            aria-pressed={viewMode === "yaml"}
            onClick={() => setViewMode("yaml")}
            className="sk-focusable"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: "4px",
              height: "24px",
              padding: "0 8px",
              borderRadius: "var(--sk-radius-xs)",
              border: `1px solid ${viewMode === "yaml" ? "var(--sk-border-selected)" : "var(--sk-border-default)"}`,
              backgroundColor: viewMode === "yaml" ? "var(--sk-bg-selected)" : "var(--sk-bg-surface)",
              color: "var(--sk-text-primary)",
              fontSize: "var(--sk-text-xs)",
              cursor: "pointer",
            }}
          >
            <Code2 size={11} aria-hidden="true" />
            YAML
          </button>
          {onEvaluate && (
            <button
              type="button"
              onClick={() => onEvaluate(value)}
              className="sk-focusable"
              style={{
                height: "24px",
                padding: "0 10px",
                borderRadius: "var(--sk-radius-xs)",
                border: "1px solid var(--sk-accent-btn-bg)",
                backgroundColor: "var(--sk-accent-btn-bg)",
                color: "var(--sk-accent-btn-fg, #FFFFFF)",
                WebkitTextFillColor: "var(--sk-accent-btn-fg, #FFFFFF)",
                WebkitAppearance: "none",
                appearance: "none",
                fontSize: "var(--sk-text-xs)",
                fontWeight: 600,
                cursor: "pointer",
              }}
            >
              Evaluate criterion
            </button>
          )}
        </div>
      </div>

      {viewMode === "yaml" ? (
        <pre
          data-assertion-yaml="true"
          style={{
            margin: 0,
            padding: "12px",
            backgroundColor: "var(--sk-bg-canvas)",
            color: "var(--sk-text-primary)",
            fontFamily: "var(--sk-font-mono)",
            fontSize: "var(--sk-text-xs)",
            lineHeight: "var(--sk-leading-mono)",
            overflowX: "auto",
          }}
        >
          {yamlPreview}
        </pre>
      ) : (
        <div style={{ display: "grid", gap: "10px", padding: "12px", fontSize: "var(--sk-text-xs)" }}>
          <label style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
            <span style={{ fontWeight: 600 }}>Claim</span>
            <input
              type="text"
              value={value.claimText}
              onChange={(e) => patch({ claimText: e.target.value })}
              className="sk-focusable"
              style={{
                height: "var(--sk-control-height)",
                padding: "0 8px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-border-default)",
                backgroundColor: "var(--sk-bg-surface)",
                color: "var(--sk-text-primary)",
              }}
            />
          </label>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "8px" }}>
            <label style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
              <span style={{ fontWeight: 600 }}>Metric Reference</span>
              <input
                type="text"
                value={value.metricRef}
                onChange={(e) => patch({ metricRef: e.target.value })}
                className="sk-focusable sk-mono"
                style={{
                  height: "var(--sk-control-height)",
                  padding: "0 8px",
                  borderRadius: "var(--sk-radius-sm)",
                  border: "1px solid var(--sk-border-default)",
                  backgroundColor: "var(--sk-bg-surface)",
                  color: "var(--sk-text-primary)",
                }}
              />
            </label>
            <label style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
              <span style={{ fontWeight: 600 }}>Baseline Reference (optional)</span>
              <input
                type="text"
                value={value.baselineRef ?? ""}
                onChange={(e) => patch({ baselineRef: e.target.value || undefined })}
                className="sk-focusable sk-mono"
                style={{
                  height: "var(--sk-control-height)",
                  padding: "0 8px",
                  borderRadius: "var(--sk-radius-sm)",
                  border: "1px solid var(--sk-border-default)",
                  backgroundColor: "var(--sk-bg-surface)",
                  color: "var(--sk-text-primary)",
                }}
              />
            </label>
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1.2fr 1fr 1fr", gap: "8px" }}>
            <label style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
              <span style={{ fontWeight: 600 }}>Operator</span>
              <select
                value={value.operator}
                onChange={(e) => patch({ operator: e.target.value as AssertionOperator })}
                className="sk-focusable sk-mono"
                style={{
                  height: "var(--sk-control-height)",
                  padding: "0 8px",
                  borderRadius: "var(--sk-radius-sm)",
                  border: "1px solid var(--sk-border-default)",
                  backgroundColor: "var(--sk-bg-surface)",
                  color: "var(--sk-text-primary)",
                }}
              >
                <option value="difference_gte">difference_gte</option>
                <option value="difference_lte">difference_lte</option>
                <option value="gte">gte</option>
                <option value="lte">lte</option>
                <option value="gt">gt</option>
                <option value="lt">lt</option>
                <option value="eq">eq</option>
                <option value="within_tolerance">within_tolerance</option>
                <option value="in_range">in_range</option>
                <option value="is_finite">is_finite</option>
                <option value="set_overlap_gte">set_overlap_gte</option>
              </select>
            </label>

            {value.operator !== "is_finite" && value.operator !== "in_range" && (
              <label style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
                <span style={{ fontWeight: 600 }}>Threshold</span>
                <input
                  type="number"
                  step="any"
                  value={value.threshold ?? 0}
                  onChange={(e) => patch({ threshold: Number(e.target.value) })}
                  className="sk-focusable sk-mono"
                  style={{
                    height: "var(--sk-control-height)",
                    padding: "0 8px",
                    borderRadius: "var(--sk-radius-sm)",
                    border: "1px solid var(--sk-border-default)",
                    backgroundColor: "var(--sk-bg-surface)",
                    color: "var(--sk-text-primary)",
                  }}
                />
              </label>
            )}

            <label style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
              <span style={{ fontWeight: 600 }}>Evaluation Split</span>
              <input
                type="text"
                value={value.evaluationSplit ?? ""}
                onChange={(e) => patch({ evaluationSplit: e.target.value || undefined })}
                className="sk-focusable sk-mono"
                style={{
                  height: "var(--sk-control-height)",
                  padding: "0 8px",
                  borderRadius: "var(--sk-radius-sm)",
                  border: "1px solid var(--sk-border-default)",
                  backgroundColor: "var(--sk-bg-surface)",
                  color: "var(--sk-text-primary)",
                }}
              />
            </label>
          </div>

          <label style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
            <span style={{ fontWeight: 600 }}>Threshold Rationale</span>
            <input
              type="text"
              value={value.rationale}
              onChange={(e) => patch({ rationale: e.target.value })}
              className="sk-focusable"
              style={{
                height: "var(--sk-control-height)",
                padding: "0 8px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-border-default)",
                backgroundColor: "var(--sk-bg-surface)",
                color: "var(--sk-text-primary)",
              }}
            />
          </label>
        </div>
      )}

      <div
        style={{
          padding: "6px 12px",
          borderTop: "1px solid var(--sk-border-subtle)",
          backgroundColor: "var(--sk-bg-surface-subtle)",
          fontSize: "var(--sk-text-2xs)",
          color: "var(--sk-text-muted)",
        }}
      >
        Checks a declared numeric or set criterion against recorded artifacts. “Criterion met” is not automatic proof or clinical validation.
      </div>
    </section>
  );
}
