import { useMemo, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { ChartFrame } from "./ChartFrame.js";
import type { ChartLegendItem } from "./ChartFrame.js";
import type { ScientificDataOrigin } from "../components/DataOriginTag.js";
import { decimateSeriesLttb } from "../utils/formatters.js";

export interface ScatterPoint {
  id: string;
  label?: string;
  x: number;
  y: number;
}

export interface ScatterSeries {
  id: string;
  label: string;
  origin: ScientificDataOrigin;
  points: readonly ScatterPoint[];
}

export interface ScatterPlotProps {
  title: string;
  subtitle?: string;
  source?: string;
  xLabel: string;
  xUnit?: string;
  yLabel: string;
  yUnit?: string;
  series: readonly ScatterSeries[];
  showIdentityLine?: boolean;
  maxPointsPerSeries?: number;
  width?: number;
  height?: number;
  onSelectPoint?: (seriesId: string, point: ScatterPoint) => void;
  onExport?: (format: "svg" | "png") => void;
  className?: string;
  style?: CSSProperties;
}

const ORIGIN_STYLE: Record<
  string,
  { color: string; shape: ChartLegendItem["shape"]; dash: string }
> = {
  measured: { color: "var(--sk-series-measured)", shape: "circle", dash: "none" },
  predicted: { color: "var(--sk-series-predicted)", shape: "diamond", dash: "6 3" },
  computed: { color: "var(--sk-series-computed)", shape: "square", dash: "8 3 2 3" },
  synthetic: { color: "var(--sk-series-synthetic)", shape: "triangle", dash: "2 3" },
  synthetic_fixture: { color: "var(--sk-series-synthetic)", shape: "triangle", dash: "2 3" },
  reference_example: { color: "var(--sk-series-baseline)", shape: "cross", dash: "4 4" },
};

function renderMarker(shape: ChartLegendItem["shape"], cx: number, cy: number, color: string) {
  switch (shape) {
    case "circle":
      return <circle cx={cx} cy={cy} r={3.5} fill={color} />;
    case "diamond":
      return (
        <polygon
          points={`${cx},${cy - 4.2} ${cx + 4.2},${cy} ${cx},${cy + 4.2} ${cx - 4.2},${cy}`}
          fill={color}
        />
      );
    case "square":
      return <rect x={cx - 3.2} y={cy - 3.2} width={6.4} height={6.4} fill={color} />;
    case "triangle":
      return (
        <polygon
          points={`${cx},${cy - 4.2} ${cx + 4},${cy + 3.6} ${cx - 4},${cy + 3.6}`}
          fill="none"
          stroke={color}
          strokeWidth={1.6}
        />
      );
    case "cross":
      return (
        <path
          d={`M ${cx - 3.5} ${cy - 3.5} L ${cx + 3.5} ${cy + 3.5} M ${cx + 3.5} ${cy - 3.5} L ${cx - 3.5} ${cy + 3.5}`}
          stroke={color}
          strokeWidth={1.6}
        />
      );
  }
}

/**
 * Scientific ScatterPlot distinguishing measured, predicted, computed, and synthetic series
 * via non-color-only geometric markers, explicit missingness counts, LTTB downsampling disclosure,
 * and full SVG/PNG export.
 */
export function ScatterPlot({
  title,
  subtitle,
  source,
  xLabel,
  xUnit,
  yLabel,
  yUnit,
  series,
  showIdentityLine = false,
  maxPointsPerSeries = 1500,
  width = 620,
  height = 320,
  onSelectPoint,
  onExport,
  className,
  style,
}: ScatterPlotProps) {
  const svgRef = useRef<SVGSVGElement | null>(null);
  const [selected, setSelected] = useState<{ seriesLabel: string; point: ScatterPoint } | null>(null);

  const prepared = useMemo(() => {
    let totalFinite = 0;
    let totalMissing = 0;
    let anyDownsampled = false;
    let downsampledNote = "";

    const processedSeries = series.map((s) => {
      const finite: ScatterPoint[] = [];
      for (const pt of s.points) {
        if (Number.isFinite(pt.x) && Number.isFinite(pt.y)) {
          finite.push(pt);
        } else {
          totalMissing++;
        }
      }
      totalFinite += finite.length;
      const sorted = [...finite].sort((a, b) => a.x - b.x);
      const dec = decimateSeriesLttb(sorted, maxPointsPerSeries);
      if (dec.downsampled) {
        anyDownsampled = true;
        downsampledNote = dec.method ?? "LTTB";
      }
      return { ...s, points: dec.points };
    });

    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    for (const s of processedSeries) {
      for (const pt of s.points) {
        if (pt.x < minX) minX = pt.x;
        if (pt.x > maxX) maxX = pt.x;
        if (pt.y < minY) minY = pt.y;
        if (pt.y > maxY) maxY = pt.y;
      }
    }
    if (!Number.isFinite(minX)) {
      minX = 0;
      maxX = 1;
      minY = 0;
      maxY = 1;
    }
    if (minX === maxX) {
      minX -= 1;
      maxX += 1;
    }
    if (minY === maxY) {
      minY -= 1;
      maxY += 1;
    }
    return {
      processedSeries,
      totalFinite,
      totalMissing,
      downsampledLabel: anyDownsampled ? downsampledNote : undefined,
      minX,
      maxX,
      minY,
      maxY,
    };
  }, [series, maxPointsPerSeries]);

  const pad = { top: 18, right: 20, bottom: 44, left: 58 };
  const plotW = width - pad.left - pad.right;
  const plotH = height - pad.top - pad.bottom;

  const scaleX = (v: number) => pad.left + ((v - prepared.minX) / (prepared.maxX - prepared.minX)) * plotW;
  const scaleY = (v: number) => pad.top + plotH - ((v - prepared.minY) / (prepared.maxY - prepared.minY)) * plotH;

  const ticks = [0, 0.25, 0.5, 0.75, 1];
  const defaultOriginStyle = { color: "var(--sk-series-computed)", shape: "square" as const, dash: "8 3 2 3" };
  const legend: ChartLegendItem[] = series.map((s) => {
    const st = ORIGIN_STYLE[s.origin] ?? defaultOriginStyle;
    return { id: s.id, label: s.label, color: st.color, shape: st.shape, dash: st.dash };
  });

  const uniqueOrigins = Array.from(new Set(series.map((s) => s.origin)));
  const unitSummary = [xUnit, yUnit].filter(Boolean).join(" vs ") || undefined;

  return (
    <ChartFrame
      title={title}
      subtitle={subtitle}
      source={source}
      units={unitSummary}
      sampleCount={prepared.totalFinite}
      missingCount={prepared.totalMissing}
      downsampledLabel={prepared.downsampledLabel}
      origins={uniqueOrigins}
      legend={legend}
      svgRef={svgRef}
      exportFileName={title.toLowerCase().replace(/[^a-z0-9]+/g, "-")}
      onExport={onExport}
      footerNote={
        selected
          ? `Inspected: ${selected.seriesLabel} · ${selected.point.label ?? selected.point.id} (x=${selected.point.x.toFixed(4)}, y=${selected.point.y.toFixed(4)})`
          : "Click any point to inspect exact coordinates. Full-resolution data is preserved on raw export."
      }
      className={className}
      style={style}
    >
      <svg
        ref={svgRef}
        role="img"
        aria-label={`${title} scatter plot`}
        viewBox={`0 0 ${width} ${height}`}
        width={width}
        height={height}
        style={{ display: "block", maxWidth: "100%", height: "auto" }}
      >
        {/* Gridlines & Ticks */}
        {ticks.map((t) => {
          const xVal = prepared.minX + t * (prepared.maxX - prepared.minX);
          const yVal = prepared.minY + t * (prepared.maxY - prepared.minY);
          const px = scaleX(xVal);
          const py = scaleY(yVal);
          return (
            <g key={t}>
              <line x1={px} y1={pad.top} x2={px} y2={pad.top + plotH} stroke="var(--sk-plot-grid)" strokeWidth={1} />
              <line x1={pad.left} y1={py} x2={pad.left + plotW} y2={py} stroke="var(--sk-plot-grid)" strokeWidth={1} />
              <text
                x={px}
                y={pad.top + plotH + 16}
                textAnchor="middle"
                fill="var(--sk-plot-label)"
                fontSize="10"
                fontFamily="var(--sk-font-mono)"
              >
                {xVal.toFixed(2)}
              </text>
              <text
                x={pad.left - 8}
                y={py + 3}
                textAnchor="end"
                fill="var(--sk-plot-label)"
                fontSize="10"
                fontFamily="var(--sk-font-mono)"
              >
                {yVal.toFixed(2)}
              </text>
            </g>
          );
        })}

        {/* Axes */}
        <line x1={pad.left} y1={pad.top + plotH} x2={pad.left + plotW} y2={pad.top + plotH} stroke="var(--sk-plot-axis)" strokeWidth={1.2} />
        <line x1={pad.left} y1={pad.top} x2={pad.left} y2={pad.top + plotH} stroke="var(--sk-plot-axis)" strokeWidth={1.2} />

        {/* Optional y=x identity line */}
        {showIdentityLine && (() => {
          const lo = Math.max(prepared.minX, prepared.minY);
          const hi = Math.min(prepared.maxX, prepared.maxY);
          if (hi <= lo) return null;
          return (
            <line
              x1={scaleX(lo)}
              y1={scaleY(lo)}
              x2={scaleX(hi)}
              y2={scaleY(hi)}
              stroke="var(--sk-series-baseline)"
              strokeWidth={1.2}
              strokeDasharray="4 4"
            />
          );
        })()}

        {/* Series points */}
        {prepared.processedSeries.map((s) => {
          const st = ORIGIN_STYLE[s.origin] ?? defaultOriginStyle;
          return (
            <g key={s.id} data-series-id={s.id}>
              {s.points.map((pt) => {
                const cx = scaleX(pt.x);
                const cy = scaleY(pt.y);
                return (
                  <g
                    key={pt.id}
                    style={{ cursor: "pointer" }}
                    onClick={() => {
                      setSelected({ seriesLabel: s.label, point: pt });
                      onSelectPoint?.(s.id, pt);
                    }}
                  >
                    <title>{`${s.label} — ${pt.label ?? pt.id}: (${pt.x}, ${pt.y})`}</title>
                    {renderMarker(st.shape, cx, cy, st.color)}
                  </g>
                );
              })}
            </g>
          );
        })}

        {/* Axis Titles */}
        <text
          x={pad.left + plotW / 2}
          y={height - 8}
          textAnchor="middle"
          fill="var(--sk-text-primary)"
          fontSize="11"
          fontFamily="var(--sk-font-sans)"
          fontWeight="600"
        >
          {xLabel}
          {xUnit ? ` (${xUnit})` : ""}
        </text>
        <text
          x={14}
          y={pad.top + plotH / 2}
          textAnchor="middle"
          fill="var(--sk-text-primary)"
          fontSize="11"
          fontFamily="var(--sk-font-sans)"
          fontWeight="600"
          transform={`rotate(-90 14 ${pad.top + plotH / 2})`}
        >
          {yLabel}
          {yUnit ? ` (${yUnit})` : ""}
        </text>
      </svg>
    </ChartFrame>
  );
}
