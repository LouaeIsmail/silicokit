import type { CSSProperties } from "react";
import {
  AlertCircle,
  CheckCircle2,
  Circle,
  CircleDashed,
  Clock,
  HelpCircle,
  Loader2,
  PackageCheck,
  PackageX,
  XCircle,
} from "lucide-react";

/**
 * Honest SilicoKit status union (assertions, runs, and model installation states).
 * Accepts canonical snake_case plus legacy hyphenated aliases for compatibility.
 */
export type SilicoKitStatus =
  | "draft"
  | "pending"
  | "running"
  | "criterion_met"
  | "criterion_not_met"
  | "criterion-met"
  | "criterion-not-met"
  | "inconclusive"
  | "stale"
  | "error"
  | "installed"
  | "not_installed";

type NormalizedStatus =
  | "draft"
  | "pending"
  | "running"
  | "criterion_met"
  | "criterion_not_met"
  | "inconclusive"
  | "stale"
  | "error"
  | "installed"
  | "not_installed";

function normalizeStatus(status: SilicoKitStatus): NormalizedStatus {
  if (status === "criterion-met") return "criterion_met";
  if (status === "criterion-not-met") return "criterion_not_met";
  return status;
}

interface StatusConfig {
  label: string;
  fg: string;
  bg: string;
  border: string;
  tooltip?: string;
}

const STATUS_CONFIG: Record<NormalizedStatus, StatusConfig> = {
  draft: {
    label: "Draft",
    fg: "var(--sk-status-neutral-fg)",
    bg: "var(--sk-status-neutral-bg)",
    border: "var(--sk-status-neutral-border)",
  },
  pending: {
    label: "Pending",
    fg: "var(--sk-status-neutral-fg)",
    bg: "var(--sk-status-neutral-bg)",
    border: "var(--sk-status-neutral-border)",
  },
  running: {
    label: "Running",
    fg: "var(--sk-status-running-fg)",
    bg: "var(--sk-status-running-bg)",
    border: "var(--sk-status-running-border)",
  },
  criterion_met: {
    label: "Criterion met",
    fg: "var(--sk-status-met-fg)",
    bg: "var(--sk-status-met-bg)",
    border: "var(--sk-status-met-border)",
    tooltip: "Executable criterion satisfied on inspected artifacts — not automatic proof of biological truth.",
  },
  criterion_not_met: {
    label: "Criterion not met",
    fg: "var(--sk-status-not-met-fg)",
    bg: "var(--sk-status-not-met-bg)",
    border: "var(--sk-status-not-met-border)",
    tooltip: "Executable criterion not satisfied under the declared metric, scope, and threshold.",
  },
  inconclusive: {
    label: "Inconclusive",
    fg: "var(--sk-status-inconclusive-fg)",
    bg: "var(--sk-status-inconclusive-bg)",
    border: "var(--sk-status-inconclusive-border)",
    tooltip: "Insufficient data, non-finite metric, or unmet preconditions prevented evaluation.",
  },
  stale: {
    label: "Stale",
    fg: "var(--sk-status-stale-fg)",
    bg: "var(--sk-status-stale-bg)",
    border: "var(--sk-status-stale-border)",
    tooltip: "An upstream dependency changed since this evaluation ran; re-evaluation required.",
  },
  error: {
    label: "Error",
    fg: "var(--sk-status-error-fg)",
    bg: "var(--sk-status-error-bg)",
    border: "var(--sk-status-error-border)",
  },
  installed: {
    label: "Installed",
    fg: "var(--sk-status-met-fg)",
    bg: "var(--sk-status-met-bg)",
    border: "var(--sk-status-met-border)",
  },
  not_installed: {
    label: "Not installed",
    fg: "var(--sk-status-neutral-fg)",
    bg: "var(--sk-status-neutral-bg)",
    border: "var(--sk-status-neutral-border)",
  },
};

function StatusIcon({ status }: { status: NormalizedStatus }) {
  const size = 12;
  switch (status) {
    case "draft":
      return <CircleDashed size={size} aria-hidden="true" />;
    case "pending":
      return <Clock size={size} aria-hidden="true" />;
    case "running":
      return <Loader2 size={size} aria-hidden="true" />;
    case "criterion_met":
      return <CheckCircle2 size={size} aria-hidden="true" />;
    case "criterion_not_met":
      return <XCircle size={size} aria-hidden="true" />;
    case "inconclusive":
      return <HelpCircle size={size} aria-hidden="true" />;
    case "stale":
      return <Circle size={size} aria-hidden="true" />;
    case "error":
      return <AlertCircle size={size} aria-hidden="true" />;
    case "installed":
      return <PackageCheck size={size} aria-hidden="true" />;
    case "not_installed":
      return <PackageX size={size} aria-hidden="true" />;
  }
}

export interface StatusBadgeProps {
  status: SilicoKitStatus;
  label?: string;
  title?: string;
  compact?: boolean;
  className?: string;
  style?: CSSProperties;
}

export function StatusBadge({
  status,
  label,
  title,
  compact = false,
  className,
  style,
}: StatusBadgeProps) {
  const norm = normalizeStatus(status);
  const cfg = STATUS_CONFIG[norm];
  const resolvedLabel = label ?? cfg.label;

  const badgeStyle: CSSProperties = {
    display: "inline-flex",
    alignItems: "center",
    gap: "4px",
    padding: compact ? "1px 6px" : "2px 7px",
    borderRadius: "var(--sk-radius-xs)",
    border: `1px solid ${cfg.border}`,
    backgroundColor: cfg.bg,
    color: cfg.fg,
    fontFamily: "var(--sk-font-sans)",
    fontSize: compact ? "var(--sk-text-xs)" : "var(--sk-text-sm)",
    fontWeight: 500,
    lineHeight: 1.3,
    whiteSpace: "nowrap",
    ...style,
  };

  return (
    <span
      role="status"
      data-status={norm}
      title={title ?? cfg.tooltip}
      className={className}
      style={badgeStyle}
    >
      <StatusIcon status={norm} />
      <span>{resolvedLabel}</span>
    </span>
  );
}
