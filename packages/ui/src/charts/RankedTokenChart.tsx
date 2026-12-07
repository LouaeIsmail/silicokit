import { useRef } from "react";
import type { CSSProperties } from "react";
import { ChartFrame } from "./ChartFrame.js";

export interface RankedTokenEntry {
  rank: number;
  geneSymbol: string;
  /** Stage 1: discrete residual rank token emitted by the foundation model. */
  stage1Token: string;
  /** Stage 2: continuous predicted log-fold change reconstructed by ExpressionDecoder (null if undecoded). */
  stage2LogFoldChange: number | null;
  /** Optional continuous predicted expression value. */
  stage2Expression?: number | null;
}

export interface RankedTokenChartProps {
  title?: string;
  subtitle?: string;
  source?: string;
  decoderLabel: string;
  lfcUnit?: string;
  entries: readonly RankedTokenEntry[];
  maxDisplay?: number;
  onSelectEntry?: (entry: RankedTokenEntry) => void;
  onExport?: (format: "svg" | "png") => void;
  className?: string;
  style?: CSSProperties;
}

/**
 * Two-stage CellGemma inspection chart explicitly separating:
 * - Stage 1: Discrete ranked residual gene tokens (left column)
 * - Stage 2: Continuous ExpressionDecoder log-fold change bars (right column, neutral blue/terracotta)
 */
export function RankedTokenChart({
  title = "Residual Tokens & Decoded LFC",
  subtitle,
  source,
  decoderLabel,
  lfcUnit = "log2_fc",
  entries,
  maxDisplay = 20,
  onSelectEntry,
  onExport,
  className,
  style,
}: RankedTokenChartProps) {
  const svgRef = useRef<SVGSVGElement | null>(null);
  const shown = entries.slice(0, maxDisplay);
  const downsampledLabel =
    entries.length > maxDisplay ? `Top ${maxDisplay} of ${entries.length.toLocaleString("en-US")} ranked tokens` : undefined;

  const missingCount = entries.filter(
    (e) => e.stage2LogFoldChange == null || !Number.isFinite(e.stage2LogFoldChange),
  ).length;

  const maxAbsLfc = Math.max(
    0.5,
    ...shown
      .map((e) => (e.stage2LogFoldChange != null && Number.isFinite(e.stage2LogFoldChange) ? Math.abs(e.stage2LogFoldChange) : 0)),
  );

  const rowH = 22;
  const headerH = 30;
  const stage1X = 12;
  const dividerX = 285;
  const barOriginX = 435;
  const barHalfW = 115;
  const width = 620;
  const height = headerH + shown.length * rowH + 18;

  return (
    <ChartFrame
      title={title}
      subtitle={subtitle ?? `Decoder: ${decoderLabel}`}
      source={source}
      units={lfcUnit}
      sampleCount={entries.length}
      missingCount={missingCount}
      downsampledLabel={downsampledLabel}
      origins={["predicted"]}
      svgRef={svgRef}
      exportFileName="silicokit-ranked-tokens-stage1-stage2"
      onExport={onExport}
      footerNote="Stage 1 residual tokens and Stage 2 decoded log-fold change. Blue = negative, terracotta = positive."
      className={className}
      style={style}
    >
      <svg
        ref={svgRef}
        role="img"
        aria-label={`${title} two-stage chart`}
        viewBox={`0 0 ${width} ${height}`}
        width={width}
        height={height}
        style={{ display: "block", maxWidth: "100%", height: "auto" }}
      >
        {/* Stage Headers */}
        <text x={stage1X} y={18} fontSize="11" fontWeight="600" fill="var(--sk-text-primary)" fontFamily="var(--sk-font-sans)">
          Stage 1 · Ranked Residual Tokens
        </text>
        <line x1={dividerX} y1={6} x2={dividerX} y2={height - 8} stroke="var(--sk-border-default)" strokeWidth={1} strokeDasharray="3 3" />
        <text x={dividerX + 12} y={18} fontSize="11" fontWeight="600" fill="var(--sk-text-primary)" fontFamily="var(--sk-font-sans)">
          Stage 2 · Decoded LFC ({lfcUnit})
        </text>

        {/* Zero baseline for Stage 2 bars */}
        <line x1={barOriginX} y1={headerH - 4} x2={barOriginX} y2={height - 10} stroke="var(--sk-plot-axis)" strokeWidth={1} />

        {shown.map((entry, idx) => {
          const y = headerH + idx * rowH;
          const lfc = entry.stage2LogFoldChange;
          const hasLfc = lfc != null && Number.isFinite(lfc);
          const barW = hasLfc ? (Math.abs(lfc) / maxAbsLfc) * barHalfW : 0;
          const barX = hasLfc && lfc < 0 ? barOriginX - barW : barOriginX;
          const barColor = hasLfc && lfc < 0 ? "var(--sk-div-low)" : "var(--sk-div-high)";

          return (
            <g
              key={`${entry.rank}-${entry.geneSymbol}`}
              style={{ cursor: onSelectEntry ? "pointer" : "default" }}
              onClick={() => onSelectEntry?.(entry)}
            >
              <text x={stage1X} y={y + 14} fontSize="10" fill="var(--sk-text-muted)" fontFamily="var(--sk-font-mono)">
                #{entry.rank}
              </text>
              <text x={stage1X + 34} y={y + 14} fontSize="10.5" fontWeight="600" fill="var(--sk-text-primary)" fontFamily="var(--sk-font-mono)">
                <title>{entry.geneSymbol}</title>
                {entry.geneSymbol.length > 14 ? `${entry.geneSymbol.slice(0, 13)}…` : entry.geneSymbol}
              </text>
              <text x={stage1X + 148} y={y + 14} fontSize="10" fill="var(--sk-accent-text)" fontFamily="var(--sk-font-mono)">
                {entry.stage1Token}
              </text>

              {hasLfc ? (
                <>
                  <rect x={barX} y={y + 4} width={Math.max(2, barW)} height={12} rx={2} fill={barColor} />
                  <text
                    x={width - 8}
                    y={y + 14}
                    textAnchor="end"
                    fontSize="10"
                    fill="var(--sk-text-secondary)"
                    fontFamily="var(--sk-font-mono)"
                  >
                    {lfc >= 0 ? `+${lfc.toFixed(3)}` : lfc.toFixed(3)}
                  </text>
                </>
              ) : (
                <text x={barOriginX + 8} y={y + 14} fontSize="10" fill="var(--sk-text-muted)" fontFamily="var(--sk-font-mono)">
                  Not decoded (NA)
                </text>
              )}
            </g>
          );
        })}
      </svg>
    </ChartFrame>
  );
}
