import { useCallback, useEffect, useRef, useState } from "react";
import type { CSSProperties, KeyboardEvent, ReactNode } from "react";
import { PanelLeftClose, PanelLeftOpen, PanelTopClose, PanelTopOpen } from "lucide-react";

export interface SplitPaneProps {
  direction?: "horizontal" | "vertical";
  initialSize?: number;
  minSize?: number;
  maxSize?: number;
  collapsible?: boolean;
  collapsed?: boolean;
  onCollapsedChange?: (collapsed: boolean) => void;
  onResize?: (sizePx: number) => void;
  primary: ReactNode;
  secondary: ReactNode;
  primaryLabel?: string;
  className?: string;
  style?: CSSProperties;
}

/**
 * Resizable, collapsible macOS IDE split pane with pointer dragging AND keyboard separator resizing.
 * Collapse toggle is always visible (never hover-only).
 */
export function SplitPane({
  direction = "horizontal",
  initialSize = 244,
  minSize = 180,
  maxSize = 480,
  collapsible = true,
  collapsed: controlledCollapsed,
  onCollapsedChange,
  onResize,
  primary,
  secondary,
  primaryLabel = "Side panel",
  className,
  style,
}: SplitPaneProps) {
  const [size, setSize] = useState(initialSize);
  const [internalCollapsed, setInternalCollapsed] = useState(false);
  const draggingRef = useRef(false);
  const startCoordRef = useRef(0);
  const startSizeRef = useRef(initialSize);

  const isCollapsed = controlledCollapsed ?? internalCollapsed;
  const setCollapsed = useCallback(
    (next: boolean) => {
      if (controlledCollapsed === undefined) {
        setInternalCollapsed(next);
      }
      onCollapsedChange?.(next);
    },
    [controlledCollapsed, onCollapsedChange],
  );

  const clamp = useCallback(
    (val: number) => Math.min(maxSize, Math.max(minSize, val)),
    [minSize, maxSize],
  );

  useEffect(() => {
    const handleMove = (e: PointerEvent) => {
      if (!draggingRef.current) return;
      const delta =
        direction === "horizontal"
          ? e.clientX - startCoordRef.current
          : e.clientY - startCoordRef.current;
      const next = clamp(startSizeRef.current + delta);
      setSize(next);
      onResize?.(next);
    };
    const handleUp = () => {
      draggingRef.current = false;
    };
    window.addEventListener("pointermove", handleMove);
    window.addEventListener("pointerup", handleUp);
    return () => {
      window.removeEventListener("pointermove", handleMove);
      window.removeEventListener("pointerup", handleUp);
    };
  }, [clamp, direction, onResize]);

  const handleSeparatorKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = e.shiftKey ? 32 : 12;
    const decKey = direction === "horizontal" ? "ArrowLeft" : "ArrowUp";
    const incKey = direction === "horizontal" ? "ArrowRight" : "ArrowDown";
    if (e.key === decKey) {
      e.preventDefault();
      const next = clamp(size - step);
      setSize(next);
      onResize?.(next);
    } else if (e.key === incKey) {
      e.preventDefault();
      const next = clamp(size + step);
      setSize(next);
      onResize?.(next);
    } else if (e.key === "Home") {
      e.preventDefault();
      setSize(minSize);
      onResize?.(minSize);
    } else if (e.key === "End") {
      e.preventDefault();
      setSize(maxSize);
      onResize?.(maxSize);
    }
  };

  const isHorizontal = direction === "horizontal";

  return (
    <div
      className={className}
      style={{
        display: "flex",
        flexDirection: isHorizontal ? "row" : "column",
        width: "100%",
        height: "100%",
        minWidth: 0,
        minHeight: 0,
        position: "relative",
        ...style,
      }}
    >
      {!isCollapsed && (
        <div
          aria-label={primaryLabel}
          style={{
            flex: `0 0 ${size}px`,
            width: isHorizontal ? `${size}px` : "100%",
            height: isHorizontal ? "100%" : `${size}px`,
            minWidth: 0,
            minHeight: 0,
            overflow: "auto",
            backgroundColor: "var(--sk-bg-sidebar)",
          }}
        >
          {primary}
        </div>
      )}

      <div
        role="separator"
        tabIndex={isCollapsed ? -1 : 0}
        aria-orientation={isHorizontal ? "vertical" : "horizontal"}
        aria-label={`Resize ${primaryLabel}`}
        aria-valuenow={isCollapsed ? 0 : size}
        aria-valuemin={minSize}
        aria-valuemax={maxSize}
        onKeyDown={handleSeparatorKeyDown}
        onPointerDown={(e) => {
          if (isCollapsed) return;
          draggingRef.current = true;
          startCoordRef.current = isHorizontal ? e.clientX : e.clientY;
          startSizeRef.current = size;
        }}
        className="sk-focusable"
        style={{
          flex: "0 0 auto",
          width: isHorizontal ? "5px" : "100%",
          height: isHorizontal ? "100%" : "5px",
          cursor: isCollapsed ? "default" : isHorizontal ? "col-resize" : "row-resize",
          backgroundColor: "var(--sk-border-subtle)",
          position: "relative",
          zIndex: "var(--sk-z-resizer)",
          display: "flex",
          alignItems: "center",
          justifyContent: "center",
        }}
      >
        {collapsible && (
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              setCollapsed(!isCollapsed);
            }}
            aria-label={isCollapsed ? `Expand ${primaryLabel}` : `Collapse ${primaryLabel}`}
            aria-expanded={!isCollapsed}
            title={isCollapsed ? `Expand ${primaryLabel}` : `Collapse ${primaryLabel}`}
            className="sk-focusable"
            style={{
              position: "absolute",
              bottom: isHorizontal ? "10px" : undefined,
              top: isHorizontal ? undefined : "-9px",
              left: isHorizontal ? "-9px" : "8px",
              width: "22px",
              height: "22px",
              display: "inline-flex",
              alignItems: "center",
              justifyContent: "center",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-secondary)",
              cursor: "pointer",
              padding: 0,
            }}
          >
            {isHorizontal ? (
              isCollapsed ? (
                <PanelLeftOpen size={12} aria-hidden="true" />
              ) : (
                <PanelLeftClose size={12} aria-hidden="true" />
              )
            ) : isCollapsed ? (
              <PanelTopOpen size={12} aria-hidden="true" />
            ) : (
              <PanelTopClose size={12} aria-hidden="true" />
            )}
          </button>
        )}
      </div>

      <div
        style={{
          flex: 1,
          minWidth: 0,
          minHeight: 0,
          overflow: "auto",
          backgroundColor: "var(--sk-bg-canvas)",
        }}
      >
        {secondary}
      </div>
    </div>
  );
}
