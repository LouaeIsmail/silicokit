import type { CSSProperties, ReactNode, RefObject } from "react";
import { Download } from "lucide-react";
import { DataOriginTag, SeriesShapeGlyph } from "../components/DataOriginTag.js";
import type { ScientificDataOrigin } from "../components/DataOriginTag.js";
import { exportSvgElement } from "../utils/formatters.js";

export interface ChartLegendItem {
  id: string;
  label: string;
  color: string;
  shape: "circle" | "diamond" | "square" | "triangle" | "cross";
  dash?: string;
}

export interface ChartFrameProps {
  title: string;
  subtitle?: string;
  source?: string;
  units?: string;
  sampleCount: number;
  missingCount?: number;
  downsampledLabel?: string;
  origins?: ScientificDataOrigin[];
  legend?: ChartLegendItem[];
  svgRef?: RefObject<SVGSVGElement | null>;
  exportFileName?: string;
  onExport?: (format: "svg" | "png") => void;
  children: ReactNode;
  footerNote?: string;
  className?: string;
  style?: CSSProperties;
}

/**
 * Shared scientific plot container guaranteeing every chart displays title, units,
 * source provenance, sample count n, missingness count, downsampling disclosure,
 * non-color-only legend swatches, and SVG/PNG export buttons.
 */
export function ChartFrame({
  title,
  subtitle,
  source,
  units,
  sampleCount,
  missingCount = 0,
  downsampledLabel,
  origins = [],
  legend = [],
  svgRef,
  exportFileName = "silicokit-plot",
  onExport,
  children,
  footerNote,
  className,
  style,
}: ChartFrameProps) {
  const triggerExport = (format: "svg" | "png") => {
    if (onExport) {
      onExport(format);
    } else if (svgRef?.current) {
      exportSvgElement(svgRef.current, exportFileName, format);
    }
  };

  return (
    <figure
      className={className}
      style={{
        margin: 0,
        display: "flex",
        flexDirection: "column",
        border: "1px solid var(--sk-border-default)",
        borderRadius: "var(--sk-radius-md)",
        backgroundColor: "var(--sk-bg-surface)",
        color: "var(--sk-text-primary)",
        fontFamily: "var(--sk-font-sans)",
        overflow: "hidden",
        ...style,
      }}
    >
      <figcaption
        style={{
          display: "flex",
          alignItems: "flex-start",
          justifyContent: "space-between",
          gap: "var(--sk-space-4)",
          padding: "8px 12px",
          borderBottom: "1px solid var(--sk-border-subtle)",
          backgroundColor: "var(--sk-bg-surface-subtle)",
        }}
      >
        <div style={{ minWidth: 0 }}>
          <div style={{ display: "flex", alignItems: "center", gap: "8px", flexWrap: "wrap" }}>
            <strong style={{ fontSize: "var(--sk-text-md)", fontWeight: 600 }}>{title}</strong>
            {origins.map((orig) => (
              <DataOriginTag key={orig} origin={orig} compact />
            ))}
            {downsampledLabel && (
              <span
                data-downsampled="true"
                style={{
                  padding: "1px 6px",
                  borderRadius: "var(--sk-radius-xs)",
                  border: "1px solid var(--sk-status-inconclusive-border)",
                  backgroundColor: "var(--sk-status-inconclusive-bg)",
                  color: "var(--sk-status-inconclusive-fg)",
                  fontFamily: "var(--sk-font-mono)",
                  fontSize: "var(--sk-text-2xs)",
                }}
              >
                Downsampled: {downsampledLabel}
              </span>
            )}
          </div>
          {subtitle && (
            <div style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)", marginTop: "2px" }}>
              {subtitle}
            </div>
          )}
          <div
            className="sk-tabular-nums"
            style={{
              marginTop: "4px",
              display: "flex",
              alignItems: "center",
              gap: "12px",
              flexWrap: "wrap",
              fontFamily: "var(--sk-font-mono)",
              fontSize: "var(--sk-text-2xs)",
              color: "var(--sk-text-muted)",
            }}
          >
            <span>n = {sampleCount.toLocaleString("en-US")}</span>
            <span>missing = {missingCount.toLocaleString("en-US")}</span>
            {units && <span>units: {units}</span>}
            {source && <span>source: {source}</span>}
          </div>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: "4px", flexShrink: 0 }}>
          <button
            type="button"
            onClick={() => triggerExport("svg")}
            aria-label={`Export ${title} as SVG`}
            className="sk-focusable"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: "4px",
              height: "24px",
              padding: "0 7px",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-secondary)",
              fontSize: "var(--sk-text-xs)",
              cursor: "pointer",
            }}
          >
            <Download size={11} aria-hidden="true" />
            SVG
          </button>
          <button
            type="button"
            onClick={() => triggerExport("png")}
            aria-label={`Export ${title} as PNG`}
            className="sk-focusable"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: "4px",
              height: "24px",
              padding: "0 7px",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-secondary)",
              fontSize: "var(--sk-text-xs)",
              cursor: "pointer",
            }}
          >
            <Download size={11} aria-hidden="true" />
            PNG
          </button>
        </div>
      </figcaption>

      {legend.length > 0 && (
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: "14px",
            flexWrap: "wrap",
            padding: "6px 12px",
            borderBottom: "1px solid var(--sk-border-subtle)",
            fontSize: "var(--sk-text-xs)",
            color: "var(--sk-text-secondary)",
          }}
        >
          {legend.map((item) => (
            <span key={item.id} style={{ display: "inline-flex", alignItems: "center", gap: "6px" }}>
              <svg width="18" height="10" viewBox="0 0 18 10" aria-hidden="true">
                <line
                  x1="0"
                  y1="5"
                  x2="18"
                  y2="5"
                  stroke={item.color}
                  strokeWidth="2"
                  strokeDasharray={item.dash && item.dash !== "none" ? item.dash : undefined}
                />
              </svg>
              <SeriesShapeGlyph shape={item.shape} color={item.color} size={10} />
              <span>{item.label}</span>
            </span>
          ))}
        </div>
      )}

      <div style={{ padding: "8px 12px", backgroundColor: "var(--sk-plot-bg)", overflowX: "auto" }}>
        {children}
      </div>

      {footerNote && (
        <div
          style={{
            padding: "5px 12px",
            borderTop: "1px solid var(--sk-border-subtle)",
            backgroundColor: "var(--sk-bg-surface-subtle)",
            fontSize: "var(--sk-text-2xs)",
            color: "var(--sk-text-muted)",
          }}
        >
          {footerNote}
        </div>
      )}
    </figure>
  );
}
