import { useState } from "react";
import { BarChart3, Download, FileText } from "lucide-react";
import {
  DataOriginTag,
  DistributionPlot,
  EmptyState,
  ExpressionHeatmap,
  RankedTokenChart,
  ScatterPlot,
  SequenceViewer,
  TabBar,
  VirtualTable,
} from "@silicokit/ui";
import type {
  DistributionSeries,
  ImportedStructureAtom,
  RankedTokenEntry,
  ScatterSeries,
  ScientificDataOrigin,
} from "@silicokit/ui";
import {
  buttonStyle,
  screenContainerStyle,
  ScreenErrorRegion,
  ScreenHeader,
  ScreenLoadingSkeleton,
} from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export interface ExpressionTableRow {
  geneId: string;
  geneSymbol: string;
  controlExpression: number | null;
  predictedExpression: number | null;
  logFoldChange: number | null;
  stage1Rank: number | null;
  origin: ScientificDataOrigin;
}

export interface ResultsInspectorScreenProps {
  runId?: string;
  runLabel?: string;
  decoderLabel?: string;
  lfcUnit?: string;
  tableRows: readonly ExpressionTableRow[];
  rankedTokens: readonly RankedTokenEntry[];
  scatterSeries: readonly ScatterSeries[];
  heatmapData?: {
    rowLabels: readonly string[];
    colLabels: readonly string[];
    values: readonly (readonly (number | null)[])[];
    unit: string;
    origin: ScientificDataOrigin;
  };
  distributionSeries: readonly DistributionSeries[];
  sequenceData?: {
    sequenceId: string;
    sequence: string;
    perResidueNorms?: readonly number[];
    importedStructure?: {
      sourceFileName: string;
      format: "pdb" | "mmcif";
      caAtoms: readonly ImportedStructureAtom[];
    };
  };
  loading?: boolean;
  error?: ScreenErrorState | null;
  onExportReport: (format: "markdown" | "html" | "pdf") => void;
  onExportTableCsv: () => void;
}

/**
 * M05 Analysis & Scientific Artifact Inspector Screen:
 * Stage 1 ranked residual tokens vs Stage 2 continuous expression/LFC, virtualized 100k+ row table,
 * scatter/heatmap/distribution/sequence/PDB viewers, non-color-only data-origin tags,
 * and MD/HTML/PDF/CSV/SVG/PNG exports. Zero placeholder fake charts.
 */
export function ResultsInspectorScreen({
  runId,
  runLabel,
  decoderLabel = "unspecified",
  lfcUnit = "log2_fc",
  tableRows,
  rankedTokens,
  scatterSeries,
  heatmapData,
  distributionSeries,
  sequenceData,
  loading = false,
  error,
  onExportReport,
  onExportTableCsv,
}: ResultsInspectorScreenProps) {
  const [activeTab, setActiveTab] = useState("tokens");

  const hasAnyData =
    tableRows.length > 0 ||
    rankedTokens.length > 0 ||
    scatterSeries.length > 0 ||
    heatmapData != null ||
    distributionSeries.length > 0 ||
    sequenceData != null;

  return (
    <main aria-label="Results and scientific artifact inspector" style={screenContainerStyle}>
      <ScreenHeader
        title="Results Inspector"
        subtitle={runLabel ? `Run ${runId ?? ""} · ${runLabel}` : "Inspect ranked tokens, expression tables, plots, and sequences."}
        icon={<BarChart3 size={18} aria-hidden="true" />}
        actions={
          <>
            <button
              type="button"
              disabled={!hasAnyData}
              onClick={() => onExportReport("markdown")}
              className="sk-focusable"
              style={buttonStyle("default", !hasAnyData)}
            >
              <FileText size={12} aria-hidden="true" />
              Export MD
            </button>
            <button
              type="button"
              disabled={!hasAnyData}
              onClick={() => onExportReport("html")}
              className="sk-focusable"
              style={buttonStyle("default", !hasAnyData)}
            >
              Export HTML
            </button>
            <button
              type="button"
              disabled={!hasAnyData}
              onClick={() => onExportReport("pdf")}
              className="sk-focusable"
              style={buttonStyle("primary", !hasAnyData)}
            >
              <Download size={12} aria-hidden="true" />
              Export PDF Report
            </button>
          </>
        }
      />

      <ScreenErrorRegion error={error} />

      {loading ? (
        <ScreenLoadingSkeleton label="Loading artifacts…" rows={5} />
      ) : !hasAnyData ? (
        <EmptyState
          title="No results loaded"
          description="Run an experiment or choose a completed run from the sidebar."
          icon={<BarChart3 size={18} aria-hidden="true" />}
        />
      ) : (
        <>
          <TabBar
            ariaLabel="Artifact inspector views"
            activeId={activeTab}
            onSelect={setActiveTab}
            tabs={[
              { id: "tokens", label: `Tokens (${rankedTokens.length})` },
              { id: "table", label: `Expression Table (${tableRows.length})` },
              { id: "plots", label: "Plots" },
              { id: "sequence", label: "Sequence & Structure" },
            ]}
          />

          {activeTab === "tokens" && (
            rankedTokens.length > 0 ? (
              <RankedTokenChart
                decoderLabel={decoderLabel}
                lfcUnit={lfcUnit}
                entries={rankedTokens}
                source={runId}
              />
            ) : (
              <EmptyState
                title="No residual tokens"
                description="Residual token outputs are produced by two-stage models such as CellGemma E4B."
              />
            )
          )}

          {activeTab === "table" && (
            tableRows.length > 0 ? (
              <VirtualTable
                ariaLabel="Gene expression and log-fold change table"
                rows={tableRows}
                getRowKey={(r) => r.geneId}
                height={380}
                onExportCsv={onExportTableCsv}
                columns={[
                  { key: "geneId", header: "Feature ID", mono: true, sortable: true, width: 170, getValue: (r) => r.geneId },
                  { key: "symbol", header: "Symbol", mono: true, sortable: true, width: 110, getValue: (r) => r.geneSymbol },
                  {
                    key: "origin",
                    header: "Origin",
                    width: 115,
                    getValue: (r) => r.origin,
                    renderCell: (r) => <DataOriginTag origin={r.origin} compact />,
                  },
                  { key: "rank", header: "Stage 1 Rank", align: "right", sortable: true, width: 100, getValue: (r) => r.stage1Rank },
                  { key: "ctrl", header: "Control", unit: "log1p", align: "right", sortable: true, getValue: (r) => r.controlExpression },
                  { key: "pred", header: "Predicted", unit: "log1p", align: "right", sortable: true, getValue: (r) => r.predictedExpression },
                  { key: "lfc", header: "LFC", unit: lfcUnit, align: "right", sortable: true, getValue: (r) => r.logFoldChange },
                ]}
              />
            ) : (
              <EmptyState title="No expression rows" description="Select a run that outputs expression or metric tables." />
            )
          )}

          {activeTab === "plots" && (
            <div style={{ display: "flex", flexDirection: "column", gap: "12px" }}>
              {scatterSeries.length > 0 && (
                <ScatterPlot
                  title="Observed vs Predicted Comparison"
                  xLabel="Reference / Control"
                  xUnit={lfcUnit}
                  yLabel="Predicted"
                  yUnit={lfcUnit}
                  showIdentityLine
                  series={scatterSeries}
                  source={runId}
                />
              )}
              {heatmapData && (
                <ExpressionHeatmap
                  title="Per-Condition Expression & LFC Matrix"
                  unit={heatmapData.unit}
                  origin={heatmapData.origin}
                  rowLabels={heatmapData.rowLabels}
                  colLabels={heatmapData.colLabels}
                  values={heatmapData.values}
                  source={runId}
                />
              )}
              {distributionSeries.length > 0 && (
                <DistributionPlot
                  title="Value Distribution Comparison"
                  xLabel="Magnitude"
                  unit={lfcUnit}
                  series={distributionSeries}
                  source={runId}
                />
              )}
              {scatterSeries.length === 0 && !heatmapData && distributionSeries.length === 0 && (
                <EmptyState
                  title="No plottable artifacts"
                  description="Charts appear when numeric outputs are available."
                />
              )}
            </div>
          )}

          {activeTab === "sequence" && (
            sequenceData ? (
              <SequenceViewer
                sequenceId={sequenceData.sequenceId}
                sequence={sequenceData.sequence}
                perResidueNorms={sequenceData.perResidueNorms}
                importedStructure={sequenceData.importedStructure}
              />
            ) : (
              <EmptyState
                title="No sequence or structure loaded"
                description="Run ESM-2 or import a PDB/mmCIF file."
              />
            )
          )}
        </>
      )}
    </main>
  );
}
