import { useMemo, useRef } from "react";
import type { CSSProperties } from "react";
import { ChartFrame } from "./ChartFrame.js";
import type { ChartLegendItem } from "./ChartFrame.js";
import type { ScientificDataOrigin } from "../components/DataOriginTag.js";

export interface DistributionSeries {
  id: string;
  label: string;
  origin: ScientificDataOrigin;
  values: readonly (number | null)[];
}

export interface DistributionPlotProps {
  title: string;
  subtitle?: string;
  source?: string;
  xLabel: string;
  unit: string;
  series: readonly DistributionSeries[];
  binCount?: number;
  width?: number;
  height?: number;
  onExport?: (format: "svg" | "png") => void;
  className?: string;
  style?: CSSProperties;
}

const DIST_STYLES: Record<string, { color: string; dash: string; shape: ChartLegendItem["shape"] }> = {
  measured: { color: "var(--sk-series-measured)", dash: "none", shape: "circle" },
  predicted: { color: "var(--sk-series-predicted)", dash: "6 3", shape: "diamond" },
  computed: { color: "var(--sk-series-computed)", dash: "8 3 2 3", shape: "square" },
  synthetic: { color: "var(--sk-series-synthetic)", dash: "2 3", shape: "triangle" },
  synthetic_fixture: { color: "var(--sk-series-synthetic)", dash: "2 3", shape: "triangle" },
  reference_example: { color: "var(--sk-series-baseline)", dash: "4 4", shape: "cross" },
};

/**
 * Multi-series histogram / step-density DistributionPlot with distinct stroke dashes,
 * explicit sample count, missingness count, and unit-labeled axes.
 */
export function DistributionPlot({
  title,
  subtitle,
  source,
  xLabel,
  unit,
  series,
  binCount = 20,
  width = 600,
  height = 280,
  onExport,
  className,
  style,
}: DistributionPlotProps) {
  const svgRef = useRef<SVGSVGElement | null>(null);

  const computed = useMemo(() => {
    let finiteTotal = 0;
    let missingTotal = 0;
    let minVal = Infinity;
    let maxVal = -Infinity;

    const cleanSeries = series.map((s) => {
      const vals: number[] = [];
      for (const v of s.values) {
        if (v != null && Number.isFinite(v)) {
          vals.push(v);
          if (v < minVal) minVal = v;
          if (v > maxVal) maxVal = v;
        } else {
          missingTotal++;
        }
      }
      finiteTotal += vals.length;
      return { ...s, vals };
    });

    if (!Number.isFinite(minVal)) {
      minVal = 0;
      maxVal = 1;
    }
    if (minVal === maxVal) {
      minVal -= 1;
      maxVal += 1;
    }

    const bins = Math.max(4, binCount);
    const step = (maxVal - minVal) / bins;
    let maxDensity = 0;

    const histograms = cleanSeries.map((s) => {
      const counts = new Array<number>(bins).fill(0);
      for (const v of s.vals) {
        const idx = Math.min(bins - 1, Math.max(0, Math.floor((v - minVal) / step)));
        counts[idx] = (counts[idx] ?? 0) + 1;
      }
      const norm = counts.map((c) => (s.vals.length > 0 ? c / s.vals.length : 0));
      for (const d of norm) {
        if (d > maxDensity) maxDensity = d;
      }
      return { ...s, counts, norm };
    });

    return { histograms, finiteTotal, missingTotal, minVal, maxVal, bins, step, maxDensity: maxDensity || 1 };
  }, [series, binCount]);

  const pad = { top: 16, right: 20, bottom: 42, left: 54 };
  const plotW = width - pad.left - pad.right;
  const plotH = height - pad.top - pad.bottom;

  const scaleX = (v: number) => pad.left + ((v - computed.minVal) / (computed.maxVal - computed.minVal)) * plotW;
  const scaleY = (d: number) => pad.top + plotH - (d / computed.maxDensity) * plotH;

  const defaultStyle = { color: "var(--sk-series-computed)", dash: "8 3 2 3", shape: "square" as const };
  const legend: ChartLegendItem[] = series.map((s) => {
    const st = DIST_STYLES[s.origin] ?? defaultStyle;
    return { id: s.id, label: s.label, color: st.color, shape: st.shape, dash: st.dash };
  });

  return (
    <ChartFrame
      title={title}
      subtitle={subtitle}
      source={source}
      units={unit}
      sampleCount={computed.finiteTotal}
      missingCount={computed.missingTotal}
      origins={Array.from(new Set(series.map((s) => s.origin)))}
      legend={legend}
      svgRef={svgRef}
      exportFileName={title.toLowerCase().replace(/[^a-z0-9]+/g, "-")}
      onExport={onExport}
      className={className}
      style={style}
    >
      <svg
        ref={svgRef}
        role="img"
        aria-label={`${title} distribution plot`}
        viewBox={`0 0 ${width} ${height}`}
        width={width}
        height={height}
        style={{ display: "block", maxWidth: "100%", height: "auto" }}
      >
        {[0, 0.25, 0.5, 0.75, 1].map((t) => {
          const py = pad.top + plotH * (1 - t);
          const xVal = computed.minVal + t * (computed.maxVal - computed.minVal);
          const px = scaleX(xVal);
          return (
            <g key={t}>
              <line x1={pad.left} y1={py} x2={pad.left + plotW} y2={py} stroke="var(--sk-plot-grid)" strokeWidth={1} />
              <text x={pad.left - 8} y={py + 3} textAnchor="end" fontSize="10" fill="var(--sk-plot-label)" fontFamily="var(--sk-font-mono)">
                {(t * computed.maxDensity * 100).toFixed(0)}%
              </text>
              <text x={px} y={pad.top + plotH + 15} textAnchor="middle" fontSize="10" fill="var(--sk-plot-label)" fontFamily="var(--sk-font-mono)">
                {xVal.toFixed(2)}
              </text>
            </g>
          );
        })}

        <line x1={pad.left} y1={pad.top + plotH} x2={pad.left + plotW} y2={pad.top + plotH} stroke="var(--sk-plot-axis)" strokeWidth={1.2} />
        <line x1={pad.left} y1={pad.top} x2={pad.left} y2={pad.top + plotH} stroke="var(--sk-plot-axis)" strokeWidth={1.2} />

        {computed.histograms.map((h) => {
          const st = DIST_STYLES[h.origin] ?? defaultStyle;
          const pts: string[] = [];
          for (let i = 0; i < h.norm.length; i++) {
            const x0 = scaleX(computed.minVal + i * computed.step);
            const x1 = scaleX(computed.minVal + (i + 1) * computed.step);
            const y = scaleY(h.norm[i] ?? 0);
            if (i === 0) pts.push(`M ${x0.toFixed(1)} ${(pad.top + plotH).toFixed(1)}`);
            pts.push(`L ${x0.toFixed(1)} ${y.toFixed(1)} L ${x1.toFixed(1)} ${y.toFixed(1)}`);
            if (i === h.norm.length - 1) pts.push(`L ${x1.toFixed(1)} ${(pad.top + plotH).toFixed(1)}`);
          }
          return (
            <path
              key={h.id}
              d={pts.join(" ")}
              fill={st.color}
              fillOpacity={0.1}
              stroke={st.color}
              strokeWidth={2}
              strokeDasharray={st.dash !== "none" ? st.dash : undefined}
            />
          );
        })}

        <text
          x={pad.left + plotW / 2}
          y={height - 8}
          textAnchor="middle"
          fill="var(--sk-text-primary)"
          fontSize="11"
          fontWeight="600"
          fontFamily="var(--sk-font-sans)"
        >
          {xLabel} ({unit})
        </text>
        <text
          x={14}
          y={pad.top + plotH / 2}
          textAnchor="middle"
          fill="var(--sk-text-primary)"
          fontSize="11"
          fontWeight="600"
          fontFamily="var(--sk-font-sans)"
          transform={`rotate(-90 14 ${pad.top + plotH / 2})`}
        >
          Proportion
        </text>
      </svg>
    </ChartFrame>
  );
}
