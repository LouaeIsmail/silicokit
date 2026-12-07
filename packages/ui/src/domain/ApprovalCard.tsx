import { useState } from "react";
import type { CSSProperties } from "react";
import { Globe, ShieldAlert, ShieldCheck, ShieldOff } from "lucide-react";
import { formatDecimalBytes } from "../utils/formatters.js";

export type ApprovalRiskLevel =
  | "read_only"
  | "local_write"
  | "heavy_compute"
  | "network_egress"
  | "system_control";

export interface ApprovalEgressPreview {
  destinationHost: string;
  byteCount?: number;
  files?: readonly string[];
}

export interface ApprovalCardProps {
  approvalId: string;
  toolName: string;
  serverId: string;
  riskLevel: ApprovalRiskLevel;
  summary: string;
  argsRedacted: Record<string, unknown>;
  egressPreview?: ApprovalEgressPreview;
  decision?: "pending" | "approved" | "denied" | "expired";
  requireJustification?: boolean;
  onApprove: (approvalId: string, justification?: string) => void;
  onDeny: (approvalId: string, justification?: string) => void;
  className?: string;
  style?: CSSProperties;
}

const RISK_LABELS: Record<ApprovalRiskLevel, { label: string; fg: string; bg: string; border: string }> = {
  read_only: {
    label: "Read only",
    fg: "var(--sk-status-neutral-fg)",
    bg: "var(--sk-status-neutral-bg)",
    border: "var(--sk-status-neutral-border)",
  },
  local_write: {
    label: "Local write",
    fg: "var(--sk-status-inconclusive-fg)",
    bg: "var(--sk-status-inconclusive-bg)",
    border: "var(--sk-status-inconclusive-border)",
  },
  heavy_compute: {
    label: "Heavy compute",
    fg: "var(--sk-status-running-fg)",
    bg: "var(--sk-status-running-bg)",
    border: "var(--sk-status-running-border)",
  },
  network_egress: {
    label: "Network egress",
    fg: "var(--sk-status-error-fg)",
    bg: "var(--sk-status-error-bg)",
    border: "var(--sk-status-error-border)",
  },
  system_control: {
    label: "System control",
    fg: "var(--sk-status-error-fg)",
    bg: "var(--sk-status-error-bg)",
    border: "var(--sk-status-error-border)",
  },
};

/**
 * Rust-enforced agent/MCP/remote approval card displaying risk level, exact redacted tool arguments,
 * explicit data-egress preview, and explicit Allow / Deny controls.
 */
export function ApprovalCard({
  approvalId,
  toolName,
  serverId,
  riskLevel,
  summary,
  argsRedacted,
  egressPreview,
  decision = "pending",
  requireJustification = false,
  onApprove,
  onDeny,
  className,
  style,
}: ApprovalCardProps) {
  const [justification, setJustification] = useState("");
  const risk = RISK_LABELS[riskLevel];
  const isPending = decision === "pending";

  return (
    <article
      aria-label={`Tool approval request: ${toolName}`}
      data-approval-id={approvalId}
      data-risk-level={riskLevel}
      className={className}
      style={{
        display: "flex",
        flexDirection: "column",
        gap: "8px",
        padding: "10px 12px",
        borderRadius: "var(--sk-radius-md)",
        border: `1px solid ${risk.border}`,
        backgroundColor: "var(--sk-bg-surface)",
        fontFamily: "var(--sk-font-sans)",
        fontSize: "var(--sk-text-xs)",
        ...style,
      }}
    >
      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "6px", flexWrap: "wrap" }}>
        <div style={{ display: "flex", alignItems: "center", gap: "5px", flexWrap: "wrap", minWidth: 0 }}>
          <ShieldAlert size={14} aria-hidden="true" style={{ color: risk.fg, flexShrink: 0 }} />
          <strong className="sk-mono" style={{ fontSize: "var(--sk-text-xs)", wordBreak: "break-word" }}>
            {toolName}
          </strong>
          <span className="sk-mono" style={{ color: "var(--sk-text-muted)", fontSize: "var(--sk-text-2xs)" }}>
            ({serverId})
          </span>
        </div>
        <span
          style={{
            padding: "1px 6px",
            borderRadius: "var(--sk-radius-xs)",
            border: `1px solid ${risk.border}`,
            backgroundColor: risk.bg,
            color: risk.fg,
            fontWeight: 600,
          }}
        >
          {risk.label}
        </span>
      </div>

      <p style={{ margin: 0, color: "var(--sk-text-primary)", fontSize: "var(--sk-text-sm)" }}>
        {summary}
      </p>

      {egressPreview && (
        <div
          data-egress-preview="true"
          style={{
            padding: "6px 8px",
            borderRadius: "var(--sk-radius-sm)",
            border: "1px solid var(--sk-status-error-border)",
            backgroundColor: "var(--sk-status-error-bg)",
            color: "var(--sk-text-primary)",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: "5px", fontWeight: 600, color: "var(--sk-status-error-fg)" }}>
            <Globe size={12} aria-hidden="true" />
            <span>External Data Egress Preview</span>
          </div>
          <div style={{ marginTop: "3px" }}>
            Destination: <code className="sk-mono">{egressPreview.destinationHost}</code>
            {egressPreview.byteCount != null && (
              <>
                {" · "}Size: <code className="sk-mono">{formatDecimalBytes(egressPreview.byteCount)}</code>
              </>
            )}
          </div>
          {egressPreview.files && egressPreview.files.length > 0 && (
            <div className="sk-mono" style={{ marginTop: "2px", color: "var(--sk-text-secondary)" }}>
              Files: {egressPreview.files.join(", ")}
            </div>
          )}
        </div>
      )}

      <pre
        aria-label="Redacted tool arguments"
        style={{
          margin: 0,
          padding: "8px",
          borderRadius: "var(--sk-radius-sm)",
          border: "1px solid var(--sk-border-subtle)",
          backgroundColor: "var(--sk-bg-canvas)",
          color: "var(--sk-text-primary)",
          fontFamily: "var(--sk-font-mono)",
          fontSize: "var(--sk-text-2xs)",
          overflowX: "auto",
          maxHeight: "150px",
        }}
      >
        {JSON.stringify(argsRedacted, null, 2)}
      </pre>

      {isPending ? (
        <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
          {requireJustification && (
            <input
              type="text"
              aria-label="Approval justification"
              value={justification}
              onChange={(e) => setJustification(e.target.value)}
              placeholder="Record scientific/operational justification…"
              className="sk-focusable"
              style={{
                height: "26px",
                padding: "0 8px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-border-default)",
                backgroundColor: "var(--sk-bg-surface)",
                color: "var(--sk-text-primary)",
                fontSize: "var(--sk-text-xs)",
              }}
            />
          )}
          <div style={{ display: "flex", justifyContent: "flex-end", gap: "6px" }}>
            <button
              type="button"
              onClick={() => onDeny(approvalId, justification.trim() || undefined)}
              className="sk-focusable"
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: "4px",
                height: "26px",
                padding: "0 10px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-border-default)",
                backgroundColor: "var(--sk-bg-surface)",
                color: "var(--sk-text-primary)",
                fontSize: "var(--sk-text-xs)",
                fontWeight: 500,
                cursor: "pointer",
              }}
            >
              <ShieldOff size={12} aria-hidden="true" />
              Deny
            </button>
            <button
              type="button"
              disabled={requireJustification && !justification.trim()}
              onClick={() => onApprove(approvalId, justification.trim() || undefined)}
              className="sk-focusable"
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: "4px",
                height: "26px",
                padding: "0 10px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-accent-btn-bg)",
                backgroundColor: "var(--sk-accent-btn-bg)",
                color: "var(--sk-accent-btn-fg, #FFFFFF)",
                WebkitTextFillColor: "var(--sk-accent-btn-fg, #FFFFFF)",
                WebkitAppearance: "none",
                appearance: "none",
                fontSize: "var(--sk-text-xs)",
                fontWeight: 600,
                cursor: requireJustification && !justification.trim() ? "not-allowed" : "pointer",
                opacity: requireJustification && !justification.trim() ? 0.65 : 1,
              }}
            >
              <ShieldCheck size={12} aria-hidden="true" />
              Approve once
            </button>
          </div>
        </div>
      ) : (
        <div className="sk-mono" style={{ color: "var(--sk-text-muted)" }}>
          Decision recorded: <strong>{decision}</strong>
        </div>
      )}
    </article>
  );
}
