import { useState } from "react";
import { Download, KeyRound, Settings, Shield, Trash2, Upload } from "lucide-react";
import { StatusBadge } from "@silicokit/ui";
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

export interface SecretAccountSummary {
  accountId: string;
  label: string;
  storage: "keychain" | "session_only" | "none";
  lastTestStatus?: "criterion_met" | "error" | "draft";
}

export interface SettingsSecurityScreenProps {
  theme: "system" | "light" | "dark";
  uiFontScale: "compact" | "default" | "large";
  cacheDir: string;
  telemetryDisabled: boolean;
  secrets: readonly SecretAccountSummary[];
  error?: ScreenErrorState | null;
  onChangeTheme: (theme: "system" | "light" | "dark") => void;
  onChangeFontScale: (scale: "compact" | "default" | "large") => void;
  onSaveSecret: (accountId: string, value: string, mode: "keychain" | "session_only") => void;
  onDeleteSecret: (accountId: string) => void;
  onTestSecretConnection: (accountId: string) => void;
  onExportSafeSettings: () => void;
  onImportSafeSettings: () => void;
}

/**
 * M16 Settings, Security, Accessibility & Keychain Credentials Screen:
 * Appearance (system/light/dark), font scaling, paths, masked Keychain inputs with explicit
 * session-only memory option (zero plaintext readback), privacy guarantees, and secret-free settings export.
 */
export function SettingsSecurityScreen({
  theme,
  uiFontScale,
  cacheDir,
  telemetryDisabled,
  secrets,
  error,
  onChangeTheme,
  onChangeFontScale,
  onSaveSecret,
  onDeleteSecret,
  onTestSecretConnection,
  onExportSafeSettings,
  onImportSafeSettings,
}: SettingsSecurityScreenProps) {
  const [draftValues, setDraftValues] = useState<Record<string, string>>({});
  const [storageModes, setStorageModes] = useState<Record<string, "keychain" | "session_only">>({});

  return (
    <main aria-label="Settings, security, and accessibility" style={screenContainerStyle}>
      <ScreenHeader
        title="Settings & Security"
        subtitle="Appearance, Keychain credentials, cache paths, and privacy."
        icon={<Settings size={18} aria-hidden="true" />}
        actions={
          <>
            <button
              type="button"
              onClick={onExportSafeSettings}
              title="Exports preferences without stored credentials"
              className="sk-focusable"
              style={buttonStyle("default")}
            >
              <Download size={13} aria-hidden="true" />
              Export Settings
            </button>
            <button type="button" onClick={onImportSafeSettings} className="sk-focusable" style={buttonStyle("default")}>
              <Upload size={13} aria-hidden="true" />
              Import Settings
            </button>
          </>
        }
      />

      <ScreenErrorRegion error={error} />

      {/* Appearance & Typography */}
      <section aria-label="Appearance and accessibility" style={cardStyle}>
        <h2 style={sectionLabelStyle}>Appearance</h2>
        <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(220px, 1fr))", gap: "12px", fontSize: "var(--sk-text-xs)" }}>
          <label style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
            <span style={{ fontWeight: 600 }}>Theme</span>
            <select
              aria-label="Application theme"
              value={theme}
              onChange={(e) => onChangeTheme(e.target.value as "system" | "light" | "dark")}
              className="sk-focusable"
              style={inputStyle}
            >
              <option value="system">System</option>
              <option value="light">Light</option>
              <option value="dark">Dark</option>
            </select>
          </label>

          <label style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
            <span style={{ fontWeight: 600 }}>Interface Density</span>
            <select
              aria-label="Interface font density"
              value={uiFontScale}
              onChange={(e) => onChangeFontScale(e.target.value as "compact" | "default" | "large")}
              className="sk-focusable"
              style={inputStyle}
            >
              <option value="compact">Compact</option>
              <option value="default">Default</option>
              <option value="large">Large</option>
            </select>
          </label>

          <div style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
            <span style={{ fontWeight: 600 }}>Model & Artifact Cache</span>
            <code className="sk-mono" style={{ padding: "6px 8px", borderRadius: "var(--sk-radius-sm)", border: "1px solid var(--sk-border-subtle)", backgroundColor: "var(--sk-bg-canvas)", color: "var(--sk-text-primary)" }}>
              {cacheDir}
            </code>
          </div>
        </div>
      </section>

      {/* Masked macOS Keychain / Session-Only Credentials */}
      <section aria-label="Credentials and macOS Keychain" style={cardStyle}>
        <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
          <KeyRound size={14} aria-hidden="true" style={{ color: "var(--sk-accent-text)" }} />
          <h2 style={sectionLabelStyle}>Credentials</h2>
        </div>
        <p style={{ margin: 0, fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>
          Stored in macOS Keychain (<code>org.silicokit.desktop</code>) or session memory. Never written to project files or logs.
        </p>

        <div style={{ display: "flex", flexDirection: "column", gap: "8px" }}>
          {secrets.map((sec) => {
            const val = draftValues[sec.accountId] ?? "";
            const mode = storageModes[sec.accountId] ?? "keychain";
            return (
              <div
                key={sec.accountId}
                style={{
                  display: "flex",
                  flexDirection: "column",
                  gap: "6px",
                  padding: "8px 10px",
                  borderRadius: "var(--sk-radius-sm)",
                  border: "1px solid var(--sk-border-subtle)",
                  backgroundColor: "var(--sk-bg-canvas)",
                }}
              >
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "8px", flexWrap: "wrap" }}>
                  <strong style={{ fontSize: "var(--sk-text-sm)" }}>{sec.label}</strong>
                  <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
                    <StatusBadge
                      compact
                      status={sec.storage === "none" ? "not_installed" : "installed"}
                      label={
                        sec.storage === "keychain"
                          ? "Keychain"
                          : sec.storage === "session_only"
                            ? "Session only"
                            : "Not set"
                      }
                    />
                    {sec.lastTestStatus && <StatusBadge compact status={sec.lastTestStatus} />}
                  </div>
                </div>
                <div style={{ display: "flex", gap: "6px", flexWrap: "wrap" }}>
                  <input
                    type="password"
                    autoComplete="off"
                    aria-label={`${sec.label} secret value`}
                    value={val}
                    onChange={(e) => setDraftValues((prev) => ({ ...prev, [sec.accountId]: e.target.value }))}
                    placeholder="Enter token or API key…"
                    className="sk-focusable sk-mono"
                    style={{ ...inputStyle, flex: 1, minWidth: "200px" }}
                  />
                  <select
                    aria-label={`${sec.label} storage mode`}
                    value={mode}
                    onChange={(e) =>
                      setStorageModes((prev) => ({
                        ...prev,
                        [sec.accountId]: e.target.value as "keychain" | "session_only",
                      }))
                    }
                    className="sk-focusable"
                    style={inputStyle}
                  >
                    <option value="keychain">macOS Keychain</option>
                    <option value="session_only">Session only</option>
                  </select>
                  <button
                    type="button"
                    disabled={!val.trim()}
                    onClick={() => {
                      if (val.trim()) {
                        onSaveSecret(sec.accountId, val.trim(), mode);
                        setDraftValues((prev) => ({ ...prev, [sec.accountId]: "" }));
                      }
                    }}
                    className="sk-focusable"
                    style={buttonStyle("primary", !val.trim())}
                  >
                    Save
                  </button>
                  <button
                    type="button"
                    disabled={sec.storage === "none"}
                    onClick={() => onTestSecretConnection(sec.accountId)}
                    className="sk-focusable"
                    style={buttonStyle("default", sec.storage === "none")}
                  >
                    Test
                  </button>
                  <button
                    type="button"
                    disabled={sec.storage === "none"}
                    aria-label={`Delete ${sec.label}`}
                    onClick={() => onDeleteSecret(sec.accountId)}
                    className="sk-focusable"
                    style={buttonStyle("danger", sec.storage === "none")}
                  >
                    <Trash2 size={12} aria-hidden="true" />
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      </section>

      {/* Privacy & Telemetry Guarantee */}
      <section aria-label="Privacy and diagnostics" style={cardStyle}>
        <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
          <Shield size={14} aria-hidden="true" style={{ color: "var(--sk-accent-text)" }} />
          <h2 style={sectionLabelStyle}>Privacy</h2>
        </div>
        <p style={{ margin: 0, fontSize: "var(--sk-text-xs)", color: "var(--sk-text-secondary)" }}>
          Telemetry: <strong>{telemetryDisabled ? "Disabled" : "Check config"}</strong>. SilicoKit runs locally with no account required.
        </p>
      </section>
    </main>
  );
}
