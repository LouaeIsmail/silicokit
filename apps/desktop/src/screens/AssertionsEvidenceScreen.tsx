import { CheckSquare, GitCommitHorizontal, RefreshCw } from "lucide-react";
import {
  AssertionBuilder,
  DagGraphCanvas,
  EmptyState,
  StatusBadge,
} from "@silicokit/ui";
import type {
  AssertionDraft,
  DagEdgeSpec,
  DagNodeSpec,
  SilicoKitStatus,
} from "@silicokit/ui";
import {
  buttonStyle,
  cardStyle,
  screenContainerStyle,
  ScreenErrorRegion,
  ScreenHeader,
  ScreenLoadingSkeleton,
  sectionLabelStyle,
} from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export interface AssertionHistoryItem {
  evaluationId: string;
  revisionNum: number;
  status: SilicoKitStatus;
  observedValue: string;
  baselineValue?: string;
  evaluatedAt: string;
  staleReason?: string;
  caveats: readonly string[];
}

export interface AssertionsEvidenceScreenProps {
  activeDraft: AssertionDraft;
  activeStatus: SilicoKitStatus;
  staleAssertionCount: number;
  history: readonly AssertionHistoryItem[];
  evidenceNodes: readonly DagNodeSpec[];
  evidenceEdges: readonly DagEdgeSpec[];
  loading?: boolean;
  error?: ScreenErrorState | null;
  onChangeDraft: (next: AssertionDraft) => void;
  onEvaluateThresholdOnly: (draft: AssertionDraft) => void;
  onRecomputeAllStale: () => void;
  onSelectEvidenceNode?: (nodeId: string) => void;
}

/**
 * M08 Executable Scientific Assertions & Evidence Graph Screen:
 * Structured AssertionBuilder + YAML view, Evidence DAG with stale propagation,
 * threshold-only fast re-evaluation without rerunning inference, historical diffs,
 * and mandatory non-proof caveats.
 */
export function AssertionsEvidenceScreen({
  activeDraft,
  activeStatus,
  staleAssertionCount,
  history,
  evidenceNodes,
  evidenceEdges,
  loading = false,
  error,
  onChangeDraft,
  onEvaluateThresholdOnly,
  onRecomputeAllStale,
  onSelectEvidenceNode,
}: AssertionsEvidenceScreenProps) {
  return (
    <main aria-label="Assertions and evidence graph" style={screenContainerStyle}>
      <ScreenHeader
        title="Assertions & Evidence"
        subtitle="Versioned criteria linked to run artifacts and lineage."
        icon={<CheckSquare size={18} aria-hidden="true" />}
        actions={
          <button
            type="button"
            disabled={staleAssertionCount === 0}
            title={staleAssertionCount === 0 ? "No stale assertions require recomputation" : "Re-evaluate stale assertions"}
            onClick={onRecomputeAllStale}
            className="sk-focusable"
            style={buttonStyle("default", staleAssertionCount === 0)}
          >
            <RefreshCw size={13} aria-hidden="true" />
            Re-evaluate Stale ({staleAssertionCount})
          </button>
        }
      />

      <ScreenErrorRegion error={error} />

      {loading ? (
        <ScreenLoadingSkeleton label="Loading assertions…" rows={4} />
      ) : (
        <>
          <AssertionBuilder
            value={activeDraft}
            status={activeStatus}
            onChange={onChangeDraft}
            onEvaluate={onEvaluateThresholdOnly}
          />

          {evidenceNodes.length > 0 ? (
            <DagGraphCanvas
              title="Evidence Lineage"
              nodes={evidenceNodes}
              edges={evidenceEdges}
              onSelectNode={onSelectEvidenceNode}
              height={300}
            />
          ) : (
            <EmptyState
              title="No lineage graph yet"
              description="Link datasets, runs, and metrics to track stale dependencies."
            />
          )}

          <section aria-label="Assertion evaluation history" style={cardStyle}>
            <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
              <GitCommitHorizontal size={14} aria-hidden="true" style={{ color: "var(--sk-text-muted)" }} />
              <h2 style={sectionLabelStyle}>Evaluation History</h2>
            </div>
            {history.length === 0 ? (
              <EmptyState
                title="No evaluations yet"
                description="Click Evaluate criterion above to record a result."
              />
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
                {history.map((h) => (
                  <div
                    key={h.evaluationId}
                    style={{
                      padding: "8px 10px",
                      borderRadius: "var(--sk-radius-sm)",
                      border: "1px solid var(--sk-border-subtle)",
                      backgroundColor: "var(--sk-bg-canvas)",
                      fontSize: "var(--sk-text-xs)",
                    }}
                  >
                    <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "8px", flexWrap: "wrap" }}>
                      <div style={{ display: "flex", alignItems: "center", gap: "8px" }}>
                        <StatusBadge compact status={h.status} />
                        <span className="sk-mono">
                          rev {h.revisionNum} · observed={h.observedValue}
                          {h.baselineValue ? ` · baseline=${h.baselineValue}` : ""}
                        </span>
                      </div>
                      <span className="sk-mono" style={{ color: "var(--sk-text-muted)" }}>
                        {h.evaluatedAt}
                      </span>
                    </div>
                    {h.staleReason && (
                      <div style={{ marginTop: "4px", color: "var(--sk-status-stale-fg)" }}>
                        Stale reason: {h.staleReason}
                      </div>
                    )}
                    {h.caveats.length > 0 && (
                      <div style={{ marginTop: "4px", color: "var(--sk-text-muted)" }}>
                        Caveats: {h.caveats.join(" · ")}
                      </div>
                    )}
                  </div>
                ))}
              </div>
            )}
          </section>
        </>
      )}
    </main>
  );
}
