import type { CSSProperties, ReactNode } from "react";

export interface EmptyStateAction {
  label: string;
  onClick: () => void;
  variant?: "primary" | "secondary";
  disabled?: boolean;
  disabledReason?: string;
}

export interface EmptyStateProps {
  title: string;
  description: string;
  icon?: ReactNode;
  primaryAction?: EmptyStateAction;
  secondaryAction?: EmptyStateAction;
  className?: string;
  style?: CSSProperties;
}

/**
 * Dense, honest workbench empty state (no marketing copy or giant hero cards).
 */
export function EmptyState({
  title,
  description,
  icon,
  primaryAction,
  secondaryAction,
  className,
  style,
}: EmptyStateProps) {
  return (
    <div
      role="region"
      aria-label={title}
      className={className}
      style={{
        display: "flex",
        flexDirection: "column",
        alignItems: "center",
        justifyContent: "center",
        textAlign: "center",
        gap: "var(--sk-space-3)",
        padding: "var(--sk-space-12) var(--sk-space-8)",
        border: "1px dashed var(--sk-border-default)",
        borderRadius: "var(--sk-radius-md)",
        backgroundColor: "var(--sk-bg-surface-subtle)",
        color: "var(--sk-text-secondary)",
        fontFamily: "var(--sk-font-sans)",
        ...style,
      }}
    >
      {icon && (
        <div style={{ color: "var(--sk-text-muted)", display: "flex", alignItems: "center" }}>
          {icon}
        </div>
      )}
      <div
        style={{
          color: "var(--sk-text-primary)",
          fontSize: "var(--sk-text-md)",
          fontWeight: 600,
        }}
      >
        {title}
      </div>
      <p
        style={{
          margin: 0,
          maxWidth: "460px",
          fontSize: "var(--sk-text-sm)",
          lineHeight: "var(--sk-leading-normal)",
          color: "var(--sk-text-secondary)",
        }}
      >
        {description}
      </p>
      {(primaryAction || secondaryAction) && (
        <div style={{ display: "flex", gap: "var(--sk-space-3)", marginTop: "var(--sk-space-2)" }}>
          {primaryAction && (
            <button
              type="button"
              onClick={primaryAction.onClick}
              disabled={primaryAction.disabled}
              title={primaryAction.disabled ? primaryAction.disabledReason : undefined}
              className="sk-focusable"
              style={{
                height: "var(--sk-control-height)",
                padding: "0 var(--sk-space-6)",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-accent-btn-bg)",
                backgroundColor: "var(--sk-accent-btn-bg)",
                color: "var(--sk-accent-btn-fg, #FFFFFF)",
                WebkitTextFillColor: "var(--sk-accent-btn-fg, #FFFFFF)",
                WebkitAppearance: "none",
                appearance: "none",
                fontFamily: "var(--sk-font-sans)",
                fontSize: "var(--sk-text-sm)",
                fontWeight: 600,
                cursor: primaryAction.disabled ? "not-allowed" : "pointer",
                opacity: primaryAction.disabled ? 0.65 : 1,
              }}
            >
              {primaryAction.label}
            </button>
          )}
          {secondaryAction && (
            <button
              type="button"
              onClick={secondaryAction.onClick}
              disabled={secondaryAction.disabled}
              title={secondaryAction.disabled ? secondaryAction.disabledReason : undefined}
              className="sk-focusable"
              style={{
                height: "var(--sk-control-height)",
                padding: "0 var(--sk-space-6)",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-border-default)",
                backgroundColor: "var(--sk-bg-surface)",
                color: "var(--sk-text-primary)",
                fontFamily: "var(--sk-font-sans)",
                fontSize: "var(--sk-text-sm)",
                fontWeight: 500,
                cursor: secondaryAction.disabled ? "not-allowed" : "pointer",
                opacity: secondaryAction.disabled ? 0.55 : 1,
              }}
            >
              {secondaryAction.label}
            </button>
          )}
        </div>
      )}
    </div>
  );
}
