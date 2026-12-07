import type { CSSProperties, ReactNode } from "react";

export interface ToolbarAction {
  id: string;
  label: string;
  icon?: ReactNode;
  shortcut?: string;
  variant?: "primary" | "default" | "danger";
  disabled?: boolean;
  disabledReason?: string;
  active?: boolean;
  onClick: () => void;
}

export interface ToolbarProps {
  left?: ReactNode;
  actions?: ToolbarAction[];
  right?: ReactNode;
  ariaLabel?: string;
  className?: string;
  style?: CSSProperties;
}

/**
 * Compact macOS IDE top toolbar supporting contextual Run/Validate/Cancel controls
 * with accessible labels, explicit disabled reasons, and keyboard shortcut hints.
 */
export function Toolbar({
  left,
  actions = [],
  right,
  ariaLabel = "Workspace toolbar",
  className,
  style,
}: ToolbarProps) {
  return (
    <div
      role="toolbar"
      aria-label={ariaLabel}
      className={className}
      style={{
        display: "flex",
        alignItems: "center",
        justifyContent: "space-between",
        flexWrap: "wrap",
        gap: "var(--sk-space-3)",
        minHeight: "var(--sk-toolbar-height)",
        padding: "5px var(--sk-space-6)",
        borderBottom: "1px solid var(--sk-border-subtle)",
        backgroundColor: "var(--sk-bg-surface)",
        fontFamily: "var(--sk-font-sans)",
        ...style,
      }}
    >
      <div style={{ display: "flex", alignItems: "center", gap: "var(--sk-space-3)", minWidth: 0, flexWrap: "wrap" }}>
        {left}
      </div>

      {actions.length > 0 && (
        <div style={{ display: "flex", alignItems: "center", gap: "var(--sk-space-2)", flexWrap: "wrap" }}>
          {actions.map((action) => {
            const isPrimary = action.variant === "primary";
            const isDanger = action.variant === "danger";
            const bg = isPrimary
              ? "var(--sk-accent-btn-bg)"
              : isDanger
                ? "var(--sk-status-error-bg)"
                : action.active
                  ? "var(--sk-bg-selected)"
                  : "var(--sk-bg-surface)";
            const borderColor = isPrimary
              ? "var(--sk-accent-btn-bg)"
              : isDanger
                ? "var(--sk-status-error-border)"
                : action.active
                  ? "var(--sk-border-selected)"
                  : "var(--sk-border-default)";
            const fg = isPrimary
              ? "var(--sk-accent-btn-fg, #FFFFFF)"
              : isDanger
                ? "var(--sk-status-error-fg)"
                : "var(--sk-text-primary)";

            const titleText = action.disabled
              ? action.disabledReason ?? `${action.label} (unavailable)`
              : action.shortcut
                ? `${action.label} (${action.shortcut})`
                : action.label;

            return (
              <button
                key={action.id}
                type="button"
                onClick={action.onClick}
                disabled={action.disabled}
                aria-pressed={action.active}
                title={titleText}
                className="sk-focusable"
                style={{
                  display: "inline-flex",
                  alignItems: "center",
                  gap: "5px",
                  height: "var(--sk-control-height-sm)",
                  padding: "0 var(--sk-space-4)",
                  borderRadius: "var(--sk-radius-sm)",
                  border: `1px solid ${borderColor}`,
                  backgroundColor: bg,
                  color: fg,
                  WebkitTextFillColor: fg,
                  WebkitAppearance: "none",
                  appearance: "none",
                  fontFamily: "var(--sk-font-sans)",
                  fontSize: "var(--sk-text-sm)",
                  fontWeight: isPrimary ? 600 : 500,
                  whiteSpace: "nowrap",
                  cursor: action.disabled ? "not-allowed" : "pointer",
                  opacity: action.disabled ? 0.65 : 1,
                }}
              >
                {action.icon}
                <span>{action.label}</span>
                {action.shortcut && (
                  <kbd
                    style={{
                      fontFamily: "var(--sk-font-mono)",
                      fontSize: "var(--sk-text-2xs)",
                      opacity: isPrimary ? 0.85 : 0.7,
                      marginLeft: "2px",
                    }}
                  >
                    {action.shortcut}
                  </kbd>
                )}
              </button>
            );
          })}
        </div>
      )}

      <div style={{ display: "flex", alignItems: "center", gap: "var(--sk-space-3)", minWidth: 0 }}>
        {right}
      </div>
    </div>
  );
}
