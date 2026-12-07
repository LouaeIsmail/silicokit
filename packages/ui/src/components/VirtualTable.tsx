import { useMemo, useState } from "react";
import type { CSSProperties, ReactNode } from "react";
import { ArrowDown, ArrowUp, Download, Search } from "lucide-react";
import { computeVirtualWindow } from "../utils/formatters.js";

export interface VirtualColumn<T> {
  key: string;
  header: string;
  width?: number | string;
  align?: "left" | "right";
  mono?: boolean;
  sortable?: boolean;
  unit?: string;
  getValue: (row: T) => string | number | null | undefined;
  renderCell?: (row: T, value: string | number | null | undefined) => ReactNode;
}

export interface VirtualTableProps<T> {
  rows: readonly T[];
  columns: readonly VirtualColumn<T>[];
  getRowKey: (row: T, index: number) => string;
  rowHeight?: number;
  height?: number;
  selectedRowKey?: string;
  onSelectRow?: (row: T) => void;
  filterPlaceholder?: string;
  showFilter?: boolean;
  onExportCsv?: () => void;
  emptyMessage?: string;
  ariaLabel?: string;
  className?: string;
  style?: CSSProperties;
}

/**
 * High-performance O(1)-window virtualized table designed for 100,000+ biological rows
 * (gene tables, token rankings, metrics). Handles long gene IDs via ellipsis + full title tooltip,
 * explicit missingness ("—"), sorting, filtering, and raw export.
 */
export function VirtualTable<T>({
  rows,
  columns,
  getRowKey,
  rowHeight = 26,
  height = 360,
  selectedRowKey,
  onSelectRow,
  filterPlaceholder = "Filter rows or gene IDs…",
  showFilter = true,
  onExportCsv,
  emptyMessage = "No rows match the current filter.",
  ariaLabel = "Data table",
  className,
  style,
}: VirtualTableProps<T>) {
  const [scrollTop, setScrollTop] = useState(0);
  const [filterText, setFilterText] = useState("");
  const [sortKey, setSortKey] = useState<string | null>(null);
  const [sortDir, setSortDir] = useState<"asc" | "desc">("asc");

  const processedRows = useMemo(() => {
    const q = filterText.trim().toLowerCase();
    let list: T[] = q
      ? rows.filter((row) =>
          columns.some((col) => {
            const v = col.getValue(row);
            return v != null && String(v).toLowerCase().includes(q);
          }),
        )
      : (rows as T[]);

    if (sortKey) {
      const col = columns.find((c) => c.key === sortKey);
      if (col) {
        list = [...list].sort((a, b) => {
          const va = col.getValue(a);
          const vb = col.getValue(b);
          if (va == null && vb == null) return 0;
          if (va == null) return 1;
          if (vb == null) return -1;
          if (typeof va === "number" && typeof vb === "number") {
            const na = Number.isFinite(va);
            const nb = Number.isFinite(vb);
            if (!na && !nb) return 0;
            if (!na) return 1;
            if (!nb) return -1;
            return sortDir === "asc" ? va - vb : vb - va;
          }
          const cmp = String(va).localeCompare(String(vb));
          return sortDir === "asc" ? cmp : -cmp;
        });
      }
    }

    return list;
  }, [rows, columns, filterText, sortKey, sortDir]);

  const windowSlice = computeVirtualWindow({
    totalCount: processedRows.length,
    rowHeight,
    scrollTop,
    viewportHeight: height,
    overscan: 8,
  });

  const visibleRows = processedRows.slice(windowSlice.startIndex, windowSlice.endIndex);

  const toggleSort = (key: string) => {
    if (sortKey === key) {
      setSortDir((prev) => (prev === "asc" ? "desc" : "asc"));
    } else {
      setSortKey(key);
      setSortDir("asc");
    }
  };

  const gridTemplateColumns = columns
    .map((col) =>
      col.width == null
        ? "minmax(110px, 1fr)"
        : typeof col.width === "number"
          ? `${col.width}px`
          : col.width,
    )
    .join(" ");

  return (
    <div
      className={className}
      style={{
        display: "flex",
        flexDirection: "column",
        border: "1px solid var(--sk-border-default)",
        borderRadius: "var(--sk-radius-md)",
        backgroundColor: "var(--sk-bg-surface)",
        fontFamily: "var(--sk-font-sans)",
        overflow: "hidden",
        ...style,
      }}
    >
      {(showFilter || onExportCsv) && (
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: "var(--sk-space-4)",
            padding: "6px 10px",
            borderBottom: "1px solid var(--sk-border-subtle)",
            backgroundColor: "var(--sk-bg-surface-subtle)",
          }}
        >
          {showFilter ? (
            <div style={{ display: "flex", alignItems: "center", gap: "6px", flex: 1, maxWidth: "340px" }}>
              <Search size={13} aria-hidden="true" style={{ color: "var(--sk-text-muted)", flexShrink: 0 }} />
              <input
                type="search"
                aria-label={filterPlaceholder}
                value={filterText}
                onChange={(e) => {
                  setFilterText(e.target.value);
                  setScrollTop(0);
                }}
                placeholder={filterPlaceholder}
                className="sk-focusable"
                style={{
                  width: "100%",
                  height: "24px",
                  padding: "0 6px",
                  borderRadius: "var(--sk-radius-xs)",
                  border: "1px solid var(--sk-border-default)",
                  backgroundColor: "var(--sk-bg-surface)",
                  color: "var(--sk-text-primary)",
                  fontFamily: "var(--sk-font-sans)",
                  fontSize: "var(--sk-text-xs)",
                }}
              />
            </div>
          ) : (
            <span />
          )}

          <div style={{ display: "flex", alignItems: "center", gap: "var(--sk-space-4)" }}>
            <span
              className="sk-tabular-nums"
              style={{
                fontFamily: "var(--sk-font-mono)",
                fontSize: "var(--sk-text-xs)",
                color: "var(--sk-text-muted)",
              }}
            >
              {processedRows.length.toLocaleString("en-US")} / {rows.length.toLocaleString("en-US")} rows
            </span>
            {onExportCsv && (
              <button
                type="button"
                onClick={onExportCsv}
                className="sk-focusable"
                style={{
                  display: "inline-flex",
                  alignItems: "center",
                  gap: "4px",
                  height: "24px",
                  padding: "0 8px",
                  borderRadius: "var(--sk-radius-xs)",
                  border: "1px solid var(--sk-border-default)",
                  backgroundColor: "var(--sk-bg-surface)",
                  color: "var(--sk-text-primary)",
                  fontSize: "var(--sk-text-xs)",
                  cursor: "pointer",
                }}
              >
                <Download size={12} aria-hidden="true" />
                Export raw
              </button>
            )}
          </div>
        </div>
      )}

      <div
        role="grid"
        aria-label={ariaLabel}
        aria-rowcount={processedRows.length}
        data-rendered-rows={visibleRows.length}
        data-total-rows={processedRows.length}
      >
        <div
          role="row"
          style={{
            display: "grid",
            gridTemplateColumns,
            alignItems: "center",
            height: `${rowHeight + 2}px`,
            borderBottom: "1px solid var(--sk-border-default)",
            backgroundColor: "var(--sk-bg-surface-subtle)",
            fontSize: "var(--sk-text-xs)",
            fontWeight: 600,
            color: "var(--sk-text-secondary)",
          }}
        >
          {columns.map((col) => {
            const isSorted = sortKey === col.key;
            const ariaSort = isSorted ? (sortDir === "asc" ? "ascending" : "descending") : "none";
            return (
              <div
                key={col.key}
                role="columnheader"
                aria-sort={col.sortable ? ariaSort : undefined}
                style={{
                  padding: "0 8px",
                  overflow: "hidden",
                  textOverflow: "ellipsis",
                  whiteSpace: "nowrap",
                  textAlign: col.align ?? "left",
                }}
              >
                {col.sortable ? (
                  <button
                    type="button"
                    onClick={() => toggleSort(col.key)}
                    className="sk-focusable"
                    style={{
                      display: "inline-flex",
                      alignItems: "center",
                      gap: "4px",
                      border: "none",
                      background: "transparent",
                      color: "inherit",
                      font: "inherit",
                      cursor: "pointer",
                      padding: 0,
                    }}
                  >
                    <span>{col.header}</span>
                    {col.unit && (
                      <span style={{ fontWeight: 400, color: "var(--sk-text-muted)" }}>
                        ({col.unit})
                      </span>
                    )}
                    {isSorted &&
                      (sortDir === "asc" ? (
                        <ArrowUp size={11} aria-hidden="true" />
                      ) : (
                        <ArrowDown size={11} aria-hidden="true" />
                      ))}
                  </button>
                ) : (
                  <>
                    <span>{col.header}</span>
                    {col.unit && (
                      <span style={{ fontWeight: 400, color: "var(--sk-text-muted)", marginLeft: "4px" }}>
                        ({col.unit})
                      </span>
                    )}
                  </>
                )}
              </div>
            );
          })}
        </div>

        <div
          onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
          style={{
            height: `${height}px`,
            overflowY: "auto",
            position: "relative",
          }}
        >
          {processedRows.length === 0 ? (
            <div
              style={{
                padding: "var(--sk-space-10)",
                textAlign: "center",
                color: "var(--sk-text-muted)",
                fontSize: "var(--sk-text-sm)",
              }}
            >
              {emptyMessage}
            </div>
          ) : (
            <div style={{ height: `${windowSlice.totalHeight}px`, position: "relative" }}>
              <div
                style={{
                  position: "absolute",
                  top: 0,
                  left: 0,
                  right: 0,
                  transform: `translateY(${windowSlice.offsetY}px)`,
                }}
              >
                {visibleRows.map((row, localIdx) => {
                  const absIdx = windowSlice.startIndex + localIdx;
                  const rowKey = getRowKey(row, absIdx);
                  const isSelected = selectedRowKey === rowKey;
                  return (
                    <div
                      key={rowKey}
                      role="row"
                      aria-rowindex={absIdx + 1}
                      aria-selected={isSelected}
                      onClick={onSelectRow ? () => onSelectRow(row) : undefined}
                      style={{
                        display: "grid",
                        gridTemplateColumns,
                        alignItems: "center",
                        height: `${rowHeight}px`,
                        borderBottom: "1px solid var(--sk-border-subtle)",
                        backgroundColor: isSelected
                          ? "var(--sk-bg-selected)"
                          : absIdx % 2 === 1
                            ? "var(--sk-bg-surface-subtle)"
                            : "var(--sk-bg-surface)",
                        cursor: onSelectRow ? "pointer" : "default",
                        fontSize: "var(--sk-text-sm)",
                        color: "var(--sk-text-primary)",
                      }}
                    >
                      {columns.map((col) => {
                        const rawVal = col.getValue(row);
                        const isMissing =
                          rawVal == null || (typeof rawVal === "number" && !Number.isFinite(rawVal));
                        const displayStr = isMissing ? "—" : String(rawVal);
                        return (
                          <div
                            key={col.key}
                            role="gridcell"
                            title={displayStr}
                            className={col.mono || typeof rawVal === "number" ? "sk-tabular-nums" : undefined}
                            style={{
                              padding: "0 8px",
                              overflow: "hidden",
                              textOverflow: "ellipsis",
                              whiteSpace: "nowrap",
                              textAlign: col.align ?? "left",
                              fontFamily:
                                col.mono || typeof rawVal === "number"
                                  ? "var(--sk-font-mono)"
                                  : "var(--sk-font-sans)",
                              fontSize:
                                col.mono || typeof rawVal === "number"
                                  ? "var(--sk-text-xs)"
                                  : "var(--sk-text-sm)",
                              color: isMissing ? "var(--sk-text-muted)" : "inherit",
                            }}
                          >
                            {col.renderCell ? col.renderCell(row, rawVal) : displayStr}
                          </div>
                        );
                      })}
                    </div>
                  );
                })}
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
