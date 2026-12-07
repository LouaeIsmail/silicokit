import { useState } from "react";
import { BookOpen, Bot, Cpu, FolderOpen, FolderPlus, HardDrive, Layers, Sparkles } from "lucide-react";
import {
  EmptyState,
  SilicoKitLockup,
  StatusBadge,
  formatDecimalBytes,
} from "@silicokit/ui";
import {
  buttonStyle,
  cardStyle,
  screenContainerStyle,
  ScreenErrorRegion,
  ScreenLoadingSkeleton,
  sectionLabelStyle,
  subtleCardStyle,
} from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export interface HardwarePreflightSummary {
  osVersion: string;
  arch: string;
  cpuModel?: string;
  unifiedMemoryBytes: number | null;
  availableDiskBytes: number | null;
  mpsAvailable: boolean;
  mlxAvailable: boolean;
  uvAvailable: boolean;
  offlineMode: boolean;
}

export interface RecentProjectEntry {
  id: string;
  name: string;
  rootPath: string;
  updatedAt: string;
  tags: readonly string[];
}

export interface ReferenceExampleEntry {
  id: string;
  title: string;
  modelName: string;
  taskLabel: string;
  description: string;
  requiresInstall: boolean;
  licenseSpdx: string;
}

export interface WelcomeScreenProps {
  themeVariant?: "light" | "dark";
  preflight?: HardwarePreflightSummary | null;
  recentProjects: readonly RecentProjectEntry[];
  examples: readonly ReferenceExampleEntry[];
  installedModelCount: number;
  agentConfigured: boolean;
  loading?: boolean;
  error?: ScreenErrorState | null;
  onOpenExample: (exampleId: string) => void;
  onNewProject: () => void;
  onOpenProject: () => void;
  onOpenRecentProject: (projectId: string) => void;
  onOpenModelLibrary: () => void;
  onOpenComputeSettings: () => void;
  onOpenAgentSettings: () => void;
  onSkipOptionalSetup?: () => void;
  onRetryPreflight?: () => void;
}

/**
 * M01 Onboarding & Welcome Screen:
 * Open Example / New Project / Open Project with zero login requirement, real Apple Silicon
 * hardware preflight, and skippable optional setup cards for scientific models, compute,
 * and optional reasoning agent.
 */
export function WelcomeScreen({
  themeVariant = "light",
  preflight,
  recentProjects,
  examples,
  installedModelCount,
  agentConfigured,
  loading = false,
  error,
  onOpenExample,
  onNewProject,
  onOpenProject,
  onOpenRecentProject,
  onOpenModelLibrary,
  onOpenComputeSettings,
  onOpenAgentSettings,
  onSkipOptionalSetup,
  onRetryPreflight,
}: WelcomeScreenProps) {
  const [setupSkipped, setSetupSkipped] = useState(false);

  return (
    <main aria-label="Welcome to SilicoKit" style={screenContainerStyle}>
      {/* Compact brand header & primary entry actions */}
      <div
        style={{
          ...cardStyle,
          flexDirection: "row",
          alignItems: "center",
          justifyContent: "space-between",
          flexWrap: "wrap",
          gap: "var(--sk-space-6)",
        }}
      >
        <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
          <SilicoKitLockup variant={themeVariant} height={30} />
          <p style={{ margin: 0, fontSize: "var(--sk-text-sm)", color: "var(--sk-text-secondary)" }}>
            Computational biology workbench for Apple Silicon. Research use only.
          </p>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: "8px", flexWrap: "wrap" }}>
          <button
            type="button"
            onClick={() => examples[0] && onOpenExample(examples[0].id)}
            disabled={examples.length === 0}
            title={examples.length === 0 ? "No reference examples bundled in workspace" : "Open first reference workflow"}
            className="sk-focusable"
            style={buttonStyle("primary", examples.length === 0)}
          >
            <BookOpen size={14} aria-hidden="true" />
            Open Example
          </button>
          <button type="button" onClick={onNewProject} className="sk-focusable" style={buttonStyle("default")}>
            <FolderPlus size={14} aria-hidden="true" />
            New Project
          </button>
          <button type="button" onClick={onOpenProject} className="sk-focusable" style={buttonStyle("default")}>
            <FolderOpen size={14} aria-hidden="true" />
            Open Project
          </button>
        </div>
      </div>

      <ScreenErrorRegion error={error} onRetry={onRetryPreflight} />

      {loading ? (
        <ScreenLoadingSkeleton label="Checking Apple Silicon hardware…" rows={4} />
      ) : (
        <>
          {/* Real Hardware Preflight Summary */}
          <section aria-label="Hardware preflight" style={subtleCardStyle}>
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "8px" }}>
              <h2 style={sectionLabelStyle}>System & Runtime</h2>
              {preflight && (
                <StatusBadge
                  compact
                  status={preflight.offlineMode ? "stale" : "installed"}
                  label={preflight.offlineMode ? "Offline Mode" : `${preflight.osVersion} · ${preflight.arch}`}
                />
              )}
            </div>
            {preflight ? (
              <dl
                style={{
                  margin: 0,
                  display: "grid",
                  gridTemplateColumns: "repeat(auto-fit, minmax(175px, 1fr))",
                  gap: "8px",
                }}
              >
                {[
                  { label: "Unified Memory", value: formatDecimalBytes(preflight.unifiedMemoryBytes) },
                  { label: "Available Disk", value: formatDecimalBytes(preflight.availableDiskBytes) },
                  { label: "PyTorch MPS", value: preflight.mpsAvailable ? "Available" : "Unavailable" },
                  { label: "MLX Backend", value: preflight.mlxAvailable ? "Available" : "Not installed" },
                  { label: "uv Runtime", value: preflight.uvAvailable ? "Ready" : "Missing" },
                ].map((metric) => (
                  <div
                    key={metric.label}
                    style={{
                      padding: "6px 8px",
                      borderRadius: "var(--sk-radius-sm)",
                      border: "1px solid var(--sk-border-subtle)",
                      backgroundColor: "var(--sk-bg-surface)",
                    }}
                  >
                    <dt style={{ fontSize: "var(--sk-text-2xs)", color: "var(--sk-text-muted)" }}>{metric.label}</dt>
                    <dd className="sk-mono" style={{ margin: "2px 0 0 0", fontSize: "var(--sk-text-sm)", fontWeight: 600, color: "var(--sk-text-primary)" }}>
                      {metric.value}
                    </dd>
                  </div>
                ))}
              </dl>
            ) : (
              <EmptyState
                title="System check pending"
                description="Detect unified memory, available disk space, and compute backends."
                icon={<HardDrive size={18} aria-hidden="true" />}
                primaryAction={onRetryPreflight ? { label: "Run check", onClick: onRetryPreflight } : undefined}
              />
            )}
          </section>

          {/* Optional Skippable Setup Cards */}
          {!setupSkipped && (
            <section aria-label="Optional setup" style={{ display: "flex", flexDirection: "column", gap: "8px" }}>
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
                <h2 style={sectionLabelStyle}>Quick Setup</h2>
                <button
                  type="button"
                  onClick={() => {
                    setSetupSkipped(true);
                    onSkipOptionalSetup?.();
                  }}
                  className="sk-focusable"
                  style={{
                    border: "none",
                    background: "transparent",
                    color: "var(--sk-accent-text)",
                    fontSize: "var(--sk-text-xs)",
                    fontWeight: 500,
                    cursor: "pointer",
                  }}
                >
                  Dismiss
                </button>
              </div>
              <div
                style={{
                  display: "grid",
                  gridTemplateColumns: "repeat(auto-fit, minmax(230px, 1fr))",
                  gap: "10px",
                }}
              >
                <div style={cardStyle}>
                  <div style={{ display: "flex", alignItems: "center", gap: "6px", fontWeight: 600 }}>
                    <Layers size={15} aria-hidden="true" style={{ color: "var(--sk-accent-text)" }} />
                    <span>Scientific Models</span>
                  </div>
                  <p style={{ margin: 0, fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>
                    {installedModelCount > 0
                      ? `${installedModelCount} model revision(s) installed locally.`
                      : "Download CellGemma, ESM-2, TxGemma, or molecular models."}
                  </p>
                  <button type="button" onClick={onOpenModelLibrary} className="sk-focusable" style={buttonStyle("default")}>
                    Open Model Library
                  </button>
                </div>

                <div style={cardStyle}>
                  <div style={{ display: "flex", alignItems: "center", gap: "6px", fontWeight: 600 }}>
                    <Cpu size={15} aria-hidden="true" style={{ color: "var(--sk-accent-text)" }} />
                    <span>Compute Targets</span>
                  </div>
                  <p style={{ margin: 0, fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>
                    Runs locally on Apple Silicon, or on an SSH/mTLS remote worker.
                  </p>
                  <button type="button" onClick={onOpenComputeSettings} className="sk-focusable" style={buttonStyle("default")}>
                    Configure Compute
                  </button>
                </div>

                <div style={cardStyle}>
                  <div style={{ display: "flex", alignItems: "center", gap: "6px", fontWeight: 600 }}>
                    <Bot size={15} aria-hidden="true" style={{ color: "var(--sk-text-muted)" }} />
                    <span>Assistant (Optional)</span>
                  </div>
                  <p style={{ margin: 0, fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>
                    {agentConfigured
                      ? "Provider connected. Toggle the assistant pane anytime."
                      : "Connect an optional AI provider for planning and analysis."}
                  </p>
                  <button type="button" onClick={onOpenAgentSettings} className="sk-focusable" style={buttonStyle("default")}>
                    Configure Assistant
                  </button>
                </div>
              </div>
            </section>
          )}

          {/* Reference Examples & Recent Projects */}
          <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(300px, 1fr))", gap: "12px" }}>
            <section aria-label="Reference workflow examples" style={cardStyle}>
              <h2 style={sectionLabelStyle}>Reference Workflows</h2>
              {examples.length === 0 ? (
                <EmptyState
                  title="No reference workflows found"
                  description="Check that the examples directory is available."
                  icon={<Sparkles size={16} aria-hidden="true" />}
                />
              ) : (
                <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
                  {examples.map((ex) => (
                    <div
                      key={ex.id}
                      style={{
                        display: "flex",
                        alignItems: "center",
                        justifyContent: "space-between",
                        gap: "8px",
                        padding: "8px",
                        borderRadius: "var(--sk-radius-sm)",
                        border: "1px solid var(--sk-border-subtle)",
                        backgroundColor: "var(--sk-bg-canvas)",
                      }}
                    >
                      <div style={{ minWidth: 0 }}>
                        <div style={{ fontWeight: 600, fontSize: "var(--sk-text-sm)" }}>{ex.title}</div>
                        <div style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>
                          {ex.modelName} · {ex.taskLabel} · {ex.licenseSpdx}
                        </div>
                      </div>
                      <button
                        type="button"
                        onClick={() => onOpenExample(ex.id)}
                        className="sk-focusable"
                        style={buttonStyle("default")}
                      >
                        Open
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </section>

            <section aria-label="Recent projects" style={cardStyle}>
              <h2 style={sectionLabelStyle}>Recent Projects</h2>
              {recentProjects.length === 0 ? (
                <EmptyState
                  title="No recent projects"
                  description="Create a project or open a reference workflow to start."
                  primaryAction={{ label: "New Project", onClick: onNewProject }}
                />
              ) : (
                <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
                  {recentProjects.map((proj) => (
                    <button
                      key={proj.id}
                      type="button"
                      onClick={() => onOpenRecentProject(proj.id)}
                      className="sk-focusable"
                      style={{
                        display: "flex",
                        alignItems: "center",
                        justifyContent: "space-between",
                        gap: "8px",
                        padding: "8px",
                        borderRadius: "var(--sk-radius-sm)",
                        border: "1px solid var(--sk-border-subtle)",
                        backgroundColor: "var(--sk-bg-canvas)",
                        color: "var(--sk-text-primary)",
                        textAlign: "left",
                        cursor: "pointer",
                      }}
                    >
                      <div style={{ minWidth: 0 }}>
                        <div style={{ fontWeight: 600, fontSize: "var(--sk-text-sm)" }}>{proj.name}</div>
                        <div className="sk-mono" style={{ fontSize: "var(--sk-text-2xs)", color: "var(--sk-text-muted)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                          {proj.rootPath}
                        </div>
                      </div>
                      <span className="sk-mono" style={{ fontSize: "var(--sk-text-2xs)", color: "var(--sk-text-muted)", flexShrink: 0 }}>
                        {proj.updatedAt}
                      </span>
                    </button>
                  ))}
                </div>
              )}
            </section>
          </div>
        </>
      )}
    </main>
  );
}
