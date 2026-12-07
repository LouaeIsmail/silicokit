import { useMemo, useState } from "react";
import type { CSSProperties, KeyboardEvent, ReactNode } from "react";
import { ChevronDown, ChevronRight } from "lucide-react";
import { nextListFocusIndex } from "../utils/formatters.js";

export interface TreeNodeItem {
  id: string;
  label: string;
  kind?: "group" | "data" | "experiment" | "workflow" | "assertion" | "note" | "output" | "file";
  icon?: ReactNode;
  badge?: string;
  children?: TreeNodeItem[];
  disabled?: boolean;
}

export interface TreeViewProps {
  nodes: TreeNodeItem[];
  selectedId?: string;
  onSelect: (node: TreeNodeItem) => void;
  defaultExpandedIds?: string[];
  ariaLabel?: string;
  className?: string;
  style?: CSSProperties;
}

interface FlatTreeRow {
  node: TreeNodeItem;
  depth: number;
  hasChildren: boolean;
  isExpanded: boolean;
}

function flattenVisibleTree(
  nodes: TreeNodeItem[],
  expanded: Set<string>,
  depth = 0,
): FlatTreeRow[] {
  const rows: FlatTreeRow[] = [];
  for (const node of nodes) {
    const hasChildren = Boolean(node.children && node.children.length > 0);
    const isExpanded = hasChildren && expanded.has(node.id);
    rows.push({ node, depth, hasChildren, isExpanded });
    if (isExpanded && node.children) {
      rows.push(...flattenVisibleTree(node.children, expanded, depth + 1));
    }
  }
  return rows;
}

/**
 * Keyboard-accessible hierarchical project tree (Data, Experiments, Workflows,
 * Assertions/Evidence, Notes/References, Outputs).
 */
export function TreeView({
  nodes,
  selectedId,
  onSelect,
  defaultExpandedIds = [],
  ariaLabel = "Project tree",
  className,
  style,
}: TreeViewProps) {
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set(defaultExpandedIds));

  const flatRows = useMemo(() => flattenVisibleTree(nodes, expanded), [nodes, expanded]);

  const toggleNode = (id: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLDivElement>, idx: number, row: FlatTreeRow) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === "Home" || e.key === "End") {
      e.preventDefault();
      const nextIdx = nextListFocusIndex(idx, e.key, flatRows.length);
      const nextRow = flatRows[nextIdx];
      if (nextRow && !nextRow.node.disabled) {
        onSelect(nextRow.node);
      }
    } else if (e.key === "ArrowRight" && row.hasChildren && !row.isExpanded) {
      e.preventDefault();
      toggleNode(row.node.id);
    } else if (e.key === "ArrowLeft" && row.hasChildren && row.isExpanded) {
      e.preventDefault();
      toggleNode(row.node.id);
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      if (row.hasChildren) toggleNode(row.node.id);
      if (!row.node.disabled) onSelect(row.node);
    }
  };

  return (
    <div
      role="tree"
      aria-label={ariaLabel}
      className={className}
      style={{
        display: "flex",
        flexDirection: "column",
        gap: "1px",
        fontFamily: "var(--sk-font-sans)",
        fontSize: "var(--sk-text-sm)",
        userSelect: "none",
        ...style,
      }}
    >
      {flatRows.map((row, idx) => {
        const isSelected = row.node.id === selectedId;
        const isGroup = row.node.kind === "group";
        return (
          <div
            key={row.node.id}
            role="treeitem"
            tabIndex={isSelected || (!selectedId && idx === 0) ? 0 : -1}
            aria-selected={isSelected}
            aria-expanded={row.hasChildren ? row.isExpanded : undefined}
            aria-level={row.depth + 1}
            onClick={() => {
              if (row.hasChildren) toggleNode(row.node.id);
              if (!row.node.disabled) onSelect(row.node);
            }}
            onKeyDown={(e) => handleKeyDown(e, idx, row)}
            className="sk-focusable"
            title={row.node.label}
            style={{
              display: "flex",
              alignItems: "center",
              gap: "5px",
              height: "var(--sk-row-height-dense)",
              paddingLeft: `${8 + row.depth * 14}px`,
              paddingRight: "8px",
              borderRadius: "var(--sk-radius-sm)",
              backgroundColor: isSelected ? "var(--sk-bg-selected)" : "transparent",
              color: isSelected
                ? "var(--sk-text-primary)"
                : isGroup
                  ? "var(--sk-text-secondary)"
                  : "var(--sk-text-primary)",
              fontWeight: isSelected || isGroup ? 600 : 400,
              cursor: row.node.disabled ? "not-allowed" : "pointer",
              opacity: row.node.disabled ? 0.5 : 1,
            }}
          >
            <span
              style={{
                width: "14px",
                display: "inline-flex",
                alignItems: "center",
                justifyContent: "center",
                color: "var(--sk-text-muted)",
                flexShrink: 0,
              }}
            >
              {row.hasChildren ? (
                row.isExpanded ? (
                  <ChevronDown size={12} aria-hidden="true" />
                ) : (
                  <ChevronRight size={12} aria-hidden="true" />
                )
              ) : null}
            </span>
            {row.node.icon && (
              <span style={{ display: "inline-flex", color: "var(--sk-text-muted)", flexShrink: 0 }}>
                {row.node.icon}
              </span>
            )}
            <span
              style={{
                flex: 1,
                minWidth: 0,
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
              }}
            >
              {row.node.label}
            </span>
            {row.node.badge && (
              <span
                className="sk-tabular-nums"
                style={{
                  fontFamily: "var(--sk-font-mono)",
                  fontSize: "var(--sk-text-2xs)",
                  color: "var(--sk-text-muted)",
                  padding: "0 4px",
                  borderRadius: "var(--sk-radius-xs)",
                  backgroundColor: "var(--sk-bg-surface-subtle)",
                }}
              >
                {row.node.badge}
              </span>
            )}
          </div>
        );
      })}
    </div>
  );
}
