import { useEffect, useMemo, useState } from "react";
import type { CSSProperties } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  HardDrive,
  KeyRound,
  Link2,
  Lock,
  RefreshCw,
  Settings,
  ShieldAlert,
  Trash2,
} from "lucide-react";
import { ModalSheet } from "../components/ModalSheet.js";
import { ErrorBanner } from "../components/ErrorBanner.js";
import {
  formatDecimalBytes,
  formatExactBytes,
  formatInstallActionLabel,
} from "../utils/formatters.js";
import type { InstallProgressState, ModelInstallPlan, ModelLicenseGate } from "./types.js";

export interface ModelInstallSheetProps {
  open: boolean;
  plan: ModelInstallPlan;
  progress?: InstallProgressState;
  onClose: () => void;
  onStartInstall: (
    acceptedLicense: boolean,
    selectedOptionalAssets: string[],
    approvedPickleSha256s?: string[],
  ) => void;
  onResolveSize?: () => void;
  onCancelInstall?: () => void;
  onResumeInstall?: () => void;
  onRepairInstall?: () => void;
  onUninstall?: () => void;
  onOpenSettings?: () => void;
  style?: CSSProperties;
}

const BUSY_STAGE_BUTTON_LABELS: Record<string, string> = {
  resolve: "Resolving…",
  download: "Downloading…",
  verify: "Verifying…",
  environment: "Setting up environment…",
  smoke_test: "Running smoke test…",
};

const STAGE_ORDER = ["resolve", "download", "verify", "environment", "smoke_test", "ready"] as const;

const STAGE_LABELS: Record<(typeof STAGE_ORDER)[number], string> = {
  resolve: "1. Resolve revision",
  download: "2. Download weights",
  verify: "3. SHA-256 verify",
  environment: "4. Python uv env",
  smoke_test: "5. Smoke test",
  ready: "6. Ready",
};

const LICENSE_GATE_LABELS: Record<ModelLicenseGate, string> = {
  open: "Open license",
  terms_acknowledgment: "Terms acknowledgment required",
  hf_gated: "Hugging Face access gate",
  external_api_key: "External API key required",
};

const USAGE_RESTRICTION_LABELS: Record<string, string> = {
  non_commercial_research_only: "Non-commercial research only",
  external_api_key_required: "External API key required",
  no_ml_training_on_outputs: "No ML training on outputs",
  explicit_network_egress_required: "Explicit network egress required",
  research_only: "Research use only",
  non_clinical: "Non-clinical use only",
  hai_def_terms_acceptance_required: "Health AI Developer Foundations terms required",
  hf_user_token_required: "Hugging Face user token required",
  verify_decoder_context_compatibility: "Verify decoder context compatibility",
  sequence_embeddings_not_3d_structures: "Sequence embeddings only (not 3D structures)",
  upstream_pytorch_bin_weights_only_load: "Upstream PyTorch .bin weights (loaded with weights_only=True)",
  deterministic_sequence_summary_only: "Deterministic sequence summary only",
};

export function formatLicenseGateLabel(gate: ModelLicenseGate): string {
  return LICENSE_GATE_LABELS[gate] ?? gate.replace(/_/g, " ");
}

export function formatUsageRestriction(slug: string): string {
  const known = USAGE_RESTRICTION_LABELS[slug];
  if (known) return known;
  const spaced = slug.replace(/_/g, " ").trim();
  if (!spaced) return "";
  return spaced.charAt(0).toUpperCase() + spaced.slice(1);
}

function formatSourceAndRevision(plan: ModelInstallPlan, isApiOnly: boolean): string {
  const shortRev = plan.upstreamCommitSha ? plan.upstreamCommitSha.slice(0, 12) : "";
  if (isApiOnly) {
    const cleanName = plan.displayName
      .replace(/\s*\(Hosted API\)\s*$/i, "")
      .replace(/\s*Hosted API\s*$/i, "")
      .trim();
    const rawSource = plan.upstreamRepoId?.trim();
    const sourceLabel =
      rawSource && !rawSource.startsWith("http://") && !rawSource.startsWith("https://")
        ? rawSource
        : `${cleanName || "Hosted"} Hosted API`;
    return shortRev ? `${sourceLabel} · ${shortRev}` : sourceLabel;
  }
  const source =
    plan.upstreamRepoId?.trim() || plan.externalEndpoint?.trim() || "Local adapter";
  return shortRev ? `${source} @ ${shortRev}` : source;
}

/**
 * Full macOS Model Install & Detail Sheet adhering strictly to DESIGN_SYSTEM.md & ARCHITECTURE.md:
 * - Separates network download, cached bytes excluded, runtime dependency download,
 *   additional installed footprint, temporary peak disk, available disk, and peak unified memory.
 * - Strictly separates Hosted API Connection (0 B local weights, Keychain API key verification,
 *   human-readable restrictions, NEVER renders local weight download/verify/uv stages) from local installs.
 * - Enforces explicit SHA-256-pinned pickle opt-in (`SEC-03`) for upstream `.bin`/`.pt` weights.
 * - Supports safe cancellation with immediate Resume / Retry / Close re-enablement.
 */
export function ModelInstallSheet({
  open,
  plan,
  progress,
  onClose,
  onStartInstall,
  onResolveSize,
  onCancelInstall,
  onResumeInstall,
  onRepairInstall,
  onUninstall,
  onOpenSettings,
  style,
}: ModelInstallSheetProps) {
  const [licenseAccepted, setLicenseAccepted] = useState(plan.licenseGate === "open");
  const [pickleApproved, setPickleApproved] = useState(false);
  const [selectedOptional, setSelectedOptional] = useState<string[]>(() =>
    (plan.optionalAssets ?? []).filter((a) => a.selected).map((a) => a.id),
  );
  const [confirmUninstall, setConfirmUninstall] = useState(false);

  // Reset consent checkboxes cleanly whenever switching to a different model/variant.
  useEffect(() => {
    setLicenseAccepted(plan.licenseGate === "open");
    setPickleApproved(false);
    setConfirmUninstall(false);
  }, [plan.adapterId, plan.variantId, plan.licenseGate]);

  const isApiOnly = plan.executionMode === "hosted_api";
  const isApiConnected = isApiOnly && Boolean(plan.apiConnected || plan.installState === "ready");
  const isApiKeyConfigured = isApiOnly
    ? Boolean(plan.apiKeyConfigured ?? isApiConnected)
    : false;

  const isBusy =
    progress != null &&
    progress.stage !== "idle" &&
    progress.stage !== "ready" &&
    progress.stage !== "failed" &&
    progress.stage !== "cancelled";

  const insufficientDisk =
    !isApiOnly &&
    plan.availableDiskBytes != null &&
    plan.tempPeakDiskBytes != null &&
    plan.tempPeakDiskBytes > plan.availableDiskBytes;

  const pickleArtifacts = useMemo(() => {
    if (plan.pickleArtifacts && plan.pickleArtifacts.length > 0) {
      return plan.pickleArtifacts;
    }
    // Defensive fallback for callers that haven't mapped `pickleArtifacts` yet
    if (
      !isApiOnly &&
      plan.usageRestrictions.includes("upstream_pytorch_bin_weights_only_load")
    ) {
      return [
        {
          relativePath: "pytorch_model.bin",
          sha256:
            plan.adapterId === "chemberta-mtr"
              ? "7882205587d3985c07e425632d0e57ba0fc2fc778e3b47aab02aef9b7961407f"
              : "",
        },
      ];
    }
    return [];
  }, [plan.pickleArtifacts, plan.usageRestrictions, plan.adapterId, isApiOnly]);

  const needsPickleOptIn = !isApiOnly && pickleArtifacts.length > 0;
  const approvedPickleShas = useMemo(
    () =>
      needsPickleOptIn && pickleApproved
        ? pickleArtifacts.map((a) => a.sha256).filter((s) => s.length === 64)
        : undefined,
    [needsPickleOptIn, pickleApproved, pickleArtifacts],
  );

  const needsLicenseCheck = plan.licenseGate !== "open";
  const canStart =
    !isBusy &&
    !insufficientDisk &&
    (!needsLicenseCheck || licenseAccepted) &&
    (!needsPickleOptIn || pickleApproved) &&
    (isApiOnly || plan.networkDownloadBytes != null);

  const effectiveInstallState = isApiOnly
    ? isApiConnected
      ? "ready"
      : "not_installed"
    : plan.installState;

  const actionLabel =
    isBusy && progress
      ? isApiOnly
        ? "Verifying API connection…"
        : (BUSY_STAGE_BUTTON_LABELS[progress.stage] ?? "Installing…")
      : formatInstallActionLabel({
          displayName: plan.displayName,
          executionMode: plan.executionMode,
          installState: effectiveInstallState,
          remainingDownloadBytes: plan.networkDownloadBytes,
          cachedBytes: plan.cachedBytesReused,
          apiConnected: isApiConnected,
        });

  const memRange = plan.estimatedPeakMemory
    ? `${formatDecimalBytes(plan.estimatedPeakMemory.minBytes)} – ${formatDecimalBytes(plan.estimatedPeakMemory.maxBytes)} (${plan.estimatedPeakMemory.provenance})`
    : "Unknown for selected backend";

  const formattedRestrictions = useMemo(
    () => plan.usageRestrictions.map(formatUsageRestriction).filter(Boolean),
    [plan.usageRestrictions],
  );

  const pct =
    !isApiOnly && progress
      ? progress.stage === "ready"
        ? 100
        : progress.bytesTotal && progress.bytesTotal > 0
          ? Math.min(100, Math.round((progress.bytesDone / progress.bytesTotal) * 100))
          : null
      : null;

  const activeStageIdx =
    progress && !isApiOnly
      ? STAGE_ORDER.indexOf(progress.stage as (typeof STAGE_ORDER)[number])
      : -1;

  const sourceAndRevText = formatSourceAndRevision(plan, isApiOnly);
  const apiEndpointLabel =
    plan.externalEndpoint?.trim() ||
    (plan.adapterId === "alphagenome-api"
      ? "https://deepmind.google/science/alphagenome/"
      : "Configured in Settings");

  return (
    <ModalSheet
      open={open}
      onClose={onClose}
      dismissible={!isBusy}
      width={620}
      title={`${plan.displayName} — ${plan.variantId}`}
      subtitle={`${plan.publisher} · ${plan.precision}${plan.quantizationLabel ? ` (${plan.quantizationLabel})` : ""} · ${plan.backendLabel}`}
      style={style}
      footer={
        <>
          {!isApiOnly && effectiveInstallState === "ready" && onRepairInstall && (
            <button
              type="button"
              onClick={onRepairInstall}
              className="sk-focusable"
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: "5px",
                height: "var(--sk-control-height)",
                padding: "0 10px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-border-default)",
                backgroundColor: "var(--sk-bg-surface)",
                color: "var(--sk-text-primary)",
                WebkitTextFillColor: "var(--sk-text-primary)",
                WebkitAppearance: "none",
                appearance: "none",
                fontSize: "var(--sk-text-sm)",
                cursor: "pointer",
              }}
            >
              <RefreshCw size={13} aria-hidden="true" />
              Repair
            </button>
          )}
          {effectiveInstallState === "ready" && onUninstall && (
            <button
              type="button"
              onClick={() => {
                if (confirmUninstall) {
                  onUninstall();
                  setConfirmUninstall(false);
                } else {
                  setConfirmUninstall(true);
                }
              }}
              className="sk-focusable"
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: "5px",
                height: "var(--sk-control-height)",
                padding: "0 10px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-status-error-border)",
                backgroundColor: "var(--sk-status-error-bg)",
                color: "var(--sk-status-error-fg)",
                WebkitTextFillColor: "var(--sk-status-error-fg)",
                WebkitAppearance: "none",
                appearance: "none",
                fontSize: "var(--sk-text-sm)",
                cursor: "pointer",
              }}
            >
              <Trash2 size={13} aria-hidden="true" />
              {confirmUninstall
                ? isApiOnly
                  ? "Confirm disconnect"
                  : "Confirm uninstall"
                : isApiOnly
                  ? "Disconnect…"
                  : "Uninstall…"}
            </button>
          )}
          <div style={{ flex: 1 }} />
          {isBusy && onCancelInstall ? (
            <button
              type="button"
              onClick={onCancelInstall}
              className="sk-focusable"
              style={{
                height: "var(--sk-control-height)",
                padding: "0 12px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-status-error-border)",
                backgroundColor: "var(--sk-status-error-bg)",
                color: "var(--sk-status-error-fg)",
                WebkitTextFillColor: "var(--sk-status-error-fg)",
                WebkitAppearance: "none",
                appearance: "none",
                fontSize: "var(--sk-text-sm)",
                fontWeight: 600,
                cursor: "pointer",
              }}
            >
              {isApiOnly ? "Cancel" : "Cancel install"}
            </button>
          ) : (
            <button
              type="button"
              onClick={onClose}
              className="sk-focusable"
              style={{
                height: "var(--sk-control-height)",
                padding: "0 12px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-border-default)",
                backgroundColor: "var(--sk-bg-surface)",
                color: "var(--sk-text-primary)",
                WebkitTextFillColor: "var(--sk-text-primary)",
                WebkitAppearance: "none",
                appearance: "none",
                fontSize: "var(--sk-text-sm)",
                cursor: "pointer",
              }}
            >
              Close
            </button>
          )}
          {!isApiOnly && plan.networkDownloadBytes == null && onResolveSize ? (
            <button
              type="button"
              onClick={onResolveSize}
              disabled={isBusy}
              className="sk-focusable"
              style={{
                height: "var(--sk-control-height)",
                padding: "0 14px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-accent-btn-bg)",
                backgroundColor: "var(--sk-accent-btn-bg)",
                color: "var(--sk-accent-btn-fg, #FFFFFF)",
                WebkitTextFillColor: "var(--sk-accent-btn-fg, #FFFFFF)",
                WebkitAppearance: "none",
                appearance: "none",
                fontSize: "var(--sk-text-sm)",
                fontWeight: 600,
                cursor: isBusy ? "not-allowed" : "pointer",
                opacity: isBusy ? 0.72 : 1,
              }}
            >
              Calculate download size
            </button>
          ) : !isApiOnly &&
            (effectiveInstallState === "partial" || progress?.stage === "cancelled") &&
            onResumeInstall &&
            !isBusy ? (
            <button
              type="button"
              onClick={() => {
                if (needsPickleOptIn) {
                  onStartInstall(licenseAccepted, selectedOptional, approvedPickleShas);
                } else {
                  onResumeInstall();
                }
              }}
              disabled={!canStart}
              className="sk-focusable"
              style={{
                height: "var(--sk-control-height)",
                padding: "0 14px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-accent-btn-bg)",
                backgroundColor: "var(--sk-accent-btn-bg)",
                color: "var(--sk-accent-btn-fg, #FFFFFF)",
                WebkitTextFillColor: "var(--sk-accent-btn-fg, #FFFFFF)",
                WebkitAppearance: "none",
                appearance: "none",
                fontSize: "var(--sk-text-sm)",
                fontWeight: 600,
                cursor: canStart ? "pointer" : "not-allowed",
                opacity: canStart ? 1 : 0.72,
              }}
            >
              {progress?.stage === "cancelled" && effectiveInstallState !== "partial"
                ? "Resume / Retry"
                : actionLabel}
            </button>
          ) : effectiveInstallState !== "ready" ? (
            <button
              type="button"
              disabled={!canStart}
              onClick={() => onStartInstall(licenseAccepted, selectedOptional, approvedPickleShas)}
              className="sk-focusable"
              style={{
                height: "var(--sk-control-height)",
                padding: "0 14px",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-accent-btn-bg)",
                backgroundColor: "var(--sk-accent-btn-bg)",
                color: "var(--sk-accent-btn-fg, #FFFFFF)",
                WebkitTextFillColor: "var(--sk-accent-btn-fg, #FFFFFF)",
                WebkitAppearance: "none",
                appearance: "none",
                fontSize: "var(--sk-text-sm)",
                fontWeight: 600,
                cursor: canStart ? "pointer" : "not-allowed",
                opacity: canStart ? 1 : 0.72,
              }}
            >
              {isApiOnly && !isBusy ? "Test & Connect" : actionLabel}
            </button>
          ) : null}
        </>
      }
    >
      <div style={{ display: "flex", flexDirection: "column", gap: "var(--sk-space-5)" }}>
        {progress?.stage === "failed" && progress.errorMessage && (
          <ErrorBanner
            code={isApiOnly ? "API_CONNECTION_FAILED" : "INSTALL_FAILED"}
            title={isApiOnly ? "API connection failed" : "Installation interrupted"}
            message={progress.errorMessage}
            remediation={
              isApiOnly
                ? "Add 'alphagenome_api_key' in Settings → Secrets & Keychain, ensure Offline Mode is off, then retry."
                : "Verified files and valid partial bytes are safely preserved; retry or repair when ready."
            }
            onRetry={
              isApiOnly
                ? () => onStartInstall(licenseAccepted, selectedOptional, approvedPickleShas)
                : onResumeInstall
            }
          />
        )}

        {!isApiOnly && progress?.stage === "cancelled" && (
          <div
            role="status"
            style={{
              padding: "8px 10px",
              borderRadius: "var(--sk-radius-sm)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface-subtle)",
              fontSize: "var(--sk-text-xs)",
              color: "var(--sk-text-primary)",
            }}
          >
            <strong>Installation cancelled.</strong> Active downloads and subprocesses were stopped
            safely; verified blobs and resumable partial bytes remain intact for Resume.
          </div>
        )}

        {insufficientDisk && (
          <ErrorBanner
            code="INSUFFICIENT_DISK"
            title="Insufficient available disk space"
            message={`Temporary peak disk requirement (${formatDecimalBytes(plan.tempPeakDiskBytes)}) exceeds available space (${formatDecimalBytes(plan.availableDiskBytes)}).`}
            remediation="Free disk space or uninstall unused model revisions before downloading."
            recoverable={false}
          />
        )}

        {/* Provenance & Revision */}
        <div
          style={{
            display: "grid",
            gridTemplateColumns: "repeat(2, minmax(0, 1fr))",
            gap: "var(--sk-space-3)",
            padding: "var(--sk-space-4)",
            borderRadius: "var(--sk-radius-md)",
            border: "1px solid var(--sk-border-subtle)",
            backgroundColor: "var(--sk-bg-surface-subtle)",
            fontSize: "var(--sk-text-xs)",
          }}
        >
          <div>
            <div style={{ color: "var(--sk-text-muted)" }}>Source & Pinned Revision</div>
            <div
              className="sk-mono"
              style={{ marginTop: "2px", wordBreak: "break-word", color: "var(--sk-text-primary)" }}
            >
              {sourceAndRevText}
            </div>
          </div>
          <div>
            <div style={{ color: "var(--sk-text-muted)" }}>License & Terms</div>
            <div style={{ marginTop: "2px", fontWeight: 500, color: "var(--sk-text-primary)" }}>
              {plan.licenseSpdx} · {formatLicenseGateLabel(plan.licenseGate)}
            </div>
          </div>
        </div>

        {/* Hosted API Connection Panel OR Separated Storage & Memory Breakdown */}
        <div>
          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: "6px",
              fontSize: "var(--sk-text-xs)",
              fontWeight: 600,
              textTransform: "uppercase",
              letterSpacing: "var(--sk-tracking-wide)",
              color: "var(--sk-text-muted)",
              marginBottom: "8px",
            }}
          >
            {isApiOnly ? (
              <Link2 size={13} aria-hidden="true" />
            ) : (
              <HardDrive size={13} aria-hidden="true" />
            )}
            <span>{isApiOnly ? "Hosted API Connection" : "Storage & Memory"}</span>
          </div>

          {isApiOnly ? (
            <div
              data-panel-kind="hosted_api_connection"
              style={{
                display: "flex",
                flexDirection: "column",
                gap: "10px",
                padding: "var(--sk-space-4)",
                borderRadius: "var(--sk-radius-sm)",
                border: "1px solid var(--sk-border-default)",
                backgroundColor: "var(--sk-bg-canvas)",
                fontSize: "var(--sk-text-sm)",
                color: "var(--sk-text-secondary)",
              }}
            >
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: "8px",
                  flexWrap: "wrap",
                }}
              >
                <div style={{ display: "inline-flex", alignItems: "center", gap: "6px" }}>
                  <KeyRound size={14} aria-hidden="true" />
                  <strong style={{ color: "var(--sk-text-primary)" }}>Keychain API Key:</strong>
                  <span
                    data-api-key-status={isApiKeyConfigured ? "configured" : "not_configured"}
                    style={{
                      fontWeight: 600,
                      color: isApiKeyConfigured
                        ? "var(--sk-status-met-fg)"
                        : "var(--sk-status-inconclusive-fg)",
                    }}
                  >
                    {isApiKeyConfigured
                      ? "Configured & verified (macOS Keychain)"
                      : "Not configured (add alphagenome_api_key in Settings)"}
                  </span>
                </div>
                {onOpenSettings && (
                  <button
                    type="button"
                    onClick={onOpenSettings}
                    className="sk-focusable"
                    style={{
                      display: "inline-flex",
                      alignItems: "center",
                      gap: "5px",
                      height: "var(--sk-control-height-sm)",
                      padding: "0 9px",
                      borderRadius: "var(--sk-radius-sm)",
                      border: "1px solid var(--sk-border-default)",
                      backgroundColor: "var(--sk-bg-surface)",
                      color: "var(--sk-text-primary)",
                      WebkitTextFillColor: "var(--sk-text-primary)",
                      WebkitAppearance: "none",
                      appearance: "none",
                      fontSize: "var(--sk-text-xs)",
                      cursor: "pointer",
                    }}
                  >
                    <Settings size={12} aria-hidden="true" />
                    Open Settings
                  </button>
                )}
              </div>

              <div style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-primary)" }}>
                <strong>Endpoint:</strong>{" "}
                <span className="sk-mono" style={{ wordBreak: "break-all" }}>
                  {apiEndpointLabel}
                </span>
              </div>

              <div style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-primary)" }}>
                <strong>Local footprint:</strong> Hosted API only (no local model weights downloaded).
              </div>

              {formattedRestrictions.length > 0 && (
                <div style={{ fontSize: "var(--sk-text-xs)" }}>
                  <div style={{ fontWeight: 600, color: "var(--sk-text-primary)", marginBottom: "4px" }}>
                    License & Egress Restrictions
                  </div>
                  <ul style={{ margin: 0, paddingLeft: "18px", display: "flex", flexDirection: "column", gap: "2px" }}>
                    {formattedRestrictions.map((label) => (
                      <li key={label}>{label}</li>
                    ))}
                  </ul>
                </div>
              )}

              <div style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-muted)" }}>
                Inputs are transmitted only when you explicitly run this model. Keys stay in macOS
                Keychain and are blocked in Offline Mode.
              </div>
            </div>
          ) : (
            <dl
              style={{
                margin: 0,
                display: "grid",
                gridTemplateColumns: "repeat(2, minmax(0, 1fr))",
                gap: "8px",
              }}
            >
              {[
                {
                  label: "Network download",
                  value: formatDecimalBytes(plan.networkDownloadBytes),
                  exact: formatExactBytes(plan.networkDownloadBytes),
                },
                {
                  label: "Cached bytes excluded",
                  value: formatDecimalBytes(plan.cachedBytesReused),
                  exact: formatExactBytes(plan.cachedBytesReused),
                },
                {
                  label: "Runtime environment (uv)",
                  value: formatDecimalBytes(plan.runtimeDownloadBytes),
                  exact: formatExactBytes(plan.runtimeDownloadBytes),
                },
                {
                  label: "Additional installed footprint",
                  value: formatDecimalBytes(plan.additionalInstalledBytes),
                  exact: formatExactBytes(plan.additionalInstalledBytes),
                },
                {
                  label: "Temporary peak disk",
                  value: formatDecimalBytes(plan.tempPeakDiskBytes),
                  exact: formatExactBytes(plan.tempPeakDiskBytes),
                },
                {
                  label: "Available disk space",
                  value: formatDecimalBytes(plan.availableDiskBytes),
                  exact: formatExactBytes(plan.availableDiskBytes),
                },
              ].map((cell) => (
                <div
                  key={cell.label}
                  title={cell.exact}
                  style={{
                    padding: "6px 8px",
                    borderRadius: "var(--sk-radius-sm)",
                    border: "1px solid var(--sk-border-subtle)",
                    backgroundColor: "var(--sk-bg-canvas)",
                  }}
                >
                  <dt style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-muted)" }}>
                    {cell.label}
                  </dt>
                  <dd
                    className="sk-mono"
                    style={{
                      margin: "2px 0 0 0",
                      fontSize: "var(--sk-text-sm)",
                      fontWeight: 600,
                      color: "var(--sk-text-primary)",
                    }}
                  >
                    {cell.value}
                  </dd>
                </div>
              ))}
              <div
                style={{
                  gridColumn: "1 / -1",
                  padding: "6px 8px",
                  borderRadius: "var(--sk-radius-sm)",
                  border: "1px solid var(--sk-border-subtle)",
                  backgroundColor: "var(--sk-bg-canvas)",
                }}
              >
                <dt style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-muted)" }}>
                  Estimated peak unified memory ({plan.backendLabel})
                </dt>
                <dd
                  className="sk-mono"
                  style={{
                    margin: "2px 0 0 0",
                    fontSize: "var(--sk-text-sm)",
                    fontWeight: 600,
                    color: "var(--sk-text-primary)",
                  }}
                >
                  {memRange}
                </dd>
              </div>
            </dl>
          )}

          {plan.unresolvedSizeReason && !isApiOnly && (
            <div
              style={{
                marginTop: "8px",
                display: "flex",
                alignItems: "center",
                gap: "6px",
                fontSize: "var(--sk-text-xs)",
                color: "var(--sk-status-inconclusive-fg)",
              }}
            >
              <AlertTriangle size={13} aria-hidden="true" />
              <span>Size unresolved: {plan.unresolvedSizeReason}</span>
            </div>
          )}
        </div>

        {/* Optional Assets (e.g., CellGemma decoders) */}
        {plan.optionalAssets && plan.optionalAssets.length > 0 && (
          <div>
            <div
              style={{
                fontSize: "var(--sk-text-xs)",
                fontWeight: 600,
                color: "var(--sk-text-muted)",
                marginBottom: "6px",
              }}
            >
              OPTIONAL ASSETS / DECODERS
            </div>
            <div style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
              {plan.optionalAssets.map((asset) => {
                const checked = selectedOptional.includes(asset.id);
                return (
                  <label
                    key={asset.id}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      padding: "5px 8px",
                      borderRadius: "var(--sk-radius-sm)",
                      border: "1px solid var(--sk-border-subtle)",
                      fontSize: "var(--sk-text-xs)",
                      color: "var(--sk-text-primary)",
                      cursor: "pointer",
                    }}
                  >
                    <span style={{ display: "inline-flex", alignItems: "center", gap: "6px" }}>
                      <input
                        type="checkbox"
                        checked={checked}
                        disabled={isBusy}
                        onChange={(e) => {
                          setSelectedOptional((prev) =>
                            e.target.checked
                              ? [...prev, asset.id]
                              : prev.filter((x) => x !== asset.id),
                          );
                        }}
                      />
                      <span>{asset.label}</span>
                    </span>
                    <span className="sk-mono" style={{ color: "var(--sk-text-muted)" }}>
                      {formatDecimalBytes(asset.bytes)}
                    </span>
                  </label>
                );
              })}
            </div>
          </div>
        )}

        {/* HF Gated Token Notice */}
        {plan.licenseGate === "hf_gated" && (
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: "8px",
              flexWrap: "wrap",
              padding: "8px 10px",
              borderRadius: "var(--sk-radius-sm)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface-subtle)",
              fontSize: "var(--sk-text-xs)",
              color: "var(--sk-text-secondary)",
            }}
          >
            <span>
              <strong style={{ color: "var(--sk-text-primary)" }}>Hugging Face access required:</strong>{" "}
              Accept terms at <span className="sk-mono">{plan.licenseUrl}</span> and save your HF Read
              token (<span className="sk-mono">hf_token</span>) in Settings → Secrets &amp; Keychain.
            </span>
            {onOpenSettings && (
              <button
                type="button"
                onClick={onOpenSettings}
                className="sk-focusable"
                style={{
                  display: "inline-flex",
                  alignItems: "center",
                  gap: "4px",
                  height: "var(--sk-control-height-sm)",
                  padding: "0 8px",
                  borderRadius: "var(--sk-radius-sm)",
                  border: "1px solid var(--sk-border-default)",
                  backgroundColor: "var(--sk-bg-surface)",
                  color: "var(--sk-text-primary)",
                  WebkitTextFillColor: "var(--sk-text-primary)",
                  WebkitAppearance: "none",
                  appearance: "none",
                  fontSize: "var(--sk-text-xs)",
                  cursor: "pointer",
                }}
              >
                <Settings size={12} aria-hidden="true" />
                Open Settings
              </button>
            )}
          </div>
        )}

        {/* Explicit SHA-256-Pinned Pickle Opt-In (SEC-03) for upstream `.bin`/`.pt` weights */}
        {needsPickleOptIn && (
          <label
            data-security-gate="pickle_override"
            style={{
              display: "flex",
              alignItems: "flex-start",
              gap: "8px",
              padding: "9px 10px",
              borderRadius: "var(--sk-radius-sm)",
              border: "1px solid var(--sk-status-inconclusive-border)",
              backgroundColor: "var(--sk-status-inconclusive-bg)",
              fontSize: "var(--sk-text-xs)",
              color: "var(--sk-text-primary)",
              cursor: isBusy ? "not-allowed" : "pointer",
            }}
          >
            <input
              type="checkbox"
              checked={pickleApproved}
              disabled={isBusy}
              onChange={(e) => setPickleApproved(e.target.checked)}
              style={{ marginTop: "2px" }}
            />
            <span style={{ display: "flex", flexDirection: "column", gap: "4px", minWidth: 0 }}>
              <span>
                <ShieldAlert
                  size={12}
                  aria-hidden="true"
                  style={{ verticalAlign: "-2px", marginRight: "4px" }}
                />
                <strong>Approve SHA-256-pinned PyTorch pickle weights:</strong> Upstream only ships{" "}
                <span className="sk-mono">
                  {pickleArtifacts.map((a) => a.relativePath).join(", ")}
                </span>{" "}
                (no <span className="sk-mono">.safetensors</span>). SilicoKit enforces{" "}
                <span className="sk-mono">trust_remote_code=False</span> and PyTorch{" "}
                <span className="sk-mono">weights_only=True</span>.
              </span>
              {pickleArtifacts.map(
                (art) =>
                  art.sha256 && (
                    <span
                      key={`${art.relativePath}:${art.sha256}`}
                      className="sk-mono"
                      style={{
                        fontSize: "var(--sk-text-2xs)",
                        color: "var(--sk-text-secondary)",
                        wordBreak: "break-all",
                      }}
                    >
                      {art.relativePath} · sha256: {art.sha256}
                    </span>
                  ),
              )}
            </span>
          </label>
        )}

        {/* License / Gating Acknowledgment */}
        {needsLicenseCheck && (
          <label
            style={{
              display: "flex",
              alignItems: "flex-start",
              gap: "8px",
              padding: "8px 10px",
              borderRadius: "var(--sk-radius-sm)",
              border: "1px solid var(--sk-status-inconclusive-border)",
              backgroundColor: "var(--sk-status-inconclusive-bg)",
              fontSize: "var(--sk-text-xs)",
              color: "var(--sk-text-primary)",
              cursor: isBusy ? "not-allowed" : "pointer",
            }}
          >
            <input
              type="checkbox"
              checked={licenseAccepted}
              disabled={isBusy}
              onChange={(e) => setLicenseAccepted(e.target.checked)}
              style={{ marginTop: "2px" }}
            />
            <span>
              <Lock size={11} aria-hidden="true" style={{ verticalAlign: "-1px", marginRight: "4px" }} />
              I have reviewed the upstream license (<strong>{plan.licenseSpdx}</strong>) and terms:{" "}
              {formattedRestrictions.join("; ") || "Research use only"}.
            </span>
          </label>
        )}

        {/* Uninstall Impact Preview */}
        {confirmUninstall && plan.uninstallImpact && !isApiOnly && (
          <div
            style={{
              padding: "8px 10px",
              borderRadius: "var(--sk-radius-sm)",
              border: "1px solid var(--sk-status-error-border)",
              backgroundColor: "var(--sk-status-error-bg)",
              fontSize: "var(--sk-text-xs)",
              color: "var(--sk-text-primary)",
            }}
          >
            <strong>Uninstall preview:</strong> Reclaims{" "}
            <span className="sk-mono">{formatDecimalBytes(plan.uninstallImpact.reclaimableBytes)}</span>.
            Retains{" "}
            <span className="sk-mono">
              {formatDecimalBytes(plan.uninstallImpact.sharedAssetBytesRetained)}
            </span>{" "}
            of shared cached assets. Referenced by{" "}
            <strong>{plan.uninstallImpact.referencedByRuns}</strong> existing run(s).
          </div>
        )}

        {/* Hosted API Connection Status (NEVER local download/verify/uv progress!) */}
        {isApiOnly && progress && (progress.stage === "resolve" || (progress.stage === "ready" && isApiConnected)) && (
          <div
            role="status"
            style={{
              display: "flex",
              alignItems: "center",
              gap: "8px",
              padding: "9px 10px",
              borderRadius: "var(--sk-radius-md)",
              border: `1px solid ${
                progress.stage === "ready"
                  ? "var(--sk-status-met-border)"
                  : "var(--sk-border-default)"
              }`,
              backgroundColor:
                progress.stage === "ready"
                  ? "var(--sk-status-met-bg)"
                  : "var(--sk-bg-surface-subtle)",
              fontSize: "var(--sk-text-xs)",
              color: "var(--sk-text-primary)",
            }}
          >
            {progress.stage === "ready" && (
              <CheckCircle2
                size={14}
                aria-hidden="true"
                style={{ color: "var(--sk-status-met-fg)", flexShrink: 0 }}
              />
            )}
            <span>
              {progress.stage === "ready"
                ? "Connected: Keychain API key verified. Ready for hosted genomic track prediction."
                : "Checking macOS Keychain credentials and hosted API configuration…"}
            </span>
          </div>
        )}

        {/* Live Stage & Byte Progress (strictly for local weight models ONLY!) */}
        {!isApiOnly && progress && progress.stage !== "idle" && progress.stage !== "cancelled" && (
          <div
            role="region"
            aria-label="Installation progress"
            style={{
              padding: "10px",
              borderRadius: "var(--sk-radius-md)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface-subtle)",
            }}
          >
            <div
              style={{
                display: "flex",
                justifyContent: "space-between",
                gap: "8px",
                fontSize: "var(--sk-text-xs)",
                marginBottom: "6px",
                color: "var(--sk-text-primary)",
              }}
            >
              <span style={{ fontWeight: 600, color: "var(--sk-text-primary)" }}>
                Stage: {progress.stage}
                {progress.currentFile ? ` · ${progress.currentFile}` : ""}
              </span>
              <span className="sk-mono" style={{ color: "var(--sk-text-secondary)", whiteSpace: "nowrap" }}>
                {formatDecimalBytes(progress.bytesDone)}
                {progress.bytesTotal != null ? ` / ${formatDecimalBytes(progress.bytesTotal)}` : ""}
                {pct != null ? ` (${pct}%)` : ""}
              </span>
            </div>
            <div
              role="progressbar"
              aria-valuenow={pct ?? 0}
              aria-valuemin={0}
              aria-valuemax={100}
              style={{
                height: "6px",
                borderRadius: "var(--sk-radius-pill)",
                backgroundColor: "var(--sk-border-subtle)",
                overflow: "hidden",
              }}
            >
              <div
                style={{
                  width: `${pct ?? (isBusy ? 12 : 0)}%`,
                  height: "100%",
                  backgroundColor: "var(--sk-accent-solid)",
                }}
              />
            </div>
            <div
              style={{
                marginTop: "8px",
                display: "flex",
                flexWrap: "wrap",
                gap: "8px",
                fontSize: "var(--sk-text-2xs)",
                color: "var(--sk-text-muted)",
              }}
            >
              {STAGE_ORDER.map((stage, idx) => {
                const active = progress.stage === stage;
                const done =
                  progress.stage === "ready" || (activeStageIdx > idx && activeStageIdx !== -1);
                return (
                  <span
                    key={stage}
                    style={{
                      display: "inline-flex",
                      alignItems: "center",
                      gap: "3px",
                      color: active || done ? "var(--sk-accent-text)" : "var(--sk-text-secondary)",
                      fontWeight: active ? 600 : 400,
                    }}
                  >
                    {done && <CheckCircle2 size={10} aria-hidden="true" />}
                    {STAGE_LABELS[stage]}
                  </span>
                );
              })}
            </div>
          </div>
        )}
      </div>
    </ModalSheet>
  );
}
