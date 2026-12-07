import { useState } from "react";
import { Database, Download, FileUp, Layers, Search, Sliders, Undo2 } from "lucide-react";
import {
  DataOriginTag,
  EmptyState,
  VirtualTable,
  formatDecimalBytes,
} from "@silicokit/ui";
import type { ScientificDataOrigin } from "@silicokit/ui";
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

export interface PublicDatasetHit {
  source: "geo" | "cellxgene" | "arc_vca" | "scperturb" | "biomcp";
  accession: string;
  title: string;
  organism: string;
  assay: string;
  license: string;
  byteSize: number | null;
  publication?: string;
}

export interface LocalDatasetSummary {
  revisionId: string;
  name: string;
  format: "h5ad" | "parquet" | "csv" | "tsv" | "fasta" | "pdb" | "mmcif";
  origin: ScientificDataOrigin;
  rowCount: number;
  colCount: number;
  isSparse: boolean;
  normalizationState: string;
  featureNamespace: string;
  missingFraction: number | null;
  transformHistory: readonly string[];
}

export interface DataWorkspaceScreenProps {
  datasets: readonly LocalDatasetSummary[];
  selectedRevisionId?: string;
  previewRows: readonly Record<string, string | number | null>[];
  previewColumns: readonly string[];
  publicHits: readonly PublicDatasetHit[];
  offlineMode?: boolean;
  loading?: boolean;
  error?: ScreenErrorState | null;
  onSelectDataset: (revisionId: string) => void;
  onImportLocalFile: (path: string) => void;
  onSearchPublic: (source: PublicDatasetHit["source"], query: string) => void;
  onConfirmDownloadPublic: (hit: PublicDatasetHit) => void;
  onApplyTransform: (revisionId: string, op: string) => void;
  onRevertTransform: (revisionId: string) => void;
  onExportDataset: (revisionId: string, format: "parquet" | "csv" | "h5ad") => void;
}

/**
 * M04 Dataset Discovery, Import, Profiling & Reversible Preparation Screen.
 * Supports public GEO/CELLxGENE/Arc/scPerturb metadata search with explicit download confirmation,
 * sparse backed preview (never densifying huge matrices), and immutable original + reversible transforms.
 */
export function DataWorkspaceScreen({
  datasets,
  selectedRevisionId,
  previewRows,
  previewColumns,
  publicHits,
  offlineMode = false,
  loading = false,
  error,
  onSelectDataset,
  onImportLocalFile,
  onSearchPublic,
  onConfirmDownloadPublic,
  onApplyTransform,
  onRevertTransform,
  onExportDataset,
}: DataWorkspaceScreenProps) {
  const [source, setSource] = useState<PublicDatasetHit["source"]>("geo");
  const [query, setQuery] = useState("");
  const [importPath, setImportPath] = useState("");
  const [transformOp, setTransformOp] = useState("filter_genes");

  const active = datasets.find((d) => d.revisionId === selectedRevisionId) ?? datasets[0];

  return (
    <main aria-label="Dataset discovery and preparation" style={screenContainerStyle}>
      <ScreenHeader
        title="Data Workspace"
        subtitle="Import datasets, search public repositories, and apply reversible transforms."
        icon={<Database size={18} aria-hidden="true" />}
      />

      <ScreenErrorRegion error={error} />

      {/* Public Discovery & Local Import Strip */}
      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(320px, 1fr))", gap: "12px" }}>
        <section aria-label="Search public repositories" style={cardStyle}>
          <h2 style={sectionLabelStyle}>Public Repositories</h2>
          <div style={{ display: "flex", gap: "6px", flexWrap: "wrap" }}>
            <select
              aria-label="Public dataset source"
              value={source}
              onChange={(e) => setSource(e.target.value as PublicDatasetHit["source"])}
              className="sk-focusable"
              style={inputStyle}
            >
              <option value="geo">GEO</option>
              <option value="cellxgene">CELLxGENE</option>
              <option value="arc_vca">Arc / VCA</option>
              <option value="scperturb">scPerturb</option>
              <option value="biomcp">BioMCP</option>
            </select>
            <input
              type="search"
              aria-label="Search public datasets"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Accession, perturbation, tissue, or organism…"
              className="sk-focusable"
              style={{ ...inputStyle, flex: 1, minWidth: "160px" }}
            />
            <button
              type="button"
              disabled={offlineMode || !query.trim()}
              title={offlineMode ? "Network search unavailable in Offline Mode" : "Search public catalog metadata"}
              onClick={() => onSearchPublic(source, query.trim())}
              className="sk-focusable"
              style={buttonStyle("primary", offlineMode || !query.trim())}
            >
              <Search size={13} aria-hidden="true" />
              Search
            </button>
          </div>
          {publicHits.length > 0 && (
            <div style={{ display: "flex", flexDirection: "column", gap: "6px", maxHeight: "160px", overflowY: "auto" }}>
              {publicHits.map((hit) => (
                <div
                  key={`${hit.source}:${hit.accession}`}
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
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontWeight: 600 }}>
                      <code className="sk-mono">{hit.accession}</code> · {hit.title}
                    </div>
                    <div style={{ color: "var(--sk-text-muted)" }}>
                      {hit.organism} · {hit.assay} · {hit.license} · {formatDecimalBytes(hit.byteSize)}
                    </div>
                  </div>
                  <button
                    type="button"
                    disabled={offlineMode}
                    onClick={() => onConfirmDownloadPublic(hit)}
                    className="sk-focusable"
                    style={buttonStyle("default", offlineMode)}
                  >
                    <Download size={12} aria-hidden="true" />
                    Download
                  </button>
                </div>
              ))}
            </div>
          )}
        </section>

        <section aria-label="Import local biological data" style={cardStyle}>
          <h2 style={sectionLabelStyle}>Import Local File</h2>
          <p style={{ margin: 0, fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>
            H5AD, Parquet, CSV/TSV, FASTA, and PDB/mmCIF.
          </p>
          <div style={{ display: "flex", gap: "6px" }}>
            <input
              type="text"
              aria-label="Local dataset file path"
              value={importPath}
              onChange={(e) => setImportPath(e.target.value)}
              placeholder="/path/to/dataset.h5ad"
              className="sk-focusable sk-mono"
              style={{ ...inputStyle, flex: 1 }}
            />
            <button
              type="button"
              disabled={!importPath.trim()}
              onClick={() => {
                if (importPath.trim()) {
                  onImportLocalFile(importPath.trim());
                  setImportPath("");
                }
              }}
              className="sk-focusable"
              style={buttonStyle("default", !importPath.trim())}
            >
              <FileUp size={13} aria-hidden="true" />
              Import
            </button>
          </div>
        </section>
      </div>

      {loading ? (
        <ScreenLoadingSkeleton label="Profiling dataset…" rows={4} />
      ) : datasets.length === 0 ? (
        <EmptyState
          title="No datasets yet"
          description="Import a local file or search a public repository above."
          icon={<Layers size={18} aria-hidden="true" />}
        />
      ) : (
        <>
          {/* Dataset Selector & Reversible Preparation Bar */}
          {active && (
            <section aria-label="Active dataset profile and transforms" style={cardStyle}>
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: "8px" }}>
                <div style={{ display: "flex", alignItems: "center", gap: "8px", flexWrap: "wrap" }}>
                  <select
                    aria-label="Select project dataset revision"
                    value={active.revisionId}
                    onChange={(e) => onSelectDataset(e.target.value)}
                    className="sk-focusable"
                    style={inputStyle}
                  >
                    {datasets.map((d) => (
                      <option key={d.revisionId} value={d.revisionId}>
                        {d.name} ({d.format.toUpperCase()})
                      </option>
                    ))}
                  </select>
                  <DataOriginTag origin={active.origin} compact />
                  <span className="sk-mono" style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>
                    {active.rowCount.toLocaleString("en-US")} × {active.colCount.toLocaleString("en-US")} ·{" "}
                    {active.isSparse ? "Sparse backed" : "Dense"} · {active.normalizationState} · {active.featureNamespace}
                    {active.missingFraction != null ? ` · missing ${(active.missingFraction * 100).toFixed(1)}%` : ""}
                  </span>
                </div>

                <div style={{ display: "flex", alignItems: "center", gap: "6px", flexWrap: "wrap" }}>
                  <select
                    aria-label="Select preparation transform"
                    value={transformOp}
                    onChange={(e) => setTransformOp(e.target.value)}
                    className="sk-focusable"
                    style={inputStyle}
                  >
                    <option value="filter_genes">Filter low-count genes</option>
                    <option value="map_feature_ids">Map feature IDs</option>
                    <option value="normalize_total">Normalize total (CP10K)</option>
                    <option value="log1p">log1p transform</option>
                  </select>
                  <button
                    type="button"
                    onClick={() => onApplyTransform(active.revisionId, transformOp)}
                    className="sk-focusable"
                    style={buttonStyle("default")}
                  >
                    <Sliders size={12} aria-hidden="true" />
                    Apply Transform
                  </button>
                  <button
                    type="button"
                    disabled={active.transformHistory.length === 0}
                    title={active.transformHistory.length === 0 ? "Original dataset has no derived transforms to revert" : "Revert latest transform"}
                    onClick={() => onRevertTransform(active.revisionId)}
                    className="sk-focusable"
                    style={buttonStyle("default", active.transformHistory.length === 0)}
                  >
                    <Undo2 size={12} aria-hidden="true" />
                    Revert
                  </button>
                  <button
                    type="button"
                    onClick={() => onExportDataset(active.revisionId, "parquet")}
                    className="sk-focusable"
                    style={buttonStyle("default")}
                  >
                    Export Parquet
                  </button>
                </div>
              </div>

              {previewColumns.length > 0 && (
                <VirtualTable<Record<string, string | number | null>>
                  ariaLabel={`Dataset preview for ${active.name}`}
                  rows={previewRows}
                  getRowKey={(_, idx) => `${active.revisionId}-row-${idx}`}
                  height={240}
                  columns={previewColumns.map((col) => ({
                    key: col,
                    header: col,
                    mono: true,
                    sortable: true,
                    getValue: (r) => r[col] ?? null,
                  }))}
                />
              )}
            </section>
          )}
        </>
      )}
    </main>
  );
}
