import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { AgentProviderPicker } from "@silicokit/ui";
import type { AgentProviderItem } from "@silicokit/ui";
import { AgentAssistantPane } from "../AgentAssistantPane.js";
import { computeAgentSendState, formatProviderCompactStatus } from "../../ipc/agentTypes.js";

const noop = () => {};

const CODEX_AUTHENTICATED: AgentProviderItem = {
  pickerKind: "agent_provider",
  providerId: "codex_cli",
  displayName: "OpenAI Codex CLI",
  transportKind: "authenticated_cli",
  authStatus: "authenticated",
  verificationStatus: "live_verified",
  note: "Authenticated · CLI Verified (codex-cli 0.171.0 · Logged in using ChatGPT)",
};

const CODEX_UNAUTHED: AgentProviderItem = {
  pickerKind: "agent_provider",
  providerId: "codex_cli",
  displayName: "OpenAI Codex CLI",
  transportKind: "authenticated_cli",
  authStatus: "not_configured",
  verificationStatus: "unverified_no_credentials",
};

const LOCAL_COMPAT: AgentProviderItem = {
  pickerKind: "agent_provider",
  providerId: "local_openai_compat",
  displayName: "Local OpenAI-Compatible",
  transportKind: "local_endpoint",
  authStatus: "authenticated",
  verificationStatus: "unverified_no_credentials",
};

describe("AgentAssistantPane & Codex CLI Send/Verification Fixes", () => {
  it("enables Send for authenticated Codex CLI even when selectedModelId is unset (defaults to cli-default)", () => {
    const ready = computeAgentSendState({
      draftText: "Explain ESM-2 residue_mean pooling",
      isStreaming: false,
      offlineMode: false,
      activeProvider: CODEX_AUTHENTICATED,
      selectedModelId: undefined,
      availableModelIds: [],
    });
    expect(ready.canSend).toBe(true);
    expect(ready.effectiveModelId).toBe("cli-default");
    expect(ready.disabledReason).toBeNull();

    // Empty message explains why Send is disabled
    const empty = computeAgentSendState({
      draftText: "   ",
      isStreaming: false,
      offlineMode: false,
      activeProvider: CODEX_AUTHENTICATED,
      selectedModelId: "cli-default",
    });
    expect(empty.canSend).toBe(false);
    expect(empty.disabledReason).toContain("Enter a message");

    // Unauthenticated Codex CLI explains how to sign in
    const unauthed = computeAgentSendState({
      draftText: "Hello",
      isStreaming: false,
      offlineMode: false,
      activeProvider: CODEX_UNAUTHED,
      selectedModelId: "cli-default",
    });
    expect(unauthed.canSend).toBe(false);
    expect(unauthed.disabledReason).toContain("not signed in");

    // Offline mode blocks external CLI while allowing local loopback endpoint
    const offlineCodex = computeAgentSendState({
      draftText: "Hello",
      isStreaming: false,
      offlineMode: true,
      activeProvider: CODEX_AUTHENTICATED,
    });
    expect(offlineCodex.canSend).toBe(false);
    expect(offlineCodex.disabledReason).toContain("Offline Mode");

    const offlineLocal = computeAgentSendState({
      draftText: "Hello",
      isStreaming: false,
      offlineMode: true,
      activeProvider: LOCAL_COMPAT,
    });
    expect(offlineLocal.canSend).toBe(true);
    expect(offlineLocal.effectiveModelId).toBe("local-default");
  });

  it("never shows 'Unverified (no credentials)' for an authenticated CLI provider", () => {
    const compact = formatProviderCompactStatus(CODEX_AUTHENTICATED, false);
    expect(compact.ready).toBe(true);
    expect(compact.label).toBe("CLI Verified");

    // Even if a CLI is authenticated without live_verified flag, status is Ready (not Unverified no credentials)
    const cliReadyOnly: AgentProviderItem = {
      ...CODEX_AUTHENTICATED,
      verificationStatus: "unverified_no_credentials",
    };
    const pickerHtml = renderToStaticMarkup(
      <AgentProviderPicker
        compact
        providers={[CODEX_AUTHENTICATED, cliReadyOnly]}
        models={[{ modelId: "cli-default", displayName: "CLI-Managed Default", providerId: "codex_cli" }]}
        selectedProviderId="codex_cli"
        selectedModelId="cli-default"
        reasoningEffort="medium"
        onSelectProvider={noop}
        onSelectModel={noop}
        onSelectReasoningEffort={noop}
      />,
    );
    expect(pickerHtml).toContain("Authenticated · CLI Verified");
    expect(pickerHtml).not.toContain("Unverified (no credentials)");
    expect(pickerHtml).toContain("Reasoning Effort");
  });

  it("renders sleek compact coding-agent UX with Ask/Plan/Agent modes, plan approval CTA, and Stop when streaming", () => {
    const html = renderToStaticMarkup(
      <AgentAssistantPane
        visible={true}
        providers={[CODEX_AUTHENTICATED]}
        models={[{ modelId: "cli-default", displayName: "CLI-Managed Default", providerId: "codex_cli" }]}
        selectedProviderId="codex_cli"
        selectedModelId="cli-default"
        mode="plan"
        sessionStatus="idle"
        messages={[
          {
            id: "m1",
            role: "user",
            content: "Draft an ESM-2 8M plan",
            timestamp: "12:00:00",
            mode: "plan",
          },
          {
            id: "m2",
            role: "assistant",
            content: "1. Validate FASTA\n2. Run ESM-2 8M\n3. Inspect PCA",
            timestamp: "12:00:04",
            mode: "plan",
            planPendingApproval: true,
            usage: { input_tokens: 120, output_tokens: 40, total_tokens: 160 },
          },
        ]}
        pendingApprovals={[]}
        onHidePane={noop}
        onSwitchToManual={noop}
        onSelectProvider={noop}
        onSelectModel={noop}
        onChangeMode={noop}
        onSendMessage={noop}
        onInterrupt={noop}
        onApproveTool={noop}
        onDenyTool={noop}
      />,
    );
    expect(html).toContain('data-picker-kind="agent_provider"');
    expect(html).toContain("Codex CLI · default");
    expect(html).toContain("CLI Verified");
    expect(html).toContain("Approve &amp; Execute");
    expect(html).toContain("160 tok");
    expect(html).toContain("Effort: Auto");
    expect(html).not.toContain("Unverified (no credentials)");

    const streamingHtml = renderToStaticMarkup(
      <AgentAssistantPane
        visible={true}
        providers={[CODEX_AUTHENTICATED]}
        models={[{ modelId: "cli-default", displayName: "CLI-Managed Default", providerId: "codex_cli" }]}
        selectedProviderId="codex_cli"
        selectedModelId="cli-default"
        mode="ask"
        sessionStatus="streaming"
        messages={[]}
        pendingApprovals={[]}
        onHidePane={noop}
        onSwitchToManual={noop}
        onSelectProvider={noop}
        onSelectModel={noop}
        onChangeMode={noop}
        onSendMessage={noop}
        onInterrupt={noop}
        onApproveTool={noop}
        onDenyTool={noop}
      />,
    );
    expect(streamingHtml).toContain("Stop");
  });

  it("handles auth, readiness, model fallback, and Send uniformly across all 7 supported providers", () => {
    const allSeven: { provider: AgentProviderItem; defaultModel: string }[] = [
      { provider: CODEX_AUTHENTICATED, defaultModel: "cli-default" },
      {
        provider: {
          pickerKind: "agent_provider",
          providerId: "claude_code_cli",
          displayName: "Anthropic Claude Code CLI",
          transportKind: "authenticated_cli",
          authStatus: "authenticated",
          verificationStatus: "live_verified",
        },
        defaultModel: "cli-default",
      },
      {
        provider: {
          pickerKind: "agent_provider",
          providerId: "gemini_cli",
          displayName: "Google Gemini CLI",
          transportKind: "authenticated_cli",
          authStatus: "authenticated",
          verificationStatus: "unverified_no_credentials",
        },
        defaultModel: "cli-default",
      },
      {
        provider: {
          pickerKind: "agent_provider",
          providerId: "openai_api",
          displayName: "OpenAI Direct API",
          transportKind: "direct_api",
          authStatus: "authenticated",
          verificationStatus: "unverified_no_credentials",
        },
        defaultModel: "gpt-4.1",
      },
      {
        provider: {
          pickerKind: "agent_provider",
          providerId: "anthropic_api",
          displayName: "Anthropic Direct API",
          transportKind: "direct_api",
          authStatus: "authenticated",
          verificationStatus: "unverified_no_credentials",
        },
        defaultModel: "claude-sonnet-4-20250514",
      },
      {
        provider: {
          pickerKind: "agent_provider",
          providerId: "gemini_api",
          displayName: "Google Gemini API",
          transportKind: "direct_api",
          authStatus: "authenticated",
          verificationStatus: "unverified_no_credentials",
        },
        defaultModel: "gemini-2.5-pro",
      },
      { provider: LOCAL_COMPAT, defaultModel: "local-default" },
    ];

    for (const { provider, defaultModel } of allSeven) {
      const send = computeAgentSendState({
        draftText: "Inspect dataset normalization",
        isStreaming: false,
        offlineMode: false,
        activeProvider: provider,
        selectedModelId: undefined,
        availableModelIds: [defaultModel],
      });
      expect(send.canSend, `provider ${provider.providerId} must allow send`).toBe(true);
      expect(send.effectiveModelId).toBe(defaultModel);
      expect(send.disabledReason).toBeNull();

      const status = formatProviderCompactStatus(provider, false);
      expect(status.ready, `provider ${provider.providerId} must be ready`).toBe(true);

      const pickerHtml = renderToStaticMarkup(
        <AgentProviderPicker
          compact
          providers={[provider]}
          models={[{ modelId: defaultModel, displayName: defaultModel, providerId: provider.providerId }]}
          selectedProviderId={provider.providerId}
          selectedModelId={defaultModel}
          onSelectProvider={noop}
          onSelectModel={noop}
        />,
      );
      expect(pickerHtml).not.toContain("Unverified (no credentials)");
    }
  });
});
