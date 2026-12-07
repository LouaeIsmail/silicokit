import { useState } from "react";
import { Compass, FlaskConical, Info, RefreshCw, Search } from "lucide-react";
import { EmptyState, StatusBadge, VirtualTable } from "@silicokit/ui";
import {
  buttonStyle,
  cardStyle,
  inputStyle,
  screenContainerStyle,
  ScreenErrorRegion,
  ScreenHeader,
  ScreenLoadingSkeleton,
} from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export type CoverageMatchKind = "measured_exact" | "measured_partial" | "no_indexed_match" | "unknown";

export interface CoverageCatalogRow {
  id: string;
  accession: string;
  sourceName: string;
  sourceRevision: string;
  cellContext: string;
  perturbation: string;
  assay: string;
  organism: string;
  doseOrTime?: string;
  matchKind: CoverageMatchKind;
  license: string;
  publication?: string;
}

export interface CoverageExplorerScreenProps {
  indexRevision: string;
  indexedRowCount: number;
  rows: readonly CoverageCatalogRow[];
  offlineMode?: boolean;
  loading?: boolean;
  error?: ScreenErrorState | null;
  onSearch: (filters: { cellContext: string; perturbation: string; organism: string }) => void;
  onRefreshIndex: () => void;
  onCreateDraftFromRow: (row: CoverageCatalogRow) => void;
}

/**
 * M09 Experiment Coverage Explorer Screen:
 * Searches a bounded, declared local index of public perturbation experiments (Arc/scPerturb),
 * distinguishes exact vs partial vs no_indexed_match vs unknown, enforces explicit non-novelty
 * disclaimers, and links compatible rows to a manual experiment draft.
 */
export function CoverageExplorerScreen({
  indexRevision,
  indexedRowCount,
  rows,
  offlineMode = false,
  loading = false,
  error,
  onSearch,
  onRefreshIndex,
  onCreateDraftFromRow,
}: CoverageExplorerScreenProps) {
  const [cellContext, setCellContext] = useState("");
  const [perturbation, setPerturbation] = useState("");
  const [organism, setOrganism] = useState("");

  return (
    <main aria-label="Experiment coverage explorer" style={screenContainerStyle}>
      <ScreenHeader
        title="Coverage Explorer"
        subtitle={`Catalog ${indexRevision} · ${indexedRowCount.toLocaleString("en-US")} entries`}
        icon={<Compass size={18} aria-hidden="true" />}
        actions={
          <button
            type="button"
            disabled={offlineMode}
            title={offlineMode ? "Catalog refresh disabled in Offline Mode" : "Refresh cached coverage catalog"}
            onClick={onRefreshIndex}
            className="sk-focusable"
            style={buttonStyle("default", offlineMode)}
          >
            <RefreshCw size={13} aria-hidden="true" />
            Refresh Index
          </button>
        }
      />

      {/* Mandatory Non-Novelty Disclaimer */}
      <div
        role="note"
        data-non-novelty-disclaimer="true"
        style={{
          display: "flex",
          alignItems: "center",
          gap: "8px",
          padding: "8px 10px",
          borderRadius: "var(--sk-radius-sm)",
          border: "1px solid var(--sk-border-default)",
          backgroundColor: "var(--sk-bg-surface-subtle)",
          fontSize: "var(--sk-text-xs)",
          color: "var(--sk-text-secondary)",
        }}
      >
        <Info size={14} aria-hidden="true" style={{ color: "var(--sk-accent-text)", flexShrink: 0 }} />
        <span>
          Limited to the local catalog ({indexRevision}). No match here does not imply biological novelty.
        </span>
      </div>

      <ScreenErrorRegion error={error} />

      <section aria-label="Filter indexed experimental measurements" style={cardStyle}>
        <div style={{ display: "flex", gap: "8px", flexWrap: "wrap" }}>
          <input
            type="text"
            aria-label="Filter by cell context"
            value={cellContext}
            onChange={(e) => setCellContext(e.target.value)}
            placeholder="Cell line / context (e.g., K562, A549)…"
            className="sk-focusable"
            style={{ ...inputStyle, flex: 1, minWidth: "160px" }}
          />
          <input
            type="text"
            aria-label="Filter by perturbation"
            value={perturbation}
            onChange={(e) => setPerturbation(e.target.value)}
            placeholder="Perturbation / drug / gene…"
            className="sk-focusable"
            style={{ ...inputStyle, flex: 1, minWidth: "160px" }}
          />
          <input
            type="text"
            aria-label="Filter by organism"
            value={organism}
            onChange={(e) => setOrganism(e.target.value)}
            placeholder="Organism (e.g., Homo sapiens)…"
            className="sk-focusable"
            style={{ ...inputStyle, width: "180px" }}
          />
          <button
            type="button"
            onClick={() => onSearch({ cellContext, perturbation, organism })}
            className="sk-focusable"
            style={buttonStyle("primary")}
          >
            <Search size={13} aria-hidden="true" />
            Search Catalog
          </button>
        </div>
      </section>

      {loading ? (
        <ScreenLoadingSkeleton label="Searching coverage catalog…" rows={4} />
      ) : rows.length === 0 ? (
        <EmptyState
          title="No matching entries"
          description="No entries matched in this catalog revision. This does not imply novelty."
        />
      ) : (
        <VirtualTable
          ariaLabel="Indexed experimental coverage results"
          rows={rows}
          getRowKey={(r) => r.id}
          height={340}
          columns={[
            { key: "acc", header: "Accession", mono: true, sortable: true, width: 120, getValue: (r) => r.accession },
            { key: "ctx", header: "Cell Context", sortable: true, width: 120, getValue: (r) => r.cellContext },
            { key: "pert", header: "Perturbation", mono: true, sortable: true, width: 140, getValue: (r) => r.perturbation },
            { key: "assay", header: "Assay", sortable: true, width: 110, getValue: (r) => r.assay },
            {
              key: "match",
              header: "Match",
              width: 145,
              getValue: (r) => r.matchKind,
              renderCell: (r) => (
                <StatusBadge
                  compact
                  status={
                    r.matchKind === "measured_exact"
                      ? "criterion_met"
                      : r.matchKind === "measured_partial"
                        ? "inconclusive"
                        : "draft"
                  }
                  label={r.matchKind}
                />
              ),
            },
            { key: "src", header: "Source", width: 110, getValue: (r) => r.sourceName },
            {
              key: "action",
              header: "Draft",
              width: 110,
              getValue: (r) => r.id,
              renderCell: (r) => (
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    onCreateDraftFromRow(r);
                  }}
                  className="sk-focusable"
                  style={{
                    display: "inline-flex",
                    alignItems: "center",
                    gap: "4px",
                    height: "20px",
                    padding: "0 6px",
                    borderRadius: "var(--sk-radius-xs)",
                    border: "1px solid var(--sk-border-default)",
                    backgroundColor: "var(--sk-bg-surface)",
                    color: "var(--sk-accent-text)",
                    fontSize: "var(--sk-text-2xs)",
                    cursor: "pointer",
                  }}
                >
                  <FlaskConical size={10} aria-hidden="true" />
                  Use draft
                </button>
              ),
            },
          ]}
        />
      )}
    </main>
  );
}
