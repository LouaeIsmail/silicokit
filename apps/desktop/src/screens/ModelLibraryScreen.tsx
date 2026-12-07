import { useState } from "react";
import { Boxes, FolderPlus, RefreshCw } from "lucide-react";
import {
  EmptyState,
  ModelInstallSheet,
  ScientificModelPicker,
} from "@silicokit/ui";
import type {
  InstallProgressState,
  ModelInstallPlan,
  ScientificModelItem,
} from "@silicokit/ui";
import {
  buttonStyle,
  cardStyle,
  screenContainerStyle,
  ScreenErrorRegion,
  ScreenHeader,
  ScreenLoadingSkeleton,
} from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export interface ModelLibraryScreenProps {
  models: readonly ScientificModelItem[];
  activeInstallPlan?: ModelInstallPlan | null;
  installProgress?: InstallProgressState;
  offlineMode?: boolean;
  loading?: boolean;
  error?: ScreenErrorState | null;
  onRefreshRegistry: () => void;
  onSelectModelForInstall: (model: ScientificModelItem) => void;
  onUseModel: (model: ScientificModelItem) => void;
  onCloseInstallSheet: () => void;
  onStartInstall: (acceptedLicense: boolean, optionalAssets: string[]) => void;
  onResolveSize?: () => void;
  onCancelInstall?: () => void;
  onResumeInstall?: () => void;
  onRepairInstall?: () => void;
  onUninstall?: () => void;
  onInstallCustomAdapter: (manifestPath: string) => void;
}

/**
 * M01 Model Library & Details Screen:
 * Registry listing, exact dynamic download/resume/connect labels, full ModelInstallSheet
 * with separated storage/memory breakdown, and custom adapter trust install.
 */
export function ModelLibraryScreen({
  models,
  activeInstallPlan,
  installProgress,
  offlineMode = false,
  loading = false,
  error,
  onRefreshRegistry,
  onSelectModelForInstall,
  onUseModel,
  onCloseInstallSheet,
  onStartInstall,
  onResolveSize,
  onCancelInstall,
  onResumeInstall,
  onRepairInstall,
  onUninstall,
  onInstallCustomAdapter,
}: ModelLibraryScreenProps) {
  const [customPath, setCustomPath] = useState("");

  return (
    <main aria-label="Scientific model library" style={screenContainerStyle}>
      <ScreenHeader
        title="Model Library"
        subtitle="Browse model revisions, storage footprints, and license terms."
        icon={<Boxes size={18} aria-hidden="true" />}
        actions={
          <button
            type="button"
            onClick={onRefreshRegistry}
            disabled={offlineMode}
            title={offlineMode ? "Disabled in Offline Mode" : "Refresh remote model manifest sizes"}
            className="sk-focusable"
            style={buttonStyle("default", offlineMode)}
          >
            <RefreshCw size={13} aria-hidden="true" />
            Refresh
          </button>
        }
      />

      <ScreenErrorRegion error={error} onRetry={onRefreshRegistry} />

      {loading ? (
        <ScreenLoadingSkeleton label="Loading model catalog…" rows={4} />
      ) : models.length === 0 ? (
        <EmptyState
          title="No models found"
          description="Check the local adapter registry or add a custom adapter below."
          icon={<Boxes size={18} aria-hidden="true" />}
          primaryAction={{ label: "Reload registry", onClick: onRefreshRegistry }}
        />
      ) : (
        <ScientificModelPicker
          models={models}
          onSelectReadyModel={onUseModel}
          onRequestInstall={onSelectModelForInstall}
          onOpenDetails={onSelectModelForInstall}
        />
      )}

      {/* Custom Adapter Install Panel */}
      <section aria-label="Install custom adapter" style={cardStyle}>
        <div style={{ fontWeight: 600, fontSize: "var(--sk-text-sm)", color: "var(--sk-text-primary)" }}>Custom Adapter</div>
        <p style={{ margin: 0, fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>
          Load a local adapter manifest after reviewing its license and SHA-256 digest.
        </p>
        <div style={{ display: "flex", gap: "8px", flexWrap: "wrap" }}>
          <input
            type="text"
            aria-label="Local adapter directory or manifest path"
            value={customPath}
            onChange={(e) => setCustomPath(e.target.value)}
            placeholder="/path/to/adapter/manifest.json"
            className="sk-focusable sk-mono"
            style={{
              flex: 1,
              minWidth: "240px",
              height: "var(--sk-control-height)",
              padding: "0 8px",
              borderRadius: "var(--sk-radius-sm)",
              border: "1px solid var(--sk-border-default)",
              backgroundColor: "var(--sk-bg-surface)",
              color: "var(--sk-text-primary)",
            }}
          />
          <button
            type="button"
            disabled={!customPath.trim()}
            title={!customPath.trim() ? "Enter a local adapter manifest path first" : "Review and install custom adapter"}
            onClick={() => {
              if (customPath.trim()) {
                onInstallCustomAdapter(customPath.trim());
                setCustomPath("");
              }
            }}
            className="sk-focusable"
            style={buttonStyle("default", !customPath.trim())}
          >
            <FolderPlus size={13} aria-hidden="true" />
            Review & Install Adapter
          </button>
        </div>
      </section>

      {activeInstallPlan && (
        <ModelInstallSheet
          open={true}
          plan={activeInstallPlan}
          progress={installProgress}
          onClose={onCloseInstallSheet}
          onStartInstall={onStartInstall}
          onResolveSize={onResolveSize}
          onCancelInstall={onCancelInstall}
          onResumeInstall={onResumeInstall}
          onRepairInstall={onRepairInstall}
          onUninstall={onUninstall}
        />
      )}
    </main>
  );
}
