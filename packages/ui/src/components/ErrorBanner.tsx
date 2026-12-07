import { useState } from "react";
import type { CSSProperties } from "react";
import { AlertTriangle, ChevronDown, ChevronRight, RefreshCw, X } from "lucide-react";

export interface ErrorBannerProps {
  code?: string;
  title?: string;
  message: string;
  remediation?: string;
  details?: string;
  recoverable?: boolean;
  onRetry?: () => void;
  onCancel?: () => void;
  onDismiss?: () => void;
  className?: string;
  style?: CSSProperties;
}

/**
 * Actionable error banner displaying structured error code, remediation guidance,
 * collapsible technical details, and safe retry/cancel/dismiss actions.
 */
export function ErrorBanner({
  code,
  title = "Action could not complete",
  message,
  remediation,
  details,
  recoverable = true,
  onRetry,
  onCancel,
  onDismiss,
  className,
  style,
}: ErrorBannerProps) {
  const [showDetails, setShowDetails] = useState(false);

  return (
    <div
      role="alert"
      aria-live="assertive"
      className={className}
      style={{
        display: "flex",
        flexDirection: "column",
        gap: "var(--sk-space-3)",
        padding: "var(--sk-space-5) var(--sk-space-6)",
        borderRadius: "var(--sk-radius-md)",
        border: "1px solid var(--sk-status-error-border)",
        backgroundColor: "var(--sk-status-error-bg)",
        color: "var(--sk-status-error-fg)",
        fontFamily: "var(--sk-font-sans)",
        fontSize: "var(--sk-text-sm)",
        ...style,
      }}
    >
      <div style={{ display: "flex", alignItems: "flex-start", gap: "var(--sk-space-4)" }}>
        <AlertTriangle size={16} aria-hidden="true" style={{ flexShrink: 0, marginTop: "1px" }} />
        <div style={{ flex: 1, minWidth: 0 }}>
          <div style={{ display: "flex", alignItems: "center", gap: "var(--sk-space-3)", flexWrap: "wrap" }}>
            <strong style={{ fontWeight: 600 }}>{title}</strong>
            {code && (
              <code
                style={{
                  fontFamily: "var(--sk-font-mono)",
                  fontSize: "var(--sk-text-xs)",
                  padding: "1px 5px",
                  borderRadius: "var(--sk-radius-xs)",
                  border: "1px solid var(--sk-status-error-border)",
                  backgroundColor: "var(--sk-bg-surface)",
                }}
              >
                {code}
              </code>
            )}
          </div>
          <p style={{ margin: "4px 0 0 0", color: "var(--sk-text-primary)", lineHeight: 1.45 }}>
            {message}
          </p>
          {remediation && (
            <p style={{ margin: "4px 0 0 0", color: "var(--sk-text-secondary)", lineHeight: 1.45 }}>
              <strong>Next step:</strong> {remediation}
            </p>
          )}
        </div>
        {onDismiss && (
          <button
            type="button"
            onClick={onDismiss}
            aria-label="Dismiss error"
            className="sk-focusable"
            style={{
              display: "inline-flex",
              alignItems: "center",
              justifyContent: "center",
              width: "24px",
              height: "24px",
              borderRadius: "var(--sk-radius-xs)",
              border: "none",
              background: "transparent",
              color: "var(--sk-status-error-fg)",
              cursor: "pointer",
            }}
          >
            <X size={14} aria-hidden="true" />
          </button>
        )}
      </div>

      {(onRetry || onCancel || details) && (
        <div style={{ display: "flex", alignItems: "center", gap: "var(--sk-space-3)", paddingLeft: "24px" }}>
          {recoverable && onRetry && (
            <button
              type="button"
              onClick={onRetry}
              className="sk-focusable"
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: "5px",
                height: "var(--sk-control-height-sm)",
                padding: "0 var(--sk-space-4)",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-status-error-border)",
                backgroundColor: "var(--sk-bg-surface)",
                color: "var(--sk-status-error-fg)",
                fontFamily: "var(--sk-font-sans)",
                fontSize: "var(--sk-text-xs)",
                fontWeight: 500,
                cursor: "pointer",
              }}
            >
              <RefreshCw size={12} aria-hidden="true" />
              Retry
            </button>
          )}
          {onCancel && (
            <button
              type="button"
              onClick={onCancel}
              className="sk-focusable"
              style={{
                height: "var(--sk-control-height-sm)",
                padding: "0 var(--sk-space-4)",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-border-default)",
                backgroundColor: "var(--sk-bg-surface)",
                color: "var(--sk-text-primary)",
                fontFamily: "var(--sk-font-sans)",
                fontSize: "var(--sk-text-xs)",
                cursor: "pointer",
              }}
            >
              Cancel
            </button>
          )}
          {details && (
            <button
              type="button"
              onClick={() => setShowDetails((prev) => !prev)}
              aria-expanded={showDetails}
              className="sk-focusable"
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: "4px",
                border: "none",
                background: "transparent",
                color: "var(--sk-text-secondary)",
                fontFamily: "var(--sk-font-sans)",
                fontSize: "var(--sk-text-xs)",
                cursor: "pointer",
              }}
            >
              {showDetails ? <ChevronDown size={12} aria-hidden="true" /> : <ChevronRight size={12} aria-hidden="true" />}
              Technical details
            </button>
          )}
        </div>
      )}

      {details && showDetails && (
        <pre
          style={{
            margin: "0 0 0 24px",
            padding: "var(--sk-space-4)",
            borderRadius: "var(--sk-radius-sm)",
            border: "1px solid var(--sk-border-subtle)",
            backgroundColor: "var(--sk-bg-surface)",
            color: "var(--sk-text-primary)",
            fontFamily: "var(--sk-font-mono)",
            fontSize: "var(--sk-text-xs)",
            overflowX: "auto",
            whiteSpace: "pre-wrap",
            wordBreak: "break-word",
          }}
        >
          {details}
        </pre>
      )}
    </div>
  );
}
