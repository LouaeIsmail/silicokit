import { useEffect, useId } from "react";
import type { CSSProperties, ReactNode } from "react";
import { X } from "lucide-react";

export interface ModalSheetProps {
  open: boolean;
  title: string;
  subtitle?: string;
  onClose: () => void;
  dismissible?: boolean;
  width?: number | string;
  children: ReactNode;
  footer?: ReactNode;
  className?: string;
  style?: CSSProperties;
}

/**
 * Compact native-feeling macOS modal sheet with Escape dismissal and ARIA dialog semantics.
 */
export function ModalSheet({
  open,
  title,
  subtitle,
  onClose,
  dismissible = true,
  width = 560,
  children,
  footer,
  className,
  style,
}: ModalSheetProps) {
  const titleId = useId();

  useEffect(() => {
    if (!open || !dismissible) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [open, dismissible, onClose]);

  if (!open) return null;

  return (
    <div
      role="presentation"
      onClick={dismissible ? onClose : undefined}
      style={{
        position: "fixed",
        inset: 0,
        zIndex: "var(--sk-z-modal)",
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        padding: "var(--sk-space-8)",
        backgroundColor: "var(--sk-bg-overlay)",
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onClick={(e) => e.stopPropagation()}
        className={className}
        style={{
          width: typeof width === "number" ? `${width}px` : width,
          maxWidth: "calc(100vw - 32px)",
          maxHeight: "calc(100vh - 48px)",
          display: "flex",
          flexDirection: "column",
          borderRadius: "var(--sk-radius-lg)",
          border: "1px solid var(--sk-border-default)",
          backgroundColor: "var(--sk-bg-surface)",
          color: "var(--sk-text-primary)",
          boxShadow: "var(--sk-shadow-lg)",
          fontFamily: "var(--sk-font-sans)",
          overflow: "hidden",
          ...style,
        }}
      >
        <div
          style={{
            display: "flex",
            alignItems: "flex-start",
            justifyContent: "space-between",
            gap: "var(--sk-space-4)",
            padding: "var(--sk-space-6) var(--sk-space-8)",
            borderBottom: "1px solid var(--sk-border-subtle)",
            backgroundColor: "var(--sk-bg-surface-subtle)",
          }}
        >
          <div style={{ minWidth: 0 }}>
            <h2
              id={titleId}
              style={{
                margin: 0,
                fontSize: "var(--sk-text-lg)",
                fontWeight: 600,
                lineHeight: "var(--sk-leading-tight)",
                color: "var(--sk-text-primary)",
              }}
            >
              {title}
            </h2>
            {subtitle && (
              <p
                style={{
                  margin: "4px 0 0 0",
                  fontSize: "var(--sk-text-sm)",
                  color: "var(--sk-text-secondary)",
                }}
              >
                {subtitle}
              </p>
            )}
          </div>
          {dismissible && (
            <button
              type="button"
              onClick={onClose}
              aria-label="Close dialog"
              className="sk-focusable"
              style={{
                display: "inline-flex",
                alignItems: "center",
                justifyContent: "center",
                width: "26px",
                height: "26px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid transparent",
                background: "transparent",
                color: "var(--sk-text-secondary)",
                cursor: "pointer",
              }}
            >
              <X size={15} aria-hidden="true" />
            </button>
          )}
        </div>

        <div
          style={{
            flex: 1,
            overflowY: "auto",
            padding: "var(--sk-space-6) var(--sk-space-8)",
          }}
        >
          {children}
        </div>

        {footer && (
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "flex-end",
              gap: "var(--sk-space-3)",
              padding: "var(--sk-space-5) var(--sk-space-8)",
              borderTop: "1px solid var(--sk-border-subtle)",
              backgroundColor: "var(--sk-bg-surface-subtle)",
            }}
          >
            {footer}
          </div>
        )}
      </div>
    </div>
  );
}
