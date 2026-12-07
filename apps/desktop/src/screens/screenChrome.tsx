import type { CSSProperties, ReactNode } from "react";
import { ErrorBanner } from "@silicokit/ui";

export interface ScreenErrorState {
  code?: string;
  message: string;
  remediation?: string;
  details?: string;
  recoverable?: boolean;
}

export const screenContainerStyle: CSSProperties = {
  display: "flex",
  flexDirection: "column",
  gap: "var(--sk-space-5)",
  padding: "var(--sk-space-5) var(--sk-space-6)",
  minHeight: 0,
  minWidth: 0,
  width: "100%",
  color: "var(--sk-text-primary)",
  fontFamily: "var(--sk-font-sans)",
  fontSize: "var(--sk-text-base)",
};

export const cardStyle: CSSProperties = {
  display: "flex",
  flexDirection: "column",
  gap: "var(--sk-space-3)",
  padding: "var(--sk-space-4) var(--sk-space-5)",
  minWidth: 0,
  borderRadius: "var(--sk-radius-md)",
  border: "1px solid var(--sk-border-subtle)",
  backgroundColor: "var(--sk-bg-surface)",
};

export const subtleCardStyle: CSSProperties = {
  ...cardStyle,
  backgroundColor: "var(--sk-bg-surface-subtle)",
  border: "1px solid var(--sk-border-subtle)",
};

export const sectionLabelStyle: CSSProperties = {
  margin: 0,
  fontSize: "var(--sk-text-xs)",
  fontWeight: 600,
  textTransform: "uppercase",
  letterSpacing: "var(--sk-tracking-wide)",
  color: "var(--sk-text-muted)",
};

export const inputStyle: CSSProperties = {
  height: "var(--sk-control-height)",
  padding: "0 8px",
  minWidth: 0,
  maxWidth: "100%",
  borderRadius: "var(--sk-radius-sm)",
  border: "1px solid var(--sk-border-default)",
  backgroundColor: "var(--sk-bg-surface)",
  color: "var(--sk-text-primary)",
  fontFamily: "var(--sk-font-sans)",
  fontSize: "var(--sk-text-sm)",
};

export const monoInputStyle: CSSProperties = {
  ...inputStyle,
  fontFamily: "var(--sk-font-mono)",
  fontSize: "var(--sk-text-xs)",
};

export function buttonStyle(variant: "primary" | "default" | "danger" = "default", disabled = false): CSSProperties {
  const base: CSSProperties = {
    display: "inline-flex",
    alignItems: "center",
    justifyContent: "center",
    gap: "6px",
    height: "var(--sk-control-height)",
    padding: "0 12px",
    borderRadius: "var(--sk-radius-sm)",
    fontFamily: "var(--sk-font-sans)",
    fontSize: "var(--sk-text-sm)",
    fontWeight: variant === "primary" ? 600 : 500,
    whiteSpace: "nowrap",
    cursor: disabled ? "not-allowed" : "pointer",
    opacity: disabled ? 0.65 : 1,
    WebkitAppearance: "none",
    appearance: "none",
    WebkitTextFillColor: "currentColor",
  };
  if (variant === "primary") {
    return {
      ...base,
      border: "1px solid var(--sk-accent-btn-bg)",
      backgroundColor: "var(--sk-accent-btn-bg)",
      color: "var(--sk-accent-btn-fg, #FFFFFF)",
      WebkitTextFillColor: "var(--sk-accent-btn-fg, #FFFFFF)",
    };
  }
  if (variant === "danger") {
    return {
      ...base,
      border: "1px solid var(--sk-status-error-border)",
      backgroundColor: "var(--sk-status-error-bg)",
      color: "var(--sk-status-error-fg)",
      WebkitTextFillColor: "var(--sk-status-error-fg)",
    };
  }
  return {
    ...base,
    border: "1px solid var(--sk-border-default)",
    backgroundColor: "var(--sk-bg-surface)",
    color: "var(--sk-text-primary)",
    WebkitTextFillColor: "var(--sk-text-primary)",
  };
}

export function ScreenHeader({
  title,
  subtitle,
  icon,
  actions,
}: {
  title: string;
  subtitle?: string;
  icon?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <header
      style={{
        display: "flex",
        alignItems: "flex-start",
        justifyContent: "space-between",
        gap: "var(--sk-space-4)",
        flexWrap: "wrap",
        paddingBottom: "var(--sk-space-4)",
        borderBottom: "1px solid var(--sk-border-subtle)",
      }}
    >
      <div style={{ display: "flex", alignItems: "flex-start", gap: "10px", minWidth: 0 }}>
        {icon && (
          <div style={{ color: "var(--sk-accent-text)", marginTop: "2px", flexShrink: 0 }}>
            {icon}
          </div>
        )}
        <div style={{ minWidth: 0 }}>
          <h1
            style={{
              margin: 0,
              fontSize: "var(--sk-text-lg)",
              fontWeight: 600,
              lineHeight: "var(--sk-leading-tight)",
              color: "var(--sk-text-primary)",
            }}
          >
            {title}
          </h1>
          {subtitle && (
            <p
              style={{
                margin: "3px 0 0 0",
                fontSize: "var(--sk-text-sm)",
                color: "var(--sk-text-secondary)",
              }}
            >
              {subtitle}
            </p>
          )}
        </div>
      </div>
      {actions && (
        <div style={{ display: "flex", alignItems: "center", gap: "var(--sk-space-2)", flexWrap: "wrap" }}>
          {actions}
        </div>
      )}
    </header>
  );
}

/**
 * Honest skeleton loader — rendered strictly while real async work is in progress.
 */
export function ScreenLoadingSkeleton({ label = "Loading workbench data…", rows = 3 }: { label?: string; rows?: number }) {
  return (
    <div
      role="status"
      aria-busy="true"
      aria-label={label}
      style={{ display: "flex", flexDirection: "column", gap: "10px" }}
    >
      <div style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-muted)" }}>{label}</div>
      {Array.from({ length: rows }, (_, i) => (
        <div
          key={i}
          style={{
            height: i === 0 ? "44px" : "28px",
            borderRadius: "var(--sk-radius-sm)",
            backgroundColor: "var(--sk-bg-surface-subtle)",
            border: "1px solid var(--sk-border-subtle)",
          }}
        />
      ))}
    </div>
  );
}

export function ScreenErrorRegion({
  error,
  onRetry,
  onDismiss,
}: {
  error?: ScreenErrorState | null;
  onRetry?: () => void;
  onDismiss?: () => void;
}) {
  if (!error) return null;
  return (
    <ErrorBanner
      code={error.code}
      message={error.message}
      remediation={error.remediation}
      details={error.details}
      recoverable={error.recoverable}
      onRetry={onRetry}
      onDismiss={onDismiss}
    />
  );
}
