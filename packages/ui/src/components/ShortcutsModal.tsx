import { useMemo, useState } from "react";
import { Keyboard, Search } from "lucide-react";
import { ModalSheet } from "./ModalSheet.js";

export interface ShortcutGroupEntry {
  label: string;
  shortcut: string;
  note?: string;
}

export interface ShortcutGroup {
  category: string;
  items: readonly ShortcutGroupEntry[];
}

export const DEFAULT_MACOS_SHORTCUT_GROUPS: readonly ShortcutGroup[] = [
  {
    category: "Tabs & Windows",
    items: [
      { label: "Close Active Tab", shortcut: "⌘W", note: "Closes window only when no closable tabs remain" },
      { label: "Close Window", shortcut: "⇧⌘W" },
      { label: "Quit SilicoKit", shortcut: "⌘Q" },
      { label: "New Tab / Quick Tab Picker", shortcut: "⌘T" },
      { label: "Reopen Last Closed Tab", shortcut: "⇧⌘T" },
      { label: "Previous / Next Tab", shortcut: "⌥⌘← / ⌥⌘→" },
      { label: "Select Tab 1 – 9", shortcut: "⌘1 – ⌘9" },
    ],
  },
  {
    category: "Files & Projects",
    items: [
      { label: "New Experiment", shortcut: "⌘N" },
      { label: "Open Project", shortcut: "⌘O" },
      { label: "Save Active Draft / Layout", shortcut: "⌘S" },
      { label: "Save As / Duplicate", shortcut: "⇧⌘S" },
    ],
  },
  {
    category: "Navigation & Search",
    items: [
      { label: "Command Palette", shortcut: "⌘K" },
      { label: "Show All Commands", shortcut: "⇧⌘P" },
      { label: "Search Active View", shortcut: "⌘F" },
      { label: "Search Project", shortcut: "⇧⌘F" },
      { label: "Open Settings", shortcut: "⌘," },
      { label: "Keyboard Shortcuts Reference", shortcut: "⌘/" },
    ],
  },
  {
    category: "Workspace Panels",
    items: [
      { label: "Toggle Project Sidebar", shortcut: "⌘B" },
      { label: "Toggle Logs & Terminal Drawer", shortcut: "⌘J" },
      { label: "Toggle Optional Assistant Pane", shortcut: "⇧⌘A" },
    ],
  },
  {
    category: "Experiments & Execution",
    items: [
      { label: "Validate Experiment Preflight", shortcut: "⇧⌘V" },
      { label: "Run Experiment", shortcut: "⌘↵" },
      { label: "Cancel Run / Emergency Stop", shortcut: "⌘." },
    ],
  },
  {
    category: "Editing & Overlays",
    items: [
      { label: "Undo / Redo", shortcut: "⌘Z / ⇧⌘Z" },
      { label: "Cut / Copy / Paste / Select All", shortcut: "⌘X / ⌘C / ⌘V / ⌘A" },
      { label: "Dismiss Active Overlay / Menu", shortcut: "Esc" },
    ],
  },
] as const;

export interface ShortcutsModalProps {
  open: boolean;
  onClose: () => void;
  groups?: readonly ShortcutGroup[];
}

/**
 * Discoverable macOS Keyboard Shortcuts Reference modal (`⌘/` or Help menu).
 */
export function ShortcutsModal({
  open,
  onClose,
  groups = DEFAULT_MACOS_SHORTCUT_GROUPS,
}: ShortcutsModalProps) {
  const [filter, setFilter] = useState("");

  const filteredGroups = useMemo(() => {
    const q = filter.trim().toLowerCase();
    if (!q) return groups;
    return groups
      .map((group) => ({
        ...group,
        items: group.items.filter(
          (item) =>
            item.label.toLowerCase().includes(q) ||
            item.shortcut.toLowerCase().includes(q) ||
            (item.note?.toLowerCase().includes(q) ?? false) ||
            group.category.toLowerCase().includes(q),
        ),
      }))
      .filter((group) => group.items.length > 0);
  }, [filter, groups]);

  return (
    <ModalSheet
      open={open}
      onClose={onClose}
      title="Keyboard Shortcuts"
      subtitle="Native macOS menu accelerators and workspace commands."
      width={680}
      footer={
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", width: "100%", gap: "8px" }}>
          <span style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-muted)", display: "inline-flex", alignItems: "center", gap: "5px" }}>
            <Keyboard size={12} aria-hidden="true" />
            Press <kbd className="sk-mono">⌘/</kbd> anytime or open Help → Keyboard Shortcuts Reference
          </span>
          <button
            type="button"
            onClick={onClose}
            className="sk-focusable"
            style={{
              height: "var(--sk-control-height-sm)",
              padding: "0 12px",
              borderRadius: "var(--sk-radius-sm)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-primary)",
              fontSize: "var(--sk-text-xs)",
              fontWeight: 500,
              cursor: "pointer",
            }}
          >
            Done
          </button>
        </div>
      }
    >
      <div style={{ display: "flex", flexDirection: "column", gap: "12px" }}>
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: "6px",
            height: "var(--sk-control-height)",
            padding: "0 8px",
            borderRadius: "var(--sk-radius-sm)",
            border: "1px solid var(--sk-border-default)",
            backgroundColor: "var(--sk-bg-canvas)",
          }}
        >
          <Search size={13} aria-hidden="true" style={{ color: "var(--sk-text-muted)", flexShrink: 0 }} />
          <input
            type="search"
            aria-label="Filter keyboard shortcuts"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            placeholder="Filter shortcuts by action or key (e.g., tab, ⌘W, run)…"
            className="sk-focusable"
            style={{
              flex: 1,
              minWidth: 0,
              border: "none",
              outline: "none",
              background: "transparent",
              color: "var(--sk-text-primary)",
              fontSize: "var(--sk-text-sm)",
            }}
          />
        </div>

        {filteredGroups.length === 0 ? (
          <div style={{ padding: "16px 0", textAlign: "center", fontSize: "var(--sk-text-sm)", color: "var(--sk-text-muted)" }}>
            No shortcuts match &ldquo;{filter}&rdquo;.
          </div>
        ) : (
          <div
            style={{
              display: "grid",
              gridTemplateColumns: "repeat(auto-fit, minmax(min(100%, 270px), 1fr))",
              gap: "12px",
            }}
          >
            {filteredGroups.map((group) => (
              <section
                key={group.category}
                aria-label={group.category}
                style={{
                  display: "flex",
                  flexDirection: "column",
                  gap: "4px",
                  padding: "10px 12px",
                  borderRadius: "var(--sk-radius-sm)",
                  border: "1px solid var(--sk-border-subtle)",
                  backgroundColor: "var(--sk-bg-surface-subtle)",
                  minWidth: 0,
                }}
              >
                <h3
                  style={{
                    margin: "0 0 4px 0",
                    fontSize: "var(--sk-text-xs)",
                    fontWeight: 600,
                    textTransform: "uppercase",
                    letterSpacing: "var(--sk-tracking-wide)",
                    color: "var(--sk-text-muted)",
                  }}
                >
                  {group.category}
                </h3>
                {group.items.map((entry) => (
                  <div
                    key={`${group.category}-${entry.label}`}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: "10px",
                      padding: "3px 0",
                      borderBottom: "1px solid var(--sk-border-subtle)",
                      fontSize: "var(--sk-text-xs)",
                    }}
                  >
                    <div style={{ minWidth: 0 }}>
                      <div style={{ color: "var(--sk-text-primary)", fontWeight: 500 }}>{entry.label}</div>
                      {entry.note && (
                        <div style={{ fontSize: "var(--sk-text-2xs)", color: "var(--sk-text-muted)" }}>
                          {entry.note}
                        </div>
                      )}
                    </div>
                    <kbd
                      className="sk-mono"
                      style={{
                        padding: "1px 6px",
                        borderRadius: "var(--sk-radius-xs)",
                        border: "1px solid var(--sk-border-default)",
                        backgroundColor: "var(--sk-bg-surface)",
                        color: "var(--sk-text-primary)",
                        fontSize: "var(--sk-text-2xs)",
                        whiteSpace: "nowrap",
                        flexShrink: 0,
                      }}
                    >
                      {entry.shortcut}
                    </kbd>
                  </div>
                ))}
              </section>
            ))}
          </div>
        )}
      </div>
    </ModalSheet>
  );
}
