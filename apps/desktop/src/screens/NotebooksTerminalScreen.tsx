import { useState } from "react";
import { BookOpen, Play, ShieldAlert, Square, Terminal } from "lucide-react";
import { EmptyState, TabBar, VirtualLogStream } from "@silicokit/ui";
import type { LogLineEntry } from "@silicokit/ui";
import {
  buttonStyle,
  cardStyle,
  inputStyle,
  screenContainerStyle,
  ScreenErrorRegion,
  ScreenHeader,
  sectionLabelStyle,
} from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export interface NotebookCellItem {
  cellId: string;
  language: "python" | "r" | "markdown";
  source: string;
  output?: string;
  status: "idle" | "running" | "completed" | "error";
}

export interface NotebooksTerminalScreenProps {
  workspaceRoot: string;
  environmentLabel: string;
  rRuntimeAvailable: boolean;
  terminalLines: readonly LogLineEntry[];
  terminalRunning: boolean;
  cells: readonly NotebookCellItem[];
  error?: ScreenErrorState | null;
  onSendTerminalCommand: (cmd: string) => void;
  onStopTerminalProcess: () => void;
  onClearTerminal: () => void;
  onRunNotebookCell: (cellId: string, source: string) => void;
  onInterruptKernel: () => void;
  onAddCell: (language: "python" | "r") => void;
}

/**
 * M13 Terminal & Isolated Notebook Runner Screen:
 * Native PTY terminal + isolated project notebook cells with explicit workspace scope banner,
 * streaming output, process cancellation, and honest external R runtime notice.
 */
export function NotebooksTerminalScreen({
  workspaceRoot,
  environmentLabel,
  rRuntimeAvailable,
  terminalLines,
  terminalRunning,
  cells,
  error,
  onSendTerminalCommand,
  onStopTerminalProcess,
  onClearTerminal,
  onRunNotebookCell,
  onInterruptKernel,
  onAddCell,
}: NotebooksTerminalScreenProps) {
  const [activeTab, setActiveTab] = useState("notebook");
  const [cmdInput, setCmdInput] = useState("");
  const [draftSources, setDraftSources] = useState<Record<string, string>>({});

  return (
    <main aria-label="Notebooks and integrated terminal" style={screenContainerStyle}>
      <ScreenHeader
        title="Notebooks & Terminal"
        subtitle="Run Python or R cells and workspace commands against project artifacts."
        icon={<Terminal size={18} aria-hidden="true" />}
        actions={
          <button
            type="button"
            onClick={onInterruptKernel}
            className="sk-focusable"
            style={buttonStyle("danger")}
          >
            <Square size={12} aria-hidden="true" />
            Interrupt Kernel
          </button>
        }
      />

      {/* Explicit Workspace Scope & External R Notice */}
      <div
        role="note"
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          flexWrap: "wrap",
          gap: "8px",
          padding: "7px 10px",
          borderRadius: "var(--sk-radius-sm)",
          border: "1px solid var(--sk-border-default)",
          backgroundColor: "var(--sk-bg-surface-subtle)",
          fontSize: "var(--sk-text-xs)",
        }}
      >
        <span style={{ display: "inline-flex", alignItems: "center", gap: "6px" }}>
          <ShieldAlert size={13} aria-hidden="true" style={{ color: "var(--sk-accent-text)" }} />
          <span>
            Workspace: <code className="sk-mono">{workspaceRoot}</code> · Env:{" "}
            <code className="sk-mono">{environmentLabel}</code>
          </span>
        </span>
        <span className="sk-mono" style={{ color: "var(--sk-text-muted)" }}>
          R runtime: {rRuntimeAvailable ? "Detected" : "Not installed"}
        </span>
      </div>

      <ScreenErrorRegion error={error} />

      <TabBar
        ariaLabel="Notebook and terminal views"
        activeId={activeTab}
        onSelect={setActiveTab}
        tabs={[
          { id: "notebook", label: `Notebook Cells (${cells.length})`, icon: <BookOpen size={12} aria-hidden="true" /> },
          { id: "terminal", label: "Terminal", icon: <Terminal size={12} aria-hidden="true" /> },
        ]}
      />

      {activeTab === "notebook" ? (
        <section aria-label="Notebook cells" style={{ display: "flex", flexDirection: "column", gap: "10px" }}>
          <div style={{ display: "flex", gap: "6px" }}>
            <button type="button" onClick={() => onAddCell("python")} className="sk-focusable" style={buttonStyle("default")}>
              + Python Cell
            </button>
            <button
              type="button"
              disabled={!rRuntimeAvailable}
              title={rRuntimeAvailable ? "Add R cell" : "Install optional external R runtime to run R cells"}
              onClick={() => onAddCell("r")}
              className="sk-focusable"
              style={buttonStyle("default", !rRuntimeAvailable)}
            >
              + R Cell
            </button>
          </div>

          {cells.length === 0 ? (
            <EmptyState
              title="No notebook cells"
              description="Add a Python cell to explore project artifacts."
              primaryAction={{ label: "Add Python Cell", onClick: () => onAddCell("python") }}
            />
          ) : (
            cells.map((cell) => {
              const src = draftSources[cell.cellId] ?? cell.source;
              return (
                <div key={cell.cellId} style={cardStyle}>
                  <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "8px" }}>
                    <span className="sk-mono" style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-muted)" }}>
                      {cell.cellId} · {cell.language} · {cell.status}
                    </span>
                    <button
                      type="button"
                      onClick={() => onRunNotebookCell(cell.cellId, src)}
                      className="sk-focusable"
                      style={buttonStyle("primary")}
                    >
                      <Play size={12} aria-hidden="true" />
                      Run Cell
                    </button>
                  </div>
                  <textarea
                    aria-label={`Code for cell ${cell.cellId}`}
                    value={src}
                    onChange={(e) => setDraftSources((prev) => ({ ...prev, [cell.cellId]: e.target.value }))}
                    rows={4}
                    className="sk-focusable sk-mono"
                    style={{
                      width: "100%",
                      padding: "8px",
                      borderRadius: "var(--sk-radius-sm)",
                      border: "1px solid var(--sk-border-default)",
                      backgroundColor: "var(--sk-bg-canvas)",
                      color: "var(--sk-text-primary)",
                      fontSize: "var(--sk-text-xs)",
                      resize: "vertical",
                    }}
                  />
                  {cell.output && (
                    <pre
                      style={{
                        margin: 0,
                        padding: "8px",
                        borderRadius: "var(--sk-radius-sm)",
                        border: "1px solid var(--sk-border-subtle)",
                        backgroundColor: "var(--sk-bg-surface-subtle)",
                        color: "var(--sk-text-primary)",
                        fontFamily: "var(--sk-font-mono)",
                        fontSize: "var(--sk-text-xs)",
                        overflowX: "auto",
                      }}
                    >
                      {cell.output}
                    </pre>
                  )}
                </div>
              );
            })
          )}
        </section>
      ) : (
        <section aria-label="PTY terminal" style={cardStyle}>
          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
            <h2 style={sectionLabelStyle}>Workspace Terminal</h2>
            <button
              type="button"
              disabled={!terminalRunning}
              onClick={onStopTerminalProcess}
              className="sk-focusable"
              style={buttonStyle("danger", !terminalRunning)}
            >
              <Square size={12} aria-hidden="true" />
              Stop Process
            </button>
          </div>
          <VirtualLogStream lines={terminalLines} height={260} onClear={onClearTerminal} ariaLabel="PTY terminal output" />
          <div style={{ display: "flex", gap: "6px" }}>
            <input
              type="text"
              aria-label="Terminal command input"
              value={cmdInput}
              onChange={(e) => setCmdInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && cmdInput.trim()) {
                  onSendTerminalCommand(cmdInput.trim());
                  setCmdInput("");
                }
              }}
              placeholder="Enter command (e.g., silicokit info --json)…"
              className="sk-focusable sk-mono"
              style={{ ...inputStyle, flex: 1 }}
            />
            <button
              type="button"
              disabled={!cmdInput.trim()}
              onClick={() => {
                if (cmdInput.trim()) {
                  onSendTerminalCommand(cmdInput.trim());
                  setCmdInput("");
                }
              }}
              className="sk-focusable"
              style={buttonStyle("primary", !cmdInput.trim())}
            >
              Run
            </button>
          </div>
        </section>
      )}
    </main>
  );
}
