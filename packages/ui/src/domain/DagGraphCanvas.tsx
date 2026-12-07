import { useRef, useState } from "react";
import type { CSSProperties } from "react";
import { Download, RotateCcw, ZoomIn, ZoomOut } from "lucide-react";
import { exportSvgElement } from "../utils/formatters.js";

export type DagNodeKind =
  | "input"
  | "preparation"
  | "transform"
  | "adapter_inference"
  | "analysis"
  | "baseline"
  | "evaluation"
  | "assertion"
  | "export";

export type DagNodeState = "idle" | "cached" | "running" | "completed" | "stale" | "error";

export interface DagPortSpec {
  portId: string;
  semanticType: string;
}

export interface DagNodeSpec {
  nodeId: string;
  kind: DagNodeKind;
  label: string;
  state: DagNodeState;
  subtitle?: string;
  x: number;
  y: number;
  inputPorts: readonly DagPortSpec[];
  outputPorts: readonly DagPortSpec[];
}

export interface DagEdgeSpec {
  edgeId: string;
  sourceNodeId: string;
  sourcePortId: string;
  targetNodeId: string;
  targetPortId: string;
  stale?: boolean;
}

export interface DagGraphCanvasProps {
  title?: string;
  nodes: readonly DagNodeSpec[];
  edges: readonly DagEdgeSpec[];
  selectedNodeId?: string;
  onSelectNode?: (nodeId: string) => void;
  width?: number;
  height?: number;
  className?: string;
  style?: CSSProperties;
}

const NODE_W = 186;
const NODE_H = 74;

const STATE_BORDER: Record<DagNodeState, string> = {
  idle: "var(--sk-border-default)",
  cached: "var(--sk-series-computed)",
  running: "var(--sk-status-running-fg)",
  completed: "var(--sk-status-met-fg)",
  stale: "var(--sk-status-stale-fg)",
  error: "var(--sk-status-error-fg)",
};

const STATE_BG: Record<DagNodeState, string> = {
  idle: "var(--sk-bg-surface)",
  cached: "var(--sk-bg-surface)",
  running: "var(--sk-status-running-bg)",
  completed: "var(--sk-bg-surface)",
  stale: "var(--sk-status-stale-bg)",
  error: "var(--sk-status-error-bg)",
};

/**
 * Interactive typed Workflow & Evidence DAG canvas with semantic ports, stale propagation highlighting,
 * pan/zoom controls, keyboard-accessible node selection, and SVG export.
 */
export function DagGraphCanvas({
  title = "Workflow & Evidence DAG",
  nodes,
  edges,
  selectedNodeId,
  onSelectNode,
  width = 760,
  height = 360,
  className,
  style,
}: DagGraphCanvasProps) {
  const [zoom, setZoom] = useState(1);
  const [pan, setPan] = useState({ x: 16, y: 16 });
  const svgRef = useRef<SVGSVGElement | null>(null);

  const nodeMap = new Map(nodes.map((n) => [n.nodeId, n]));
  const staleCount = nodes.filter((n) => n.state === "stale").length;

  return (
    <section
      aria-label={title}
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
      <div
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: "8px",
          padding: "6px 10px",
          borderBottom: "1px solid var(--sk-border-subtle)",
          backgroundColor: "var(--sk-bg-surface-subtle)",
          fontSize: "var(--sk-text-xs)",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: "10px" }}>
          <strong style={{ fontSize: "var(--sk-text-sm)" }}>{title}</strong>
          <span className="sk-mono" style={{ color: "var(--sk-text-muted)" }}>
            {nodes.length} nodes · {edges.length} edges
            {staleCount > 0 ? ` · ${staleCount} stale` : ""}
          </span>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: "4px" }}>
          <button
            type="button"
            aria-label="Zoom out"
            onClick={() => setZoom((z) => Math.max(0.5, Number((z - 0.15).toFixed(2))))}
            className="sk-focusable"
            style={{
              width: "24px",
              height: "24px",
              display: "inline-flex",
              alignItems: "center",
              justifyContent: "center",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-secondary)",
              cursor: "pointer",
            }}
          >
            <ZoomOut size={12} aria-hidden="true" />
          </button>
          <span className="sk-mono" style={{ minWidth: "40px", textAlign: "center", color: "var(--sk-text-secondary)" }}>
            {Math.round(zoom * 100)}%
          </span>
          <button
            type="button"
            aria-label="Zoom in"
            onClick={() => setZoom((z) => Math.min(2.0, Number((z + 0.15).toFixed(2))))}
            className="sk-focusable"
            style={{
              width: "24px",
              height: "24px",
              display: "inline-flex",
              alignItems: "center",
              justifyContent: "center",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-secondary)",
              cursor: "pointer",
            }}
          >
            <ZoomIn size={12} aria-hidden="true" />
          </button>
          <button
            type="button"
            aria-label="Reset view"
            onClick={() => {
              setZoom(1);
              setPan({ x: 16, y: 16 });
            }}
            className="sk-focusable"
            style={{
              width: "24px",
              height: "24px",
              display: "inline-flex",
              alignItems: "center",
              justifyContent: "center",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-secondary)",
              cursor: "pointer",
            }}
          >
            <RotateCcw size={12} aria-hidden="true" />
          </button>
          <button
            type="button"
            aria-label="Export DAG as SVG"
            onClick={() => exportSvgElement(svgRef.current, "silicokit-dag", "svg")}
            className="sk-focusable"
            style={{
              height: "24px",
              padding: "0 7px",
              display: "inline-flex",
              alignItems: "center",
              gap: "4px",
              borderRadius: "var(--sk-radius-xs)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-secondary)",
              fontSize: "var(--sk-text-xs)",
              cursor: "pointer",
            }}
          >
            <Download size={11} aria-hidden="true" />
            SVG
          </button>
        </div>
      </div>

      <svg
        ref={svgRef}
        role="img"
        aria-label={`${title} graph`}
        viewBox={`0 0 ${width} ${height}`}
        width={width}
        height={height}
        style={{ display: "block", width: "100%", height: `${height}px`, backgroundColor: "var(--sk-bg-canvas)" }}
      >
        <g transform={`translate(${pan.x}, ${pan.y}) scale(${zoom})`}>
          {/* Edges */}
          {edges.map((edge) => {
            const src = nodeMap.get(edge.sourceNodeId);
            const dst = nodeMap.get(edge.targetNodeId);
            if (!src || !dst) return null;
            const x1 = src.x + NODE_W;
            const y1 = src.y + NODE_H / 2;
            const x2 = dst.x;
            const y2 = dst.y + NODE_H / 2;
            const dx = Math.max(36, Math.abs(x2 - x1) * 0.45);
            const isStale = edge.stale || src.state === "stale" || dst.state === "stale";
            return (
              <path
                key={edge.edgeId}
                data-edge-stale={isStale ? "true" : "false"}
                d={`M ${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`}
                fill="none"
                stroke={isStale ? "var(--sk-status-stale-fg)" : "var(--sk-plot-axis)"}
                strokeWidth={isStale ? 2 : 1.5}
                strokeDasharray={isStale ? "5 3" : undefined}
              />
            );
          })}

          {/* Nodes */}
          {nodes.map((node) => {
            const isSelected = selectedNodeId === node.nodeId;
            return (
              <g
                key={node.nodeId}
                transform={`translate(${node.x}, ${node.y})`}
                data-node-id={node.nodeId}
                data-node-state={node.state}
                style={{ cursor: onSelectNode ? "pointer" : "default" }}
                onClick={() => onSelectNode?.(node.nodeId)}
              >
                <rect
                  width={NODE_W}
                  height={NODE_H}
                  rx={6}
                  fill={STATE_BG[node.state]}
                  stroke={isSelected ? "var(--sk-border-selected)" : STATE_BORDER[node.state]}
                  strokeWidth={isSelected ? 2.2 : 1.3}
                  strokeDasharray={node.state === "stale" ? "4 2" : undefined}
                />
                <text x={10} y={18} fontSize="9.5" fontFamily="var(--sk-font-mono)" fill="var(--sk-text-muted)">
                  {node.kind} · {node.state}
                </text>
                <text x={10} y={37} fontSize="12" fontWeight="600" fontFamily="var(--sk-font-sans)" fill="var(--sk-text-primary)">
                  {node.label.length > 22 ? `${node.label.slice(0, 21)}…` : node.label}
                </text>
                {node.subtitle && (
                  <text x={10} y={54} fontSize="10" fontFamily="var(--sk-font-mono)" fill="var(--sk-text-secondary)">
                    {node.subtitle.length > 26 ? `${node.subtitle.slice(0, 25)}…` : node.subtitle}
                  </text>
                )}

                {/* Typed Input Ports */}
                {node.inputPorts.map((port, pIdx) => {
                  const py = 20 + pIdx * 16;
                  return (
                    <circle key={port.portId} cx={0} cy={py} r={4} fill="var(--sk-accent-solid)" stroke="var(--sk-bg-surface)" strokeWidth={1.2}>
                      <title>{`Input ${port.portId}: ${port.semanticType}`}</title>
                    </circle>
                  );
                })}

                {/* Typed Output Ports */}
                {node.outputPorts.map((port, pIdx) => {
                  const py = 20 + pIdx * 16;
                  return (
                    <circle key={port.portId} cx={NODE_W} cy={py} r={4} fill="var(--sk-series-computed)" stroke="var(--sk-bg-surface)" strokeWidth={1.2}>
                      <title>{`Output ${port.portId}: ${port.semanticType}`}</title>
                    </circle>
                  );
                })}
              </g>
            );
          })}
        </g>
      </svg>
    </section>
  );
}
