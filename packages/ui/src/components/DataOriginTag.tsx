import type { CSSProperties } from "react";

export type ScientificDataOrigin =
  | "measured"
  | "predicted"
  | "computed"
  | "synthetic"
  | "synthetic_fixture"
  | "reference_example";

type CanonicalOrigin = "measured" | "predicted" | "computed" | "synthetic" | "reference_example";

function normalizeOrigin(origin: ScientificDataOrigin): CanonicalOrigin {
  return origin === "synthetic_fixture" ? "synthetic" : origin;
}

interface OriginSpec {
  label: string;
  shortLabel: string;
  color: string;
  borderStyle: CSSProperties["borderStyle"];
  shape: "circle" | "diamond" | "square" | "triangle" | "cross";
}

const ORIGIN_SPECS: Record<CanonicalOrigin, OriginSpec> = {
  measured: {
    label: "Measured",
    shortLabel: "Measured",
    color: "var(--sk-series-measured)",
    borderStyle: "solid",
    shape: "circle",
  },
  predicted: {
    label: "Predicted",
    shortLabel: "Predicted",
    color: "var(--sk-series-predicted)",
    borderStyle: "dashed",
    shape: "diamond",
  },
  computed: {
    label: "Computed",
    shortLabel: "Computed",
    color: "var(--sk-series-computed)",
    borderStyle: "dotted",
    shape: "square",
  },
  synthetic: {
    label: "Synthetic",
    shortLabel: "Synthetic",
    color: "var(--sk-series-synthetic)",
    borderStyle: "double",
    shape: "triangle",
  },
  reference_example: {
    label: "Reference example",
    shortLabel: "Reference",
    color: "var(--sk-series-baseline)",
    borderStyle: "solid",
    shape: "cross",
  },
};

export function SeriesShapeGlyph({
  shape,
  color,
  size = 10,
}: {
  shape: OriginSpec["shape"];
  color: string;
  size?: number;
}) {
  return (
    <svg width={size} height={size} viewBox="0 0 12 12" aria-hidden="true" style={{ flexShrink: 0 }}>
      {shape === "circle" && <circle cx="6" cy="6" r="4" fill={color} />}
      {shape === "diamond" && <polygon points="6,1 11,6 6,11 1,6" fill={color} />}
      {shape === "square" && <rect x="2" y="2" width="8" height="8" fill={color} />}
      {shape === "triangle" && (
        <polygon points="6,1.5 11,10.5 1,10.5" fill="none" stroke={color} strokeWidth="1.8" />
      )}
      {shape === "cross" && (
        <path d="M2 2 L10 10 M10 2 L2 10" stroke={color} strokeWidth="1.8" strokeLinecap="round" />
      )}
    </svg>
  );
}

export interface DataOriginTagProps {
  origin: ScientificDataOrigin;
  compact?: boolean;
  className?: string;
  style?: CSSProperties;
}

/**
 * Non-color-only data provenance tag combining distinct geometric shape,
 * border line pattern (solid/dashed/dotted/double), and explicit text label.
 */
export function DataOriginTag({ origin, compact = false, className, style }: DataOriginTagProps) {
  const canonical = normalizeOrigin(origin);
  const spec = ORIGIN_SPECS[canonical];

  const tagStyle: CSSProperties = {
    display: "inline-flex",
    alignItems: "center",
    gap: "5px",
    padding: compact ? "1px 5px" : "2px 7px",
    borderRadius: "var(--sk-radius-xs)",
    borderWidth: "1px",
    borderStyle: spec.borderStyle,
    borderColor: spec.color,
    backgroundColor: "var(--sk-bg-surface-subtle)",
    color: "var(--sk-text-primary)",
    fontFamily: "var(--sk-font-mono)",
    fontSize: "var(--sk-text-xs)",
    fontWeight: 500,
    lineHeight: 1.35,
    whiteSpace: "nowrap",
    ...style,
  };

  return (
    <span
      data-origin={canonical}
      data-shape={spec.shape}
      className={className}
      style={tagStyle}
      title={`Data origin: ${spec.label} (${spec.shape} marker, ${spec.borderStyle} border)`}
    >
      <SeriesShapeGlyph shape={spec.shape} color={spec.color} size={10} />
      <span>{compact ? spec.shortLabel : spec.label}</span>
    </span>
  );
}
