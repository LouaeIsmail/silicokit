import { useEffect, useRef, useState } from "react";
import type { CSSProperties, KeyboardEvent, MouseEvent, ReactNode, WheelEvent } from "react";
import { Check, ChevronDown, Pin, Plus, RotateCcw, X } from "lucide-react";
import { nextListFocusIndex } from "../utils/formatters.js";

export interface TabItem {
  id: string;
  label: string;
  icon?: ReactNode;
  dirty?: boolean;
  pinned?: boolean;
  closable?: boolean;
  disabled?: boolean;
  tooltip?: string;
}

export interface TabBarProps {
  tabs: TabItem[];
  activeId: string;
  onSelect: (id: string) => void;
  onClose?: (id: string) => void;
  onCloseOthers?: (id: string) => void;
  onCloseAll?: () => void;
  onTogglePin?: (id: string) => void;
  onNewTab?: () => void;
  onReopenClosedTab?: () => void;
  canReopenClosed?: boolean;
  ariaLabel?: string;
  trailing?: ReactNode;
  className?: string;
  style?: CSSProperties;
}

interface ContextMenuState {
  tabId: string;
  x: number;
  y: number;
}

/**
 * Compact macOS IDE tab bar with hidden native scrollbars, smooth wheel scrolling,
 * pinned tabs, dirty-state dots, right-click context menu, `+` new tab button,
 * and right-side overflow dropdown (`⌄`) listing all open tabs.
 */
export function TabBar({
  tabs,
  activeId,
  onSelect,
  onClose,
  onCloseOthers,
  onCloseAll,
  onTogglePin,
  onNewTab,
  onReopenClosedTab,
  canReopenClosed = false,
  ariaLabel = "Editor tabs",
  trailing,
  className,
  style,
}: TabBarProps) {
  const stripRef = useRef<HTMLDivElement | null>(null);
  const overflowWrapRef = useRef<HTMLDivElement | null>(null);
  const contextMenuRef = useRef<HTMLDivElement | null>(null);

  const [overflowOpen, setOverflowOpen] = useState(false);
  const [overflowPos, setOverflowPos] = useState<{ top: number; right: number } | null>(null);
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);

  const updateOverflowPosition = () => {
    const el = overflowWrapRef.current;
    if (!el || typeof window === "undefined") return;
    const rect = el.getBoundingClientRect();
    setOverflowPos({
      top: Math.round(rect.bottom + 4),
      right: Math.max(8, Math.round(window.innerWidth - rect.right)),
    });
  };

  useEffect(() => {
    if (!overflowOpen || typeof window === "undefined") return;
    updateOverflowPosition();
    window.addEventListener("resize", updateOverflowPosition);
    window.addEventListener("scroll", updateOverflowPosition, true);
    return () => {
      window.removeEventListener("resize", updateOverflowPosition);
      window.removeEventListener("scroll", updateOverflowPosition, true);
    };
  }, [overflowOpen]);

  // Scroll active tab smoothly into view when selection changes
  useEffect(() => {
    const strip = stripRef.current;
    if (!strip) return;
    const activeEl = strip.querySelector<HTMLElement>(`[data-tab-id="${CSS.escape ? CSS.escape(activeId) : activeId}"]`);
    if (activeEl && typeof activeEl.scrollIntoView === "function") {
      activeEl.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
  }, [activeId, tabs.length]);

  // Dismiss overflow dropdown or context menu on outside click or Escape
  useEffect(() => {
    if (!overflowOpen && !contextMenu) return;
    const handlePointerDown = (e: globalThis.MouseEvent) => {
      const target = e.target as Node | null;
      if (overflowOpen && overflowWrapRef.current && target && !overflowWrapRef.current.contains(target)) {
        setOverflowOpen(false);
      }
      if (contextMenu && contextMenuRef.current && target && !contextMenuRef.current.contains(target)) {
        setContextMenu(null);
      }
    };
    const handleKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") {
        setOverflowOpen(false);
        setContextMenu(null);
      }
    };
    window.addEventListener("mousedown", handlePointerDown);
    window.addEventListener("keydown", handleKey);
    return () => {
      window.removeEventListener("mousedown", handlePointerDown);
      window.removeEventListener("keydown", handleKey);
    };
  }, [overflowOpen, contextMenu]);

  const handleKeyDown = (e: KeyboardEvent<HTMLButtonElement>, idx: number) => {
    if (e.key === "ArrowRight" || e.key === "ArrowLeft" || e.key === "Home" || e.key === "End") {
      e.preventDefault();
      const nextIdx = nextListFocusIndex(idx, e.key, tabs.length);
      const nextTab = tabs[nextIdx];
      if (nextTab && !nextTab.disabled) {
        onSelect(nextTab.id);
      }
    }
  };

  const handleWheel = (e: WheelEvent<HTMLDivElement>) => {
    const strip = stripRef.current;
    if (!strip) return;
    if (strip.scrollWidth <= strip.clientWidth) return;
    const delta = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
    if (delta !== 0) {
      strip.scrollLeft += delta;
    }
  };

  const handleContextMenu = (e: MouseEvent<HTMLDivElement>, tabId: string) => {
    if (!onClose && !onCloseOthers && !onCloseAll && !onTogglePin) return;
    e.preventDefault();
    setOverflowOpen(false);
    setContextMenu({ tabId, x: e.clientX, y: e.clientY });
  };

  const contextTab = contextMenu ? tabs.find((t) => t.id === contextMenu.tabId) ?? null : null;

  return (
    <div
      className={className ? `sk-tabbar ${className}` : "sk-tabbar"}
      style={{
        display: "flex",
        alignItems: "stretch",
        justifyContent: "space-between",
        height: "var(--sk-tabbar-height)",
        minHeight: "var(--sk-tabbar-height)",
        maxHeight: "var(--sk-tabbar-height)",
        borderBottom: "1px solid var(--sk-border-subtle)",
        backgroundColor: "var(--sk-bg-sidebar)",
        fontFamily: "var(--sk-font-sans)",
        overflow: "hidden",
        flexShrink: 0,
        position: "relative",
        ...style,
      }}
    >
      {/* Smooth hidden-scrollbar horizontal tab strip */}
      <div
        ref={stripRef}
        role="tablist"
        aria-label={ariaLabel}
        className="sk-tabbar-strip"
        onWheel={handleWheel}
        style={{
          display: "flex",
          alignItems: "stretch",
          flex: 1,
          minWidth: 0,
          overflowX: "auto",
          overflowY: "hidden",
          scrollbarWidth: "none",
        }}
      >
        {tabs.map((tab, idx) => {
          const isActive = tab.id === activeId;
          const canCloseTab = Boolean(tab.closable && !tab.pinned && onClose);
          return (
            <div
              key={tab.id}
              data-tab-id={tab.id}
              data-tab-pinned={tab.pinned ? "true" : undefined}
              data-tab-dirty={tab.dirty ? "true" : undefined}
              onContextMenu={(e) => handleContextMenu(e, tab.id)}
              onAuxClick={(e) => {
                // Middle-click closes non-pinned closable tabs (standard IDE ergonomics)
                if (e.button === 1 && canCloseTab) {
                  e.preventDefault();
                  onClose?.(tab.id);
                }
              }}
              className={`sk-tabbar-item${isActive ? " is-active" : ""}`}
              style={{
                display: "inline-flex",
                alignItems: "center",
                flexShrink: 0,
                borderRight: "1px solid var(--sk-border-subtle)",
                borderBottom: isActive
                  ? "2px solid var(--sk-accent-solid)"
                  : "2px solid transparent",
                backgroundColor: isActive ? "var(--sk-bg-surface)" : "transparent",
                transition: "background-color var(--sk-duration-instant) var(--sk-ease-standard)",
              }}
            >
              <button
                type="button"
                role="tab"
                id={`sk-tab-${tab.id}`}
                aria-selected={isActive}
                tabIndex={isActive ? 0 : -1}
                disabled={tab.disabled}
                title={
                  tab.tooltip ??
                  `${tab.label}${tab.pinned ? " (Pinned)" : ""}${tab.dirty ? " — Unsaved changes" : ""}`
                }
                onClick={() => onSelect(tab.id)}
                onKeyDown={(e) => handleKeyDown(e, idx)}
                className="sk-focusable"
                style={{
                  display: "inline-flex",
                  alignItems: "center",
                  gap: "5px",
                  height: "100%",
                  padding: canCloseTab ? "0 6px 0 10px" : "0 10px",
                  border: "none",
                  background: "transparent",
                  color: isActive ? "var(--sk-text-primary)" : "var(--sk-text-secondary)",
                  fontFamily: "var(--sk-font-sans)",
                  fontSize: "var(--sk-text-xs)",
                  fontWeight: isActive ? 600 : 500,
                  cursor: tab.disabled ? "not-allowed" : "pointer",
                  whiteSpace: "nowrap",
                  maxWidth: "184px",
                }}
              >
                {tab.pinned && (
                  <Pin
                    size={10}
                    aria-label="Pinned tab"
                    style={{ color: "var(--sk-accent-text)", flexShrink: 0 }}
                  />
                )}
                {tab.icon}
                <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{tab.label}</span>
                {tab.dirty && (
                  <span
                    aria-label="Unsaved changes"
                    title="Unsaved draft changes"
                    style={{
                      width: "6px",
                      height: "6px",
                      borderRadius: "var(--sk-radius-pill)",
                      backgroundColor: "var(--sk-accent-solid)",
                      flexShrink: 0,
                    }}
                  />
                )}
              </button>
              {canCloseTab && (
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    onClose?.(tab.id);
                  }}
                  aria-label={`Close ${tab.label}`}
                  title={`Close ${tab.label} (⌘W)`}
                  className="sk-focusable sk-tabbar-close"
                  style={{
                    display: "inline-flex",
                    alignItems: "center",
                    justifyContent: "center",
                    width: "18px",
                    height: "18px",
                    marginRight: "4px",
                    border: "none",
                    borderRadius: "var(--sk-radius-xs)",
                    background: "transparent",
                    color: "var(--sk-text-muted)",
                    cursor: "pointer",
                    padding: 0,
                    flexShrink: 0,
                  }}
                >
                  <X size={11} aria-hidden="true" />
                </button>
              )}
            </div>
          );
        })}
      </div>

      {/* Compact pinned right controls: + New Tab, Overflow Menu (⌄), and optional trailing */}
      <div
        style={{
          display: "flex",
          alignItems: "center",
          gap: "2px",
          padding: "0 6px",
          borderLeft: "1px solid var(--sk-border-subtle)",
          backgroundColor: "var(--sk-bg-sidebar)",
          flexShrink: 0,
        }}
      >
        {onNewTab && (
          <button
            type="button"
            onClick={onNewTab}
            aria-label="New tab"
            title="New Tab (⌘T)"
            className="sk-focusable sk-tabbar-action-btn"
            style={{
              display: "inline-flex",
              alignItems: "center",
              justifyContent: "center",
              width: "22px",
              height: "22px",
              border: "none",
              borderRadius: "var(--sk-radius-xs)",
              background: "transparent",
              color: "var(--sk-text-secondary)",
              cursor: "pointer",
              padding: 0,
            }}
          >
            <Plus size={13} aria-hidden="true" />
          </button>
        )}

        <div ref={overflowWrapRef} style={{ position: "relative", display: "inline-flex" }}>
          <button
            type="button"
            onClick={() => {
              setContextMenu(null);
              setOverflowOpen((open) => {
                const next = !open;
                if (next) updateOverflowPosition();
                return next;
              });
            }}
            aria-label="Open tabs menu"
            aria-haspopup="menu"
            aria-expanded={overflowOpen}
            title={`All open tabs (${tabs.length})`}
            className="sk-focusable sk-tabbar-action-btn"
            style={{
              display: "inline-flex",
              alignItems: "center",
              justifyContent: "center",
              gap: "2px",
              height: "22px",
              padding: "0 5px",
              border: "none",
              borderRadius: "var(--sk-radius-xs)",
              background: overflowOpen ? "var(--sk-bg-hover)" : "transparent",
              color: "var(--sk-text-secondary)",
              fontFamily: "var(--sk-font-mono)",
              fontSize: "var(--sk-text-2xs)",
              cursor: "pointer",
            }}
          >
            {tabs.length > 1 && <span>{tabs.length}</span>}
            <ChevronDown size={12} aria-hidden="true" />
          </button>

          {overflowOpen && (
            <div
              role="menu"
              aria-label="Open tabs list"
              style={{
                position: "fixed",
                top: overflowPos ? `${overflowPos.top}px` : "calc(var(--sk-titlebar-height) + var(--sk-tabbar-height) + 2px)",
                right: overflowPos ? `${overflowPos.right}px` : "8px",
                zIndex: "var(--sk-z-dropdown)",
                minWidth: "220px",
                maxWidth: "300px",
                maxHeight: "340px",
                overflowY: "auto",
                padding: "4px",
                borderRadius: "var(--sk-radius-md)",
                border: "1px solid var(--sk-border-default)",
                backgroundColor: "var(--sk-bg-surface)",
                boxShadow: "var(--sk-shadow-md)",
                display: "flex",
                flexDirection: "column",
                gap: "1px",
              }}
            >
              {tabs.map((tab) => {
                const isActive = tab.id === activeId;
                const canCloseTab = Boolean(tab.closable && !tab.pinned && onClose);
                return (
                  <div
                    key={tab.id}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: "4px",
                      borderRadius: "var(--sk-radius-xs)",
                      backgroundColor: isActive ? "var(--sk-bg-selected)" : "transparent",
                    }}
                  >
                    <button
                      type="button"
                      role="menuitem"
                      onClick={() => {
                        onSelect(tab.id);
                        setOverflowOpen(false);
                      }}
                      className="sk-focusable"
                      style={{
                        flex: 1,
                        minWidth: 0,
                        display: "flex",
                        alignItems: "center",
                        gap: "6px",
                        height: "26px",
                        padding: "0 8px",
                        border: "none",
                        background: "transparent",
                        color: "var(--sk-text-primary)",
                        fontSize: "var(--sk-text-xs)",
                        fontWeight: isActive ? 600 : 400,
                        textAlign: "left",
                        cursor: "pointer",
                      }}
                    >
                      <span style={{ width: "12px", display: "inline-flex", justifyContent: "center", flexShrink: 0 }}>
                        {isActive ? (
                          <Check size={11} aria-hidden="true" style={{ color: "var(--sk-accent-text)" }} />
                        ) : tab.pinned ? (
                          <Pin size={10} aria-hidden="true" style={{ color: "var(--sk-text-muted)" }} />
                        ) : null}
                      </span>
                      <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                        {tab.label}
                      </span>
                      {tab.dirty && (
                        <span
                          aria-label="Unsaved changes"
                          style={{
                            width: "5px",
                            height: "5px",
                            borderRadius: "var(--sk-radius-pill)",
                            backgroundColor: "var(--sk-accent-solid)",
                            flexShrink: 0,
                          }}
                        />
                      )}
                    </button>
                    {canCloseTab && (
                      <button
                        type="button"
                        aria-label={`Close ${tab.label}`}
                        onClick={(e) => {
                          e.stopPropagation();
                          onClose?.(tab.id);
                        }}
                        className="sk-focusable"
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          justifyContent: "center",
                          width: "20px",
                          height: "20px",
                          marginRight: "3px",
                          border: "none",
                          borderRadius: "var(--sk-radius-xs)",
                          background: "transparent",
                          color: "var(--sk-text-muted)",
                          cursor: "pointer",
                          padding: 0,
                        }}
                      >
                        <X size={11} aria-hidden="true" />
                      </button>
                    )}
                  </div>
                );
              })}

              {(onReopenClosedTab || onCloseAll) && (
                <div
                  style={{
                    marginTop: "3px",
                    paddingTop: "3px",
                    borderTop: "1px solid var(--sk-border-subtle)",
                    display: "flex",
                    flexDirection: "column",
                    gap: "1px",
                  }}
                >
                  {onReopenClosedTab && (
                    <button
                      type="button"
                      role="menuitem"
                      disabled={!canReopenClosed}
                      onClick={() => {
                        onReopenClosedTab();
                        setOverflowOpen(false);
                      }}
                      className="sk-focusable"
                      style={{
                        display: "flex",
                        alignItems: "center",
                        justifyContent: "space-between",
                        gap: "8px",
                        height: "26px",
                        padding: "0 8px",
                        border: "none",
                        borderRadius: "var(--sk-radius-xs)",
                        background: "transparent",
                        color: canReopenClosed ? "var(--sk-text-primary)" : "var(--sk-text-disabled)",
                        fontSize: "var(--sk-text-xs)",
                        cursor: canReopenClosed ? "pointer" : "not-allowed",
                      }}
                    >
                      <span style={{ display: "inline-flex", alignItems: "center", gap: "6px" }}>
                        <RotateCcw size={11} aria-hidden="true" />
                        Reopen Closed Tab
                      </span>
                      <kbd className="sk-mono" style={{ fontSize: "var(--sk-text-2xs)", color: "var(--sk-text-muted)" }}>
                        ⇧⌘T
                      </kbd>
                    </button>
                  )}
                  {onCloseAll && (
                    <button
                      type="button"
                      role="menuitem"
                      onClick={() => {
                        onCloseAll();
                        setOverflowOpen(false);
                      }}
                      className="sk-focusable"
                      style={{
                        display: "flex",
                        alignItems: "center",
                        height: "26px",
                        padding: "0 8px",
                        border: "none",
                        borderRadius: "var(--sk-radius-xs)",
                        background: "transparent",
                        color: "var(--sk-text-secondary)",
                        fontSize: "var(--sk-text-xs)",
                        textAlign: "left",
                        cursor: "pointer",
                      }}
                    >
                      Close All Unpinned Tabs
                    </button>
                  )}
                </div>
              )}
            </div>
          )}
        </div>

        {trailing}
      </div>

      {/* Native-feeling Tab Context Menu (Close / Close Others / Close All / Pin / Unpin) */}
      {contextMenu && contextTab && (
        <div
          ref={contextMenuRef}
          role="menu"
          aria-label={`Tab actions for ${contextTab.label}`}
          style={{
            position: "fixed",
            left: `${contextMenu.x}px`,
            top: `${contextMenu.y}px`,
            zIndex: "var(--sk-z-dropdown)",
            minWidth: "172px",
            padding: "4px",
            borderRadius: "var(--sk-radius-md)",
            border: "1px solid var(--sk-border-default)",
            backgroundColor: "var(--sk-bg-surface)",
            boxShadow: "var(--sk-shadow-md)",
            display: "flex",
            flexDirection: "column",
            gap: "1px",
          }}
        >
          {onTogglePin && (
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                onTogglePin(contextTab.id);
                setContextMenu(null);
              }}
              className="sk-focusable"
              style={contextMenuItemStyle(false)}
            >
              <span>{contextTab.pinned ? "Unpin Tab" : "Pin Tab"}</span>
            </button>
          )}
          {onClose && (
            <button
              type="button"
              role="menuitem"
              disabled={!contextTab.closable || Boolean(contextTab.pinned)}
              onClick={() => {
                onClose(contextTab.id);
                setContextMenu(null);
              }}
              className="sk-focusable"
              style={contextMenuItemStyle(!contextTab.closable || Boolean(contextTab.pinned))}
            >
              <span>Close</span>
              <kbd className="sk-mono" style={{ fontSize: "var(--sk-text-2xs)", color: "var(--sk-text-muted)" }}>
                ⌘W
              </kbd>
            </button>
          )}
          {onCloseOthers && (
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                onCloseOthers(contextTab.id);
                setContextMenu(null);
              }}
              className="sk-focusable"
              style={contextMenuItemStyle(false)}
            >
              <span>Close Others</span>
            </button>
          )}
          {onCloseAll && (
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                onCloseAll();
                setContextMenu(null);
              }}
              className="sk-focusable"
              style={contextMenuItemStyle(false)}
            >
              <span>Close All</span>
            </button>
          )}
        </div>
      )}
    </div>
  );
}

function contextMenuItemStyle(disabled: boolean): CSSProperties {
  return {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "12px",
    height: "26px",
    padding: "0 8px",
    border: "none",
    borderRadius: "var(--sk-radius-xs)",
    background: "transparent",
    color: disabled ? "var(--sk-text-disabled)" : "var(--sk-text-primary)",
    fontFamily: "var(--sk-font-sans)",
    fontSize: "var(--sk-text-xs)",
    textAlign: "left",
    cursor: disabled ? "not-allowed" : "pointer",
  };
}
