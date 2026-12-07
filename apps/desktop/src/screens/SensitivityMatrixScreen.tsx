import { useState } from "react";
import { Download, Grid3X3, Play, Square } from "lucide-react";
import { EmptyState, StatusBadge, VirtualTable } from "@silicokit/ui";
import type { SilicoKitStatus } from "@silicokit/ui";
import {
  buttonStyle,
  cardStyle,
  inputStyle,
  screenContainerStyle,
  ScreenErrorRegion,
  ScreenHeader,
  ScreenLoadingSkeleton,
  sectionLabelStyle,
} from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export interface SensitivityAxisSpec {
  paramKey: string;
  label: string;
  values: readonly string[];
}

export interface SensitivityBranchResult {
  branchId: string;
  paramsLabel: string;
  cacheReused: boolean;
  status: SilicoKitStatus;
  primaryMetricName: string;
  primaryMetricValue: number | null;
  denominatorN: number;
  assertionStatus: SilicoKitStatus;
  failureReason?: string;
}

export interface SensitivityMatrixScreenProps {
  axes: readonly SensitivityAxisSpec[];
  maxBranchesCap: number;
  estimatedNewRuns: number;
  estimatedCachedRuns: number;
  branches: readonly SensitivityBranchResult[];
  isRunning?: boolean;
  loading?: boolean;
  error?: ScreenErrorState | null;
  onPreviewMatrix: (axes: readonly SensitivityAxisSpec[], maxCap: number) => void;
  onRunMatrix: () => void;
  onCancelMatrix: () => void;
  onExportMatrix: () => void;
}

/**
 * M10 Scientific Sensitivity Analysis Matrix Screen:
 * Bounded Cartesian parameter matrix with explicit cap & cost preview, upstream cache-reuse badges,
 * cross-branch metric/assertion comparison preserving failed branches, and raw matrix export.
 */
export function SensitivityMatrixScreen({
  axes,
  maxBranchesCap,
  estimatedNewRuns,
  estimatedCachedRuns,
  branches,
  isRunning = false,
  loading = false,
  error,
  onPreviewMatrix,
  onRunMatrix,
  onCancelMatrix,
  onExportMatrix,
}: SensitivityMatrixScreenProps) {
  const [capInput, setCapInput] = useState(maxBranchesCap);
  const totalCartesian = axes.reduce((prod, a) => prod * Math.max(1, a.values.length), axes.length > 0 ? 1 : 0);
  const exceedsCap = totalCartesian > capInput;

  return (
    <main aria-label="Scientific sensitivity analysis matrix" style={screenContainerStyle}>
      <ScreenHeader
        title="Sensitivity Matrix"
        subtitle="Sweep parameter, normalization, or model variants across branches."
        icon={<Grid3X3 size={18} aria-hidden="true" />}
        actions={
          <>
            <button
              type="button"
              disabled={isRunning || axes.length === 0}
              onClick={() => onPreviewMatrix(axes, capInput)}
              className="sk-focusable"
              style={buttonStyle("default", isRunning || axes.length === 0)}
            >
              Preview Cost
            </button>
            <button
              type="button"
              disabled={isRunning || axes.length === 0 || exceedsCap}
              title={exceedsCap ? `Cartesian size (${totalCartesian}) exceeds branch cap (${capInput})` : "Run sensitivity branches"}
              onClick={onRunMatrix}
              className="sk-focusable"
              style={buttonStyle("primary", isRunning || axes.length === 0 || exceedsCap)}
            >
              <Play size={13} aria-hidden="true" />
              Run Matrix
            </button>
            <button
              type="button"
              disabled={!isRunning}
              onClick={onCancelMatrix}
              className="sk-focusable"
              style={buttonStyle("danger", !isRunning)}
            >
              <Square size={12} aria-hidden="true" />
              Cancel
            </button>
            <button
              type="button"
              disabled={branches.length === 0}
              onClick={onExportMatrix}
              className="sk-focusable"
              style={buttonStyle("default", branches.length === 0)}
            >
              <Download size={12} aria-hidden="true" />
              Export Matrix
            </button>
          </>
        }
      />

      <ScreenErrorRegion error={error} />

      <section aria-label="Matrix configuration and cost guard" style={cardStyle}>
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: "8px" }}>
          <h2 style={sectionLabelStyle}>Sweep Axes</h2>
          <div style={{ display: "flex", alignItems: "center", gap: "10px", fontSize: "var(--sk-text-xs)" }}>
            <label style={{ display: "inline-flex", alignItems: "center", gap: "5px" }}>
              Branch cap:
              <input
                type="number"
                min={1}
                max={256}
                aria-label="Maximum sensitivity branches"
                value={capInput}
                onChange={(e) => setCapInput(Math.max(1, Number(e.target.value)))}
                className="sk-focusable sk-mono"
                style={{ ...inputStyle, width: "72px", height: "24px" }}
              />
            </label>
            <span className="sk-mono" style={{ color: exceedsCap ? "var(--sk-status-error-fg)" : "var(--sk-text-secondary)" }}>
              Combinations: {totalCartesian} · New runs: {estimatedNewRuns} · Cached: {estimatedCachedRuns}
            </span>
          </div>
        </div>

        {axes.length === 0 ? (
          <EmptyState
            title="No axes configured"
            description="Add a parameter, normalization, or threshold axis to sweep."
          />
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
            {axes.map((axis) => (
              <div
                key={axis.paramKey}
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  padding: "6px 8px",
                  borderRadius: "var(--sk-radius-sm)",
                  border: "1px solid var(--sk-border-subtle)",
                  fontSize: "var(--sk-text-xs)",
                }}
              >
                <strong>{axis.label}</strong>
                <span className="sk-mono" style={{ color: "var(--sk-text-secondary)" }}>
                  [{axis.values.join(", ")}] ({axis.values.length})
                </span>
              </div>
            ))}
          </div>
        )}
      </section>

      {loading ? (
        <ScreenLoadingSkeleton label="Aggregating branch results…" rows={4} />
      ) : branches.length === 0 ? (
        <EmptyState
          title="No branches run yet"
          description="Preview run cost and start the sweep to compare variants."
        />
      ) : (
        <VirtualTable
          ariaLabel="Sensitivity branch results"
          rows={branches}
          getRowKey={(r) => r.branchId}
          height={320}
          columns={[
            { key: "id", header: "Branch", mono: true, sortable: true, width: 100, getValue: (r) => r.branchId },
            { key: "params", header: "Variant Configuration", mono: true, width: 220, getValue: (r) => r.paramsLabel },
            {
              key: "cache",
              header: "Upstream Cache",
              width: 110,
              getValue: (r) => (r.cacheReused ? "Cache hit" : "Computed"),
            },
            {
              key: "status",
              header: "Run Status",
              width: 120,
              getValue: (r) => r.status,
              renderCell: (r) => <StatusBadge compact status={r.status} />,
            },
            { key: "val", header: "Primary Metric", align: "right", sortable: true, getValue: (r) => r.primaryMetricValue },
            { key: "n", header: "n", align: "right", width: 60, getValue: (r) => r.denominatorN },
            {
              key: "assert",
              header: "Assertion",
              width: 140,
              getValue: (r) => r.assertionStatus,
              renderCell: (r) => <StatusBadge compact status={r.assertionStatus} />,
            },
            { key: "fail", header: "Failure / Note", width: 180, getValue: (r) => r.failureReason ?? "" },
          ]}
        />
      )}
    </main>
  );
}
