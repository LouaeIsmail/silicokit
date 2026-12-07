import { Eye, Lock, Scale, ShieldAlert } from "lucide-react";
import { DataOriginTag, EmptyState, StatusBadge, VirtualTable } from "@silicokit/ui";
import {
  buttonStyle,
  cardStyle,
  screenContainerStyle,
  ScreenErrorRegion,
  ScreenHeader,
  ScreenLoadingSkeleton,
  sectionLabelStyle,
  subtleCardStyle,
} from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export type TrainingExposureKind =
  | "verified_disjoint_split"
  | "domain_overlap_possible"
  | "known_training_exposure"
  | "unknown";

export interface ValidationMetricComparison {
  metricKey: string;
  displayName: string;
  unit: string;
  modelValue: number | null;
  baselineName: string;
  baselineValue: number | null;
  deltaOverBaseline: number | null;
  denominatorN: number;
  missingN: number;
  replicateUnit: string;
  trainingExposure: TrainingExposureKind;
}

export interface ConditionDiscrepancyRow {
  condition: string;
  pearsonR: number | null;
  mae: number | null;
  baselineMae: number | null;
  missingGenes: number;
  note: string;
}

export interface BackendParityRow {
  backendA: string;
  backendB: string;
  precisionA: string;
  precisionB: string;
  maxAbsDiff: number | null;
  cosineSimilarity: number | null;
  status: "criterion_met" | "criterion_not_met" | "inconclusive";
}

export interface ValidationDebugScreenProps {
  splitId?: string;
  blindedCommitted: boolean;
  blindedCommitHash?: string;
  unblinded: boolean;
  leakageChecks: readonly { id: string; label: string; passed: boolean; detail: string }[];
  metrics: readonly ValidationMetricComparison[];
  discrepancies: readonly ConditionDiscrepancyRow[];
  backendParity: readonly BackendParityRow[];
  loading?: boolean;
  error?: ScreenErrorState | null;
  onCommitBlindedSplit: () => void;
  onRevealBlindedEvaluation: () => void;
  onRunEvaluation: () => void;
}

/**
 * M07 Independent Validation, Model Debugging & Blinded Split Screen:
 * Blinded split commit-before-unblinding, matched simple baseline comparisons,
 * training_exposure_status & leakage audit, per-condition discrepancies, and backend/precision parity.
 */
export function ValidationDebugScreen({
  splitId,
  blindedCommitted,
  blindedCommitHash,
  unblinded,
  leakageChecks,
  metrics,
  discrepancies,
  backendParity,
  loading = false,
  error,
  onCommitBlindedSplit,
  onRevealBlindedEvaluation,
  onRunEvaluation,
}: ValidationDebugScreenProps) {
  return (
    <main aria-label="Independent validation and model debugging" style={screenContainerStyle}>
      <ScreenHeader
        title="Validation & Debugging"
        subtitle="Evaluate predictions against held-out splits and matched baselines."
        icon={<Scale size={18} aria-hidden="true" />}
        actions={
          <>
            {!blindedCommitted ? (
              <button type="button" onClick={onCommitBlindedSplit} className="sk-focusable" style={buttonStyle("default")}>
                <Lock size={13} aria-hidden="true" />
                Commit Blinded Split
              </button>
            ) : !unblinded ? (
              <button type="button" onClick={onRevealBlindedEvaluation} className="sk-focusable" style={buttonStyle("primary")}>
                <Eye size={13} aria-hidden="true" />
                Unblind & Evaluate Held-Out Split
              </button>
            ) : null}
            <button type="button" onClick={onRunEvaluation} className="sk-focusable" style={buttonStyle("default")}>
              Run Evaluation
            </button>
          </>
        }
      />

      <ScreenErrorRegion error={error} onRetry={onRunEvaluation} />

      {/* Blinded Split Commitment & Leakage Audit */}
      <section aria-label="Blinded split and leakage audit" style={subtleCardStyle}>
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: "8px" }}>
          <h2 style={sectionLabelStyle}>Blinded Split & Leakage Checks</h2>
          <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
            <DataOriginTag origin="measured" compact />
            <DataOriginTag origin="predicted" compact />
            <StatusBadge
              compact
              status={unblinded ? "criterion_met" : blindedCommitted ? "pending" : "draft"}
              label={unblinded ? "Unblinded" : blindedCommitted ? "Split locked" : "Not committed"}
            />
          </div>
        </div>
        {splitId && (
          <div className="sk-mono" style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>
            Split: {splitId}
            {blindedCommitHash ? ` · SHA-256 commitment: ${blindedCommitHash.slice(0, 16)}…` : ""}
          </div>
        )}
        {leakageChecks.length > 0 && (
          <div style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
            {leakageChecks.map((chk) => (
              <div
                key={chk.id}
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: "8px",
                  fontSize: "var(--sk-text-xs)",
                  color: chk.passed ? "var(--sk-text-primary)" : "var(--sk-status-error-fg)",
                }}
              >
                {!chk.passed && <ShieldAlert size={13} aria-hidden="true" />}
                <strong>{chk.label}:</strong>
                <span>{chk.detail}</span>
              </div>
            ))}
          </div>
        )}
      </section>

      {loading ? (
        <ScreenLoadingSkeleton label="Running validation evaluation…" rows={4} />
      ) : metrics.length === 0 ? (
        <EmptyState
          title="No validation results"
          description="Select a measured dataset, lock a held-out split, and run evaluation."
          primaryAction={{ label: "Run Evaluation", onClick: onRunEvaluation }}
        />
      ) : (
        <>
          <section aria-label="Metric vs baseline comparison" style={cardStyle}>
            <h2 style={sectionLabelStyle}>Metrics vs Baselines</h2>
            <VirtualTable
              ariaLabel="Validation metrics comparison"
              rows={metrics}
              getRowKey={(r) => r.metricKey}
              height={200}
              showFilter={false}
              columns={[
                { key: "name", header: "Metric", sortable: true, width: 170, getValue: (r) => r.displayName },
                { key: "model", header: "Model", align: "right", sortable: true, getValue: (r) => r.modelValue },
                { key: "base", header: "Baseline", align: "right", sortable: true, getValue: (r) => r.baselineValue },
                { key: "delta", header: "Δ vs Baseline", align: "right", sortable: true, getValue: (r) => r.deltaOverBaseline },
                { key: "n", header: "n", align: "right", width: 64, getValue: (r) => r.denominatorN },
                { key: "rep", header: "Replicate Unit", mono: true, width: 120, getValue: (r) => r.replicateUnit },
                { key: "exp", header: "Training Exposure", mono: true, width: 170, getValue: (r) => r.trainingExposure },
              ]}
            />
          </section>

          {discrepancies.length > 0 && (
            <section aria-label="Per-condition discrepancies" style={cardStyle}>
              <h2 style={sectionLabelStyle}>Per-Condition Breakdown</h2>
              <VirtualTable
                ariaLabel="Per-condition failure and discrepancy table"
                rows={discrepancies}
                getRowKey={(r) => r.condition}
                height={200}
                columns={[
                  { key: "cond", header: "Condition", mono: true, sortable: true, getValue: (r) => r.condition },
                  { key: "r", header: "Pearson r", align: "right", sortable: true, getValue: (r) => r.pearsonR },
                  { key: "mae", header: "MAE", align: "right", sortable: true, getValue: (r) => r.mae },
                  { key: "bmae", header: "Baseline MAE", align: "right", sortable: true, getValue: (r) => r.baselineMae },
                  { key: "miss", header: "Missing Genes", align: "right", sortable: true, getValue: (r) => r.missingGenes },
                  { key: "note", header: "Diagnostic Note", width: 220, getValue: (r) => r.note },
                ]}
              />
            </section>
          )}

          {backendParity.length > 0 && (
            <section aria-label="Backend and precision parity" style={cardStyle}>
              <h2 style={sectionLabelStyle}>Backend & Precision Parity</h2>
              <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
                {backendParity.map((p, idx) => (
                  <div
                    key={idx}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: "8px",
                      padding: "6px 8px",
                      borderRadius: "var(--sk-radius-sm)",
                      border: "1px solid var(--sk-border-subtle)",
                      fontSize: "var(--sk-text-xs)",
                    }}
                  >
                    <span className="sk-mono">
                      {p.backendA} ({p.precisionA}) vs {p.backendB} ({p.precisionB}) · max|Δ|={p.maxAbsDiff ?? "—"} · cos={p.cosineSimilarity ?? "—"}
                    </span>
                    <StatusBadge compact status={p.status} />
                  </div>
                ))}
              </div>
            </section>
          )}
        </>
      )}
    </main>
  );
}
