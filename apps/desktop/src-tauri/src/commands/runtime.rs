use crate::ipc_types::{
    events, map_core_err, map_worker_err, AgentModelInfo, AgentProviderStatus,
    ComputerUsePermissionStatus, CreateAgentSessionRequest, IpcResult, LoadedModelMemoryInfo,
    McpCapabilitiesReport, McpServerConfig, McpToolSchemaDto, NotebookOutputEvent, PluginRecord,
    QueueSnapshot, RemoteHandshakeReport, RemoteWorkerConfig, SkillRecord, TerminalDataEvent,
    UnloadReport,
};
use crate::state::{AppState, NotebookKernelEntry};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use silicokit_core::domain::{
    new_id, AgentCapabilities, AgentMode, AgentProviderId, AgentSession, AgentSessionStatus,
    Approval, ApprovalDecision, ApprovalSubjectKind, ComputeBackend, ComputeTarget,
    ComputeTargetKind, RiskLevel as CoreRiskLevel, TransportKind, TrustLevel, SCHEMA_VERSION,
};
use silicokit_core::{ErrorCode, StructuredError};
use silicokit_security::{SecretStore, SessionSecretStore};
use silicokit_workers::agent::{
    augmented_cli_path, normalize_reasoning_effort, probe_cli_auth_sync, resolve_cli_binary,
    AgentMode as WorkerAgentMode, AgentProvider, AgentStreamEvent, AgentTurnRequest,
    AnthropicDirectProvider, ChatMessage, CliAgentProvider, CliHarnessKind, GeminiDirectProvider,
    MessageRole, OpenAiDirectProvider, ProviderAuthStatus, RiskLevel as WorkerRiskLevel,
    TokenUsage,
};
use silicokit_workers::compute::{
    ComputeBackend as WorkerBackend, ComputeTarget as WorkerTarget,
    ComputeTargetKind as WorkerTargetKind, MacOsResourceProbe, QueueJobState, SystemResourceProbe,
};
use silicokit_workers::extensions::{
    NotebookManager, PluginManager, PluginTrustGrant, PluginTrustLevel, PtyTerminalManager,
    SkillLoader,
};
use silicokit_workers::mcp::{McpClient, McpServerConfig as WorkerMcpConfig, McpTransportConfig};
use silicokit_workers::{CancellationToken, SecretScrubber};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::mpsc;

pub const AGENT_EVENT_CHANNEL: &str = "silicokit://agent-event";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedAgentMessage {
    pub id: String,
    pub role: String, // "user" | "assistant" | "tool" | "system"
    pub content: String,
    pub timestamp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<AgentMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_args: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_pending_approval: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupted: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentMcpServerSummary {
    pub server_id: String,
    pub display_name: String,
    pub transport: String,
    pub enabled: bool,
    pub allowed_scopes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentWorkspaceContext {
    pub project_id: String,
    pub project_name: String,
    pub project_root: String,
    pub installed_models: Vec<String>,
    pub recent_run_count: usize,
    pub mcp_servers: Vec<AgentMcpServerSummary>,
    pub skills: Vec<String>,
    pub pending_approvals: Vec<Approval>,
}

fn to_worker_mode(mode: AgentMode) -> WorkerAgentMode {
    match mode {
        AgentMode::Plan => WorkerAgentMode::Plan,
        AgentMode::Ask => WorkerAgentMode::Ask,
        AgentMode::Agent => WorkerAgentMode::Agent,
    }
}

fn transcript_path(project_root: &Path, session_id: &str) -> PathBuf {
    let safe_id: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    project_root
        .join(".silicokit")
        .join("agent_transcripts")
        .join(format!("{safe_id}.json"))
}

fn load_session_messages(project_root: &Path, session_id: &str) -> Vec<PersistedAgentMessage> {
    let path = transcript_path(project_root, session_id);
    fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<PersistedAgentMessage>>(&raw).ok())
        .unwrap_or_default()
}

fn save_session_messages(
    project_root: &Path,
    session_id: &str,
    messages: &[PersistedAgentMessage],
) -> IpcResult<()> {
    let path = transcript_path(project_root, session_id);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            StructuredError::new(
                ErrorCode::InternalError,
                format!("Failed to create transcript directory: {e}"),
                true,
            )
        })?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(messages).map_err(|e| {
        StructuredError::new(
            ErrorCode::InternalError,
            format!("Failed to serialize transcript: {e}"),
            false,
        )
    })?;
    fs::write(&tmp, &bytes).map_err(|e| {
        StructuredError::new(
            ErrorCode::InternalError,
            format!("Failed to write transcript: {e}"),
            true,
        )
    })?;
    fs::rename(&tmp, &path).map_err(|e| {
        StructuredError::new(
            ErrorCode::InternalError,
            format!("Failed to commit transcript: {e}"),
            true,
        )
    })?;
    Ok(())
}

fn append_session_message(
    project_root: &Path,
    session_id: &str,
    msg: PersistedAgentMessage,
) -> IpcResult<()> {
    let mut msgs = load_session_messages(project_root, session_id);
    msgs.push(msg);
    save_session_messages(project_root, session_id, &msgs)
}

fn derive_session_title(message: &str) -> String {
    let cleaned = message
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("Assistant Session");
    let mut chars = cleaned.chars();
    let prefix: String = chars.by_ref().take(48).collect();
    if chars.next().is_some() {
        format!("{}…", prefix.trim_end())
    } else {
        prefix
    }
}

fn probe_cli_version(path: &Path) -> Option<String> {
    let out = StdCommand::new(path)
        .arg("--version")
        .env("PATH", augmented_cli_path(Some(path)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("WARNING:"))
        .unwrap_or("")
        .to_string();
    (!text.is_empty()).then_some(text)
}

// ---------------------------------------------------------------------------
// Agent Harness (M12 — strictly separate from scientific models!)
// ---------------------------------------------------------------------------

pub fn agent_providers_discover_impl(state: &AppState) -> IpcResult<Vec<AgentProviderStatus>> {
    let has_secret = |acct: &str| {
        state
            .secrets
            .status(acct)
            .map(|s| s.configured)
            .unwrap_or(false)
    };
    let codex_path = resolve_cli_binary("codex");
    let claude_path = resolve_cli_binary("claude");
    let gemini_path = resolve_cli_binary("gemini");
    let codex_bin = codex_path.is_some();
    let claude_bin = claude_path.is_some();
    let gemini_bin = gemini_path.is_some();
    let codex_ver = codex_path.as_deref().and_then(probe_cli_version);
    let claude_ver = claude_path.as_deref().and_then(probe_cli_version);
    let gemini_ver = gemini_path.as_deref().and_then(probe_cli_version);
    let codex_probe = codex_path
        .as_deref()
        .map(|p| probe_cli_auth_sync(CliHarnessKind::Codex, p));
    let claude_probe = claude_path
        .as_deref()
        .map(|p| probe_cli_auth_sync(CliHarnessKind::ClaudeCode, p));
    let gemini_probe = gemini_path
        .as_deref()
        .map(|p| probe_cli_auth_sync(CliHarnessKind::Gemini, p));

    let codex_authed = codex_probe
        .as_ref()
        .map(|p| {
            matches!(
                p.auth_status,
                ProviderAuthStatus::Authenticated | ProviderAuthStatus::CliDetectedUnverified
            )
        })
        .unwrap_or(false);
    let codex_live_verified = codex_probe
        .as_ref()
        .map(|p| p.auth_status == ProviderAuthStatus::Authenticated)
        .unwrap_or(false);
    let codex_status_msg = match (&codex_path, &codex_ver, &codex_probe) {
        (Some(_), Some(v), Some(pr)) if pr.auth_status == ProviderAuthStatus::Authenticated => {
            format!("Authenticated · CLI Verified ({v} · {})", pr.detail)
        }
        (Some(_), None, Some(pr)) if pr.auth_status == ProviderAuthStatus::Authenticated => {
            format!("Authenticated · CLI Verified ({})", pr.detail)
        }
        (Some(_), Some(v), Some(pr)) if pr.auth_status == ProviderAuthStatus::Unauthenticated => {
            format!("Found {v} — {}", pr.detail)
        }
        (Some(p), Some(v), _) => format!("Found {v} at {} (CLI-managed auth).", p.display()),
        (Some(p), None, _) => format!("Found codex at {} (CLI-managed auth).", p.display()),
        (None, _, _) => "`codex` binary not found in PATH or Homebrew/local bin directories.".into(),
    };

    let claude_authed = claude_probe
        .as_ref()
        .map(|p| {
            matches!(
                p.auth_status,
                ProviderAuthStatus::Authenticated | ProviderAuthStatus::CliDetectedUnverified
            )
        })
        .unwrap_or(false);
    let claude_live_verified = claude_probe
        .as_ref()
        .map(|p| p.auth_status == ProviderAuthStatus::Authenticated)
        .unwrap_or(false);
    let claude_status_msg = match (&claude_path, &claude_ver, &claude_probe) {
        (Some(_), Some(v), Some(pr)) if pr.auth_status == ProviderAuthStatus::Authenticated => {
            format!("Authenticated · CLI Verified ({v} · {})", pr.detail)
        }
        (Some(p), Some(v), _) => format!("Found {v} at {} (CLI-managed auth).", p.display()),
        (Some(p), None, _) => format!("Found claude at {} (CLI-managed auth).", p.display()),
        (None, _, _) => "`claude` binary not found in PATH or Homebrew/local bin directories.".into(),
    };

    let gemini_authed = gemini_probe
        .as_ref()
        .map(|p| {
            matches!(
                p.auth_status,
                ProviderAuthStatus::Authenticated | ProviderAuthStatus::CliDetectedUnverified
            )
        })
        .unwrap_or(false);
    let gemini_live_verified = gemini_probe
        .as_ref()
        .map(|p| p.auth_status == ProviderAuthStatus::Authenticated)
        .unwrap_or(false);

    Ok(vec![
        AgentProviderStatus {
            provider_id: AgentProviderId::CodexCli,
            display_name: "OpenAI Codex CLI".into(),
            transport_kind: TransportKind::CliJsonRpc,
            auth_configured: codex_authed,
            cli_binary_found: Some(codex_bin),
            live_verified: codex_live_verified,
            status_message: codex_status_msg,
            capabilities: AgentCapabilities {
                tools: true,
                vision: true,
                streaming: true,
                resume: true,
                reasoning_config: true,
                context_window_tokens: None,
            },
        },
        AgentProviderStatus {
            provider_id: AgentProviderId::ClaudeCodeCli,
            display_name: "Anthropic Claude Code CLI".into(),
            transport_kind: TransportKind::CliNdjson,
            auth_configured: claude_authed,
            cli_binary_found: Some(claude_bin),
            live_verified: claude_live_verified,
            status_message: claude_status_msg,
            capabilities: AgentCapabilities {
                tools: true,
                vision: true,
                streaming: true,
                resume: true,
                reasoning_config: true,
                context_window_tokens: None,
            },
        },
        AgentProviderStatus {
            provider_id: AgentProviderId::GeminiCli,
            display_name: "Google Gemini CLI".into(),
            transport_kind: TransportKind::CliNdjson,
            auth_configured: gemini_authed,
            cli_binary_found: Some(gemini_bin),
            live_verified: gemini_live_verified,
            status_message: match (&gemini_path, &gemini_ver) {
                (Some(p), Some(v)) => format!("Found {v} at {} (CLI-managed auth).", p.display()),
                (Some(p), None) => format!("Found gemini at {} (CLI-managed auth).", p.display()),
                (None, _) => "`gemini` binary not found in PATH or Homebrew/local bin directories.".into(),
            },
            capabilities: AgentCapabilities {
                tools: true,
                vision: true,
                streaming: true,
                resume: false,
                reasoning_config: false,
                context_window_tokens: None,
            },
        },
        AgentProviderStatus {
            provider_id: AgentProviderId::OpenaiApi,
            display_name: "OpenAI Direct API".into(),
            transport_kind: TransportKind::DirectHttpSse,
            auth_configured: has_secret("openai_api_key"),
            cli_binary_found: None,
            live_verified: false,
            status_message: if has_secret("openai_api_key") {
                "API key configured in secure store.".into()
            } else {
                "Configure OpenAI API key in Settings -> Security to enable.".into()
            },
            capabilities: AgentCapabilities {
                tools: true,
                vision: true,
                streaming: true,
                resume: false,
                reasoning_config: true,
                context_window_tokens: Some(128_000),
            },
        },
        AgentProviderStatus {
            provider_id: AgentProviderId::AnthropicApi,
            display_name: "Anthropic Direct API".into(),
            transport_kind: TransportKind::DirectHttpSse,
            auth_configured: has_secret("anthropic_api_key"),
            cli_binary_found: None,
            live_verified: false,
            status_message: if has_secret("anthropic_api_key") {
                "API key configured in secure store.".into()
            } else {
                "Configure Anthropic API key in Settings -> Security to enable.".into()
            },
            capabilities: AgentCapabilities {
                tools: true,
                vision: true,
                streaming: true,
                resume: false,
                reasoning_config: true,
                context_window_tokens: Some(200_000),
            },
        },
        AgentProviderStatus {
            provider_id: AgentProviderId::GeminiApi,
            display_name: "Google Gemini API".into(),
            transport_kind: TransportKind::DirectHttpSse,
            auth_configured: has_secret("gemini_api_key"),
            cli_binary_found: None,
            live_verified: false,
            status_message: if has_secret("gemini_api_key") {
                "API key configured in secure store.".into()
            } else {
                "Configure Gemini API key in Settings -> Security to enable.".into()
            },
            capabilities: AgentCapabilities {
                tools: true,
                vision: true,
                streaming: true,
                resume: false,
                reasoning_config: true,
                context_window_tokens: Some(1_000_000),
            },
        },
        AgentProviderStatus {
            provider_id: AgentProviderId::LocalOpenaiCompat,
            display_name: "Local OpenAI-Compatible (Ollama / LM Studio / vLLM)".into(),
            transport_kind: TransportKind::DirectHttpSse,
            auth_configured: true,
            cli_binary_found: None,
            live_verified: false,
            status_message: "Local loopback endpoint; no external API key required.".into(),
            capabilities: AgentCapabilities {
                tools: true,
                vision: false,
                streaming: true,
                resume: false,
                reasoning_config: false,
                context_window_tokens: None,
            },
        },
    ])
}

pub fn agent_provider_list_models_impl(
    _state: &AppState,
    provider_id: AgentProviderId,
) -> IpcResult<Vec<AgentModelInfo>> {
    let default_caps = AgentCapabilities {
        tools: true,
        vision: true,
        streaming: true,
        resume: false,
        reasoning_config: true,
        context_window_tokens: None,
    };
    let codex_caps = AgentCapabilities {
        tools: true,
        vision: true,
        streaming: true,
        resume: true,
        reasoning_config: true,
        context_window_tokens: None,
    };
    let models = match provider_id {
        AgentProviderId::CodexCli => vec![
            AgentModelInfo {
                model_id: "cli-default".into(),
                display_name: "CLI-Managed Default".into(),
                provider_id,
                source: "cli_managed".into(),
                capabilities: codex_caps.clone(),
            },
            AgentModelInfo {
                model_id: "gpt-5.4".into(),
                display_name: "GPT-5.4".into(),
                provider_id,
                source: "documented_fallback".into(),
                capabilities: codex_caps.clone(),
            },
            AgentModelInfo {
                model_id: "gpt-5.3-codex".into(),
                display_name: "GPT-5.3 Codex".into(),
                provider_id,
                source: "documented_fallback".into(),
                capabilities: codex_caps.clone(),
            },
            AgentModelInfo {
                model_id: "o3".into(),
                display_name: "o3".into(),
                provider_id,
                source: "documented_fallback".into(),
                capabilities: codex_caps,
            },
        ],
        AgentProviderId::ClaudeCodeCli => vec![AgentModelInfo {
            model_id: "cli-default".into(),
            display_name: "CLI-Managed Default".into(),
            provider_id,
            source: "cli_managed".into(),
            capabilities: AgentCapabilities {
                tools: true,
                vision: true,
                streaming: true,
                resume: true,
                reasoning_config: true,
                context_window_tokens: None,
            },
        }],
        AgentProviderId::GeminiCli => vec![AgentModelInfo {
            model_id: "cli-default".into(),
            display_name: "CLI-Managed Default".into(),
            provider_id,
            source: "cli_managed".into(),
            capabilities: AgentCapabilities {
                tools: true,
                vision: true,
                streaming: true,
                resume: false,
                reasoning_config: false,
                context_window_tokens: None,
            },
        }],
        AgentProviderId::OpenaiApi => vec![AgentModelInfo {
            model_id: "gpt-4.1".into(),
            display_name: "GPT-4.1 (documented fallback — refresh with key for live list)".into(),
            provider_id,
            source: "documented_fallback".into(),
            capabilities: default_caps,
        }],
        AgentProviderId::AnthropicApi => vec![AgentModelInfo {
            model_id: "claude-sonnet-4-20250514".into(),
            display_name: "Claude Sonnet 4 (documented fallback — refresh with key for live list)"
                .into(),
            provider_id,
            source: "documented_fallback".into(),
            capabilities: default_caps,
        }],
        AgentProviderId::GeminiApi => vec![AgentModelInfo {
            model_id: "gemini-2.5-pro".into(),
            display_name: "Gemini 2.5 Pro (documented fallback — refresh with key for live list)"
                .into(),
            provider_id,
            source: "documented_fallback".into(),
            capabilities: default_caps,
        }],
        AgentProviderId::LocalOpenaiCompat => vec![AgentModelInfo {
            model_id: "local-default".into(),
            display_name: "Local Server Default Model".into(),
            provider_id,
            source: "cli_managed".into(),
            capabilities: AgentCapabilities {
                tools: true,
                vision: false,
                streaming: true,
                resume: false,
                reasoning_config: false,
                context_window_tokens: None,
            },
        }],
    };
    Ok(models)
}

pub fn agent_session_create_impl(
    state: &AppState,
    project_id: &str,
    req: CreateAgentSessionRequest,
) -> IpcResult<AgentSession> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let transport_kind = match req.provider_id {
        AgentProviderId::CodexCli => TransportKind::CliJsonRpc,
        AgentProviderId::ClaudeCodeCli | AgentProviderId::GeminiCli => TransportKind::CliNdjson,
        _ => TransportKind::DirectHttpSse,
    };
    let model_id = if req.model_id.trim().is_empty() {
        match req.provider_id {
            AgentProviderId::CodexCli
            | AgentProviderId::ClaudeCodeCli
            | AgentProviderId::GeminiCli => "cli-default".to_string(),
            AgentProviderId::LocalOpenaiCompat => "local-default".to_string(),
            AgentProviderId::OpenaiApi => "gpt-4.1".to_string(),
            AgentProviderId::AnthropicApi => "claude-sonnet-4-20250514".to_string(),
            AgentProviderId::GeminiApi => "gemini-2.5-pro".to_string(),
        }
    } else {
        req.model_id
    };
    let now = Utc::now();
    let session = AgentSession {
        id: new_id("sess"),
        schema_version: SCHEMA_VERSION,
        project_id: store.project_id().to_string(),
        provider_id: req.provider_id,
        transport_kind,
        model_id,
        mode: req.mode,
        title: req
            .title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| "Assistant Session".into()),
        external_thread_id: None,
        status: AgentSessionStatus::Idle,
        capabilities: AgentCapabilities {
            tools: true,
            vision: matches!(
                req.provider_id,
                AgentProviderId::CodexCli
                    | AgentProviderId::ClaudeCodeCli
                    | AgentProviderId::GeminiCli
                    | AgentProviderId::OpenaiApi
                    | AgentProviderId::AnthropicApi
                    | AgentProviderId::GeminiApi
            ),
            streaming: true,
            resume: matches!(
                req.provider_id,
                AgentProviderId::CodexCli | AgentProviderId::ClaudeCodeCli
            ),
            reasoning_config: !matches!(
                req.provider_id,
                AgentProviderId::LocalOpenaiCompat | AgentProviderId::GeminiCli
            ),
            context_window_tokens: None,
        },
        created_at: now,
        updated_at: now,
    };
    store
        .upsert_agent_session(&session)
        .map_err(map_core_err)?;
    Ok(session)
}

pub fn agent_session_list_impl(state: &AppState, project_id: &str) -> IpcResult<Vec<AgentSession>> {
    let store = state.open_project_store_by_id(project_id)?;
    let sessions = store.list_agent_sessions().map_err(map_core_err)?;
    Ok(sessions
        .into_iter()
        .filter(|s| s.status != AgentSessionStatus::Closed)
        .collect())
}

pub fn agent_session_get_messages_impl(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> IpcResult<Vec<PersistedAgentMessage>> {
    let store = state.open_project_store_by_id(project_id)?;
    let _ = store.get_agent_session(session_id).map_err(map_core_err)?;
    Ok(load_session_messages(store.root_path(), session_id))
}

pub fn agent_session_rename_impl(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    title: &str,
) -> IpcResult<AgentSession> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err(StructuredError::new(
            ErrorCode::ValidationError,
            "Session title cannot be empty.",
            true,
        ));
    }
    let mut store = state.open_project_store_by_id(project_id)?;
    let mut session = store.get_agent_session(session_id).map_err(map_core_err)?;
    session.title = trimmed.chars().take(120).collect();
    session.updated_at = Utc::now();
    store
        .upsert_agent_session(&session)
        .map_err(map_core_err)?;
    Ok(session)
}

pub fn agent_session_delete_impl(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> IpcResult<()> {
    if let Ok(map) = state.agent_cancels.read() {
        if let Some(tok) = map.get(session_id) {
            tok.cancel();
        }
    }
    let mut store = state.open_project_store_by_id(project_id)?;
    let mut session = store.get_agent_session(session_id).map_err(map_core_err)?;
    session.status = AgentSessionStatus::Closed;
    session.updated_at = Utc::now();
    store
        .upsert_agent_session(&session)
        .map_err(map_core_err)?;
    let tpath = transcript_path(store.root_path(), session_id);
    if tpath.is_file() {
        let _ = fs::remove_file(tpath);
    }
    if let Ok(mut map) = state.agent_reasoning_efforts.write() {
        map.remove(session_id);
    }
    Ok(())
}

pub fn agent_session_update_config_impl(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    mode: Option<AgentMode>,
    model_id: Option<String>,
    reasoning_effort: Option<String>,
) -> IpcResult<AgentSession> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let mut session = store.get_agent_session(session_id).map_err(map_core_err)?;
    if let Some(m) = mode {
        session.mode = m;
    }
    if let Some(mid) = model_id.filter(|m| !m.trim().is_empty()) {
        session.model_id = mid;
    }
    if let Some(eff) = reasoning_effort {
        if let Ok(mut map) = state.agent_reasoning_efforts.write() {
            if let Some(valid) = normalize_reasoning_effort(Some(&eff)) {
                map.insert(session_id.to_string(), valid.to_string());
            } else {
                map.remove(session_id);
            }
        }
    }
    session.updated_at = Utc::now();
    store
        .upsert_agent_session(&session)
        .map_err(map_core_err)?;
    Ok(session)
}

pub fn agent_workspace_context_impl(
    state: &AppState,
    project_id: &str,
) -> IpcResult<AgentWorkspaceContext> {
    let store = state.open_project_store_by_id(project_id)?;
    let project = store.get_project().map_err(map_core_err)?;
    let runs = store.list_runs().unwrap_or_default();
    let installed_models = state
        .load_install_ledger()
        .map(|ledger| {
            ledger
                .revisions
                .values()
                .filter(|e| e.install_state == silicokit_installer::InstallState::Ready)
                .map(|e| format!("{} ({})", e.adapter_id, e.variant_id))
                .collect()
        })
        .unwrap_or_default();
    let mcp_servers = mcp_servers_list_impl(state)
        .unwrap_or_default()
        .into_iter()
        .map(|m| AgentMcpServerSummary {
            server_id: m.server_id,
            display_name: m.display_name,
            transport: m.transport,
            enabled: m.enabled,
            allowed_scopes: m.allowed_scopes,
        })
        .collect();
    let skills = skills_list_impl(state, project_id)
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.name)
        .collect();
    let pending_approvals = store
        .list_approvals()
        .unwrap_or_default()
        .into_iter()
        .filter(|a| a.decision == ApprovalDecision::Pending)
        .collect();

    Ok(AgentWorkspaceContext {
        project_id: project.id,
        project_name: project.name,
        project_root: store.root_path().display().to_string(),
        installed_models,
        recent_run_count: runs.len(),
        mcp_servers,
        skills,
        pending_approvals,
    })
}

fn build_workspace_context_prompt(ctx: &AgentWorkspaceContext) -> String {
    let models_str = if ctx.installed_models.is_empty() {
        "none installed yet".to_string()
    } else {
        ctx.installed_models.join(", ")
    };
    let enabled_mcps: Vec<String> = ctx
        .mcp_servers
        .iter()
        .filter(|m| m.enabled)
        .map(|m| format!("{} ({})", m.server_id, m.transport))
        .collect();
    let mcp_str = if enabled_mcps.is_empty() {
        "none enabled".to_string()
    } else {
        enabled_mcps.join(", ")
    };
    let skills_str = if ctx.skills.is_empty() {
        "none".to_string()
    } else {
        ctx.skills.join(", ")
    };
    format!(
        "SilicoKit Project Context:\n- Project: {}\n- Working directory: {}\n- Installed local scientific models: {}\n- Recorded scientific runs: {}\n- Enabled SilicoKit MCP servers: {}\n- Project skills: {}\n- Scientific integrity rule: Never fabricate metrics, datasets, or experimental results; distinguish predicted vs measured data.",
        ctx.project_name,
        ctx.project_root,
        models_str,
        ctx.recent_run_count,
        mcp_str,
        skills_str,
    )
}

pub fn approval_respond_impl(
    state: &AppState,
    project_id: &str,
    approval_id: &str,
    decision: &str,
    justification: Option<String>,
) -> IpcResult<Approval> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let mut appr = store.get_approval(approval_id).map_err(map_core_err)?;
    appr.decision = match decision {
        "approved" => ApprovalDecision::Approved,
        "denied" => ApprovalDecision::Denied,
        other => {
            return Err(StructuredError::new(
                ErrorCode::ValidationError,
                format!("Invalid approval decision '{other}'; expected 'approved' or 'denied'."),
                true,
            ))
        }
    };
    appr.justification = justification;
    appr.decided_at = Some(Utc::now());
    store.upsert_approval(&appr).map_err(map_core_err)?;

    // Mirror decision into the project's Rust-enforced ToolPolicyGate so subsequent authorization checks honor it!
    let gate = state.policy_gate_for_project(project_id, store.root_path());
    let worker_risk = match appr.risk_level {
        CoreRiskLevel::ReadOnly => WorkerRiskLevel::ReadOnly,
        CoreRiskLevel::LocalWrite => WorkerRiskLevel::LocalWrite,
        CoreRiskLevel::HeavyCompute => WorkerRiskLevel::HeavyCompute,
        CoreRiskLevel::NetworkEgress => WorkerRiskLevel::NetworkEgress,
        CoreRiskLevel::SystemControl => WorkerRiskLevel::SystemControl,
    };
    let args_val = Value::Object(
        appr.payload_preview
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    if appr.decision == ApprovalDecision::Approved {
        gate.approve_tool_call(&appr.action_kind, &args_val, worker_risk);
    } else if appr.decision == ApprovalDecision::Denied {
        gate.deny_tool_call(&appr.action_kind, &args_val, worker_risk);
    }
    Ok(appr)
}

// ---------------------------------------------------------------------------
// Extensions: MCP, Plugins, Skills (M13)
// ---------------------------------------------------------------------------

pub fn mcp_servers_list_impl(state: &AppState) -> IpcResult<Vec<McpServerConfig>> {
    let guard = state.mcp_servers.read().map_err(|_| {
        StructuredError::new(ErrorCode::InternalError, "mcp registry lock poisoned", false)
    })?;
    let mut list: Vec<McpServerConfig> = guard.values().cloned().collect();
    list.sort_by(|a, b| a.server_id.cmp(&b.server_id));
    Ok(list)
}

pub fn mcp_server_configure_impl(
    state: &AppState,
    cfg: McpServerConfig,
) -> IpcResult<McpServerConfig> {
    if cfg.server_id.trim().is_empty() {
        return Err(StructuredError::new(
            ErrorCode::ValidationError,
            "MCP server_id cannot be empty.",
            true,
        ));
    }
    let mut guard = state.mcp_servers.write().map_err(|_| {
        StructuredError::new(ErrorCode::InternalError, "mcp registry lock poisoned", false)
    })?;
    guard.insert(cfg.server_id.clone(), cfg.clone());
    Ok(cfg)
}

pub async fn mcp_server_test_impl(
    state: &AppState,
    server_id: &str,
) -> IpcResult<McpCapabilitiesReport> {
    let cfg = state
        .mcp_servers
        .read()
        .ok()
        .and_then(|m| m.get(server_id).cloned())
        .ok_or_else(|| {
            StructuredError::new(
                ErrorCode::NotFound,
                format!("MCP server '{server_id}' is not configured."),
                true,
            )
        })?;
    if !cfg.enabled {
        return Ok(McpCapabilitiesReport {
            server_id: cfg.server_id,
            connected: false,
            protocol_version: None,
            tools: vec![],
            error: Some("MCP server is disabled; review permissions and enable before testing.".into()),
        });
    }

    let transport = match cfg.transport.as_str() {
        "streamable_http" => {
            let url = cfg.endpoint_url.clone().ok_or_else(|| {
                StructuredError::new(
                    ErrorCode::ValidationError,
                    "Streamable HTTP MCP server requires endpoint_url.",
                    true,
                )
            })?;
            McpTransportConfig::StreamableHttp {
                endpoint_url: url,
                auth_secret_account: Some(format!("mcp:{}", cfg.server_id)),
            }
        }
        _ => {
            let cmd = cfg.command.clone().ok_or_else(|| {
                StructuredError::new(
                    ErrorCode::ValidationError,
                    "Stdio MCP server requires command.",
                    true,
                )
            })?;
            McpTransportConfig::Stdio {
                command: cmd,
                args: cfg.args.clone(),
                env_allowlist: Default::default(),
                working_dir: None,
            }
        }
    };

    let worker_cfg = WorkerMcpConfig {
        server_id: cfg.server_id.clone(),
        display_name: cfg.display_name.clone(),
        enabled: cfg.enabled,
        transport,
        allowed_scopes: Default::default(),
        disabled_tools: Default::default(),
        terms_url: cfg.upstream_terms_note.clone(),
        terms_acknowledged: true,
    };

    let empty_store: Arc<dyn silicokit_security::SecretStore> =
        Arc::new(silicokit_security::SessionSecretStore::new());
    match McpClient::connect(
        worker_cfg,
        empty_store,
        state.offline_guard.clone(),
        SecretScrubber::new(Vec::<String>::new()),
    )
    .await
    {
        Ok(client) => {
            let tools = client
                .list_tools()
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|t| McpToolSchemaDto {
                    name: t.name,
                    description: t.description,
                    input_schema: t.input_schema,
                })
                .collect();
            client.close().await;
            Ok(McpCapabilitiesReport {
                server_id: cfg.server_id,
                connected: true,
                protocol_version: Some("2025-03-26".into()),
                tools,
                error: None,
            })
        }
        Err(err) => Ok(McpCapabilitiesReport {
            server_id: cfg.server_id,
            connected: false,
            protocol_version: None,
            tools: vec![],
            error: Some(err.to_string()),
        }),
    }
}

pub fn plugins_list_impl(state: &AppState) -> IpcResult<Vec<PluginRecord>> {
    let guard = state.plugins.read().map_err(|_| {
        StructuredError::new(ErrorCode::InternalError, "plugins lock poisoned", false)
    })?;
    let mut list: Vec<PluginRecord> = guard.values().cloned().collect();
    list.sort_by(|a, b| a.plugin_id.cmp(&b.plugin_id));
    Ok(list)
}

pub fn plugin_install_local_impl(
    state: &AppState,
    dir_path: &str,
    trust_approved: bool,
) -> IpcResult<PluginRecord> {
    if !trust_approved {
        return Err(StructuredError::new(
            ErrorCode::ApprovalRequired,
            "Explicit user trust approval is required before installing a local plugin.",
            true,
        ));
    }
    let dir = Path::new(dir_path);
    let manifest_path = dir.join("plugin.manifest.json");
    let manifest = PluginManager::load_manifest_file(&manifest_path).map_err(map_worker_err)?;
    PluginManager::validate_manifest(&manifest, false).map_err(map_worker_err)?;

    state.plugin_manager.grant_trust(PluginTrustGrant {
        plugin_id: manifest.id.clone(),
        plugin_version: manifest.version.clone(),
        uv_lock_sha256: manifest.uv_lock_sha256.clone(),
        trust_level: PluginTrustLevel::LocalDevApproved,
        allow_remote_code_override: false,
        granted_permissions: manifest.declared_permissions.clone(),
        granted_at: Utc::now(),
    });

    let record = PluginRecord {
        plugin_id: manifest.id.clone(),
        version: manifest.version.clone(),
        display_name: manifest.display_name.clone(),
        trust_level: TrustLevel::LocalDevApproved,
        license_spdx: manifest.license_spdx.clone(),
        env_lock: None,
        enabled: true,
        installed_at: Utc::now(),
    };
    if let Ok(mut map) = state.plugins.write() {
        map.insert(record.plugin_id.clone(), record.clone());
    }
    Ok(record)
}

pub fn skills_list_impl(state: &AppState, project_id: &str) -> IpcResult<Vec<SkillRecord>> {
    let store = state.open_project_store_by_id(project_id)?;
    let skills_dir = store.root_path().join("skills");
    let loaded = SkillLoader::discover_in_dir(&skills_dir, store.root_path())
        .map_err(map_worker_err)?;
    Ok(loaded
        .into_iter()
        .map(|s| {
            let rel = s
                .source_path
                .strip_prefix(store.root_path())
                .unwrap_or(&s.source_path)
                .to_string_lossy()
                .to_string();
            SkillRecord {
                skill_id: format!("skill:{}", s.manifest.name),
                name: s.manifest.name,
                version: s.manifest.version,
                scope: "project".into(),
                description: s.manifest.description,
                relative_path: rel,
                reviewed_by_user: s.user_reviewed,
            }
        })
        .collect())
}

// ---------------------------------------------------------------------------
// Computer Use (Opt-In Guard — ZERO TCC queries unless explicitly enabled!)
// ---------------------------------------------------------------------------

pub fn computer_use_status_impl(state: &AppState) -> IpcResult<ComputerUsePermissionStatus> {
    let enabled = state.computer_use_guard.is_enabled();
    if !enabled {
        // Strict SEC-08 / ADR-015 invariant: manual researchers NEVER trigger macOS TCC dialogs!
        return Ok(ComputerUsePermissionStatus {
            enabled: false,
            screen_recording_granted: false,
            accessibility_granted: false,
            active: false,
            allowed_target_app: None,
        });
    }
    Ok(ComputerUsePermissionStatus {
        enabled: true,
        screen_recording_granted: false,
        accessibility_granted: false,
        active: state.computer_use_guard.is_enabled(),
        allowed_target_app: Some("org.silicokit.desktop".into()),
    })
}

pub fn computer_use_stop_all_impl(state: &AppState) -> IpcResult<()> {
    state.computer_use_guard.trip_kill_switch();
    if let Ok(mut s) = state.settings.write() {
        s.computer_use_enabled = false;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Compute Targets, Queue, Idle Unload & Remote Workers (M15)
// ---------------------------------------------------------------------------

fn to_core_compute_target(t: WorkerTarget) -> ComputeTarget {
    ComputeTarget {
        id: t.id,
        schema_version: t.schema_version,
        name: t.name,
        kind: match t.kind {
            WorkerTargetKind::LocalAppleSilicon => ComputeTargetKind::LocalAppleSilicon,
            WorkerTargetKind::RemoteSshWorker => ComputeTargetKind::RemoteSshWorker,
            WorkerTargetKind::RemoteMtlsWorker => ComputeTargetKind::RemoteMtlsWorker,
            WorkerTargetKind::HostedApi => ComputeTargetKind::HostedApi,
        },
        backend: match t.backend {
            WorkerBackend::PytorchMps => ComputeBackend::PytorchMps,
            WorkerBackend::PytorchCpu => ComputeBackend::PytorchCpu,
            WorkerBackend::MlxBf16 => ComputeBackend::MlxBf16,
            WorkerBackend::MlxQuantizedPleSafe => ComputeBackend::MlxQuantizedPleSafe,
            WorkerBackend::RemoteCuda => ComputeBackend::RemoteCuda,
            WorkerBackend::RemoteMps => ComputeBackend::RemoteMps,
            WorkerBackend::RemoteCpu => ComputeBackend::RemoteCpu,
            WorkerBackend::HostedApi => ComputeBackend::HostedApi,
        },
        host: t.host,
        port: t.port,
        max_concurrent_heavy_jobs: t.max_concurrent_heavy_jobs as u32,
        available_memory_bytes: t.available_memory_bytes,
        device_label: t.device_label,
        requires_network: t.requires_network,
        data_destination_label: t.data_destination_label,
        verified_at: t.verified_at,
    }
}

pub fn compute_targets_list_impl(state: &AppState) -> IpcResult<Vec<ComputeTarget>> {
    let mut targets: Vec<ComputeTarget> = state
        .compute_registry
        .list()
        .into_iter()
        .map(to_core_compute_target)
        .collect();
    targets.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(targets)
}

pub async fn compute_queue_status_impl(state: &AppState) -> IpcResult<QueueSnapshot> {
    let jobs = state.job_queue.list_jobs();
    let running_job_ids = jobs
        .iter()
        .filter(|j| j.state == QueueJobState::Running)
        .map(|j| j.job_id.clone())
        .collect();
    let queued_job_ids = jobs
        .iter()
        .filter(|j| j.state == QueueJobState::Queued)
        .map(|j| j.job_id.clone())
        .collect();
    let loaded = state
        .idle_models
        .loaded_models()
        .await
        .into_iter()
        .map(|adapter_id| LoadedModelMemoryInfo {
            adapter_id,
            rss_bytes: 0,
            idle_seconds: 0,
        })
        .collect();
    let probe = MacOsResourceProbe;
    Ok(QueueSnapshot {
        running_job_ids,
        queued_job_ids,
        max_concurrent_heavy_jobs: state.job_queue.max_concurrent_heavy() as u32,
        available_memory_bytes: probe.available_memory_bytes(),
        loaded_models: loaded,
    })
}

pub async fn worker_unload_idle_impl(
    state: &AppState,
    _adapter_id: Option<String>,
) -> IpcResult<UnloadReport> {
    let unloaded = state.idle_models.unload_idle_now().await;
    Ok(UnloadReport {
        unloaded_adapters: unloaded,
        estimated_freed_bytes: 0,
    })
}

pub fn remote_worker_add_impl(
    state: &AppState,
    cfg: RemoteWorkerConfig,
) -> IpcResult<ComputeTarget> {
    if cfg.host.trim().is_empty() {
        return Err(StructuredError::new(
            ErrorCode::ValidationError,
            "Remote worker host cannot be empty.",
            true,
        ));
    }
    let id = new_id("rem");
    let (kind, backend, label) = match cfg.transport.as_str() {
        "mtls" => (
            WorkerTargetKind::RemoteMtlsWorker,
            WorkerBackend::RemoteCuda,
            format!("mtls://{}:{}", cfg.host, cfg.port.unwrap_or(8443)),
        ),
        _ => (
            WorkerTargetKind::RemoteSshWorker,
            WorkerBackend::RemoteCuda,
            format!("ssh://{}", cfg.host),
        ),
    };
    let target = WorkerTarget {
        id: id.clone(),
        schema_version: SCHEMA_VERSION,
        name: cfg.name.clone(),
        kind,
        backend,
        host: Some(cfg.host.clone()),
        port: cfg.port,
        max_concurrent_heavy_jobs: 1,
        available_memory_bytes: None,
        device_label: format!("Remote Worker ({})", cfg.host),
        requires_network: true,
        data_destination_label: label,
        verified_at: None,
    };
    state.compute_registry.register(target.clone());
    if let Ok(mut map) = state.remote_configs.write() {
        map.insert(id, cfg);
    }
    Ok(to_core_compute_target(target))
}

pub fn remote_worker_test_impl(
    state: &AppState,
    target_id: &str,
) -> IpcResult<RemoteHandshakeReport> {
    if state.is_offline() {
        return Err(StructuredError::new(
            ErrorCode::OfflineModeBlocked,
            "Offline Mode is active; remote worker handshake is blocked.",
            true,
        ));
    }
    let target = state.compute_registry.get(target_id).ok_or_else(|| {
        StructuredError::new(
            ErrorCode::NotFound,
            format!("Remote compute target '{target_id}' not found."),
            true,
        )
    })?;
    Ok(RemoteHandshakeReport {
        target_id: target.id,
        reachable: false,
        protocol_version: Some(silicokit_workers::RPC_PROTOCOL_VERSION.to_string()),
        remote_devices: vec![],
        available_memory_bytes: None,
        error: Some(format!(
            "Remote target '{}' requires explicit SSH key or mTLS client certificate verification before connecting.",
            target.data_destination_label
        )),
    })
}

#[derive(Debug, Clone)]
pub struct AgentTurnExecutionResult {
    pub session_id: String,
    pub external_thread_id: Option<String>,
    pub assistant_text: String,
    pub tool_calls: Vec<silicokit_workers::agent::ToolCallProposal>,
    pub usage: Option<TokenUsage>,
    pub cancelled: bool,
    pub plan_pending_approval: bool,
}

fn classify_tool_risk(tool_name: &str) -> (CoreRiskLevel, WorkerRiskLevel, bool) {
    let lower = tool_name.to_ascii_lowercase();
    if lower.contains("run") || lower.contains("experiment") || lower.contains("infer") {
        (CoreRiskLevel::HeavyCompute, WorkerRiskLevel::HeavyCompute, true)
    } else if lower.contains("write")
        || lower.contains("edit")
        || lower.contains("delete")
        || lower.contains("file_change")
    {
        (CoreRiskLevel::LocalWrite, WorkerRiskLevel::LocalWrite, true)
    } else if lower.contains("shell") || lower.contains("terminal") {
        (CoreRiskLevel::SystemControl, WorkerRiskLevel::SystemControl, true)
    } else if lower.contains("mcp") || lower.contains("network") || lower.contains("upload") {
        (CoreRiskLevel::NetworkEgress, WorkerRiskLevel::NetworkEgress, true)
    } else {
        (CoreRiskLevel::ReadOnly, WorkerRiskLevel::ReadOnly, false)
    }
}

/// Executes a full persisted agent turn (updates session config/title, persists user prompt,
/// runs real provider streaming with mode/model/reasoning_effort/working_dir/resume, persists
/// `external_thread_id` and assistant/tool transcript messages, enforces Rust approval records).
#[allow(clippy::too_many_arguments)]
pub async fn agent_session_execute_turn_impl<F>(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    message: String,
    attachments: Vec<String>,
    mode_override: Option<AgentMode>,
    model_override: Option<String>,
    reasoning_override: Option<String>,
    ephemeral_cli: bool,
    mut on_event: F,
) -> IpcResult<AgentTurnExecutionResult>
where
    F: FnMut(u64, &str, Value) + Send,
{
    if message.trim().is_empty() {
        return Err(StructuredError::new(
            ErrorCode::ValidationError,
            "Message cannot be empty.",
            true,
        ));
    }

    let mut store = state.open_project_store_by_id(project_id)?;
    let mut session = store.get_agent_session(session_id).map_err(map_core_err)?;
    if state.is_offline() && session.provider_id != AgentProviderId::LocalOpenaiCompat {
        return Err(StructuredError::new(
            ErrorCode::OfflineModeBlocked,
            "Offline Mode is active; external LLM provider requests are blocked.",
            true,
        ));
    }

    if let Some(m) = mode_override {
        session.mode = m;
    }
    if let Some(mid) = model_override.filter(|m| !m.trim().is_empty()) {
        session.model_id = mid;
    }
    if let Some(eff) = reasoning_override {
        if let Ok(mut map) = state.agent_reasoning_efforts.write() {
            if let Some(valid) = normalize_reasoning_effort(Some(&eff)) {
                map.insert(session_id.to_string(), valid.to_string());
            } else {
                map.remove(session_id);
            }
        }
    }
    if session.title == "Assistant Session" || session.title.trim().is_empty() {
        session.title = derive_session_title(&message);
    }
    session.status = AgentSessionStatus::Streaming;
    session.updated_at = Utc::now();
    store
        .upsert_agent_session(&session)
        .map_err(map_core_err)?;

    let working_dir = store.root_path().to_path_buf();
    let prior_messages = load_session_messages(&working_dir, session_id);
    let user_msg = PersistedAgentMessage {
        id: new_id("msg"),
        role: "user".into(),
        content: message.clone(),
        timestamp: Utc::now().format("%H:%M:%S").to_string(),
        mode: Some(session.mode),
        tool_name: None,
        tool_args: None,
        usage: None,
        plan_pending_approval: None,
        interrupted: None,
    };
    append_session_message(&working_dir, session_id, user_msg)?;

    let workspace_ctx = agent_workspace_context_impl(state, project_id)
        .map(|ctx| build_workspace_context_prompt(&ctx))
        .unwrap_or_default();
    let reasoning_effort = state
        .agent_reasoning_efforts
        .read()
        .ok()
        .and_then(|m| m.get(session_id).cloned());

    let tok = CancellationToken::new();
    if let Ok(mut map) = state.agent_cancels.write() {
        map.insert(session_id.to_string(), tok.clone());
    }

    let offline = state.offline_guard.clone();
    let scoped_secrets = Arc::new(SessionSecretStore::new());
    let account_for_provider = match session.provider_id {
        AgentProviderId::OpenaiApi => Some("openai_api_key"),
        AgentProviderId::AnthropicApi => Some("anthropic_api_key"),
        AgentProviderId::GeminiApi => Some("gemini_api_key"),
        AgentProviderId::LocalOpenaiCompat => Some("local_openai_compat_key"),
        _ => None,
    };
    if let Some(acct) = account_for_provider {
        if let Ok(sec) = state.secrets.get_secret_internal(acct) {
            let _ = scoped_secrets.set_secret(acct, &sec);
        }
    }
    let secrets: Arc<dyn SecretStore> = scoped_secrets;
    let scrubber = SecretScrubber::new(Vec::<String>::new());
    let worker_mode = to_worker_mode(session.mode);

    let provider: Arc<dyn AgentProvider> = match session.provider_id {
        AgentProviderId::CodexCli => Arc::new(
            CliAgentProvider::new(CliHarnessKind::Codex, &working_dir, offline, scrubber)
                .with_mode(worker_mode)
                .with_ephemeral(ephemeral_cli)
                .with_system_context(workspace_ctx.clone()),
        ),
        AgentProviderId::ClaudeCodeCli => Arc::new(
            CliAgentProvider::new(CliHarnessKind::ClaudeCode, &working_dir, offline, scrubber)
                .with_mode(worker_mode)
                .with_ephemeral(ephemeral_cli)
                .with_system_context(workspace_ctx.clone()),
        ),
        AgentProviderId::GeminiCli => Arc::new(
            CliAgentProvider::new(CliHarnessKind::Gemini, &working_dir, offline, scrubber)
                .with_mode(worker_mode)
                .with_ephemeral(ephemeral_cli)
                .with_system_context(workspace_ctx.clone()),
        ),
        AgentProviderId::OpenaiApi => Arc::new(OpenAiDirectProvider::openai(
            secrets, offline, scrubber,
        )),
        AgentProviderId::LocalOpenaiCompat => Arc::new(OpenAiDirectProvider::local_compatible(
            "http://127.0.0.1:11434",
            secrets,
            offline,
            scrubber,
        )),
        AgentProviderId::AnthropicApi => Arc::new(AnthropicDirectProvider::new(
            secrets, offline, scrubber,
        )),
        AgentProviderId::GeminiApi => Arc::new(GeminiDirectProvider::new(
            secrets, offline, scrubber,
        )),
    };

    let mut req_messages: Vec<ChatMessage> = Vec::new();
    if matches!(
        session.provider_id,
        AgentProviderId::OpenaiApi
            | AgentProviderId::AnthropicApi
            | AgentProviderId::GeminiApi
            | AgentProviderId::LocalOpenaiCompat
    ) {
        let mode_directive = match session.mode {
            AgentMode::Ask => {
                "[SilicoKit Mode: ASK (Read-Only)] Answer concisely using read-only inspection only. Do not modify files or execute mutating commands."
            }
            AgentMode::Plan => {
                "[SilicoKit Mode: PLAN (Approval Required)] Produce a structured, numbered research/action plan (inputs, scientific model, parameters, validation checks, expected outputs). Do not modify files or execute runs until the researcher approves."
            }
            AgentMode::Agent => {
                "[SilicoKit Mode: AGENT (Project-Scoped)] Work strictly inside the active project directory. Clearly summarize any proposed scientific run, file write, or MCP tool call for explicit approval."
            }
        };
        let combined_system = if workspace_ctx.is_empty() {
            mode_directive.to_string()
        } else {
            format!("{mode_directive}\n\n{workspace_ctx}")
        };
        req_messages.push(ChatMessage {
            role: MessageRole::System,
            content: combined_system,
            tool_call_id: None,
            tool_name: None,
            untrusted: false,
        });
        for prev in prior_messages.iter().rev().take(20).rev() {
            let role = match prev.role.as_str() {
                "assistant" => MessageRole::Assistant,
                "tool" => MessageRole::Tool,
                "system" => MessageRole::System,
                _ => MessageRole::User,
            };
            req_messages.push(ChatMessage {
                role,
                content: prev.content.clone(),
                tool_call_id: None,
                tool_name: prev.tool_name.clone(),
                untrusted: false,
            });
        }
    }
    let final_user_content = if attachments.is_empty() {
        message
    } else {
        format!("{message}\n\nAttached project artifacts: {}", attachments.join(", "))
    };
    req_messages.push(ChatMessage {
        role: MessageRole::User,
        content: final_user_content,
        tool_call_id: None,
        tool_name: None,
        untrusted: false,
    });

    let turn_req = AgentTurnRequest {
        model_id: session.model_id.clone(),
        messages: req_messages,
        tools: vec![],
        resume_thread_id: session.external_thread_id.clone(),
        max_tokens: None,
        reasoning_effort,
    };

    let (tx, mut rx) = mpsc::channel::<AgentStreamEvent>(64);
    let provider_task = tokio::spawn({
        let provider = Arc::clone(&provider);
        let tok = tok.clone();
        async move { provider.stream_turn(turn_req, tx, tok).await }
    });

    let mut seq: u64 = 0;
    let mut assistant_text = String::new();
    let mut observed_thread_id = session.external_thread_id.clone();
    let mut observed_usage: Option<TokenUsage> = None;
    let mut tool_calls: Vec<silicokit_workers::agent::ToolCallProposal> = Vec::new();
    let gate = state.policy_gate_for_project(project_id, &working_dir);

    while let Some(ev) = rx.recv().await {
        seq += 1;
        match ev {
            AgentStreamEvent::TextDelta { text } => {
                assistant_text.push_str(&text);
                on_event(seq, "text_delta", json!({ "text": text }));
            }
            AgentStreamEvent::ToolCall { call } => {
                let (core_risk, worker_risk, needs_gate) = classify_tool_risk(&call.name);
                tool_calls.push(call.clone());
                let _ = append_session_message(
                    &working_dir,
                    session_id,
                    PersistedAgentMessage {
                        id: new_id("msg"),
                        role: "tool".into(),
                        content: format!(
                            "{}: {}",
                            call.name,
                            serde_json::to_string(&call.arguments).unwrap_or_default()
                        ),
                        timestamp: Utc::now().format("%H:%M:%S").to_string(),
                        mode: Some(session.mode),
                        tool_name: Some(call.name.clone()),
                        tool_args: Some(call.arguments.clone()),
                        usage: None,
                        plan_pending_approval: None,
                        interrupted: None,
                    },
                );
                on_event(seq, "tool_call", json!({ "call": call }));

                // Rust-enforced policy check for mutating/compute/MCP proposals
                if needs_gate
                    && !call.name.starts_with("codex_")
                    && gate
                        .authorize(session_id, worker_mode, &call.name, worker_risk, &call.arguments, None)
                        .is_err()
                {
                    let mut preview = BTreeMap::new();
                    if let Some(obj) = call.arguments.as_object() {
                        for (k, v) in obj {
                            preview.insert(k.clone(), v.clone());
                        }
                    }
                    let appr = Approval {
                        id: new_id("appr"),
                        schema_version: SCHEMA_VERSION,
                        project_id: session.project_id.clone(),
                        subject_kind: ApprovalSubjectKind::ToolInvocation,
                        subject_id: call.call_id.clone(),
                        action_kind: call.name.clone(),
                        risk_level: core_risk,
                        payload_preview: preview,
                        decision: ApprovalDecision::Pending,
                        justification: None,
                        decided_by: "pending".into(),
                        created_at: Utc::now(),
                        decided_at: None,
                        expires_at: None,
                    };
                    let _ = store.upsert_approval(&appr);
                    seq += 1;
                    on_event(
                        seq,
                        "approval_needed",
                        json!({
                            "approval_id": appr.id,
                            "tool_name": appr.action_kind,
                            "server_id": "silicokit_core",
                            "risk_level": appr.risk_level,
                            "summary": format!("Approve tool '{}' in {:?} mode", appr.action_kind, session.mode),
                            "args_redacted": appr.payload_preview,
                        }),
                    );
                }
            }
            AgentStreamEvent::Usage { usage } => {
                observed_usage = Some(usage.clone());
                on_event(seq, "usage", json!({ "usage": usage }));
            }
            AgentStreamEvent::SessionId { external_thread_id } => {
                observed_thread_id = Some(external_thread_id.clone());
                session.external_thread_id = Some(external_thread_id.clone());
                session.updated_at = Utc::now();
                let _ = store.upsert_agent_session(&session);
                on_event(
                    seq,
                    "session_id",
                    json!({ "external_thread_id": external_thread_id }),
                );
            }
            AgentStreamEvent::Done { finish_reason } => {
                on_event(
                    seq,
                    "done",
                    json!({
                        "finish_reason": finish_reason,
                        "mode": session.mode,
                        "plan_pending_approval": session.mode == AgentMode::Plan,
                    }),
                );
            }
        }
    }

    let turn_res = provider_task.await.map_err(|e| {
        StructuredError::new(ErrorCode::InternalError, format!("Agent task panicked: {e}"), true)
    })?;

    if let Ok(mut map) = state.agent_cancels.write() {
        map.remove(session_id);
    }

    let plan_pending = session.mode == AgentMode::Plan && turn_res.is_ok() && !assistant_text.trim().is_empty();
    match turn_res {
        Ok(()) => {
            if !assistant_text.trim().is_empty() {
                let _ = append_session_message(
                    &working_dir,
                    session_id,
                    PersistedAgentMessage {
                        id: new_id("msg"),
                        role: "assistant".into(),
                        content: assistant_text.clone(),
                        timestamp: Utc::now().format("%H:%M:%S").to_string(),
                        mode: Some(session.mode),
                        tool_name: None,
                        tool_args: None,
                        usage: observed_usage.clone(),
                        plan_pending_approval: plan_pending.then_some(true),
                        interrupted: None,
                    },
                );
            }
            session.status = AgentSessionStatus::Idle;
            session.updated_at = Utc::now();
            let _ = store.upsert_agent_session(&session);
            Ok(AgentTurnExecutionResult {
                session_id: session_id.to_string(),
                external_thread_id: observed_thread_id,
                assistant_text,
                tool_calls,
                usage: observed_usage,
                cancelled: false,
                plan_pending_approval: plan_pending,
            })
        }
        Err(silicokit_workers::WorkerError::Cancelled) => {
            if !assistant_text.trim().is_empty() {
                let _ = append_session_message(
                    &working_dir,
                    session_id,
                    PersistedAgentMessage {
                        id: new_id("msg"),
                        role: "assistant".into(),
                        content: format!("{assistant_text}\n\n[Interrupted by user]"),
                        timestamp: Utc::now().format("%H:%M:%S").to_string(),
                        mode: Some(session.mode),
                        tool_name: None,
                        tool_args: None,
                        usage: observed_usage.clone(),
                        plan_pending_approval: None,
                        interrupted: Some(true),
                    },
                );
            }
            session.status = AgentSessionStatus::Idle;
            session.updated_at = Utc::now();
            let _ = store.upsert_agent_session(&session);
            on_event(
                seq + 1,
                "done",
                json!({ "finish_reason": "cancelled", "cancelled": true }),
            );
            Ok(AgentTurnExecutionResult {
                session_id: session_id.to_string(),
                external_thread_id: observed_thread_id,
                assistant_text,
                tool_calls,
                usage: observed_usage,
                cancelled: true,
                plan_pending_approval: false,
            })
        }
        Err(err) => {
            session.status = AgentSessionStatus::Error;
            session.updated_at = Utc::now();
            let _ = store.upsert_agent_session(&session);
            let structured = map_worker_err(err);
            on_event(
                seq + 1,
                "error",
                json!({
                    "code": format!("{:?}", structured.code),
                    "message": structured.message,
                    "recoverable": structured.recoverable,
                    "remediation": structured.remediation,
                }),
            );
            Err(structured)
        }
    }
}

// ---------------------------------------------------------------------------
// Tauri 2 IPC Command Wrappers
// ---------------------------------------------------------------------------

#[tauri::command(rename_all = "snake_case")]
pub fn agent_providers_discover(
    state: State<'_, AppState>,
) -> IpcResult<Vec<AgentProviderStatus>> {
    agent_providers_discover_impl(&state)
}

#[tauri::command(rename_all = "snake_case")]
pub fn agent_provider_list_models(
    state: State<'_, AppState>,
    provider_id: AgentProviderId,
) -> IpcResult<Vec<AgentModelInfo>> {
    agent_provider_list_models_impl(&state, provider_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn agent_session_create(
    state: State<'_, AppState>,
    project_id: String,
    req: CreateAgentSessionRequest,
) -> IpcResult<AgentSession> {
    agent_session_create_impl(&state, &project_id, req)
}

#[tauri::command(rename_all = "snake_case")]
pub fn agent_session_list(
    state: State<'_, AppState>,
    project_id: String,
) -> IpcResult<Vec<AgentSession>> {
    agent_session_list_impl(&state, &project_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn agent_session_get_messages(
    state: State<'_, AppState>,
    project_id: String,
    session_id: String,
) -> IpcResult<Vec<PersistedAgentMessage>> {
    agent_session_get_messages_impl(&state, &project_id, &session_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn agent_session_rename(
    state: State<'_, AppState>,
    project_id: String,
    session_id: String,
    title: String,
) -> IpcResult<AgentSession> {
    agent_session_rename_impl(&state, &project_id, &session_id, &title)
}

#[tauri::command(rename_all = "snake_case")]
pub fn agent_session_delete(
    state: State<'_, AppState>,
    project_id: String,
    session_id: String,
) -> IpcResult<()> {
    agent_session_delete_impl(&state, &project_id, &session_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn agent_session_update_config(
    state: State<'_, AppState>,
    project_id: String,
    session_id: String,
    mode: Option<AgentMode>,
    model_id: Option<String>,
    reasoning_effort: Option<String>,
) -> IpcResult<AgentSession> {
    agent_session_update_config_impl(
        &state,
        &project_id,
        &session_id,
        mode,
        model_id,
        reasoning_effort,
    )
}

#[tauri::command(rename_all = "snake_case")]
pub fn agent_workspace_context(
    state: State<'_, AppState>,
    project_id: String,
) -> IpcResult<AgentWorkspaceContext> {
    agent_workspace_context_impl(&state, &project_id)
}

#[tauri::command(rename_all = "snake_case")]
#[allow(clippy::too_many_arguments)]
pub async fn agent_session_send(
    app: AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    session_id: String,
    message: String,
    attachments: Vec<String>,
    mode: Option<AgentMode>,
    model_id: Option<String>,
    reasoning_effort: Option<String>,
) -> IpcResult<()> {
    // Validate synchronously before spawning background streaming task so validation/offline errors return immediately.
    if message.trim().is_empty() {
        return Err(StructuredError::new(
            ErrorCode::ValidationError,
            "Message cannot be empty.",
            true,
        ));
    }
    let store = state.open_project_store_by_id(&project_id)?;
    let session = store.get_agent_session(&session_id).map_err(map_core_err)?;
    if state.is_offline() && session.provider_id != AgentProviderId::LocalOpenaiCompat {
        return Err(StructuredError::new(
            ErrorCode::OfflineModeBlocked,
            "Offline Mode is active; external LLM provider requests are blocked.",
            true,
        ));
    }
    drop(store);

    let app_clone = app.clone();
    let sid = session_id.clone();
    // Spawn non-blocking streaming turn using Tauri's managed AppState inside the async task.
    tauri::async_runtime::spawn(async move {
        let managed = app_clone.state::<AppState>();
        let emit_app = app_clone.clone();
        let emit_sid = sid.clone();
        let _ = agent_session_execute_turn_impl(
            &managed,
            &project_id,
            &session_id,
            message,
            attachments,
            mode,
            model_id,
            reasoning_effort,
            false,
            move |seq, kind, payload| {
                let envelope = json!({
                    "session_id": emit_sid,
                    "seq": seq,
                    "event_kind": kind,
                    "payload": payload,
                });
                let _ = emit_app.emit(events::AGENT_STREAM, envelope.clone());
                let _ = emit_app.emit(AGENT_EVENT_CHANNEL, envelope);
            },
        )
        .await;
    });

    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn agent_session_interrupt(state: State<'_, AppState>, session_id: String) -> IpcResult<()> {
    if let Ok(map) = state.agent_cancels.read() {
        if let Some(tok) = map.get(&session_id) {
            tok.cancel();
        }
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn approval_respond(
    state: State<'_, AppState>,
    project_id: String,
    approval_id: String,
    decision: String,
    justification: Option<String>,
) -> IpcResult<Approval> {
    approval_respond_impl(&state, &project_id, &approval_id, &decision, justification)
}

#[tauri::command(rename_all = "snake_case")]
pub fn mcp_servers_list(state: State<'_, AppState>) -> IpcResult<Vec<McpServerConfig>> {
    mcp_servers_list_impl(&state)
}

#[tauri::command(rename_all = "snake_case")]
pub fn mcp_server_configure(
    state: State<'_, AppState>,
    cfg: McpServerConfig,
) -> IpcResult<McpServerConfig> {
    mcp_server_configure_impl(&state, cfg)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn mcp_server_test(
    state: State<'_, AppState>,
    server_id: String,
) -> IpcResult<McpCapabilitiesReport> {
    mcp_server_test_impl(&state, &server_id).await
}

#[tauri::command(rename_all = "snake_case")]
pub fn plugins_list(state: State<'_, AppState>) -> IpcResult<Vec<PluginRecord>> {
    plugins_list_impl(&state)
}

#[tauri::command(rename_all = "snake_case")]
pub fn plugin_install_local(
    state: State<'_, AppState>,
    dir_path: String,
    trust_approved: bool,
) -> IpcResult<PluginRecord> {
    plugin_install_local_impl(&state, &dir_path, trust_approved)
}

#[tauri::command(rename_all = "snake_case")]
pub fn skills_list(
    state: State<'_, AppState>,
    project_id: String,
) -> IpcResult<Vec<SkillRecord>> {
    skills_list_impl(&state, &project_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn terminal_spawn(
    app: AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    cols: u16,
    rows: u16,
) -> IpcResult<String> {
    let store = state.open_project_store_by_id(&project_id)?;
    let mgr = PtyTerminalManager::new(
        store.root_path(),
        SecretScrubber::new(Vec::<String>::new()),
    );
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let session = mgr
        .open_session(&shell, &[], None, rows.max(8), cols.max(20), true)
        .map_err(map_worker_err)?;
    let session_id = new_id("term");
    let mut rx = session.subscribe_output();
    let sid_emit = session_id.clone();

    if let Ok(mut map) = state.terminals.lock() {
        map.insert(session_id.clone(), Arc::clone(&session));
    }

    tauri::async_runtime::spawn(async move {
        while let Ok(chunk) = rx.recv().await {
            let encoded = encode_base64(chunk.as_bytes());
            let _ = app.emit(
                events::TERMINAL_DATA,
                TerminalDataEvent {
                    session_id: sid_emit.clone(),
                    chunk_b64: encoded,
                },
            );
        }
    });

    Ok(session_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn terminal_write(
    state: State<'_, AppState>,
    session_id: String,
    data_b64: String,
) -> IpcResult<()> {
    let bytes = decode_base64(&data_b64).ok_or_else(|| {
        StructuredError::new(ErrorCode::ValidationError, "Invalid base64 terminal input", true)
    })?;
    let session = state
        .terminals
        .lock()
        .ok()
        .and_then(|m| m.get(&session_id).cloned())
        .ok_or_else(|| {
            StructuredError::new(
                ErrorCode::NotFound,
                format!("Terminal session '{session_id}' not found."),
                true,
            )
        })?;
    session.write_input(&bytes).map_err(map_worker_err)
}

#[tauri::command(rename_all = "snake_case")]
pub fn terminal_resize(
    state: State<'_, AppState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> IpcResult<()> {
    let session = state
        .terminals
        .lock()
        .ok()
        .and_then(|m| m.get(&session_id).cloned())
        .ok_or_else(|| {
            StructuredError::new(
                ErrorCode::NotFound,
                format!("Terminal session '{session_id}' not found."),
                true,
            )
        })?;
    session.resize(rows.max(4), cols.max(10)).map_err(map_worker_err)
}

#[tauri::command(rename_all = "snake_case")]
pub fn terminal_kill(state: State<'_, AppState>, session_id: String) -> IpcResult<()> {
    let removed = state
        .terminals
        .lock()
        .ok()
        .and_then(|mut m| m.remove(&session_id));
    if let Some(session) = removed {
        session.terminate().map_err(map_worker_err)?;
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn notebook_kernel_start(
    state: State<'_, AppState>,
    project_id: String,
    env_lock_id: String,
) -> IpcResult<String> {
    let store = state.open_project_store_by_id(&project_id)?;
    let python_bin = state
        .open_global_store()
        .ok()
        .and_then(|g| g.get_environment_lock(&env_lock_id).ok())
        .and_then(|lock| lock.venv_path)
        .map(|vp| PathBuf::from(vp).join("bin/python"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("python3"));

    let kernel_id = new_id("kern");
    if let Ok(mut map) = state.notebook_kernels.write() {
        map.insert(
            kernel_id.clone(),
            NotebookKernelEntry {
                kernel_id: kernel_id.clone(),
                project_id: store.project_id().to_string(),
                project_root: store.root_path().to_path_buf(),
                env_lock_id,
                python_bin,
                active: true,
            },
        );
    }
    Ok(kernel_id)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn notebook_cell_execute(
    app: AppHandle,
    state: State<'_, AppState>,
    kernel_id: String,
    code: String,
) -> IpcResult<String> {
    let entry = state
        .notebook_kernels
        .read()
        .ok()
        .and_then(|m| m.get(&kernel_id).cloned())
        .ok_or_else(|| {
            StructuredError::new(
                ErrorCode::NotFound,
                format!("Notebook kernel '{kernel_id}' is not running."),
                true,
            )
        })?;

    let cell_exec_id = new_id("cell");
    let mgr = NotebookManager::new(
        entry.project_root,
        entry.python_bin,
        SecretScrubber::new(Vec::<String>::new()),
    );
    let cancel = CancellationToken::new();
    let res = mgr
        .execute_cell(
            0,
            &code,
            true,
            std::time::Duration::from_secs(60),
            cancel,
            None,
        )
        .await
        .map_err(map_worker_err)?;

    let _ = app.emit(
        events::NOTEBOOK_OUTPUT,
        NotebookOutputEvent {
            kernel_id,
            cell_exec_id: cell_exec_id.clone(),
            msg_type: if res.exit_code == Some(0) {
                "stream".into()
            } else {
                "error".into()
            },
            payload: json!({
                "stdout": res.stdout,
                "stderr": res.stderr,
                "exit_code": res.exit_code,
                "duration_ms": res.duration_ms
            }),
        },
    );
    Ok(cell_exec_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn notebook_kernel_interrupt(state: State<'_, AppState>, kernel_id: String) -> IpcResult<()> {
    if let Ok(mut map) = state.notebook_kernels.write() {
        if let Some(k) = map.get_mut(&kernel_id) {
            k.active = false;
            return Ok(());
        }
    }
    Err(StructuredError::new(
        ErrorCode::NotFound,
        format!("Notebook kernel '{kernel_id}' not found."),
        true,
    ))
}

#[tauri::command(rename_all = "snake_case")]
pub fn notebook_kernel_shutdown(state: State<'_, AppState>, kernel_id: String) -> IpcResult<()> {
    if let Ok(mut map) = state.notebook_kernels.write() {
        map.remove(&kernel_id);
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn computer_use_status(
    state: State<'_, AppState>,
) -> IpcResult<ComputerUsePermissionStatus> {
    computer_use_status_impl(&state)
}

#[tauri::command(rename_all = "snake_case")]
pub fn computer_use_stop_all(state: State<'_, AppState>) -> IpcResult<()> {
    computer_use_stop_all_impl(&state)
}

#[tauri::command(rename_all = "snake_case")]
pub fn compute_targets_list(state: State<'_, AppState>) -> IpcResult<Vec<ComputeTarget>> {
    compute_targets_list_impl(&state)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn compute_queue_status(state: State<'_, AppState>) -> IpcResult<QueueSnapshot> {
    compute_queue_status_impl(&state).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn worker_unload_idle(
    state: State<'_, AppState>,
    adapter_id: Option<String>,
) -> IpcResult<UnloadReport> {
    worker_unload_idle_impl(&state, adapter_id).await
}

#[tauri::command(rename_all = "snake_case")]
pub fn remote_worker_add(
    state: State<'_, AppState>,
    cfg: RemoteWorkerConfig,
) -> IpcResult<ComputeTarget> {
    remote_worker_add_impl(&state, cfg)
}

#[tauri::command(rename_all = "snake_case")]
pub fn remote_worker_test(
    state: State<'_, AppState>,
    target_id: String,
) -> IpcResult<RemoteHandshakeReport> {
    remote_worker_test_impl(&state, &target_id)
}

// ---------------------------------------------------------------------------
// Minimal dependency-free RFC 4648 Base64 helpers for PTY terminal binary chunks
// ---------------------------------------------------------------------------

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode_base64(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHABET[((n >> 18) & 63) as usize] as char);
        out.push(B64_ALPHABET[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_ALPHABET[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_ALPHABET[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.len() % 4 != 0 {
        return None;
    }
    let val = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks(4) {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        let c_pad = chunk[2] == b'=';
        let d_pad = chunk[3] == b'=';
        let c = if c_pad { 0 } else { val(chunk[2])? };
        let d = if d_pad { 0 } else { val(chunk[3])? };
        let n = (a << 18) | (b << 12) | (c << 6) | d;
        out.push(((n >> 16) & 0xff) as u8);
        if !c_pad {
            out.push(((n >> 8) & 0xff) as u8);
        }
        if !d_pad {
            out.push((n & 0xff) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod agent_harness_tests {
    use super::*;
    use crate::commands::projects::project_create_impl;
    use crate::ipc_types::CreateProjectRequest;
    use tempfile::tempdir;

    #[test]
    fn agent_session_crud_rename_delete_config_and_workspace_context() {
        let dir = tempdir().expect("tempdir");
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let state = AppState::new_for_tests(dir.path().join("appdata"), repo_root);
        let proj = project_create_impl(
            &state,
            CreateProjectRequest {
                name: "ESM-2 Assistant Study".into(),
                root_path: dir.path().join("esm2-study").to_str().unwrap().into(),
                description: None,
                tags: None,
            },
        )
        .expect("create project");

        // 1. Create two sessions, verify empty model_id defaults to cli-default for CodexCli
        let s1 = agent_session_create_impl(
            &state,
            &proj.id,
            CreateAgentSessionRequest {
                provider_id: AgentProviderId::CodexCli,
                model_id: "".into(),
                mode: AgentMode::Ask,
                title: None,
            },
        )
        .expect("create s1");
        assert_eq!(s1.model_id, "cli-default");
        assert_eq!(s1.mode, AgentMode::Ask);

        let s2 = agent_session_create_impl(
            &state,
            &proj.id,
            CreateAgentSessionRequest {
                provider_id: AgentProviderId::CodexCli,
                model_id: "gpt-5.4".into(),
                mode: AgentMode::Plan,
                title: Some("Protein Embedding Plan".into()),
            },
        )
        .expect("create s2");

        let list = agent_session_list_impl(&state, &proj.id).expect("list sessions");
        assert_eq!(list.len(), 2);

        // 2. Rename & update config (mode + reasoning effort)
        let renamed =
            agent_session_rename_impl(&state, &proj.id, &s1.id, "Ubiquitin Q&A").expect("rename");
        assert_eq!(renamed.title, "Ubiquitin Q&A");

        let updated = agent_session_update_config_impl(
            &state,
            &proj.id,
            &s1.id,
            Some(AgentMode::Agent),
            Some("o3".into()),
            Some("high".into()),
        )
        .expect("update config");
        assert_eq!(updated.mode, AgentMode::Agent);
        assert_eq!(updated.model_id, "o3");
        assert_eq!(
            state
                .agent_reasoning_efforts
                .read()
                .unwrap()
                .get(&s1.id)
                .map(String::as_str),
            Some("high")
        );

        // 3. Workspace context surfaces real project metadata and MCP servers
        let ctx = agent_workspace_context_impl(&state, &proj.id).expect("workspace context");
        assert_eq!(ctx.project_name, "ESM-2 Assistant Study");
        assert!(ctx.mcp_servers.iter().any(|m| m.server_id == "biomcp"));

        // 4. Delete session removes it from active list cleanly
        agent_session_delete_impl(&state, &proj.id, &s2.id).expect("delete s2");
        let after_del = agent_session_list_impl(&state, &proj.id).expect("list after delete");
        assert_eq!(after_del.len(), 1);
        assert_eq!(after_del[0].id, s1.id);

        // 5. Codex model list includes cli-default first
        let codex_models =
            agent_provider_list_models_impl(&state, AgentProviderId::CodexCli).expect("codex models");
        assert_eq!(codex_models[0].model_id, "cli-default");
        assert!(codex_models.len() >= 2);
    }

    /// Live authenticated Codex CLI verification test (run explicitly with `--ignored`).
    #[tokio::test]
    #[ignore = "Requires live authenticated /opt/homebrew/bin/codex and network access"]
    async fn live_codex_cli_end_to_end_verification() {
        let dir = tempdir().expect("tempdir");
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let state = AppState::new_for_tests(dir.path().join("appdata"), repo_root);

        // 1. Discover providers -> Codex CLI must report Authenticated & LiveVerified!
        let providers = agent_providers_discover_impl(&state).expect("discover");
        let codex = providers
            .iter()
            .find(|p| p.provider_id == AgentProviderId::CodexCli)
            .expect("codex provider");
        assert_eq!(codex.cli_binary_found, Some(true));
        assert!(codex.auth_configured, "codex must be authenticated: {}", codex.status_message);
        assert!(codex.live_verified, "codex must be live_verified: {}", codex.status_message);

        // 2. Create project with a tiny FASTA fixture for ESM-2 context
        let proj_dir = dir.path().join("esm2-live-verify");
        let proj = project_create_impl(
            &state,
            CreateProjectRequest {
                name: "ESM-2 Live Verify".into(),
                root_path: proj_dir.to_str().unwrap().into(),
                description: Some("Live Codex CLI verification project".into()),
                tags: Some(vec!["esm2".into()]),
            },
        )
        .expect("create project");
        fs::write(
            proj_dir.join("ubiquitin.fasta"),
            ">UBB_HUMAN\nMQIFVKTLTGKTITLEVEPSDTIENVKAKIQDKEGIPPDQQRLIFAGKQLEDGRTLSDYNIQKESTLHLVLRLRGG\n",
        )
        .unwrap();

        // 3. Smoke test (Ask mode, read-only)
        let smoke_sess = agent_session_create_impl(
            &state,
            &proj.id,
            CreateAgentSessionRequest {
                provider_id: AgentProviderId::CodexCli,
                model_id: "cli-default".into(),
                mode: AgentMode::Ask,
                title: None,
            },
        )
        .expect("smoke session");
        let mut smoke_events = Vec::new();
        let smoke_res = agent_session_execute_turn_impl(
            &state,
            &proj.id,
            &smoke_sess.id,
            "Reply with a concise greeting containing the exact word SILICOKIT_OK.".into(),
            vec![],
            Some(AgentMode::Ask),
            None,
            Some("low".into()),
            false,
            |seq, kind, _payload| smoke_events.push((seq, kind.to_string())),
        )
        .await
        .expect("smoke turn");
        assert!(
            smoke_res.assistant_text.contains("SILICOKIT_OK"),
            "unexpected smoke text: {}",
            smoke_res.assistant_text
        );
        assert!(smoke_res.external_thread_id.is_some());
        println!("SMOKE_THREAD_ID={:?}", smoke_res.external_thread_id);
        println!("SMOKE_RESPONSE={}", smoke_res.assistant_text);
        println!("SMOKE_USAGE={:?}", smoke_res.usage);

        // 4. Multi-turn ESM-2 research conversation (Turn 1: Plan mode -> Turn 2: Resumed Ask follow-up)
        let research_sess = agent_session_create_impl(
            &state,
            &proj.id,
            CreateAgentSessionRequest {
                provider_id: AgentProviderId::CodexCli,
                model_id: "cli-default".into(),
                mode: AgentMode::Plan,
                title: None,
            },
        )
        .expect("research session");

        let turn1 = agent_session_execute_turn_impl(
            &state,
            &proj.id,
            &research_sess.id,
            "Inspect ubiquitin.fasta in the project directory and propose a concise 3-step ESM-2 8M residue_mean embedding plan with length_policy=reject. Do not modify any files.".into(),
            vec!["ubiquitin.fasta".into()],
            Some(AgentMode::Plan),
            None,
            Some("low".into()),
            false,
            |_seq, _kind, _payload| {},
        )
        .await
        .expect("research turn 1");
        assert!(turn1.plan_pending_approval);
        let tid1 = turn1
            .external_thread_id
            .clone()
            .expect("turn 1 must persist thread_id");
        println!("TURN1_THREAD_ID={tid1}");
        println!("TURN1_RESPONSE={}", turn1.assistant_text);

        // Turn 2: Resumes the exact persisted Codex thread_id!
        let turn2 = agent_session_execute_turn_impl(
            &state,
            &proj.id,
            &research_sess.id,
            "Based on the plan you just wrote, how many residues are in UBB_HUMAN and what pooling mode did you recommend? Answer in 2 sentences.".into(),
            vec![],
            Some(AgentMode::Ask),
            None,
            Some("low".into()),
            false,
            |_seq, _kind, _payload| {},
        )
        .await
        .expect("research turn 2");
        assert_eq!(turn2.external_thread_id.as_deref(), Some(tid1.as_str()));
        assert!(!turn2.assistant_text.trim().is_empty());
        println!("TURN2_RESPONSE={}", turn2.assistant_text);

        // Verify persistence, rename, delete
        let persisted_msgs =
            agent_session_get_messages_impl(&state, &proj.id, &research_sess.id).expect("messages");
        assert!(persisted_msgs.len() >= 4, "expected >=4 persisted msgs, got {}", persisted_msgs.len());
        let renamed = agent_session_rename_impl(&state, &proj.id, &research_sess.id, "ESM-2 Ubiquitin Plan")
            .expect("rename");
        assert_eq!(renamed.title, "ESM-2 Ubiquitin Plan");

        // 5. Verify live mid-stream cancellation cleanly stops a live Codex process
        let cancel_sess = agent_session_create_impl(
            &state,
            &proj.id,
            CreateAgentSessionRequest {
                provider_id: AgentProviderId::CodexCli,
                model_id: "cli-default".into(),
                mode: AgentMode::Ask,
                title: Some("Cancel Test".into()),
            },
        )
        .expect("cancel session");
        let cancels_ref = Arc::clone(&state.agent_cancels);
        let csid = cancel_sess.id.clone();
        let trigger = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(900)).await;
            if let Ok(map) = cancels_ref.read() {
                if let Some(tok) = map.get(&csid) {
                    tok.cancel();
                }
            }
        });
        let cancel_res = agent_session_execute_turn_impl(
            &state,
            &proj.id,
            &cancel_sess.id,
            "Write a detailed 1500-word essay on protein language models and attention heads.".into(),
            vec![],
            Some(AgentMode::Ask),
            None,
            Some("medium".into()),
            true,
            |_seq, _kind, _payload| {},
        )
        .await
        .expect("cancelled turn returns clean Ok with cancelled=true");
        let _ = trigger.await;
        assert!(cancel_res.cancelled, "expected cancelled=true");
        println!("CANCEL_VERIFIED=true");

        agent_session_delete_impl(&state, &proj.id, &cancel_sess.id).expect("delete cancel session");
        let final_sessions = agent_session_list_impl(&state, &proj.id).expect("list sessions");
        assert_eq!(final_sessions.len(), 2);
    }
}
