import { useState } from "react";
import { Archive, FileUp, GitCompare, Play, ShieldCheck, Workflow } from "lucide-react";
import { DagGraphCanvas, EmptyState, StatusBadge } from "@silicokit/ui";
import type { DagEdgeSpec, DagNodeSpec } from "@silicokit/ui";
import {
  buttonStyle,
  cardStyle,
  inputStyle,
  screenContainerStyle,
  ScreenErrorRegion,
  ScreenHeader,
  ScreenLoadingSkeleton,
  sectionLabelStyle,
} from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export interface WorkflowTemplateItem {
  id: string;
  name: string;
  description: string;
}

export interface BundleImportPreview {
  archivePath: string;
  bundleSchemaVersion: number;
  projectName: string;
  containsSecrets: boolean;
  fileCount: number;
  checksumVerified: boolean;
  warnings: readonly string[];
}

export interface WorkflowDagScreenProps {
  workflowName: string;
  revisionNum: number;
  nodes: readonly DagNodeSpec[];
  edges: readonly DagEdgeSpec[];
  selectedNodeId?: string;
  validationErrors: readonly string[];
  templates: readonly WorkflowTemplateItem[];
  importPreview?: BundleImportPreview | null;
  loading?: boolean;
  error?: ScreenErrorState | null;
  onSelectNode: (nodeId: string) => void;
  onValidateDag: () => void;
  onRunSelectedSubgraph: (nodeId?: string) => void;
  onApplyTemplate: (templateId: string) => void;
  onCompareBranchDiff: () => void;
  onExportPortableBundle: () => void;
  onInspectBundleImport: (archivePath: string) => void;
  onConfirmBundleImport: (archivePath: string) => void;
}

/**
 * M11 Typed Workflow DAG & Portable Project Bundle Screen:
 * Semantic port validation, cycle rejection, subgraph execution, templates, branch diff,
 * and secret-free portable `.silicokit-bundle.tar.gz` export/import with trust/path preview.
 */
export function WorkflowDagScreen({
  workflowName,
  revisionNum,
  nodes,
  edges,
  selectedNodeId,
  validationErrors,
  templates,
  importPreview,
  loading = false,
  error,
  onSelectNode,
  onValidateDag,
  onRunSelectedSubgraph,
  onApplyTemplate,
  onCompareBranchDiff,
  onExportPortableBundle,
  onInspectBundleImport,
  onConfirmBundleImport,
}: WorkflowDagScreenProps) {
  const [bundlePath, setBundlePath] = useState("");
  const hasValidationErrors = validationErrors.length > 0;

  return (
    <main aria-label="Workflow DAG and portable project bundles" style={screenContainerStyle}>
      <ScreenHeader
        title={`Workflow · ${workflowName}`}
        subtitle={`Revision v${revisionNum}`}
        icon={<Workflow size={18} aria-hidden="true" />}
        actions={
          <>
            <button type="button" onClick={onValidateDag} className="sk-focusable" style={buttonStyle("default")}>
              <ShieldCheck size={13} aria-hidden="true" />
              Validate DAG
            </button>
            <button
              type="button"
              disabled={nodes.length === 0 || hasValidationErrors}
              title={hasValidationErrors ? "Resolve DAG port or cycle errors before running" : "Run full DAG or selected subgraph"}
              onClick={() => onRunSelectedSubgraph(selectedNodeId)}
              className="sk-focusable"
              style={buttonStyle("primary", nodes.length === 0 || hasValidationErrors)}
            >
              <Play size={13} aria-hidden="true" />
              {selectedNodeId ? "Run Selected Subgraph" : "Run Workflow"}
            </button>
            <button type="button" onClick={onCompareBranchDiff} className="sk-focusable" style={buttonStyle("default")}>
              <GitCompare size={13} aria-hidden="true" />
              Branch Diff
            </button>
            <button type="button" onClick={onExportPortableBundle} className="sk-focusable" style={buttonStyle("default")}>
              <Archive size={13} aria-hidden="true" />
              Export Bundle
            </button>
          </>
        }
      />

      <ScreenErrorRegion error={error} />

      {hasValidationErrors && (
        <div
          role="alert"
          style={{
            padding: "8px 10px",
            borderRadius: "var(--sk-radius-sm)",
            border: "1px solid var(--sk-status-error-border)",
            backgroundColor: "var(--sk-status-error-bg)",
            color: "var(--sk-status-error-fg)",
            fontSize: "var(--sk-text-xs)",
          }}
        >
          <strong>DAG Validation Errors:</strong> {validationErrors.join(" · ")}
        </div>
      )}

      {loading ? (
        <ScreenLoadingSkeleton label="Loading workflow…" rows={4} />
      ) : nodes.length === 0 ? (
        <EmptyState
          title="Empty workflow"
          description="Load a template below or add workflow nodes."
        />
      ) : (
        <DagGraphCanvas
          title={`${workflowName} (v${revisionNum})`}
          nodes={nodes}
          edges={edges}
          selectedNodeId={selectedNodeId}
          onSelectNode={onSelectNode}
          height={340}
        />
      )}

      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(300px, 1fr))", gap: "12px" }}>
        <section aria-label="Reusable workflow templates" style={cardStyle}>
          <h2 style={sectionLabelStyle}>Workflow Templates</h2>
          {templates.length === 0 ? (
            <EmptyState title="No templates loaded" description="Workflow templates appear here when registered." />
          ) : (
            <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
              {templates.map((tpl) => (
                <div
                  key={tpl.id}
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: "8px",
                    padding: "6px 8px",
                    borderRadius: "var(--sk-radius-sm)",
                    border: "1px solid var(--sk-border-subtle)",
                  }}
                >
                  <div>
                    <div style={{ fontWeight: 600, fontSize: "var(--sk-text-sm)" }}>{tpl.name}</div>
                    <div style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>{tpl.description}</div>
                  </div>
                  <button type="button" onClick={() => onApplyTemplate(tpl.id)} className="sk-focusable" style={buttonStyle("default")}>
                    Load
                  </button>
                </div>
              ))}
            </div>
          )}
        </section>

        <section aria-label="Import portable project bundle" style={cardStyle}>
          <h2 style={sectionLabelStyle}>Import Project Bundle</h2>
          <div style={{ display: "flex", gap: "6px" }}>
            <input
              type="text"
              aria-label="Portable bundle archive path"
              value={bundlePath}
              onChange={(e) => setBundlePath(e.target.value)}
              placeholder="/path/to/project.silicokit-bundle.tar.gz"
              className="sk-focusable sk-mono"
              style={{ ...inputStyle, flex: 1 }}
            />
            <button
              type="button"
              disabled={!bundlePath.trim()}
              onClick={() => onInspectBundleImport(bundlePath.trim())}
              className="sk-focusable"
              style={buttonStyle("default", !bundlePath.trim())}
            >
              <FileUp size={13} aria-hidden="true" />
              Inspect
            </button>
          </div>
          {importPreview && (
            <div
              style={{
                padding: "8px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-border-default)",
                backgroundColor: "var(--sk-bg-canvas)",
                fontSize: "var(--sk-text-xs)",
              }}
            >
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "8px" }}>
                <strong>{importPreview.projectName}</strong>
                <StatusBadge
                  compact
                  status={importPreview.checksumVerified && !importPreview.containsSecrets ? "criterion_met" : "error"}
                  label={importPreview.containsSecrets ? "Rejected: secrets found" : importPreview.checksumVerified ? "Checksums verified" : "Checksum mismatch"}
                />
              </div>
              <div className="sk-mono" style={{ marginTop: "4px", color: "var(--sk-text-secondary)" }}>
                schema v{importPreview.bundleSchemaVersion} · {importPreview.fileCount} files · contains_secrets={String(importPreview.containsSecrets)}
              </div>
              <button
                type="button"
                disabled={!importPreview.checksumVerified || importPreview.containsSecrets}
                onClick={() => onConfirmBundleImport(importPreview.archivePath)}
                className="sk-focusable"
                style={{ ...buttonStyle("primary", !importPreview.checksumVerified || importPreview.containsSecrets), marginTop: "8px" }}
              >
                Trust & Import Bundle
              </button>
            </div>
          )}
        </section>
      </div>
    </main>
  );
}
