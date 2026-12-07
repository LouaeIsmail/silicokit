import { useEffect, useMemo, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { Pause, Play, Search, Trash2 } from "lucide-react";
import { computeVirtualWindow } from "../utils/formatters.js";

export interface LogLineEntry {
  seq: number;
  timestamp?: string;
  stream: "stdout" | "stderr" | "system";
  text: string;
}

export interface VirtualLogStreamProps {
  lines: readonly LogLineEntry[];
  maxBufferedLines?: number;
  height?: number;
  fillHeight?: boolean;
  lineHeight?: number;
  onClear?: () => void;
  ariaLabel?: string;
  className?: string;
  style?: CSSProperties;
}

/**
 * Virtualized bounded log stream smoothly handling 10,000+ lines with stream filtering,
 * search, pause toggle, auto-scroll, horizontal scroll for long lines, and explicit
 * truncation disclosure when ring-buffer cap is reached.
 */
export function VirtualLogStream({
  lines,
  maxBufferedLines = 10_000,
  height = 220,
  fillHeight = false,
  lineHeight = 20,
  onClear,
  ariaLabel = "Execution log output",
  className,
  style,
}: VirtualLogStreamProps) {
  const scrollContainerRef = useRef<HTMLDivElement | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [measuredHeight, setMeasuredHeight] = useState<number>(height);
  const [filterText, setFilterText] = useState("");
  const [streamFilter, setStreamFilter] = useState<"all" | "stdout" | "stderr" | "system">("all");
  const [paused, setPaused] = useState(false);

  const boundedLines = useMemo(
    () => (lines.length > maxBufferedLines ? lines.slice(lines.length - maxBufferedLines) : lines),
    [lines, maxBufferedLines],
  );

  const filtered = useMemo(() => {
    const q = filterText.trim().toLowerCase();
    return boundedLines.filter((entry) => {
      if (streamFilter !== "all" && entry.stream !== streamFilter) return false;
      if (q && !entry.text.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [boundedLines, filterText, streamFilter]);

  useEffect(() => {
    setMeasuredHeight(height);
  }, [height]);

  useEffect(() => {
    const el = scrollContainerRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const update = () => {
      const nextH = Math.round(el.clientHeight);
      if (nextH > 0) setMeasuredHeight(nextH);
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, [fillHeight]);

  const effectiveViewportHeight = fillHeight ? Math.max(80, measuredHeight) : height;

  const win = computeVirtualWindow({
    totalCount: filtered.length,
    rowHeight: lineHeight,
    scrollTop,
    viewportHeight: effectiveViewportHeight,
    overscan: 10,
  });

  // Auto-scroll cleanly to the latest log line when new lines arrive (unless paused)
  useEffect(() => {
    if (paused) return;
    const el = scrollContainerRef.current;
    if (!el || filtered.length === 0) return;
    const targetTop = Math.max(0, el.scrollHeight - el.clientHeight);
    el.scrollTop = targetTop;
    setScrollTop(targetTop);
  }, [filtered.length, paused]);

  const visible = filtered.slice(win.startIndex, win.endIndex);

  return (
    <div
      className={className}
      style={{
        display: "flex",
        flexDirection: "column",
        minHeight: 0,
        height: fillHeight ? "100%" : undefined,
        border: "1px solid var(--sk-border-default)",
        borderRadius: "var(--sk-radius-md)",
        backgroundColor: "var(--sk-bg-surface)",
        overflow: "hidden",
        ...style,
      }}
    >
      <div
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: "var(--sk-space-3)",
          padding: "5px 8px",
          borderBottom: "1px solid var(--sk-border-subtle)",
          backgroundColor: "var(--sk-bg-surface-subtle)",
          fontFamily: "var(--sk-font-sans)",
          fontSize: "var(--sk-text-xs)",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: "6px", flex: 1 }}>
          <Search size={12} aria-hidden="true" style={{ color: "var(--sk-text-muted)" }} />
          <input
            type="search"
            aria-label="Filter log lines"
            value={filterText}
            onChange={(e) => {
              setFilterText(e.target.value);
              setScrollTop(0);
            }}
            placeholder="Filter logs…"
            className="sk-focusable"
            style={{
              width: "180px",
              height: "22px",
              padding: "0 6px",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-primary)",
              fontSize: "var(--sk-text-xs)",
            }}
          />
          <select
            aria-label="Filter by stream"
            value={streamFilter}
            onChange={(e) => setStreamFilter(e.target.value as "all" | "stdout" | "stderr" | "system")}
            className="sk-focusable"
            style={{
              height: "22px",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-primary)",
              fontSize: "var(--sk-text-xs)",
            }}
          >
            <option value="all">All streams</option>
            <option value="stdout">stdout</option>
            <option value="stderr">stderr</option>
            <option value="system">system</option>
          </select>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
          <span
            className="sk-tabular-nums"
            style={{ fontFamily: "var(--sk-font-mono)", color: "var(--sk-text-muted)" }}
          >
            {filtered.length.toLocaleString("en-US")} lines
            {lines.length > maxBufferedLines ? ` (capped at ${maxBufferedLines.toLocaleString("en-US")})` : ""}
          </span>
          <button
            type="button"
            onClick={() => setPaused((p) => !p)}
            aria-pressed={paused}
            className="sk-focusable"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: "4px",
              height: "22px",
              padding: "0 7px",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-primary)",
              fontSize: "var(--sk-text-xs)",
              cursor: "pointer",
            }}
          >
            {paused ? <Play size={11} aria-hidden="true" /> : <Pause size={11} aria-hidden="true" />}
            {paused ? "Resume" : "Pause"}
          </button>
          {onClear && (
            <button
              type="button"
              onClick={onClear}
              aria-label="Clear logs"
              className="sk-focusable"
              style={{
                display: "inline-flex",
                alignItems: "center",
                justifyContent: "center",
                width: "22px",
                height: "22px",
                borderRadius: "var(--sk-radius-xs)",
                border: "1px solid var(--sk-border-default)",
                backgroundColor: "var(--sk-bg-surface)",
                color: "var(--sk-text-secondary)",
                cursor: "pointer",
                padding: 0,
              }}
            >
              <Trash2 size={11} aria-hidden="true" />
            </button>
          )}
        </div>
      </div>

      <div
        ref={scrollContainerRef}
        role="log"
        aria-label={ariaLabel}
        aria-live={paused ? "off" : "polite"}
        data-rendered-lines={visible.length}
        data-total-lines={filtered.length}
        onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
        style={{
          ...(fillHeight ? { flex: 1, minHeight: 0 } : { height: `${height}px` }),
          overflowY: "auto",
          overflowX: "auto",
          position: "relative",
          paddingTop: "4px",
          paddingBottom: "12px",
          fontFamily: "var(--sk-font-mono)",
          fontSize: "var(--sk-text-xs)",
          lineHeight: `${lineHeight}px`,
          backgroundColor: "var(--sk-bg-canvas)",
        }}
      >
        {filtered.length === 0 ? (
          <div style={{ padding: "var(--sk-space-6)", color: "var(--sk-text-muted)" }}>
            No log output recorded.
          </div>
        ) : (
          <div style={{ height: `${win.totalHeight + 12}px`, minWidth: "100%", position: "relative" }}>
            <div
              style={{
                position: "absolute",
                top: 0,
                left: 0,
                minWidth: "100%",
                transform: `translateY(${win.offsetY}px)`,
              }}
            >
              {visible.map((entry) => {
                const streamColor =
                  entry.stream === "stderr"
                    ? "var(--sk-status-error-fg)"
                    : entry.stream === "system"
                      ? "var(--sk-accent-text)"
                      : "var(--sk-text-muted)";
                return (
                  <div
                    key={entry.seq}
                    title={entry.text}
                    style={{
                      display: "flex",
                      alignItems: "baseline",
                      gap: "8px",
                      height: `${lineHeight}px`,
                      padding: "0 12px 0 8px",
                      whiteSpace: "pre",
                      minWidth: "max-content",
                    }}
                  >
                    <span
                      className="sk-tabular-nums"
                      style={{
                        minWidth: "46px",
                        textAlign: "right",
                        color: "var(--sk-text-muted)",
                        userSelect: "none",
                        flexShrink: 0,
                      }}
                    >
                      {entry.seq}
                    </span>
                    <span
                      style={{
                        minWidth: "44px",
                        color: streamColor,
                        fontWeight: 600,
                        flexShrink: 0,
                      }}
                    >
                      {entry.stream}
                    </span>
                    <span style={{ color: "var(--sk-text-primary)" }}>
                      {entry.text}
                    </span>
                  </div>
                );
              })}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
