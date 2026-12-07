import { MonitorSmartphone, OctagonAlert, Plug, Puzzle, ScrollText } from "lucide-react";
import { EmptyState, StatusBadge } from "@silicokit/ui";
import {
  buttonStyle,
  cardStyle,
  screenContainerStyle,
  ScreenErrorRegion,
  ScreenHeader,
  ScreenLoadingSkeleton,
  sectionLabelStyle,
} from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export interface McpServerEntry {
  id: string;
  name: string;
  transport: "stdio" | "streamable_http";
  endpointOrCommand: string;
  enabled: boolean;
  scopes: readonly string[];
  toolCount: number;
}

export interface PluginEntry {
  id: string;
  displayName: string;
  version: string;
  trustLevel: "builtin_verified" | "signed_plugin" | "local_dev_approved";
  licenseSpdx: string;
  enabled: boolean;
}

export interface SkillEntry {
  id: string;
  name: string;
  version: string;
  scope: "project" | "user";
  reviewed: boolean;
}

export interface ComputerUseStatus {
  optInEnabled: boolean;
  activeSession: boolean;
  screenRecordingGranted: boolean;
  accessibilityGranted: boolean;
}

export interface ExtensionsManagerScreenProps {
  mcpServers: readonly McpServerEntry[];
  localMcpServeActive: boolean;
  plugins: readonly PluginEntry[];
  skills: readonly SkillEntry[];
  computerUse: ComputerUseStatus;
  loading?: boolean;
  error?: ScreenErrorState | null;
  onToggleMcpServer: (serverId: string, enabled: boolean) => void;
  onTestMcpServer: (serverId: string) => void;
  onToggleLocalMcpServe: (enabled: boolean) => void;
  onTogglePlugin: (pluginId: string, enabled: boolean) => void;
  onToggleComputerUseOptIn: (enabled: boolean) => void;
  onEmergencyStopComputerUse: () => void;
}

/**
 * M13 MCP, Plugins SDK, Untrusted Markdown Skills & Opt-In macOS Computer Use Screen.
 */
export function ExtensionsManagerScreen({
  mcpServers,
  localMcpServeActive,
  plugins,
  skills,
  computerUse,
  loading = false,
  error,
  onToggleMcpServer,
  onTestMcpServer,
  onToggleLocalMcpServe,
  onTogglePlugin,
  onToggleComputerUseOptIn,
  onEmergencyStopComputerUse,
}: ExtensionsManagerScreenProps) {
  return (
    <main aria-label="MCP, plugins, skills, and opt-in computer use" style={screenContainerStyle}>
      <ScreenHeader
        title="Extensions & MCP"
        subtitle="Manage MCP servers, adapter plugins, skills, and desktop automation."
        icon={<Puzzle size={18} aria-hidden="true" />}
      />

      <ScreenErrorRegion error={error} />

      {loading ? (
        <ScreenLoadingSkeleton label="Loading extensions…" rows={4} />
      ) : (
        <>
          {/* MCP Client & Local silicokit mcp serve */}
          <section aria-label="MCP servers" style={cardStyle}>
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: "8px" }}>
              <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
                <Plug size={14} aria-hidden="true" style={{ color: "var(--sk-accent-text)" }} />
                <h2 style={sectionLabelStyle}>MCP Servers</h2>
              </div>
              <button
                type="button"
                onClick={() => onToggleLocalMcpServe(!localMcpServeActive)}
                className="sk-focusable"
                style={buttonStyle(localMcpServeActive ? "danger" : "default")}
              >
                {localMcpServeActive ? "Stop Local MCP Server" : "Start Local MCP Server"}
              </button>
            </div>
            {mcpServers.length === 0 ? (
              <EmptyState title="No MCP servers configured" description="Add a stdio or HTTP MCP server such as BioMCP." />
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
                {mcpServers.map((srv) => (
                  <div
                    key={srv.id}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: "8px",
                      padding: "8px",
                      borderRadius: "var(--sk-radius-sm)",
                      border: "1px solid var(--sk-border-subtle)",
                      fontSize: "var(--sk-text-xs)",
                    }}
                  >
                    <div>
                      <strong>{srv.name}</strong>{" "}
                      <span className="sk-mono" style={{ color: "var(--sk-text-muted)" }}>
                        ({srv.transport} · {srv.toolCount} tools · scopes: {srv.scopes.join(", ") || "none"})
                      </span>
                      <div className="sk-mono" style={{ color: "var(--sk-text-secondary)", marginTop: "2px" }}>
                        {srv.endpointOrCommand}
                      </div>
                    </div>
                    <div style={{ display: "flex", gap: "6px" }}>
                      <button type="button" onClick={() => onTestMcpServer(srv.id)} className="sk-focusable" style={buttonStyle("default")}>
                        Test
                      </button>
                      <button
                        type="button"
                        onClick={() => onToggleMcpServer(srv.id, !srv.enabled)}
                        className="sk-focusable"
                        style={buttonStyle(srv.enabled ? "primary" : "default")}
                      >
                        {srv.enabled ? "Enabled" : "Disabled"}
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </section>

          {/* Plugins & Untrusted Markdown Skills */}
          <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(300px, 1fr))", gap: "12px" }}>
            <section aria-label="Adapter plugins" style={cardStyle}>
              <h2 style={sectionLabelStyle}>Adapter Plugins ({plugins.length})</h2>
              {plugins.length === 0 ? (
                <EmptyState title="No plugins installed" description="Install local or signed adapter plugins to add custom models." />
              ) : (
                plugins.map((pl) => (
                  <div
                    key={pl.id}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: "8px",
                      padding: "6px 8px",
                      borderRadius: "var(--sk-radius-sm)",
                      border: "1px solid var(--sk-border-subtle)",
                      fontSize: "var(--sk-text-xs)",
                    }}
                  >
                    <div>
                      <strong>{pl.displayName}</strong> <span className="sk-mono">v{pl.version}</span>
                      <div style={{ color: "var(--sk-text-muted)" }}>
                        {pl.trustLevel} · {pl.licenseSpdx}
                      </div>
                    </div>
                    <button
                      type="button"
                      onClick={() => onTogglePlugin(pl.id, !pl.enabled)}
                      className="sk-focusable"
                      style={buttonStyle("default")}
                    >
                      {pl.enabled ? "Disable" : "Enable"}
                    </button>
                  </div>
                ))
              )}
            </section>

            <section aria-label="Markdown skills" style={cardStyle}>
              <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
                <ScrollText size={14} aria-hidden="true" style={{ color: "var(--sk-text-muted)" }} />
                <h2 style={sectionLabelStyle}>Markdown Skills</h2>
              </div>
              {skills.length === 0 ? (
                <EmptyState title="No skills loaded" description="Add project or user Markdown skills to guide assistant workflows." />
              ) : (
                skills.map((sk) => (
                  <div
                    key={sk.id}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      padding: "6px 8px",
                      borderRadius: "var(--sk-radius-sm)",
                      border: "1px solid var(--sk-border-subtle)",
                      fontSize: "var(--sk-text-xs)",
                    }}
                  >
                    <div>
                      <strong>{sk.name}</strong> <span className="sk-mono">v{sk.version} · {sk.scope}</span>
                    </div>
                    <StatusBadge compact status={sk.reviewed ? "criterion_met" : "inconclusive"} label={sk.reviewed ? "Reviewed" : "Unreviewed"} />
                  </div>
                ))
              )}
            </section>
          </div>

          {/* Opt-In macOS Computer Use Panel */}
          <section aria-label="Opt-in macOS computer use" style={cardStyle}>
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: "8px" }}>
              <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
                <MonitorSmartphone size={15} aria-hidden="true" style={{ color: "var(--sk-accent-text)" }} />
                <h2 style={sectionLabelStyle}>Desktop Control (Opt-In)</h2>
              </div>
              <div style={{ display: "flex", gap: "6px" }}>
                <button
                  type="button"
                  onClick={() => onToggleComputerUseOptIn(!computerUse.optInEnabled)}
                  className="sk-focusable"
                  style={buttonStyle("default")}
                >
                  {computerUse.optInEnabled ? "Disable" : "Enable"}
                </button>
                <button
                  type="button"
                  onClick={onEmergencyStopComputerUse}
                  className="sk-focusable"
                  style={buttonStyle("danger")}
                >
                  <OctagonAlert size={13} aria-hidden="true" />
                  Emergency Stop All
                </button>
              </div>
            </div>
            <div className="sk-mono" style={{ display: "flex", gap: "12px", flexWrap: "wrap", fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>
              <span>Status: {computerUse.optInEnabled ? "Enabled" : "Off"}</span>
              <span>Session: {computerUse.activeSession ? "Active" : "Idle"}</span>
              <span>Screen Recording: {computerUse.screenRecordingGranted ? "Granted" : "Not granted"}</span>
              <span>Accessibility: {computerUse.accessibilityGranted ? "Granted" : "Not granted"}</span>
            </div>
          </section>
        </>
      )}
    </main>
  );
}
