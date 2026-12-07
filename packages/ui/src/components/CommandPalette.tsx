import { useEffect, useMemo, useState } from "react";
import type { CSSProperties, KeyboardEvent, ReactNode } from "react";
import { Search } from "lucide-react";
import { nextListFocusIndex } from "../utils/formatters.js";

export interface CommandPaletteItem {
  id: string;
  label: string;
  group: string;
  description?: string;
  shortcut?: string;
  icon?: ReactNode;
  disabled?: boolean;
  onExecute: () => void;
}

export interface CommandPaletteProps {
  open: boolean;
  items: CommandPaletteItem[];
  onClose: () => void;
  placeholder?: string;
  className?: string;
  style?: CSSProperties;
}

/**
 * Keyboard-first Cmd+K command palette with instant filtering and roving keyboard selection.
 */
export function CommandPalette({
  open,
  items,
  onClose,
  placeholder = "Search commands, models, files, or views…",
  className,
  style,
}: CommandPaletteProps) {
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return items;
    return items.filter(
      (item) =>
        item.label.toLowerCase().includes(q) ||
        item.group.toLowerCase().includes(q) ||
        (item.description && item.description.toLowerCase().includes(q)),
    );
  }, [items, query]);

  const safeActiveIndex = filtered.length === 0 ? -1 : Math.min(activeIndex, filtered.length - 1);

  useEffect(() => {
    if (!open) return;
    const handleGlobalKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", handleGlobalKey);
    return () => window.removeEventListener("keydown", handleGlobalKey);
  }, [open, onClose]);

  if (!open) return null;

  const handleInputKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === "Home" || e.key === "End") {
      e.preventDefault();
      setActiveIndex(nextListFocusIndex(safeActiveIndex, e.key, filtered.length));
    } else if (e.key === "Enter" && safeActiveIndex >= 0) {
      e.preventDefault();
      const target = filtered[safeActiveIndex];
      if (target && !target.disabled) {
        target.onExecute();
        onClose();
      }
    } else if (e.key === "Escape") {
      e.preventDefault();
      onClose();
    }
  };

  return (
    <div
      role="presentation"
      onClick={onClose}
      style={{
        position: "fixed",
        inset: 0,
        zIndex: "var(--sk-z-command-palette)",
        display: "flex",
        alignItems: "flex-start",
        justifyContent: "center",
        paddingTop: "12vh",
        backgroundColor: "var(--sk-bg-overlay)",
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Command palette"
        onClick={(e) => e.stopPropagation()}
        className={className}
        style={{
          width: "560px",
          maxWidth: "calc(100vw - 32px)",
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
            alignItems: "center",
            gap: "var(--sk-space-4)",
            padding: "var(--sk-space-5) var(--sk-space-6)",
            borderBottom: "1px solid var(--sk-border-subtle)",
          }}
        >
          <Search size={15} aria-hidden="true" style={{ color: "var(--sk-text-muted)", flexShrink: 0 }} />
          <input
            type="text"
            role="combobox"
            aria-expanded="true"
            aria-controls="sk-cmd-listbox"
            aria-activedescendant={
              safeActiveIndex >= 0 && filtered[safeActiveIndex]
                ? `sk-cmd-opt-${filtered[safeActiveIndex].id}`
                : undefined
            }
            autoFocus
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIndex(0);
            }}
            onKeyDown={handleInputKeyDown}
            placeholder={placeholder}
            style={{
              flex: 1,
              border: "none",
              outline: "none",
              background: "transparent",
              color: "var(--sk-text-primary)",
              fontFamily: "var(--sk-font-sans)",
              fontSize: "var(--sk-text-base)",
            }}
          />
          <kbd
            style={{
              fontFamily: "var(--sk-font-mono)",
              fontSize: "var(--sk-text-2xs)",
              padding: "2px 5px",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              color: "var(--sk-text-muted)",
            }}
          >
            Esc
          </kbd>
        </div>

        <div
          id="sk-cmd-listbox"
          role="listbox"
          aria-label="Commands"
          style={{ maxHeight: "340px", overflowY: "auto", padding: "var(--sk-space-2)" }}
        >
          {filtered.length === 0 ? (
            <div
              style={{
                padding: "var(--sk-space-8)",
                textAlign: "center",
                color: "var(--sk-text-muted)",
                fontSize: "var(--sk-text-sm)",
              }}
            >
              No matching commands for “{query}”.
            </div>
          ) : (
            filtered.map((item, idx) => {
              const isActive = idx === safeActiveIndex;
              return (
                <button
                  key={item.id}
                  id={`sk-cmd-opt-${item.id}`}
                  type="button"
                  role="option"
                  aria-selected={isActive}
                  disabled={item.disabled}
                  onMouseEnter={() => setActiveIndex(idx)}
                  onClick={() => {
                    if (!item.disabled) {
                      item.onExecute();
                      onClose();
                    }
                  }}
                  style={{
                    width: "100%",
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: "var(--sk-space-4)",
                    padding: "6px 10px",
                    border: "none",
                    borderRadius: "var(--sk-radius-sm)",
                    backgroundColor: isActive ? "var(--sk-bg-selected)" : "transparent",
                    color: "var(--sk-text-primary)",
                    fontFamily: "var(--sk-font-sans)",
                    fontSize: "var(--sk-text-sm)",
                    textAlign: "left",
                    cursor: item.disabled ? "not-allowed" : "pointer",
                    opacity: item.disabled ? 0.5 : 1,
                  }}
                >
                  <div style={{ display: "flex", alignItems: "center", gap: "8px", minWidth: 0 }}>
                    {item.icon}
                    <div style={{ minWidth: 0 }}>
                      <div style={{ fontWeight: 500, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                        {item.label}
                      </div>
                      {item.description && (
                        <div style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-muted)" }}>
                          {item.description}
                        </div>
                      )}
                    </div>
                  </div>
                  <div style={{ display: "flex", alignItems: "center", gap: "8px", flexShrink: 0 }}>
                    <span style={{ fontSize: "var(--sk-text-2xs)", color: "var(--sk-text-muted)" }}>
                      {item.group}
                    </span>
                    {item.shortcut && (
                      <kbd
                        style={{
                          fontFamily: "var(--sk-font-mono)",
                          fontSize: "var(--sk-text-2xs)",
                          padding: "1px 5px",
                          borderRadius: "var(--sk-radius-xs)",
                          border: "1px solid var(--sk-border-default)",
                          color: "var(--sk-text-secondary)",
                        }}
                      >
                        {item.shortcut}
                      </kbd>
                    )}
                  </div>
                </button>
              );
            })
          )}
        </div>
      </div>
    </div>
  );
}
