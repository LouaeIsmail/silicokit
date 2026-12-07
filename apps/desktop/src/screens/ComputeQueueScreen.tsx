import { useState } from "react";
import { Activity, Cpu, RefreshCw, Server, Square, Trash2, Wifi, WifiOff } from "lucide-react";
import {
  ComputeTargetPicker,
  EmptyState,
  StatusBadge,
  formatDecimalBytes,
} from "@silicokit/ui";
import type { ComputeTargetItem, SilicoKitStatus } from "@silicokit/ui";
import {
  buttonStyle,
  cardStyle,
  inputStyle,
  screenContainerStyle,
  ScreenErrorRegion,
  ScreenHeader,
  sectionLabelStyle,
  subtleCardStyle,
} from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export interface QueuedJobItem {
  jobId: string;
  label: string;
  adapterId: string;
  computeTargetName: string;
  priority: "high" | "normal" | "low";
  status: SilicoKitStatus;
  progressPct?: number;
  rssBytes?: number;
}

export interface ResourceMonitorSnapshot {
  appRssBytes: number;
  workerRssBytes: number;
  availableMemoryBytes: number;
  loadedModels: readonly string[];
}

export interface ComputeQueueScreenProps {
  targets: readonly ComputeTargetItem[];
  selectedTargetId?: string;
  jobs: readonly QueuedJobItem[];
  resources?: ResourceMonitorSnapshot | null;
  offlineMode: boolean;
  error?: ScreenErrorState | null;
  onSelectTarget: (target: ComputeTargetItem) => void;
  onToggleOfflineMode: (enabled: boolean) => void;
  onCancelJob: (jobId: string) => void;
  onRetryJob: (jobId: string) => void;
  onUnloadIdleModels: () => void;
  onAddRemoteWorker: (endpoint: string) => void;
}

/**
 * M15 Compute Queue, Real Resource Monitor, Remote SSH/mTLS Worker & Offline Mode Screen.
 */
export function ComputeQueueScreen({
  targets,
  selectedTargetId,
  jobs,
  resources,
  offlineMode,
  error,
  onSelectTarget,
  onToggleOfflineMode,
  onCancelJob,
  onRetryJob,
  onUnloadIdleModels,
  onAddRemoteWorker,
}: ComputeQueueScreenProps) {
  const [remoteEndpoint, setRemoteEndpoint] = useState("");

  return (
    <main aria-label="Compute queue and resource monitor" style={screenContainerStyle}>
      <ScreenHeader
        title="Compute & Queue"
        subtitle="Monitor memory, active jobs, remote workers, and offline status."
        icon={<Cpu size={18} aria-hidden="true" />}
        actions={
          <>
            <button
              type="button"
              onClick={onUnloadIdleModels}
              className="sk-focusable"
              style={buttonStyle("default")}
            >
              <Trash2 size={13} aria-hidden="true" />
              Unload Idle Models
            </button>
            <button
              type="button"
              aria-pressed={offlineMode}
              onClick={() => onToggleOfflineMode(!offlineMode)}
              className="sk-focusable"
              style={buttonStyle(offlineMode ? "primary" : "default")}
            >
              {offlineMode ? <WifiOff size={13} aria-hidden="true" /> : <Wifi size={13} aria-hidden="true" />}
              {offlineMode ? "Offline Mode: ON" : "Offline Mode: OFF"}
            </button>
          </>
        }
      />

      <ScreenErrorRegion error={error} />

      {/* Live Resource Metrics */}
      <section aria-label="Live resource metrics" style={subtleCardStyle}>
        <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
          <Activity size={14} aria-hidden="true" style={{ color: "var(--sk-accent-text)" }} />
          <h2 style={sectionLabelStyle}>Memory & Processes</h2>
        </div>
        {resources ? (
          <dl
            style={{
              margin: 0,
              display: "grid",
              gridTemplateColumns: "repeat(auto-fit, minmax(170px, 1fr))",
              gap: "8px",
            }}
          >
            {[
              { label: "App Memory", value: formatDecimalBytes(resources.appRssBytes) },
              { label: "Worker Memory", value: formatDecimalBytes(resources.workerRssBytes) },
              { label: "Available Memory", value: formatDecimalBytes(resources.availableMemoryBytes) },
              {
                label: "Loaded Models",
                value: resources.loadedModels.length > 0 ? resources.loadedModels.join(", ") : "None",
              },
            ].map((m) => (
              <div
                key={m.label}
                style={{
                  padding: "6px 8px",
                  borderRadius: "var(--sk-radius-sm)",
                  border: "1px solid var(--sk-border-subtle)",
                  backgroundColor: "var(--sk-bg-surface)",
                }}
              >
                <dt style={{ fontSize: "var(--sk-text-2xs)", color: "var(--sk-text-muted)" }}>{m.label}</dt>
                <dd className="sk-mono" style={{ margin: "2px 0 0 0", fontSize: "var(--sk-text-sm)", fontWeight: 600, color: "var(--sk-text-primary)" }}>
                  {m.value}
                </dd>
              </div>
            ))}
          </dl>
        ) : (
          <EmptyState
            title="Waiting for runtime metrics"
            description="Memory usage appears once connected to the local engine."
          />
        )}
      </section>

      {/* Bounded Job Queue */}
      <section aria-label="Bounded job queue" style={cardStyle}>
        <h2 style={sectionLabelStyle}>Jobs ({jobs.length})</h2>
        {jobs.length === 0 ? (
          <EmptyState title="Queue is idle" description="No inference, download, or evaluation jobs running." />
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
            {jobs.map((job) => (
              <div
                key={job.jobId}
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
                  <div style={{ display: "flex", alignItems: "center", gap: "8px" }}>
                    <strong>{job.label}</strong>
                    <StatusBadge compact status={job.status} />
                  </div>
                  <div className="sk-mono" style={{ color: "var(--sk-text-muted)", marginTop: "2px" }}>
                    {job.adapterId} · {job.computeTargetName} · priority={job.priority}
                    {job.progressPct != null ? ` · ${job.progressPct}%` : ""}
                    {job.rssBytes != null ? ` · RSS ${formatDecimalBytes(job.rssBytes)}` : ""}
                  </div>
                </div>
                <div style={{ display: "flex", gap: "6px" }}>
                  {job.status === "error" && (
                    <button type="button" onClick={() => onRetryJob(job.jobId)} className="sk-focusable" style={buttonStyle("default")}>
                      <RefreshCw size={12} aria-hidden="true" />
                      Retry
                    </button>
                  )}
                  {(job.status === "running" || job.status === "pending") && (
                    <button type="button" onClick={() => onCancelJob(job.jobId)} className="sk-focusable" style={buttonStyle("danger")}>
                      <Square size={11} aria-hidden="true" />
                      Cancel
                    </button>
                  )}
                </div>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* Compute Targets & Remote Worker Attachment */}
      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(300px, 1fr))", gap: "12px" }}>
        <section aria-label="Registered compute targets" style={cardStyle}>
          <h2 style={sectionLabelStyle}>Compute Targets</h2>
          <ComputeTargetPicker
            targets={targets}
            selectedTargetId={selectedTargetId}
            offlineMode={offlineMode}
            onSelect={onSelectTarget}
          />
        </section>

        <section aria-label="Attach user-owned remote worker" style={cardStyle}>
          <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
            <Server size={14} aria-hidden="true" style={{ color: "var(--sk-accent-text)" }} />
            <h2 style={sectionLabelStyle}>Remote Worker (SSH / mTLS)</h2>
          </div>
          <p style={{ margin: 0, fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>
            Connect an SSH or mTLS worker. File transfers are previewed before upload.
          </p>
          <div style={{ display: "flex", gap: "6px" }}>
            <input
              type="text"
              aria-label="Remote worker SSH or mTLS endpoint"
              value={remoteEndpoint}
              onChange={(e) => setRemoteEndpoint(e.target.value)}
              placeholder="ssh://researcher@gpu-box.lab:22"
              className="sk-focusable sk-mono"
              style={{ ...inputStyle, flex: 1 }}
            />
            <button
              type="button"
              disabled={offlineMode || !remoteEndpoint.trim()}
              title={offlineMode ? "Remote worker attachment disabled in Offline Mode" : "Verify handshake and register remote worker"}
              onClick={() => {
                if (remoteEndpoint.trim()) {
                  onAddRemoteWorker(remoteEndpoint.trim());
                  setRemoteEndpoint("");
                }
              }}
              className="sk-focusable"
              style={buttonStyle("default", offlineMode || !remoteEndpoint.trim())}
            >
              Verify & Add
            </button>
          </div>
        </section>
      </div>
    </main>
  );
}
