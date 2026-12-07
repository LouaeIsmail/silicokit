import type { CSSProperties } from "react";
import { Cloud, Cpu, GlobeLock, Info, Server, WifiOff } from "lucide-react";
import { formatDecimalBytes } from "../utils/formatters.js";
import type { ComputeTargetItem } from "./types.js";

export interface ComputeTargetPickerProps {
  targets: readonly ComputeTargetItem[];
  selectedTargetId?: string;
  offlineMode?: boolean;
  onSelect: (target: ComputeTargetItem) => void;
  className?: string;
  style?: CSSProperties;
}

/**
 * Compact single-line Compute Target Picker (independent of scientific model and agent provider).
 * Displays crisp single-line rows with local/remote destination pills and tucks hardware specs
 * (`deviceLabel`, unified memory, concurrency, destination) into an accessible `ⓘ` hover tooltip.
 */
export function ComputeTargetPicker({
  targets,
  selectedTargetId,
  offlineMode = false,
  onSelect,
  className,
  style,
}: ComputeTargetPickerProps) {
  return (
    <div
      role="radiogroup"
      aria-label="Compute target picker"
      data-picker-kind="compute_target"
      className={className}
      style={{
        display: "flex",
        flexDirection: "column",
        gap: "4px",
        minWidth: 0,
        width: "100%",
        fontFamily: "var(--sk-font-sans)",
        ...style,
      }}
    >
      {targets.map((target) => {
        const isSelected = target.id === selectedTargetId;
        const offlineBlocked = offlineMode && target.requiresNetwork;
        const disabled = !target.compatible || offlineBlocked;
        const disabledReason = offlineBlocked
          ? "Unavailable while Offline Mode is enabled."
          : target.incompatibilityReason;

        const Icon =
          target.kind === "local_apple_silicon"
            ? Cpu
            : target.kind === "hosted_api"
              ? Cloud
              : Server;

        const shortScopeLabel =
          target.kind === "local_apple_silicon"
            ? "Local"
            : target.kind === "hosted_api"
              ? "API"
              : "Remote";

        const memoryPart =
          target.availableMemoryBytes != null
            ? ` · ${formatDecimalBytes(target.availableMemoryBytes)} memory`
            : "";
        const specTooltip = `${target.deviceLabel}${memoryPart} · max ${target.maxConcurrentHeavyJobs} heavy job · ${target.dataDestinationLabel}`;

        return (
          <button
            key={target.id}
            type="button"
            role="radio"
            aria-checked={isSelected}
            disabled={disabled}
            title={disabled && disabledReason ? `${disabledReason} (${specTooltip})` : specTooltip}
            onClick={() => !disabled && onSelect(target)}
            className="sk-focusable"
            style={{
              display: "flex",
              flexDirection: "column",
              gap: "3px",
              width: "100%",
              minWidth: 0,
              padding: "6px 8px",
              borderRadius: "var(--sk-radius-sm)",
              border: `1px solid ${isSelected ? "var(--sk-border-selected)" : "var(--sk-border-subtle)"}`,
              backgroundColor: isSelected ? "var(--sk-bg-selected)" : "var(--sk-bg-surface)",
              color: "var(--sk-text-primary)",
              textAlign: "left",
              cursor: disabled ? "not-allowed" : "pointer",
              opacity: disabled ? 0.58 : 1,
            }}
          >
            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: "8px",
                width: "100%",
                minWidth: 0,
              }}
            >
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: "6px",
                  minWidth: 0,
                  flex: 1,
                }}
              >
                <Icon
                  size={13}
                  aria-hidden="true"
                  style={{
                    color: isSelected ? "var(--sk-accent-text)" : "var(--sk-text-muted)",
                    flexShrink: 0,
                  }}
                />
                <strong
                  style={{
                    fontSize: "var(--sk-text-xs)",
                    fontWeight: isSelected ? 600 : 500,
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                  }}
                >
                  {target.name}
                </strong>
                <span
                  className="sk-mono"
                  style={{
                    fontSize: "var(--sk-text-2xs)",
                    color: "var(--sk-text-muted)",
                    whiteSpace: "nowrap",
                    flexShrink: 0,
                  }}
                >
                  {target.backend}
                </span>
              </div>

              <div
                style={{
                  display: "inline-flex",
                  alignItems: "center",
                  gap: "5px",
                  flexShrink: 0,
                }}
              >
                {isSelected && (
                  <span
                    data-active-target="true"
                    style={{
                      padding: "1px 5px",
                      borderRadius: "var(--sk-radius-xs)",
                      border: "1px solid var(--sk-accent-subtle-border)",
                      backgroundColor: "var(--sk-accent-subtle-bg)",
                      color: "var(--sk-accent-text)",
                      fontFamily: "var(--sk-font-mono)",
                      fontSize: "var(--sk-text-2xs)",
                      fontWeight: 600,
                      whiteSpace: "nowrap",
                    }}
                  >
                    Active
                  </span>
                )}
                <span
                  title={target.dataDestinationLabel}
                  style={{
                    display: "inline-flex",
                    alignItems: "center",
                    gap: "3px",
                    padding: "1px 5px",
                    borderRadius: "var(--sk-radius-xs)",
                    border: "1px solid var(--sk-border-subtle)",
                    backgroundColor: "var(--sk-bg-surface-subtle)",
                    fontFamily: "var(--sk-font-mono)",
                    fontSize: "var(--sk-text-2xs)",
                    color: "var(--sk-text-secondary)",
                    whiteSpace: "nowrap",
                  }}
                >
                  {!target.requiresNetwork && <GlobeLock size={9} aria-hidden="true" />}
                  {shortScopeLabel}
                </span>
                <span
                  title={specTooltip}
                  aria-label={specTooltip}
                  style={{
                    display: "inline-flex",
                    alignItems: "center",
                    justifyContent: "center",
                    color: "var(--sk-text-muted)",
                    flexShrink: 0,
                  }}
                >
                  <Info size={12} aria-hidden="true" />
                </span>
              </div>
            </div>

            {disabledReason && (
              <div
                style={{
                  display: "inline-flex",
                  alignItems: "center",
                  gap: "4px",
                  paddingLeft: "19px",
                  fontSize: "var(--sk-text-2xs)",
                  color: "var(--sk-status-error-fg)",
                  minWidth: 0,
                }}
              >
                {offlineBlocked && <WifiOff size={10} aria-hidden="true" style={{ flexShrink: 0 }} />}
                <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{disabledReason}</span>
              </div>
            )}
          </button>
        );
      })}
    </div>
  );
}
