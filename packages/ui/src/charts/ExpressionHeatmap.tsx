import { useMemo, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { ChartFrame } from "./ChartFrame.js";
import type { ScientificDataOrigin } from "../components/DataOriginTag.js";

export interface ExpressionHeatmapProps {
  title: string;
  subtitle?: string;
  source?: string;
  unit: string;
  origin: ScientificDataOrigin;
  rowLabels: readonly string[];
  colLabels: readonly string[];
  /** Matrix [row][col]; null or non-finite values render as explicit hatched missing cells. */
  values: readonly (readonly (number | null)[])[];
  /** Symmetric diverging scale clamp (e.g. max abs log2FC); auto-computed if omitted. */
  maxAbsValue?: number;
  cellWidth?: number;
  cellHeight?: number;
  onSelectCell?: (row: number, col: number, value: number | null) => void;
  onExport?: (format: "svg" | "png") => void;
  className?: string;
  style?: CSSProperties;
}

/**
 * Colorblind-safe diverging blue <-> neutral <-> terracotta interpolation (NEVER red/green!).
 */
function divergingColor(val: number, maxAbs: number): string {
  const norm = Math.max(-1, Math.min(1, val / Math.max(1e-9, maxAbs)));
  // Low (-1): #215B8E (33,91,142); Mid (0): #F3F5F7 (243,245,247); High (+1): #B34D2E (179,77,46)
  if (norm < 0) {
    const t = -norm;
    const r = Math.round(243 + (33 - 243) * t);
    const g = Math.round(245 + (91 - 245) * t);
    const b = Math.round(247 + (142 - 247) * t);
    return `rgb(${r},${g},${b})`;
  }
  const t = norm;
  const r = Math.round(243 + (179 - 243) * t);
  const g = Math.round(245 + (77 - 245) * t);
  const b = Math.round(247 + (46 - 247) * t);
  return `rgb(${r},${g},${b})`;
}

function truncateLabel(s: string, maxChars = 16): string {
  return s.length > maxChars ? `${s.slice(0, maxChars - 1)}…` : s;
}

/**
 * Scientific Expression / Log-Fold-Change Heatmap using neutral colorblind-safe diverging encoding
 * (blue <-> off-white <-> terracotta, zero red/green biological judgement), explicit NA hatching,
 * and long gene ID truncation with full hover tooltips.
 */
export function ExpressionHeatmap({
  title,
  subtitle,
  source,
  unit,
  origin,
  rowLabels,
  colLabels,
  values,
  maxAbsValue,
  cellWidth = 34,
  cellHeight = 20,
  onSelectCell,
  onExport,
  className,
  style,
}: ExpressionHeatmapProps) {
  const svgRef = useRef<SVGSVGElement | null>(null);
  const [inspected, setInspected] = useState<{ row: string; col: string; val: number | null } | null>(null);

  const stats = useMemo(() => {
    let finite = 0;
    let missing = 0;
    let maxA = 0;
    for (let r = 0; r < rowLabels.length; r++) {
      for (let c = 0; c < colLabels.length; c++) {
        const v = values[r]?.[c];
        if (v != null && Number.isFinite(v)) {
          finite++;
          if (Math.abs(v) > maxA) maxA = Math.abs(v);
        } else {
          missing++;
        }
      }
    }
    return { finite, missing, maxAbs: maxAbsValue ?? (maxA || 1) };
  }, [rowLabels, colLabels, values, maxAbsValue]);

  const labelW = 132;
  const topH = 44;
  const legendH = 32;
  const width = labelW + colLabels.length * cellWidth + 24;
  const height = topH + rowLabels.length * cellHeight + legendH + 12;

  return (
    <ChartFrame
      title={title}
      subtitle={subtitle}
      source={source}
      units={unit}
      sampleCount={stats.finite}
      missingCount={stats.missing}
      origins={[origin]}
      svgRef={svgRef}
      exportFileName={title.toLowerCase().replace(/[^a-z0-9]+/g, "-")}
      onExport={onExport}
      footerNote={
        inspected
          ? `Inspected: ${inspected.row} × ${inspected.col} = ${inspected.val != null && Number.isFinite(inspected.val) ? `${inspected.val.toFixed(4)} ${unit}` : "Missing (NA)"}`
          : "Blue = negative, terracotta = positive. Hatched cells indicate missing values."
      }
      className={className}
      style={style}
    >
      <svg
        ref={svgRef}
        role="img"
        aria-label={`${title} expression heatmap`}
        viewBox={`0 0 ${width} ${height}`}
        width={width}
        height={height}
        style={{ display: "block" }}
      >
        <defs>
          <pattern id="sk-na-hatch" width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
            <rect width="6" height="6" fill="var(--sk-plot-missing-fill)" />
            <line x1="0" y1="0" x2="0" y2="6" stroke="var(--sk-plot-axis)" strokeWidth="1.2" />
          </pattern>
        </defs>

        {/* Column headers */}
        {colLabels.map((col, c) => (
          <text
            key={col}
            x={labelW + c * cellWidth + cellWidth / 2}
            y={topH - 8}
            textAnchor="middle"
            fill="var(--sk-plot-label)"
            fontSize="10"
            fontFamily="var(--sk-font-mono)"
          >
            <title>{col}</title>
            {truncateLabel(col, 8)}
          </text>
        ))}

        {/* Rows & Cells */}
        {rowLabels.map((row, r) => {
          const y = topH + r * cellHeight;
          return (
            <g key={row}>
              <text
                x={labelW - 8}
                y={y + cellHeight / 2 + 3.5}
                textAnchor="end"
                fill="var(--sk-text-primary)"
                fontSize="10.5"
                fontFamily="var(--sk-font-mono)"
              >
                <title>{row}</title>
                {truncateLabel(row, 16)}
              </text>
              {colLabels.map((col, c) => {
                const v = values[r]?.[c] ?? null;
                const isMissing = v == null || !Number.isFinite(v);
                return (
                  <rect
                    key={`${r}-${c}`}
                    x={labelW + c * cellWidth}
                    y={y}
                    width={cellWidth - 1}
                    height={cellHeight - 1}
                    fill={isMissing ? "url(#sk-na-hatch)" : divergingColor(v, stats.maxAbs)}
                    stroke="var(--sk-plot-bg)"
                    strokeWidth={0.5}
                    style={{ cursor: "pointer" }}
                    onClick={() => {
                      setInspected({ row, col, val: v });
                      onSelectCell?.(r, c, v);
                    }}
                  >
                    <title>
                      {`${row} × ${col}: ${isMissing ? "Missing (NA)" : `${v.toFixed(4)} ${unit}`}`}
                    </title>
                  </rect>
                );
              })}
            </g>
          );
        })}

        {/* Colorbar Legend */}
        <g transform={`translate(${labelW}, ${topH + rowLabels.length * cellHeight + 12})`}>
          {[-1, -0.5, 0, 0.5, 1].map((step, idx) => (
            <rect
              key={step}
              x={idx * 28}
              y={0}
              width={28}
              height={10}
              fill={divergingColor(step * stats.maxAbs, stats.maxAbs)}
              stroke="var(--sk-border-subtle)"
              strokeWidth={0.5}
            />
          ))}
          <text x={0} y={22} fontSize="9.5" fill="var(--sk-plot-label)" fontFamily="var(--sk-font-mono)">
            -{stats.maxAbs.toFixed(2)}
          </text>
          <text x={70} y={22} textAnchor="middle" fontSize="9.5" fill="var(--sk-plot-label)" fontFamily="var(--sk-font-mono)">
            0 ({unit})
          </text>
          <text x={140} y={22} textAnchor="end" fontSize="9.5" fill="var(--sk-plot-label)" fontFamily="var(--sk-font-mono)">
            +{stats.maxAbs.toFixed(2)}
          </text>
        </g>
      </svg>
    </ChartFrame>
  );
}
