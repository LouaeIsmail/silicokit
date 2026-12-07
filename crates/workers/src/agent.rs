use crate::compute::OfflineModeGuard;
use crate::error::{Result, WorkerError};
use crate::redact::{ensure_contained_path, truncate_utf8, SecretScrubber};
use crate::rpc::CancellationToken;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use silicokit_security::SecretStore;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use uuid::Uuid;

// ============================================================================
// Provider Discovery, Capabilities & Honest Verification Status
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentProviderId {
    OpenAiApi,
    AnthropicApi,
    GeminiApi,
    LocalOpenAiCompat,
    CodexCli,
    ClaudeCodeCli,
    GeminiCli,
}

impl AgentProviderId {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OpenAiApi => "openai_api",
            Self::AnthropicApi => "anthropic_api",
            Self::GeminiApi => "gemini_api",
            Self::LocalOpenAiCompat => "local_openai_compat",
            Self::CodexCli => "codex_cli",
            Self::ClaudeCodeCli => "claude_code_cli",
            Self::GeminiCli => "gemini_cli",
        }
    }

    pub fn secret_account_name(&self) -> Option<&'static str> {
        match self {
            Self::OpenAiApi => Some("openai_api_key"),
            Self::AnthropicApi => Some("anthropic_api_key"),
            Self::GeminiApi => Some("gemini_api_key"),
            Self::LocalOpenAiCompat => Some("local_openai_compat_key"),
            Self::CodexCli | Self::ClaudeCodeCli | Self::GeminiCli => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentTransportKind {
    DirectHttpSse,
    CliJsonRpc,
    CliNdjson,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderAuthStatus {
    Authenticated,
    Unauthenticated,
    BinaryMissing,
    CliDetectedUnverified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationState {
    LiveVerified,
    UnverifiedNoCredentials,
    MockTransportTested,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    pub supports_model_list: bool,
    pub supports_tools: bool,
    pub supports_vision: bool,
    pub supports_streaming: bool,
    pub supports_resume: bool,
    pub supports_reasoning_effort: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window_tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderModelInfo {
    pub id: String,
    pub display_name: String,
    pub provider_id: AgentProviderId,
    pub capabilities: ProviderCapabilities,
    pub is_live_discovered: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderDiscoveryStatus {
    pub provider_id: AgentProviderId,
    pub transport_kind: AgentTransportKind,
    pub auth_status: ProviderAuthStatus,
    pub verification_state: VerificationState,
    pub capabilities: ProviderCapabilities,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binary_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binary_version: Option<String>,
    pub notes: String,
}

// ============================================================================
// Chat Turn, Tool Definitions, Streaming Events & Usage Reporting
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentMode {
    Plan,
    Ask,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageRole {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: MessageRole,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub untrusted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSchema {
    pub name: String,
    pub description: String,
    pub parameters_schema: Value,
    pub risk_level: RiskLevel,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallProposal {
    pub call_id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentStreamEvent {
    TextDelta {
        text: String,
    },
    ToolCall {
        call: ToolCallProposal,
    },
    Usage {
        usage: TokenUsage,
    },
    SessionId {
        external_thread_id: String,
    },
    Done {
        finish_reason: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentTurnRequest {
    pub model_id: String,
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolSchema>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume_thread_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataEgressPreview {
    pub provider_id: AgentProviderId,
    pub destination_url: String,
    pub destination_host: String,
    pub model_id: String,
    pub message_count: usize,
    pub total_bytes: usize,
    pub attached_files: Vec<String>,
    pub redacted_headers: HashMap<String, String>,
    pub contains_detected_secrets: bool,
    pub generated_at: DateTime<Utc>,
}

#[async_trait]
pub trait AgentProvider: Send + Sync {
    fn provider_id(&self) -> AgentProviderId;
    fn transport_kind(&self) -> AgentTransportKind;
    fn destination_url(&self) -> String;

    async fn discover_status(&self) -> ProviderDiscoveryStatus;
    async fn list_models(&self) -> Result<Vec<ProviderModelInfo>>;
    async fn stream_turn(
        &self,
        request: AgentTurnRequest,
        events_tx: mpsc::Sender<AgentStreamEvent>,
        cancel: CancellationToken,
    ) -> Result<()>;

    fn build_egress_preview(
        &self,
        request: &AgentTurnRequest,
        attached_files: Vec<String>,
        scrubber: &SecretScrubber,
    ) -> DataEgressPreview {
        let dest_url = self.destination_url();
        let dest_host = url::Url::parse(&dest_url)
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_string()))
            .unwrap_or_else(|| "local-cli".to_string());
        let serialized = serde_json::to_string(request).unwrap_or_default();
        let contains_secrets = scrubber.contains_secret(&serialized);
        let mut headers = HashMap::new();
        if let Some(acc) = self.provider_id().secret_account_name() {
            headers.insert(
                "Authorization / API-Key".to_string(),
                format!("[REDACTED Keychain:{acc}]"),
            );
        }
        DataEgressPreview {
            provider_id: self.provider_id(),
            destination_url: dest_url,
            destination_host: dest_host,
            model_id: request.model_id.clone(),
            message_count: request.messages.len(),
            total_bytes: serialized.len(),
            attached_files,
            redacted_headers: headers,
            contains_detected_secrets: contains_secrets,
            generated_at: Utc::now(),
        }
    }
}

// ============================================================================
// Direct API Clients (OpenAI, Anthropic, Gemini, Local OpenAI-Compatible)
// ============================================================================

fn build_http_client(url: &str) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent(format!("SilicoKit/{}", env!("CARGO_PKG_VERSION")));
    if let Ok(parsed) = url::Url::parse(url) {
        if parsed
            .host_str()
            .map(crate::compute::is_loopback_host)
            .unwrap_or(false)
        {
            builder = builder.no_proxy();
        }
    }
    builder
        .build()
        .map_err(|e| WorkerError::Transport(e.to_string()))
}

fn read_provider_secret(
    store: &dyn SecretStore,
    provider_id: AgentProviderId,
    required: bool,
) -> Result<Option<String>> {
    let Some(account) = provider_id.secret_account_name() else {
        return Ok(None);
    };
    match store.get_secret(account) {
        Ok(secret) if !secret.trim().is_empty() => Ok(Some(secret.to_string())),
        Ok(_) if !required => Ok(None),
        Err(silicokit_security::SecurityError::SecretNotFound(_)) if !required => Ok(None),
        Ok(_) | Err(silicokit_security::SecurityError::SecretNotFound(_)) => {
            Err(WorkerError::Auth {
                provider: provider_id.as_str().to_string(),
                message: format!(
                    "No API key configured in Keychain/session store for account '{account}'"
                ),
            })
        }
        Err(e) => Err(WorkerError::Security(e)),
    }
}

/// OpenAI direct API client (and reusable base for Local OpenAI-Compatible endpoints).
pub struct OpenAiDirectProvider {
    provider_id: AgentProviderId,
    base_url: String,
    require_api_key: bool,
    secrets: Arc<dyn SecretStore>,
    offline: OfflineModeGuard,
    scrubber: SecretScrubber,
}

impl OpenAiDirectProvider {
    pub fn openai(
        secrets: Arc<dyn SecretStore>,
        offline: OfflineModeGuard,
        scrubber: SecretScrubber,
    ) -> Self {
        Self::with_base_url(
            AgentProviderId::OpenAiApi,
            "https://api.openai.com",
            true,
            secrets,
            offline,
            scrubber,
        )
    }

    pub fn local_compatible(
        base_url: impl Into<String>,
        secrets: Arc<dyn SecretStore>,
        offline: OfflineModeGuard,
        scrubber: SecretScrubber,
    ) -> Self {
        Self::with_base_url(
            AgentProviderId::LocalOpenAiCompat,
            base_url,
            false,
            secrets,
            offline,
            scrubber,
        )
    }

    pub fn with_base_url(
        provider_id: AgentProviderId,
        base_url: impl Into<String>,
        require_api_key: bool,
        secrets: Arc<dyn SecretStore>,
        offline: OfflineModeGuard,
        scrubber: SecretScrubber,
    ) -> Self {
        Self {
            provider_id,
            base_url: base_url.into().trim_end_matches('/').to_string(),
            require_api_key,
            secrets,
            offline,
            scrubber,
        }
    }

    fn default_capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            supports_model_list: true,
            supports_tools: true,
            supports_vision: self.provider_id == AgentProviderId::OpenAiApi,
            supports_streaming: true,
            supports_resume: false,
            supports_reasoning_effort: self.provider_id == AgentProviderId::OpenAiApi,
            context_window_tokens: None,
        }
    }
}

#[async_trait]
impl AgentProvider for OpenAiDirectProvider {
    fn provider_id(&self) -> AgentProviderId {
        self.provider_id
    }

    fn transport_kind(&self) -> AgentTransportKind {
        AgentTransportKind::DirectHttpSse
    }

    fn destination_url(&self) -> String {
        format!("{}/v1/chat/completions", self.base_url)
    }

    async fn discover_status(&self) -> ProviderDiscoveryStatus {
        let key = read_provider_secret(&*self.secrets, self.provider_id, false).ok().flatten();
        let has_auth = !self.require_api_key || key.is_some();
        ProviderDiscoveryStatus {
            provider_id: self.provider_id,
            transport_kind: AgentTransportKind::DirectHttpSse,
            auth_status: if has_auth {
                ProviderAuthStatus::Authenticated
            } else {
                ProviderAuthStatus::Unauthenticated
            },
            verification_state: if has_auth {
                VerificationState::UnverifiedNoCredentials
            } else {
                VerificationState::UnverifiedNoCredentials
            },
            capabilities: self.default_capabilities(),
            binary_path: None,
            binary_version: None,
            notes: if has_auth {
                format!("Direct HTTP/SSE endpoint configured at {}", self.base_url)
            } else {
                "API key not configured in Keychain/session store".into()
            },
        }
    }

    async fn list_models(&self) -> Result<Vec<ProviderModelInfo>> {
        let url = format!("{}/v1/models", self.base_url);
        self.offline
            .check_url_allowed("agent list_models", &url)?;
        let api_key = read_provider_secret(&*self.secrets, self.provider_id, self.require_api_key)?;
        if let Some(ref k) = api_key {
            self.scrubber.register_secret(k.clone());
        }

        let client = build_http_client(&url)?;
        let mut req = client.get(&url);
        if let Some(ref k) = api_key {
            req = req.bearer_auth(k);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?;

        let status = resp.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(WorkerError::Auth {
                provider: self.provider_id.as_str().into(),
                message: format!("HTTP {} from /v1/models (invalid or unauthorized key)", status.as_u16()),
            });
        }
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(WorkerError::Transport(self.scrubber.redact(&format!(
                "HTTP {}: {}",
                status.as_u16(),
                truncate_utf8(&body, 512)
            ))));
        }

        let payload: Value = resp
            .json()
            .await
            .map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?;

        let mut models = Vec::new();
        if let Some(arr) = payload.get("data").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                    models.push(ProviderModelInfo {
                        id: id.to_string(),
                        display_name: id.to_string(),
                        provider_id: self.provider_id,
                        capabilities: self.default_capabilities(),
                        is_live_discovered: true,
                    });
                }
            }
        }
        Ok(models)
    }

    async fn stream_turn(
        &self,
        request: AgentTurnRequest,
        events_tx: mpsc::Sender<AgentStreamEvent>,
        cancel: CancellationToken,
    ) -> Result<()> {
        let url = self.destination_url();
        self.offline
            .check_url_allowed("agent stream_turn", &url)?;
        let api_key = read_provider_secret(&*self.secrets, self.provider_id, self.require_api_key)?;
        if let Some(ref k) = api_key {
            self.scrubber.register_secret(k.clone());
        }

        let messages_json: Vec<Value> = request
            .messages
            .iter()
            .map(|m| {
                let role = match m.role {
                    MessageRole::System => "system",
                    MessageRole::User => "user",
                    MessageRole::Assistant => "assistant",
                    MessageRole::Tool => "tool",
                };
                let mut obj = json!({ "role": role, "content": m.content });
                if let Some(ref id) = m.tool_call_id {
                    obj["tool_call_id"] = json!(id);
                }
                obj
            })
            .collect();

        let tools_json: Vec<Value> = request
            .tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters_schema
                    }
                })
            })
            .collect();

        let mut body = json!({
            "model": request.model_id,
            "messages": messages_json,
            "stream": true,
            "stream_options": { "include_usage": true },
        });
        if !tools_json.is_empty() {
            body["tools"] = json!(tools_json);
        }
        if let Some(max_tok) = request.max_tokens {
            body["max_tokens"] = json!(max_tok);
        }
        if self.provider_id == AgentProviderId::OpenAiApi {
            if let Some(eff) = normalize_reasoning_effort(request.reasoning_effort.as_deref()) {
                body["reasoning_effort"] = json!(eff);
            }
        }

        let client = build_http_client(&url)?;
        let mut req = client.post(&url).json(&body);
        if let Some(ref k) = api_key {
            req = req.bearer_auth(k);
        }

        let resp = tokio::select! {
            r = req.send() => r.map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?,
            _ = cancel.cancelled() => return Err(WorkerError::Cancelled),
        };

        let status = resp.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(WorkerError::Auth {
                provider: self.provider_id.as_str().into(),
                message: format!("HTTP {} authentication rejected", status.as_u16()),
            });
        }
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(WorkerError::Transport(self.scrubber.redact(&format!(
                "HTTP {}: {}",
                status.as_u16(),
                truncate_utf8(&text, 512)
            ))));
        }

        let mut stream = resp.bytes_stream();
        let mut buf = String::new();
        let mut tool_accum: HashMap<usize, (String, String, String)> = HashMap::new();
        let mut finish_reason: Option<String> = None;

        loop {
            let chunk = tokio::select! {
                c = stream.next() => c,
                _ = cancel.cancelled() => return Err(WorkerError::Cancelled),
            };
            let Some(chunk_res) = chunk else {
                break;
            };
            let bytes = chunk_res
                .map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?;
            buf.push_str(&String::from_utf8_lossy(&bytes));

            while let Some(pos) = buf.find('\n') {
                let line = buf[..pos].trim_end_matches('\r').to_string();
                buf.drain(..=pos);
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let data = data.trim();
                if data.is_empty() || data == "[DONE]" {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(data) else {
                    continue;
                };

                if let Some(usage) = val.get("usage").filter(|u| u.is_object()) {
                    let _ = events_tx
                        .send(AgentStreamEvent::Usage {
                            usage: TokenUsage {
                                input_tokens: usage.get("prompt_tokens").and_then(|v| v.as_u64()),
                                output_tokens: usage
                                    .get("completion_tokens")
                                    .and_then(|v| v.as_u64()),
                                total_tokens: usage.get("total_tokens").and_then(|v| v.as_u64()),
                            },
                        })
                        .await;
                }

                if let Some(choice) = val
                    .get("choices")
                    .and_then(|c| c.as_array())
                    .and_then(|a| a.first())
                {
                    if let Some(fr) = choice.get("finish_reason").and_then(|v| v.as_str()) {
                        finish_reason = Some(fr.to_string());
                    }
                    if let Some(delta) = choice.get("delta") {
                        if let Some(text) = delta.get("content").and_then(|v| v.as_str()) {
                            if !text.is_empty() {
                                let _ = events_tx
                                    .send(AgentStreamEvent::TextDelta {
                                        text: text.to_string(),
                                    })
                                    .await;
                            }
                        }
                        if let Some(tcs) = delta.get("tool_calls").and_then(|v| v.as_array()) {
                            for tc in tcs {
                                let idx =
                                    tc.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                                let entry = tool_accum
                                    .entry(idx)
                                    .or_insert_with(|| (String::new(), String::new(), String::new()));
                                if let Some(id) = tc.get("id").and_then(|v| v.as_str()) {
                                    entry.0 = id.to_string();
                                }
                                if let Some(func) = tc.get("function") {
                                    if let Some(name) = func.get("name").and_then(|v| v.as_str()) {
                                        entry.1.push_str(name);
                                    }
                                    if let Some(args) =
                                        func.get("arguments").and_then(|v| v.as_str())
                                    {
                                        entry.2.push_str(args);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut indices: Vec<usize> = tool_accum.keys().copied().collect();
        indices.sort_unstable();
        for idx in indices {
            if let Some((call_id, name, args_str)) = tool_accum.remove(&idx) {
                let parsed_args =
                    serde_json::from_str::<Value>(&args_str).unwrap_or_else(|_| json!({ "raw": args_str }));
                let _ = events_tx
                    .send(AgentStreamEvent::ToolCall {
                        call: ToolCallProposal {
                            call_id: if call_id.is_empty() {
                                format!("call_{}", Uuid::new_v4().simple())
                            } else {
                                call_id
                            },
                            name,
                            arguments: parsed_args,
                        },
                    })
                    .await;
            }
        }

        let _ = events_tx
            .send(AgentStreamEvent::Done { finish_reason })
            .await;
        Ok(())
    }
}

/// Anthropic Messages direct API client (`/v1/models`, `/v1/messages` SSE + `tool_use`).
pub struct AnthropicDirectProvider {
    base_url: String,
    secrets: Arc<dyn SecretStore>,
    offline: OfflineModeGuard,
    scrubber: SecretScrubber,
}

impl AnthropicDirectProvider {
    pub fn new(
        secrets: Arc<dyn SecretStore>,
        offline: OfflineModeGuard,
        scrubber: SecretScrubber,
    ) -> Self {
        Self::with_base_url("https://api.anthropic.com", secrets, offline, scrubber)
    }

    pub fn with_base_url(
        base_url: impl Into<String>,
        secrets: Arc<dyn SecretStore>,
        offline: OfflineModeGuard,
        scrubber: SecretScrubber,
    ) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            secrets,
            offline,
            scrubber,
        }
    }

    fn default_capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            supports_model_list: true,
            supports_tools: true,
            supports_vision: true,
            supports_streaming: true,
            supports_resume: false,
            supports_reasoning_effort: true,
            context_window_tokens: None,
        }
    }
}

#[async_trait]
impl AgentProvider for AnthropicDirectProvider {
    fn provider_id(&self) -> AgentProviderId {
        AgentProviderId::AnthropicApi
    }

    fn transport_kind(&self) -> AgentTransportKind {
        AgentTransportKind::DirectHttpSse
    }

    fn destination_url(&self) -> String {
        format!("{}/v1/messages", self.base_url)
    }

    async fn discover_status(&self) -> ProviderDiscoveryStatus {
        let has_key = read_provider_secret(&*self.secrets, AgentProviderId::AnthropicApi, false)
            .ok()
            .flatten()
            .is_some();
        ProviderDiscoveryStatus {
            provider_id: AgentProviderId::AnthropicApi,
            transport_kind: AgentTransportKind::DirectHttpSse,
            auth_status: if has_key {
                ProviderAuthStatus::Authenticated
            } else {
                ProviderAuthStatus::Unauthenticated
            },
            verification_state: VerificationState::UnverifiedNoCredentials,
            capabilities: self.default_capabilities(),
            binary_path: None,
            binary_version: None,
            notes: if has_key {
                format!("Anthropic API key present; endpoint {}", self.base_url)
            } else {
                "Anthropic API key not configured".into()
            },
        }
    }

    async fn list_models(&self) -> Result<Vec<ProviderModelInfo>> {
        let url = format!("{}/v1/models", self.base_url);
        self.offline
            .check_url_allowed("anthropic list_models", &url)?;
        let key = read_provider_secret(&*self.secrets, AgentProviderId::AnthropicApi, true)?
            .expect("required secret");
        self.scrubber.register_secret(key.clone());

        let client = build_http_client(&url)?;
        let resp = client
            .get(&url)
            .header("x-api-key", &key)
            .header("anthropic-version", "2023-06-01")
            .send()
            .await
            .map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?;

        if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 {
            return Err(WorkerError::Auth {
                provider: "anthropic_api".into(),
                message: format!("HTTP {} from Anthropic /v1/models", resp.status().as_u16()),
            });
        }
        if !resp.status().is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(WorkerError::Transport(self.scrubber.redact(&text)));
        }
        let payload: Value = resp
            .json()
            .await
            .map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?;

        let mut models = Vec::new();
        if let Some(arr) = payload.get("data").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                    let display = item
                        .get("display_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(id);
                    models.push(ProviderModelInfo {
                        id: id.to_string(),
                        display_name: display.to_string(),
                        provider_id: AgentProviderId::AnthropicApi,
                        capabilities: self.default_capabilities(),
                        is_live_discovered: true,
                    });
                }
            }
        }
        Ok(models)
    }

    async fn stream_turn(
        &self,
        request: AgentTurnRequest,
        events_tx: mpsc::Sender<AgentStreamEvent>,
        cancel: CancellationToken,
    ) -> Result<()> {
        let url = self.destination_url();
        self.offline
            .check_url_allowed("anthropic stream_turn", &url)?;
        let key = read_provider_secret(&*self.secrets, AgentProviderId::AnthropicApi, true)?
            .expect("required secret");
        self.scrubber.register_secret(key.clone());

        let system_prompt: String = request
            .messages
            .iter()
            .filter(|m| m.role == MessageRole::System)
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");

        let msgs: Vec<Value> = request
            .messages
            .iter()
            .filter(|m| m.role != MessageRole::System)
            .map(|m| {
                if m.role == MessageRole::Tool {
                    json!({
                        "role": "user",
                        "content": [{
                            "type": "tool_result",
                            "tool_use_id": m.tool_call_id.clone().unwrap_or_default(),
                            "content": m.content
                        }]
                    })
                } else {
                    json!({
                        "role": if m.role == MessageRole::Assistant { "assistant" } else { "user" },
                        "content": m.content
                    })
                }
            })
            .collect();

        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.parameters_schema
                })
            })
            .collect();

        let mut body = json!({
            "model": request.model_id,
            "max_tokens": request.max_tokens.unwrap_or(4096),
            "messages": msgs,
            "stream": true
        });
        if !system_prompt.is_empty() {
            body["system"] = json!(system_prompt);
        }
        if !tools.is_empty() {
            body["tools"] = json!(tools);
        }

        let client = build_http_client(&url)?;
        let resp = tokio::select! {
            r = client
                .post(&url)
                .header("x-api-key", &key)
                .header("anthropic-version", "2023-06-01")
                .json(&body)
                .send() => r.map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?,
            _ = cancel.cancelled() => return Err(WorkerError::Cancelled),
        };

        if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 {
            return Err(WorkerError::Auth {
                provider: "anthropic_api".into(),
                message: format!("HTTP {} authentication rejected", resp.status().as_u16()),
            });
        }
        if !resp.status().is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(WorkerError::Transport(self.scrubber.redact(&text)));
        }

        let mut stream = resp.bytes_stream();
        let mut buf = String::new();
        let mut active_tools: HashMap<usize, (String, String, String)> = HashMap::new();
        let mut input_tokens = None;
        let mut output_tokens = None;
        let mut finish_reason = None;

        loop {
            let chunk = tokio::select! {
                c = stream.next() => c,
                _ = cancel.cancelled() => return Err(WorkerError::Cancelled),
            };
            let Some(chunk_res) = chunk else {
                break;
            };
            let bytes = chunk_res
                .map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?;
            buf.push_str(&String::from_utf8_lossy(&bytes));

            while let Some(pos) = buf.find('\n') {
                let line = buf[..pos].trim_end_matches('\r').to_string();
                buf.drain(..=pos);
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let Ok(val) = serde_json::from_str::<Value>(data.trim()) else {
                    continue;
                };
                let ev_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                match ev_type {
                    "message_start" => {
                        if let Some(u) = val.pointer("/message/usage/input_tokens").and_then(|v| v.as_u64()) {
                            input_tokens = Some(u);
                        }
                    }
                    "content_block_start" => {
                        let idx = val.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        if let Some(cb) = val.get("content_block") {
                            if cb.get("type").and_then(|v| v.as_str()) == Some("tool_use") {
                                let id = cb.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                let name = cb.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                active_tools.insert(idx, (id, name, String::new()));
                            }
                        }
                    }
                    "content_block_delta" => {
                        let idx = val.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        if let Some(delta) = val.get("delta") {
                            match delta.get("type").and_then(|v| v.as_str()).unwrap_or("") {
                                "text_delta" => {
                                    if let Some(t) = delta.get("text").and_then(|v| v.as_str()) {
                                        let _ = events_tx
                                            .send(AgentStreamEvent::TextDelta { text: t.to_string() })
                                            .await;
                                    }
                                }
                                "input_json_delta" => {
                                    if let Some(partial) = delta.get("partial_json").and_then(|v| v.as_str()) {
                                        if let Some(entry) = active_tools.get_mut(&idx) {
                                            entry.2.push_str(partial);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    "content_block_stop" => {
                        let idx = val.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        if let Some((id, name, args_str)) = active_tools.remove(&idx) {
                            let args = serde_json::from_str::<Value>(&args_str)
                                .unwrap_or_else(|_| json!({}));
                            let _ = events_tx
                                .send(AgentStreamEvent::ToolCall {
                                    call: ToolCallProposal {
                                        call_id: id,
                                        name,
                                        arguments: args,
                                    },
                                })
                                .await;
                        }
                    }
                    "message_delta" => {
                        if let Some(sr) = val.pointer("/delta/stop_reason").and_then(|v| v.as_str()) {
                            finish_reason = Some(sr.to_string());
                        }
                        if let Some(out) = val.pointer("/usage/output_tokens").and_then(|v| v.as_u64()) {
                            output_tokens = Some(out);
                        }
                    }
                    _ => {}
                }
            }
        }

        if input_tokens.is_some() || output_tokens.is_some() {
            let total = match (input_tokens, output_tokens) {
                (Some(i), Some(o)) => Some(i + o),
                _ => None,
            };
            let _ = events_tx
                .send(AgentStreamEvent::Usage {
                    usage: TokenUsage {
                        input_tokens,
                        output_tokens,
                        total_tokens: total,
                    },
                })
                .await;
        }
        let _ = events_tx
            .send(AgentStreamEvent::Done { finish_reason })
            .await;
        Ok(())
    }
}

/// Google Gemini API direct client (`/v1beta/models`, `:streamGenerateContent?alt=sse`).
/// Uses `x-goog-api-key` header rather than URL query parameters so credentials never leak in URLs.
pub struct GeminiDirectProvider {
    base_url: String,
    secrets: Arc<dyn SecretStore>,
    offline: OfflineModeGuard,
    scrubber: SecretScrubber,
}

impl GeminiDirectProvider {
    pub fn new(
        secrets: Arc<dyn SecretStore>,
        offline: OfflineModeGuard,
        scrubber: SecretScrubber,
    ) -> Self {
        Self::with_base_url(
            "https://generativelanguage.googleapis.com",
            secrets,
            offline,
            scrubber,
        )
    }

    pub fn with_base_url(
        base_url: impl Into<String>,
        secrets: Arc<dyn SecretStore>,
        offline: OfflineModeGuard,
        scrubber: SecretScrubber,
    ) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            secrets,
            offline,
            scrubber,
        }
    }

    fn default_capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            supports_model_list: true,
            supports_tools: true,
            supports_vision: true,
            supports_streaming: true,
            supports_resume: false,
            supports_reasoning_effort: true,
            context_window_tokens: None,
        }
    }
}

#[async_trait]
impl AgentProvider for GeminiDirectProvider {
    fn provider_id(&self) -> AgentProviderId {
        AgentProviderId::GeminiApi
    }

    fn transport_kind(&self) -> AgentTransportKind {
        AgentTransportKind::DirectHttpSse
    }

    fn destination_url(&self) -> String {
        format!("{}/v1beta/models", self.base_url)
    }

    async fn discover_status(&self) -> ProviderDiscoveryStatus {
        let has_key = read_provider_secret(&*self.secrets, AgentProviderId::GeminiApi, false)
            .ok()
            .flatten()
            .is_some();
        ProviderDiscoveryStatus {
            provider_id: AgentProviderId::GeminiApi,
            transport_kind: AgentTransportKind::DirectHttpSse,
            auth_status: if has_key {
                ProviderAuthStatus::Authenticated
            } else {
                ProviderAuthStatus::Unauthenticated
            },
            verification_state: VerificationState::UnverifiedNoCredentials,
            capabilities: self.default_capabilities(),
            binary_path: None,
            binary_version: None,
            notes: if has_key {
                format!("Gemini API key present; endpoint {}", self.base_url)
            } else {
                "Gemini API key not configured".into()
            },
        }
    }

    async fn list_models(&self) -> Result<Vec<ProviderModelInfo>> {
        let url = format!("{}/v1beta/models", self.base_url);
        self.offline
            .check_url_allowed("gemini list_models", &url)?;
        let key = read_provider_secret(&*self.secrets, AgentProviderId::GeminiApi, true)?
            .expect("required secret");
        self.scrubber.register_secret(key.clone());

        let client = build_http_client(&url)?;
        let resp = client
            .get(&url)
            .header("x-goog-api-key", &key)
            .send()
            .await
            .map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?;

        if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 {
            return Err(WorkerError::Auth {
                provider: "gemini_api".into(),
                message: format!("HTTP {} from Gemini /v1beta/models", resp.status().as_u16()),
            });
        }
        if !resp.status().is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(WorkerError::Transport(self.scrubber.redact(&text)));
        }

        let payload: Value = resp
            .json()
            .await
            .map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?;
        let mut models = Vec::new();
        if let Some(arr) = payload.get("models").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                    let id = name.strip_prefix("models/").unwrap_or(name).to_string();
                    let display = item
                        .get("displayName")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&id)
                        .to_string();
                    let mut caps = self.default_capabilities();
                    caps.context_window_tokens =
                        item.get("inputTokenLimit").and_then(|v| v.as_u64());
                    models.push(ProviderModelInfo {
                        id,
                        display_name: display,
                        provider_id: AgentProviderId::GeminiApi,
                        capabilities: caps,
                        is_live_discovered: true,
                    });
                }
            }
        }
        Ok(models)
    }

    async fn stream_turn(
        &self,
        request: AgentTurnRequest,
        events_tx: mpsc::Sender<AgentStreamEvent>,
        cancel: CancellationToken,
    ) -> Result<()> {
        let model_slug = request
            .model_id
            .strip_prefix("models/")
            .unwrap_or(&request.model_id);
        let url = format!(
            "{}/v1beta/models/{}:streamGenerateContent?alt=sse",
            self.base_url, model_slug
        );
        self.offline
            .check_url_allowed("gemini stream_turn", &url)?;
        let key = read_provider_secret(&*self.secrets, AgentProviderId::GeminiApi, true)?
            .expect("required secret");
        self.scrubber.register_secret(key.clone());

        let system_prompt: String = request
            .messages
            .iter()
            .filter(|m| m.role == MessageRole::System)
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");

        let contents: Vec<Value> = request
            .messages
            .iter()
            .filter(|m| m.role != MessageRole::System)
            .map(|m| {
                let role = if m.role == MessageRole::Assistant {
                    "model"
                } else {
                    "user"
                };
                json!({
                    "role": role,
                    "parts": [{ "text": m.content }]
                })
            })
            .collect();

        let mut body = json!({ "contents": contents });
        if !system_prompt.is_empty() {
            body["systemInstruction"] = json!({
                "parts": [{ "text": system_prompt }]
            });
        }
        if !request.tools.is_empty() {
            let decls: Vec<Value> = request
                .tools
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters_schema
                    })
                })
                .collect();
            body["tools"] = json!([{ "functionDeclarations": decls }]);
        }

        let client = build_http_client(&url)?;
        let resp = tokio::select! {
            r = client
                .post(&url)
                .header("x-goog-api-key", &key)
                .json(&body)
                .send() => r.map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?,
            _ = cancel.cancelled() => return Err(WorkerError::Cancelled),
        };

        if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 {
            return Err(WorkerError::Auth {
                provider: "gemini_api".into(),
                message: format!("HTTP {} authentication rejected", resp.status().as_u16()),
            });
        }
        if !resp.status().is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(WorkerError::Transport(self.scrubber.redact(&text)));
        }

        let mut stream = resp.bytes_stream();
        let mut buf = String::new();
        let mut finish_reason = None;

        loop {
            let chunk = tokio::select! {
                c = stream.next() => c,
                _ = cancel.cancelled() => return Err(WorkerError::Cancelled),
            };
            let Some(chunk_res) = chunk else {
                break;
            };
            let bytes = chunk_res
                .map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?;
            buf.push_str(&String::from_utf8_lossy(&bytes));

            while let Some(pos) = buf.find('\n') {
                let line = buf[..pos].trim_end_matches('\r').to_string();
                buf.drain(..=pos);
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let Ok(val) = serde_json::from_str::<Value>(data.trim()) else {
                    continue;
                };

                if let Some(usage) = val.get("usageMetadata") {
                    let _ = events_tx
                        .send(AgentStreamEvent::Usage {
                            usage: TokenUsage {
                                input_tokens: usage.get("promptTokenCount").and_then(|v| v.as_u64()),
                                output_tokens: usage
                                    .get("candidatesTokenCount")
                                    .and_then(|v| v.as_u64()),
                                total_tokens: usage.get("totalTokenCount").and_then(|v| v.as_u64()),
                            },
                        })
                        .await;
                }
                if let Some(cand) = val
                    .get("candidates")
                    .and_then(|c| c.as_array())
                    .and_then(|a| a.first())
                {
                    if let Some(fr) = cand.get("finishReason").and_then(|v| v.as_str()) {
                        finish_reason = Some(fr.to_string());
                    }
                    if let Some(parts) = cand.pointer("/content/parts").and_then(|p| p.as_array()) {
                        for part in parts {
                            if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                                let _ = events_tx
                                    .send(AgentStreamEvent::TextDelta { text: t.to_string() })
                                    .await;
                            }
                            if let Some(fc) = part.get("functionCall") {
                                let name = fc
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                                let _ = events_tx
                                    .send(AgentStreamEvent::ToolCall {
                                        call: ToolCallProposal {
                                            call_id: format!("call_{}", Uuid::new_v4().simple()),
                                            name,
                                            arguments: args,
                                        },
                                    })
                                    .await;
                            }
                        }
                    }
                }
            }
        }

        let _ = events_tx
            .send(AgentStreamEvent::Done { finish_reason })
            .await;
        Ok(())
    }
}

// ============================================================================
// Authenticated CLI Harness Adapters (Codex CLI, Claude Code CLI, Gemini CLI)
// Never scrapes or reads auth files; uses official structured CLI protocols only.
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliHarnessKind {
    Codex,
    ClaudeCode,
    Gemini,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliAuthProbe {
    pub auth_status: ProviderAuthStatus,
    pub verification_state: VerificationState,
    pub detail: String,
}

/// Normalizes and validates reasoning effort against officially supported Codex CLI levels.
pub fn normalize_reasoning_effort(raw: Option<&str>) -> Option<&'static str> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("low") => Some("low"),
        Some("medium") => Some("medium"),
        Some("high") => Some("high"),
        Some("xhigh") => Some("xhigh"),
        _ => None,
    }
}

/// Probes authentication status using ONLY official CLI subcommands (never reads or scrapes
/// `~/.codex`, `~/.claude`, or `~/.gemini` credential files!).
pub fn probe_cli_auth_sync(kind: CliHarnessKind, binary_path: &Path) -> CliAuthProbe {
    let scrubber = SecretScrubber::new(Vec::<String>::new());
    match kind {
        CliHarnessKind::Codex => {
            let output = std::process::Command::new(binary_path)
                .args(["login", "status"])
                .env("PATH", augmented_cli_path(Some(binary_path)))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output();
            match output {
                Ok(out) => {
                    let stdout = scrubber.redact(&String::from_utf8_lossy(&out.stdout));
                    let stderr = scrubber.redact(&String::from_utf8_lossy(&out.stderr));
                    let combined = format!("{stdout}\n{stderr}");
                    let lower = combined.to_ascii_lowercase();
                    let first_line = stdout
                        .lines()
                        .map(str::trim)
                        .find(|l| !l.is_empty() && !l.starts_with("WARNING:"))
                        .or_else(|| {
                            stderr
                                .lines()
                                .map(str::trim)
                                .find(|l| !l.is_empty() && !l.starts_with("WARNING:"))
                        })
                        .unwrap_or("")
                        .to_string();

                    if out.status.success() && lower.contains("logged in") {
                        let detail = if first_line.is_empty() {
                            "Authenticated via Codex CLI".to_string()
                        } else {
                            first_line
                        };
                        CliAuthProbe {
                            auth_status: ProviderAuthStatus::Authenticated,
                            verification_state: VerificationState::LiveVerified,
                            detail,
                        }
                    } else if lower.contains("operation not permitted")
                        || lower.contains("permission denied")
                    {
                        CliAuthProbe {
                            auth_status: ProviderAuthStatus::CliDetectedUnverified,
                            verification_state: VerificationState::UnverifiedNoCredentials,
                            detail: "Codex CLI detected; auth probe blocked by sandbox/permissions."
                                .into(),
                        }
                    } else {
                        CliAuthProbe {
                            auth_status: ProviderAuthStatus::Unauthenticated,
                            verification_state: VerificationState::UnverifiedNoCredentials,
                            detail: if first_line.is_empty() {
                                "Codex CLI not signed in. Run `codex login` in Terminal.".into()
                            } else {
                                format!(
                                    "Codex CLI not signed in ({first_line}). Run `codex login` in Terminal."
                                )
                            },
                        }
                    }
                }
                Err(_) => CliAuthProbe {
                    auth_status: ProviderAuthStatus::CliDetectedUnverified,
                    verification_state: VerificationState::UnverifiedNoCredentials,
                    detail: "Codex CLI detected; unable to execute `codex login status`.".into(),
                },
            }
        }
        CliHarnessKind::ClaudeCode => {
            let output = std::process::Command::new(binary_path)
                .args(["auth", "status"])
                .env("PATH", augmented_cli_path(Some(binary_path)))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output();
            if let Ok(out) = output {
                let stdout = scrubber.redact(&String::from_utf8_lossy(&out.stdout));
                let lower = stdout.to_ascii_lowercase();
                if out.status.success()
                    && (lower.contains("\"loggedin\":true")
                        || lower.contains("\"logged_in\":true")
                        || lower.contains("logged in"))
                {
                    return CliAuthProbe {
                        auth_status: ProviderAuthStatus::Authenticated,
                        verification_state: VerificationState::LiveVerified,
                        detail: "Authenticated via Claude Code CLI".into(),
                    };
                }
            }
            CliAuthProbe {
                auth_status: ProviderAuthStatus::CliDetectedUnverified,
                verification_state: VerificationState::UnverifiedNoCredentials,
                detail: "Official CLI binary detected; authentication is managed exclusively by the CLI (zero token scraping).".into(),
            }
        }
        CliHarnessKind::Gemini => CliAuthProbe {
            auth_status: ProviderAuthStatus::CliDetectedUnverified,
            verification_state: VerificationState::UnverifiedNoCredentials,
            detail: "Official CLI binary detected; authentication is managed exclusively by the CLI (zero token scraping).".into(),
        },
    }
}

pub struct CliAgentProvider {
    kind: CliHarnessKind,
    binary_override: Option<PathBuf>,
    working_dir: PathBuf,
    mode: AgentMode,
    ephemeral: bool,
    system_context: Option<String>,
    offline: OfflineModeGuard,
    scrubber: SecretScrubber,
}

impl CliAgentProvider {
    pub fn new(
        kind: CliHarnessKind,
        working_dir: impl Into<PathBuf>,
        offline: OfflineModeGuard,
        scrubber: SecretScrubber,
    ) -> Self {
        Self {
            kind,
            binary_override: None,
            working_dir: working_dir.into(),
            mode: AgentMode::Ask,
            ephemeral: false,
            system_context: None,
            offline,
            scrubber,
        }
    }

    pub fn with_binary(mut self, binary: impl Into<PathBuf>) -> Self {
        self.binary_override = Some(binary.into());
        self
    }

    pub fn with_mode(mut self, mode: AgentMode) -> Self {
        self.mode = mode;
        self
    }

    pub fn with_ephemeral(mut self, ephemeral: bool) -> Self {
        self.ephemeral = ephemeral;
        self
    }

    pub fn with_system_context(mut self, context: impl Into<String>) -> Self {
        let ctx = context.into();
        if !ctx.trim().is_empty() {
            self.system_context = Some(ctx);
        }
        self
    }

    fn binary_name(&self) -> &'static str {
        match self.kind {
            CliHarnessKind::Codex => "codex",
            CliHarnessKind::ClaudeCode => "claude",
            CliHarnessKind::Gemini => "gemini",
        }
    }

    fn resolve_binary(&self) -> Option<PathBuf> {
        if let Some(ref b) = self.binary_override {
            return b.exists().then(|| b.clone());
        }
        resolve_cli_binary(self.binary_name())
    }

    fn capabilities(&self) -> ProviderCapabilities {
        match self.kind {
            CliHarnessKind::Codex => ProviderCapabilities {
                supports_model_list: false,
                supports_tools: true,
                supports_vision: true,
                supports_streaming: true,
                supports_resume: true,
                supports_reasoning_effort: true,
                context_window_tokens: None,
            },
            CliHarnessKind::ClaudeCode => ProviderCapabilities {
                supports_model_list: false,
                supports_tools: true,
                supports_vision: true,
                supports_streaming: true,
                supports_resume: true,
                supports_reasoning_effort: true,
                context_window_tokens: None,
            },
            CliHarnessKind::Gemini => ProviderCapabilities {
                supports_model_list: false,
                supports_tools: true,
                supports_vision: true,
                supports_streaming: true,
                supports_resume: false,
                supports_reasoning_effort: false,
                context_window_tokens: None,
            },
        }
    }

    fn codex_sandbox_mode(&self) -> &'static str {
        match self.mode {
            AgentMode::Ask | AgentMode::Plan => "read-only",
            AgentMode::Agent => "workspace-write",
        }
    }

    fn compose_prompt(&self, request: &AgentTurnRequest) -> String {
        let user_prompt = request
            .messages
            .iter()
            .filter(|m| m.role == MessageRole::User)
            .map(|m| m.content.as_str())
            .last()
            .unwrap_or("")
            .trim();

        // When resuming an existing Codex/Claude thread, send the user prompt with a minimal
        // mode reminder only if system messages were explicitly attached.
        let system_msgs: Vec<&str> = request
            .messages
            .iter()
            .filter(|m| m.role == MessageRole::System && !m.content.trim().is_empty())
            .map(|m| m.content.as_str())
            .collect();

        if request.resume_thread_id.is_some() && system_msgs.is_empty() && self.system_context.is_none() {
            return user_prompt.to_string();
        }

        let mut sections: Vec<String> = Vec::new();
        let mode_directive = match self.mode {
            AgentMode::Ask => {
                "[SilicoKit Mode: ASK (Read-Only)] Answer concisely using read-only inspection only. Do not modify files or execute mutating commands."
            }
            AgentMode::Plan => {
                "[SilicoKit Mode: PLAN (Approval Required)] Produce a structured, numbered research/action plan (inputs, scientific model, parameters, validation checks, expected outputs). Do not modify files or execute runs until the researcher approves."
            }
            AgentMode::Agent => {
                "[SilicoKit Mode: AGENT (Project-Scoped)] Work strictly inside the active project directory. Clearly summarize any proposed scientific run, file write, or MCP tool call."
            }
        };

        if self.binary_override.is_none() {
            sections.push(mode_directive.to_string());
            if let Some(ref ctx) = self.system_context {
                sections.push(ctx.clone());
            }
            for s in system_msgs {
                sections.push(s.to_string());
            }
            sections.push(format!("User request:\n{user_prompt}"));
            sections.join("\n\n")
        } else {
            // Preserve raw prompt for deterministic mock CLI tests.
            user_prompt.to_string()
        }
    }

    pub fn build_cli_args(&self, request: &AgentTurnRequest) -> Vec<String> {
        let prompt = self.compose_prompt(request);

        match self.kind {
            CliHarnessKind::Codex => {
                let sandbox = self.codex_sandbox_mode();
                let mut args = vec!["exec".to_string()];
                if let Some(ref tid) = request.resume_thread_id {
                    args.push("resume".to_string());
                    args.push("--json".to_string());
                    args.push("--skip-git-repo-check".to_string());
                    if self.ephemeral {
                        args.push("--ephemeral".to_string());
                    }
                    args.push("-c".to_string());
                    args.push(format!("sandbox_mode=\"{sandbox}\""));
                    if !request.model_id.is_empty() && request.model_id != "cli-default" {
                        args.push("-m".to_string());
                        args.push(request.model_id.clone());
                    }
                    if let Some(eff) = normalize_reasoning_effort(request.reasoning_effort.as_deref())
                    {
                        args.push("-c".to_string());
                        args.push(format!("model_reasoning_effort=\"{eff}\""));
                    }
                    args.push(tid.clone());
                    args.push(prompt);
                } else {
                    args.push("--json".to_string());
                    args.push("--skip-git-repo-check".to_string());
                    args.push("-C".to_string());
                    args.push(self.working_dir.display().to_string());
                    args.push("-s".to_string());
                    args.push(sandbox.to_string());
                    if self.ephemeral {
                        args.push("--ephemeral".to_string());
                    }
                    if !request.model_id.is_empty() && request.model_id != "cli-default" {
                        args.push("-m".to_string());
                        args.push(request.model_id.clone());
                    }
                    if let Some(eff) = normalize_reasoning_effort(request.reasoning_effort.as_deref())
                    {
                        args.push("-c".to_string());
                        args.push(format!("model_reasoning_effort=\"{eff}\""));
                    }
                    args.push(prompt);
                }
                args
            }
            CliHarnessKind::ClaudeCode => {
                let mut args = vec![
                    "-p".to_string(),
                    prompt,
                    "--output-format".to_string(),
                    "stream-json".to_string(),
                    "--verbose".to_string(),
                    "--include-partial-messages".to_string(),
                ];
                if let Some(ref tid) = request.resume_thread_id {
                    args.push("--resume".to_string());
                    args.push(tid.clone());
                }
                if !request.model_id.is_empty() && request.model_id != "cli-default" {
                    args.push("--model".to_string());
                    args.push(request.model_id.clone());
                }
                args
            }
            CliHarnessKind::Gemini => {
                let mut args = vec![
                    "-p".to_string(),
                    prompt,
                    "--output-format".to_string(),
                    "stream-json".to_string(),
                ];
                if !request.model_id.is_empty() && request.model_id != "cli-default" {
                    args.push("--model".to_string());
                    args.push(request.model_id.clone());
                }
                args
            }
        }
    }
}

#[async_trait]
impl AgentProvider for CliAgentProvider {
    fn provider_id(&self) -> AgentProviderId {
        match self.kind {
            CliHarnessKind::Codex => AgentProviderId::CodexCli,
            CliHarnessKind::ClaudeCode => AgentProviderId::ClaudeCodeCli,
            CliHarnessKind::Gemini => AgentProviderId::GeminiCli,
        }
    }

    fn transport_kind(&self) -> AgentTransportKind {
        match self.kind {
            CliHarnessKind::Codex => AgentTransportKind::CliJsonRpc,
            CliHarnessKind::ClaudeCode | CliHarnessKind::Gemini => AgentTransportKind::CliNdjson,
        }
    }

    fn destination_url(&self) -> String {
        format!("cli://{}", self.binary_name())
    }

    async fn discover_status(&self) -> ProviderDiscoveryStatus {
        let Some(path) = self.resolve_binary() else {
            return ProviderDiscoveryStatus {
                provider_id: self.provider_id(),
                transport_kind: self.transport_kind(),
                auth_status: ProviderAuthStatus::BinaryMissing,
                verification_state: VerificationState::UnverifiedNoCredentials,
                capabilities: self.capabilities(),
                binary_path: None,
                binary_version: None,
                notes: format!(
                    "'{}' binary not found in PATH; install official CLI to enable.",
                    self.binary_name()
                ),
            };
        };

        let version_out = Command::new(&path)
            .arg("--version")
            .env("PATH", augmented_cli_path(Some(&path)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .ok()
            .filter(|o| o.status.success())
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty() && !l.starts_with("WARNING:"))
                    .unwrap_or("")
                    .to_string()
            })
            .filter(|s| !s.is_empty());

        // Never inspect or scrape ~/.codex, ~/.claude, or ~/.gemini token files!
        // Use only official CLI subcommands (`codex login status`, `claude auth status`).
        let kind = self.kind;
        let path_for_probe = path.clone();
        let probe = tokio::task::spawn_blocking(move || probe_cli_auth_sync(kind, &path_for_probe))
            .await
            .unwrap_or_else(|_| CliAuthProbe {
                auth_status: ProviderAuthStatus::CliDetectedUnverified,
                verification_state: VerificationState::UnverifiedNoCredentials,
                detail: "CLI detected; auth status probe did not complete.".into(),
            });

        ProviderDiscoveryStatus {
            provider_id: self.provider_id(),
            transport_kind: self.transport_kind(),
            auth_status: probe.auth_status,
            verification_state: probe.verification_state,
            capabilities: self.capabilities(),
            binary_path: Some(path),
            binary_version: version_out,
            notes: probe.detail,
        }
    }

    async fn list_models(&self) -> Result<Vec<ProviderModelInfo>> {
        // Official CLIs manage model selection directly; expose CLI-managed default first.
        Ok(vec![ProviderModelInfo {
            id: "cli-default".to_string(),
            display_name: format!("{} (CLI-managed default)", self.binary_name()),
            provider_id: self.provider_id(),
            capabilities: self.capabilities(),
            is_live_discovered: false,
        }])
    }

    async fn stream_turn(
        &self,
        request: AgentTurnRequest,
        events_tx: mpsc::Sender<AgentStreamEvent>,
        cancel: CancellationToken,
    ) -> Result<()> {
        // External CLI providers contact remote provider APIs unless overridden by a local test shim.
        if self.binary_override.is_none() {
            self.offline.check_network_allowed(
                &format!("{} CLI turn", self.binary_name()),
                Some(self.binary_name()),
            )?;
        }

        let binary = self.resolve_binary().ok_or_else(|| WorkerError::NotFound(format!(
            "CLI binary '{}' not found",
            self.binary_name()
        )))?;

        let args = self.build_cli_args(&request);
        let mut cmd = Command::new(&binary);
        cmd.args(&args)
            .current_dir(&self.working_dir)
            .env("PATH", augmented_cli_path(Some(&binary)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = cmd.spawn()?;
        let pid = child.id();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| WorkerError::Protocol("CLI stdout unavailable".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| WorkerError::Protocol("CLI stderr unavailable".into()))?;

        let stderr_handle = tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut acc = String::new();
            let mut line = String::new();
            while let Ok(n) = reader.read_line(&mut line).await {
                if n == 0 {
                    break;
                }
                if acc.len() < 8192 {
                    acc.push_str(&line);
                }
                line.clear();
            }
            acc
        });

        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let mut emitted_item_text_lens: HashMap<String, usize> = HashMap::new();
        let mut turn_error: Option<String> = None;

        loop {
            line.clear();
            let read_res = tokio::select! {
                r = reader.read_line(&mut line) => r?,
                _ = cancel.cancelled() => {
                    if let Some(p) = pid {
                        let _ = crate::rpc::signal_process_group(p, "TERM");
                    }
                    let _ = tokio::time::timeout(Duration::from_millis(200), child.wait()).await;
                    if let Some(p) = pid {
                        let _ = crate::rpc::signal_process_group(p, "KILL");
                    }
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    return Err(WorkerError::Cancelled);
                }
            };
            if read_res == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                let ev_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");

                if let Some(sid) = val
                    .get("session_id")
                    .or_else(|| val.get("thread_id"))
                    .and_then(|v| v.as_str())
                {
                    let _ = events_tx
                        .send(AgentStreamEvent::SessionId {
                            external_thread_id: sid.to_string(),
                        })
                        .await;
                }

                // Codex structured error events
                if ev_type == "error" || ev_type == "turn.failed" {
                    if let Some(msg) = val
                        .get("message")
                        .or_else(|| val.pointer("/error/message"))
                        .and_then(|v| v.as_str())
                    {
                        turn_error = Some(self.scrubber.redact(msg));
                    }
                }

                // Codex turn.completed usage reporting
                if ev_type == "turn.completed" {
                    if let Some(usage) = val.get("usage").filter(|u| u.is_object()) {
                        let input_tokens = usage.get("input_tokens").and_then(|v| v.as_u64());
                        let output_tokens = usage.get("output_tokens").and_then(|v| v.as_u64());
                        let total_tokens = match (input_tokens, output_tokens) {
                            (Some(i), Some(o)) => Some(i + o),
                            _ => usage.get("total_tokens").and_then(|v| v.as_u64()),
                        };
                        let _ = events_tx
                            .send(AgentStreamEvent::Usage {
                                usage: TokenUsage {
                                    input_tokens,
                                    output_tokens,
                                    total_tokens,
                                },
                            })
                            .await;
                    }
                }

                // Codex item.* events vs generic Claude/Gemini NDJSON events
                if ev_type == "item.started" || ev_type == "item.updated" || ev_type == "item.completed" {
                    if let Some(item) = val.get("item") {
                        let item_type = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
                        let item_id = item
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("item_default")
                            .to_string();

                        match item_type {
                            "agent_message" | "message" => {
                                if let Some(full_text) = extract_codex_item_text(item) {
                                    let prev_len =
                                        emitted_item_text_lens.get(&item_id).copied().unwrap_or(0);
                                    if full_text.len() > prev_len && full_text.is_char_boundary(prev_len)
                                    {
                                        let delta = &full_text[prev_len..];
                                        if !delta.is_empty() {
                                            let _ = events_tx
                                                .send(AgentStreamEvent::TextDelta {
                                                    text: self.scrubber.redact(delta),
                                                })
                                                .await;
                                        }
                                        emitted_item_text_lens.insert(item_id, full_text.len());
                                    }
                                }
                            }
                            "command_execution" if ev_type == "item.completed" => {
                                let command = item
                                    .get("command")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let exit_code = item.get("exit_code").and_then(|v| v.as_i64());
                                let status = item
                                    .get("status")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("completed");
                                let output_excerpt = item
                                    .get("aggregated_output")
                                    .and_then(|v| v.as_str())
                                    .map(|s| truncate_utf8(&self.scrubber.redact(s), 512))
                                    .unwrap_or_default();
                                let _ = events_tx
                                    .send(AgentStreamEvent::ToolCall {
                                        call: ToolCallProposal {
                                            call_id: item_id,
                                            name: "codex_shell".into(),
                                            arguments: json!({
                                                "command": self.scrubber.redact(&command),
                                                "status": status,
                                                "exit_code": exit_code,
                                                "output_excerpt": output_excerpt,
                                            }),
                                        },
                                    })
                                    .await;
                            }
                            "file_change" if ev_type == "item.completed" => {
                                let changes = item.get("changes").cloned().unwrap_or_else(|| json!([]));
                                let _ = events_tx
                                    .send(AgentStreamEvent::ToolCall {
                                        call: ToolCallProposal {
                                            call_id: item_id,
                                            name: "codex_file_change".into(),
                                            arguments: self.scrubber.redact_json(&json!({ "changes": changes })),
                                        },
                                    })
                                    .await;
                            }
                            "mcp_tool_call" if ev_type == "item.completed" => {
                                let tool_name = item
                                    .get("tool")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("mcp_tool")
                                    .to_string();
                                let server = item.get("server").and_then(|v| v.as_str()).unwrap_or("mcp");
                                let args_val = item
                                    .get("arguments")
                                    .cloned()
                                    .unwrap_or_else(|| json!({}));
                                let _ = events_tx
                                    .send(AgentStreamEvent::ToolCall {
                                        call: ToolCallProposal {
                                            call_id: item_id,
                                            name: tool_name,
                                            arguments: self.scrubber.redact_json(&json!({
                                                "server": server,
                                                "arguments": args_val,
                                            })),
                                        },
                                    })
                                    .await;
                            }
                            "reasoning" => {
                                // Internal reasoning summaries are intentionally not merged into final answer deltas.
                            }
                            _ => {
                                if let Some(text) = extract_cli_text_delta(&val) {
                                    let _ = events_tx
                                        .send(AgentStreamEvent::TextDelta {
                                            text: self.scrubber.redact(&text),
                                        })
                                        .await;
                                }
                            }
                        }
                    }
                    continue;
                }

                if let Some(text) = extract_cli_text_delta(&val) {
                    let _ = events_tx
                        .send(AgentStreamEvent::TextDelta {
                            text: self.scrubber.redact(&text),
                        })
                        .await;
                }
                if let Some(tc) = extract_cli_tool_call(&val) {
                    let _ = events_tx.send(AgentStreamEvent::ToolCall { call: tc }).await;
                }
            }
        }

        let status = child.wait().await?;
        let stderr_text = stderr_handle.await.unwrap_or_default();
        if let Some(err_msg) = turn_error {
            let lower = err_msg.to_ascii_lowercase();
            if lower.contains("auth") || lower.contains("login") || lower.contains("401") {
                return Err(WorkerError::Auth {
                    provider: self.provider_id().as_str().into(),
                    message: truncate_utf8(&err_msg, 512),
                });
            }
            if !status.success() {
                return Err(WorkerError::Transport(truncate_utf8(&err_msg, 1024)));
            }
        }
        if !status.success() {
            let redacted = self.scrubber.redact(&stderr_text);
            let lower = redacted.to_ascii_lowercase();
            if lower.contains("auth") || lower.contains("login") || lower.contains("401") {
                return Err(WorkerError::Auth {
                    provider: self.provider_id().as_str().into(),
                    message: truncate_utf8(&redacted, 512),
                });
            }
            return Err(WorkerError::Crashed {
                exit_code: status.code(),
                stderr_excerpt: truncate_utf8(&redacted, 1024),
            });
        }

        let _ = events_tx
            .send(AgentStreamEvent::Done {
                finish_reason: Some("stop".into()),
            })
            .await;
        Ok(())
    }
}

fn extract_codex_item_text(item: &Value) -> Option<String> {
    if let Some(s) = item.get("text").and_then(|v| v.as_str()) {
        return Some(s.to_string());
    }
    if let Some(parts) = item.get("content").and_then(|v| v.as_array()) {
        let joined: String = parts
            .iter()
            .filter_map(|p| p.get("text").and_then(|v| v.as_str()))
            .collect::<Vec<_>>()
            .join("");
        if !joined.is_empty() {
            return Some(joined);
        }
    }
    None
}

fn extract_cli_text_delta(val: &Value) -> Option<String> {
    if let Some(s) = val.pointer("/delta/text").and_then(|v| v.as_str()) {
        return Some(s.to_string());
    }
    if let Some(s) = val.get("text").and_then(|v| v.as_str()) {
        return Some(s.to_string());
    }
    if let Some(s) = val.pointer("/item/text").and_then(|v| v.as_str()) {
        return Some(s.to_string());
    }
    if let Some(s) = val.pointer("/message/content/0/text").and_then(|v| v.as_str()) {
        return Some(s.to_string());
    }
    None
}

fn extract_cli_tool_call(val: &Value) -> Option<ToolCallProposal> {
    if val.get("type").and_then(|v| v.as_str()) == Some("tool_use")
        || val.get("type").and_then(|v| v.as_str()) == Some("tool_call")
    {
        let name = val.get("name").and_then(|v| v.as_str())?.to_string();
        let call_id = val
            .get("id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("call_{}", Uuid::new_v4().simple()));
        let arguments = val
            .get("input")
            .or_else(|| val.get("arguments"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        return Some(ToolCallProposal {
            call_id,
            name,
            arguments,
        });
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| (m.permissions().mode() & 0o111) != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Standard macOS/Unix CLI installation directories that Finder/Dock-launched `.app`
/// bundles miss because macOS passes bare `PATH=/usr/bin:/bin:/usr/sbin:/sbin`.
pub fn standard_cli_search_dirs() -> Vec<PathBuf> {
    let mut dirs_list: Vec<PathBuf> = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/opt/homebrew/sbin"),
        PathBuf::from("/opt/homebrew/opt/node/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/local/sbin"),
    ];

    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        dirs_list.push(home.join(".local/bin"));
        dirs_list.push(home.join(".npm-global/bin"));
        dirs_list.push(home.join(".volta/bin"));
        dirs_list.push(home.join(".bun/bin"));
        dirs_list.push(home.join(".cargo/bin"));
        dirs_list.push(home.join(".asdf/shims"));
        dirs_list.push(home.join(".local/share/mise/shims"));

        // Include newest nvm / fnm Node bin directories if installed.
        let nvm_versions = home.join(".nvm/versions/node");
        if let Ok(entries) = std::fs::read_dir(&nvm_versions) {
            let mut versions: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|x| x.path().join("bin")))
                .filter(|p| p.is_dir())
                .collect();
            versions.sort();
            versions.reverse();
            dirs_list.extend(versions);
        }
        let fnm_versions = home.join(".fnm/node-versions");
        if let Ok(entries) = std::fs::read_dir(&fnm_versions) {
            let mut versions: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|x| x.path().join("installation/bin")))
                .filter(|p| p.is_dir())
                .collect();
            versions.sort();
            versions.reverse();
            dirs_list.extend(versions);
        }
    }

    dirs_list.push(PathBuf::from("/usr/bin"));
    dirs_list.push(PathBuf::from("/bin"));
    dirs_list.push(PathBuf::from("/usr/sbin"));
    dirs_list.push(PathBuf::from("/sbin"));
    dirs_list
}

/// Resolves a CLI binary (`codex`, `claude`, `gemini`, `uv`, etc.) by searching current `PATH`
/// first and then standard macOS/Homebrew/user bin directories so Finder-launched `.app` bundles
/// discover user-installed CLIs even under bare `PATH=/usr/bin:/bin`.
pub fn resolve_cli_binary(binary: &str) -> Option<PathBuf> {
    resolve_cli_binary_in(binary, std::env::var_os("PATH").as_deref())
}

/// Pure helper allowing deterministic testing under any explicit `PATH` (e.g. bare Finder `PATH=/usr/bin:/bin`).
pub fn resolve_cli_binary_in(binary: &str, path_var: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    if binary.is_empty() {
        return None;
    }
    let direct = Path::new(binary);
    if direct.components().count() > 1 {
        return is_executable_file(direct).then(|| direct.to_path_buf());
    }

    if let Some(pv) = path_var {
        for dir in std::env::split_paths(pv) {
            let candidate = dir.join(binary);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }

    for dir in standard_cli_search_dirs() {
        let candidate = dir.join(binary);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }

    None
}

/// Builds an augmented `PATH` for spawning resolved CLI binaries from a macOS `.app` bundle
/// so `#!/usr/bin/env node` and companion tools work reliably even when launched from Finder.
pub fn augmented_cli_path(binary_path: Option<&Path>) -> std::ffi::OsString {
    let mut dirs_out: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    let mut push_dir = |p: PathBuf| {
        if !p.as_os_str().is_empty() && seen.insert(p.clone()) {
            dirs_out.push(p);
        }
    };

    if let Some(parent) = binary_path.and_then(|p| p.parent()) {
        push_dir(parent.to_path_buf());
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            push_dir(dir);
        }
    }
    for dir in standard_cli_search_dirs() {
        if dir.is_dir() {
            push_dir(dir);
        }
    }

    std::env::join_paths(dirs_out).unwrap_or_else(|_| {
        std::ffi::OsString::from("/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin")
    })
}

pub fn find_in_path(binary: &str) -> Option<PathBuf> {
    resolve_cli_binary(binary)
}

// ============================================================================
// Rust-Enforced Tool Permission & Approval Gate (Independent of LLM!)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    ReadOnly,
    LocalWrite,
    HeavyCompute,
    NetworkEgress,
    SystemControl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Pending,
    Approved,
    Denied,
    Expired,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalGrant {
    pub approval_id: String,
    pub tool_name: String,
    pub args_sha256: String,
    pub risk_level: RiskLevel,
    pub decision: ApprovalDecision,
    pub decided_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolAuditEntry {
    pub invocation_id: String,
    pub session_id: String,
    pub tool_name: String,
    pub risk_level: RiskLevel,
    pub args_redacted: Value,
    pub allowed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
    pub reason: String,
    pub timestamp: DateTime<Utc>,
}

/// Hard-forbidden tool names that an agent can NEVER execute (Threat Model §2.5, ADR-012):
/// agents cannot directly forge scientific artifacts, metrics, or assertion evaluations.
const FORBIDDEN_AGENT_TOOLS: &[&str] = &[
    "forge_artifact",
    "write_artifact_record",
    "write_metric_record",
    "forge_metric_record",
    "write_assertion_evaluation",
    "forge_assertion_evaluation",
    "bypass_preflight",
    "read_raw_secret",
];

pub fn canonical_args_sha256(args: &Value) -> String {
    let bytes = serde_json::to_vec(args).unwrap_or_default();
    let digest = Sha256::digest(&bytes);
    hex::encode(digest)
}

/// Rust-enforced permission & approval boundary for all agent tool invocations.
#[derive(Clone)]
pub struct ToolPolicyGate {
    project_root: PathBuf,
    offline: OfflineModeGuard,
    scrubber: SecretScrubber,
    approvals: Arc<RwLock<HashMap<String, ApprovalGrant>>>,
    audit_log: Arc<RwLock<Vec<ToolAuditEntry>>>,
}

impl ToolPolicyGate {
    pub fn new(
        project_root: impl Into<PathBuf>,
        offline: OfflineModeGuard,
        scrubber: SecretScrubber,
    ) -> Self {
        Self {
            project_root: project_root.into(),
            offline,
            scrubber,
            approvals: Arc::new(RwLock::new(HashMap::new())),
            audit_log: Arc::new(RwLock::new(Vec::new())),
        }
    }

    pub fn record_approval(&self, grant: ApprovalGrant) {
        if let Ok(mut map) = self.approvals.write() {
            map.insert(grant.approval_id.clone(), grant);
        }
    }

    pub fn approve_tool_call(
        &self,
        tool_name: &str,
        args: &Value,
        risk_level: RiskLevel,
    ) -> ApprovalGrant {
        let grant = ApprovalGrant {
            approval_id: format!("appr_{}", Uuid::new_v4().simple()),
            tool_name: tool_name.to_string(),
            args_sha256: canonical_args_sha256(args),
            risk_level,
            decision: ApprovalDecision::Approved,
            decided_at: Utc::now(),
            expires_at: None,
        };
        self.record_approval(grant.clone());
        grant
    }

    pub fn deny_tool_call(
        &self,
        tool_name: &str,
        args: &Value,
        risk_level: RiskLevel,
    ) -> ApprovalGrant {
        let grant = ApprovalGrant {
            approval_id: format!("appr_{}", Uuid::new_v4().simple()),
            tool_name: tool_name.to_string(),
            args_sha256: canonical_args_sha256(args),
            risk_level,
            decision: ApprovalDecision::Denied,
            decided_at: Utc::now(),
            expires_at: None,
        };
        self.record_approval(grant.clone());
        grant
    }

    pub fn audit_log(&self) -> Vec<ToolAuditEntry> {
        self.audit_log
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Evaluates whether a tool call is permitted in Rust, completely independent of
    /// LLM instructions, prompt injections, skills, or MCP outputs.
    pub fn authorize(
        &self,
        session_id: &str,
        mode: AgentMode,
        tool_name: &str,
        risk_level: RiskLevel,
        args: &Value,
        approval_id: Option<&str>,
    ) -> Result<ToolAuditEntry> {
        let args_redacted = self.scrubber.redact_json(args);

        // 1. Unconditionally block forbidden scientific-record forgery tools
        if FORBIDDEN_AGENT_TOOLS.contains(&tool_name) {
            let entry = self.push_audit(
                session_id,
                tool_name,
                risk_level,
                args_redacted,
                false,
                approval_id,
                "Agents cannot directly forge artifacts, metrics, assertions, or read raw secrets",
            );
            return Err(WorkerError::ApprovalDenied {
                action: tool_name.into(),
                reason: entry.reason,
            });
        }

        // 2. Enforce project-root containment for any path-like arguments
        for key in ["path", "file_path", "output_path", "artifact_path", "cwd", "dir"] {
            if let Some(p) = args.get(key).and_then(|v| v.as_str()) {
                if let Err(err) = ensure_contained_path(&self.project_root, Path::new(p)) {
                    let _ = self.push_audit(
                        session_id,
                        tool_name,
                        risk_level,
                        args_redacted,
                        false,
                        approval_id,
                        &format!("Path '{p}' escapes project root"),
                    );
                    return Err(err);
                }
            }
        }

        // 3. Offline mode blocks network egress tools regardless of approval
        if risk_level == RiskLevel::NetworkEgress {
            let host = args
                .get("url")
                .and_then(|v| v.as_str())
                .and_then(|u| url::Url::parse(u).ok())
                .and_then(|u| u.host_str().map(|s| s.to_string()))
                .or_else(|| args.get("host").and_then(|v| v.as_str()).map(|s| s.to_string()));
            if let Err(err) = self.offline.check_network_allowed(tool_name, host.as_deref()) {
                let _ = self.push_audit(
                    session_id,
                    tool_name,
                    risk_level,
                    args_redacted,
                    false,
                    approval_id,
                    "Blocked by Offline Mode",
                );
                return Err(err);
            }
        }

        // 4. Mode & risk-level gating
        if risk_level == RiskLevel::ReadOnly {
            let entry = self.push_audit(
                session_id,
                tool_name,
                risk_level,
                args_redacted,
                true,
                approval_id,
                "Read-only project-scoped tool allowed",
            );
            return Ok(entry);
        }

        // Non-read-only tools are strictly forbidden in Plan and Ask modes
        if mode != AgentMode::Agent {
            let reason = format!(
                "Mode '{mode:?}' forbids mutating/compute/network/system tool '{tool_name}'"
            );
            let _ = self.push_audit(
                session_id,
                tool_name,
                risk_level,
                args_redacted,
                false,
                approval_id,
                &reason,
            );
            return Err(WorkerError::ApprovalDenied {
                action: tool_name.into(),
                reason,
            });
        }

        // In Agent mode, all non-read-only tools require explicit user Approval matching exact args hash
        let Some(appr_id) = approval_id else {
            let reason = format!(
                "Explicit user approval required for '{tool_name}' (risk: {risk_level:?})"
            );
            let _ = self.push_audit(
                session_id,
                tool_name,
                risk_level,
                args_redacted,
                false,
                None,
                &reason,
            );
            return Err(WorkerError::ApprovalRequired {
                action: tool_name.into(),
                reason,
            });
        };

        let expected_hash = canonical_args_sha256(args);
        let grant_opt = self
            .approvals
            .read()
            .ok()
            .and_then(|m| m.get(appr_id).cloned());
        let Some(grant) = grant_opt else {
            let reason = format!("Approval '{appr_id}' not found");
            let _ = self.push_audit(
                session_id,
                tool_name,
                risk_level,
                args_redacted,
                false,
                Some(appr_id),
                &reason,
            );
            return Err(WorkerError::ApprovalRequired {
                action: tool_name.into(),
                reason,
            });
        };

        if grant.decision == ApprovalDecision::Denied {
            let reason = "User explicitly denied tool invocation".to_string();
            let _ = self.push_audit(
                session_id,
                tool_name,
                risk_level,
                args_redacted,
                false,
                Some(appr_id),
                &reason,
            );
            return Err(WorkerError::ApprovalDenied {
                action: tool_name.into(),
                reason,
            });
        }

        if grant.decision != ApprovalDecision::Approved
            || grant.tool_name != tool_name
            || grant.args_sha256 != expected_hash
            || grant.expires_at.map(|e| Utc::now() > e).unwrap_or(false)
        {
            let reason =
                "Approval does not match tool name, exact argument digest, or has expired"
                    .to_string();
            let _ = self.push_audit(
                session_id,
                tool_name,
                risk_level,
                args_redacted,
                false,
                Some(appr_id),
                &reason,
            );
            return Err(WorkerError::ApprovalRequired {
                action: tool_name.into(),
                reason,
            });
        }

        let entry = self.push_audit(
            session_id,
            tool_name,
            risk_level,
            args_redacted,
            true,
            Some(appr_id),
            "Approved by user matching exact argument digest",
        );
        Ok(entry)
    }

    #[allow(clippy::too_many_arguments)]
    fn push_audit(
        &self,
        session_id: &str,
        tool_name: &str,
        risk_level: RiskLevel,
        args_redacted: Value,
        allowed: bool,
        approval_id: Option<&str>,
        reason: &str,
    ) -> ToolAuditEntry {
        let entry = ToolAuditEntry {
            invocation_id: format!("inv_{}", Uuid::new_v4().simple()),
            session_id: session_id.to_string(),
            tool_name: tool_name.to_string(),
            risk_level,
            args_redacted,
            allowed,
            approval_id: approval_id.map(|s| s.to_string()),
            reason: reason.to_string(),
            timestamp: Utc::now(),
        };
        if let Ok(mut log) = self.audit_log.write() {
            log.push(entry.clone());
        }
        entry
    }
}

// ============================================================================
// Session / Thread Manager, Bounded Context, Retry Loops & Subagent Bounds
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentLimits {
    pub max_concurrent_sessions: usize,
    pub max_tool_turns_per_step: usize,
    pub max_inline_tool_output_bytes: usize,
    pub max_context_chars: usize,
    pub max_retries: u32,
}

impl Default for AgentLimits {
    fn default() -> Self {
        Self {
            max_concurrent_sessions: 2,
            max_tool_turns_per_step: 15,
            max_inline_tool_output_bytes: 65_536,
            max_context_chars: 120_000,
            max_retries: 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubagentBudget {
    pub max_depth: usize,
    pub current_depth: usize,
    pub max_turns: usize,
    pub timeout_ms: u64,
    pub allowed_tools: HashSet<String>,
}

impl SubagentBudget {
    pub fn spawn_child(&self, requested_tools: &HashSet<String>, max_turns: usize) -> Result<Self> {
        if self.current_depth >= self.max_depth {
            return Err(WorkerError::Validation(format!(
                "subagent max depth {} reached",
                self.max_depth
            )));
        }
        // Subagents can NEVER escalate beyond parent's allowed tools!
        let intersection: HashSet<String> = requested_tools
            .intersection(&self.allowed_tools)
            .cloned()
            .collect();
        Ok(Self {
            max_depth: self.max_depth,
            current_depth: self.current_depth + 1,
            max_turns: max_turns.min(self.max_turns).max(1),
            timeout_ms: self.timeout_ms,
            allowed_tools: intersection,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSessionState {
    pub id: String,
    pub project_id: String,
    pub provider_id: AgentProviderId,
    pub model_id: String,
    pub mode: AgentMode,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_thread_id: Option<String>,
    pub messages: Vec<ChatMessage>,
    pub closed: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub struct AgentSessionManager {
    limits: AgentLimits,
    sessions: Arc<RwLock<HashMap<String, AgentSessionState>>>,
}

impl AgentSessionManager {
    pub fn new(limits: AgentLimits) -> Self {
        Self {
            limits,
            sessions: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn limits(&self) -> &AgentLimits {
        &self.limits
    }

    pub fn create_session(
        &self,
        project_id: impl Into<String>,
        provider_id: AgentProviderId,
        model_id: impl Into<String>,
        mode: AgentMode,
        title: impl Into<String>,
    ) -> Result<AgentSessionState> {
        let mut map = self
            .sessions
            .write()
            .map_err(|_| WorkerError::Protocol("session lock poisoned".into()))?;
        let active_count = map.values().filter(|s| !s.closed).count();
        if active_count >= self.limits.max_concurrent_sessions {
            return Err(WorkerError::QueueFull {
                max_queued: self.limits.max_concurrent_sessions,
            });
        }
        let now = Utc::now();
        let session = AgentSessionState {
            id: format!("sess_{}", Uuid::new_v4().simple()),
            project_id: project_id.into(),
            provider_id,
            model_id: model_id.into(),
            mode,
            title: title.into(),
            parent_session_id: None,
            external_thread_id: None,
            messages: Vec::new(),
            closed: false,
            created_at: now,
            updated_at: now,
        };
        map.insert(session.id.clone(), session.clone());
        Ok(session)
    }

    /// Switching provider or model explicitly forks into a new session (no silent substitution!).
    pub fn fork_session_for_switch(
        &self,
        source_session_id: &str,
        new_provider_id: AgentProviderId,
        new_model_id: impl Into<String>,
    ) -> Result<AgentSessionState> {
        let mut map = self
            .sessions
            .write()
            .map_err(|_| WorkerError::Protocol("session lock poisoned".into()))?;
        let source = map
            .get(source_session_id)
            .cloned()
            .ok_or_else(|| WorkerError::NotFound(format!("session '{source_session_id}'")))?;
        // Close source if at cap, or require space
        let active_count = map.values().filter(|s| !s.closed).count();
        if active_count >= self.limits.max_concurrent_sessions {
            if let Some(src_mut) = map.get_mut(source_session_id) {
                src_mut.closed = true;
            }
        }
        let now = Utc::now();
        let forked = AgentSessionState {
            id: format!("sess_{}", Uuid::new_v4().simple()),
            project_id: source.project_id,
            provider_id: new_provider_id,
            model_id: new_model_id.into(),
            mode: source.mode,
            title: format!("{} (fork)", source.title),
            parent_session_id: Some(source.id),
            external_thread_id: None, // external thread state cannot transfer across providers
            messages: source.messages,
            closed: false,
            created_at: now,
            updated_at: now,
        };
        map.insert(forked.id.clone(), forked.clone());
        Ok(forked)
    }

    pub fn append_message(&self, session_id: &str, mut msg: ChatMessage) -> Result<()> {
        if msg.role == MessageRole::Tool {
            msg.content = truncate_utf8(&msg.content, self.limits.max_inline_tool_output_bytes);
        }
        let mut map = self
            .sessions
            .write()
            .map_err(|_| WorkerError::Protocol("session lock poisoned".into()))?;
        let session = map
            .get_mut(session_id)
            .ok_or_else(|| WorkerError::NotFound(format!("session '{session_id}'")))?;
        session.messages.push(msg);
        // Enforce bounded context budget while preserving any initial system message
        while total_message_chars(&session.messages) > self.limits.max_context_chars
            && session.messages.len() > 2
        {
            let drop_idx = if session.messages[0].role == MessageRole::System {
                1
            } else {
                0
            };
            session.messages.remove(drop_idx);
        }
        session.updated_at = Utc::now();
        Ok(())
    }

    pub fn set_mode(&self, session_id: &str, mode: AgentMode) -> Result<()> {
        let mut map = self
            .sessions
            .write()
            .map_err(|_| WorkerError::Protocol("session lock poisoned".into()))?;
        let session = map
            .get_mut(session_id)
            .ok_or_else(|| WorkerError::NotFound(format!("session '{session_id}'")))?;
        session.mode = mode;
        session.updated_at = Utc::now();
        Ok(())
    }

    pub fn close_session(&self, session_id: &str) -> Result<()> {
        let mut map = self
            .sessions
            .write()
            .map_err(|_| WorkerError::Protocol("session lock poisoned".into()))?;
        let session = map
            .get_mut(session_id)
            .ok_or_else(|| WorkerError::NotFound(format!("session '{session_id}'")))?;
        session.closed = true;
        session.updated_at = Utc::now();
        Ok(())
    }

    pub fn get(&self, session_id: &str) -> Option<AgentSessionState> {
        self.sessions
            .read()
            .ok()
            .and_then(|m| m.get(session_id).cloned())
    }
}

fn total_message_chars(msgs: &[ChatMessage]) -> usize {
    msgs.iter().map(|m| m.content.len()).sum()
}

#[cfg(test)]
mod cli_discovery_tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn cli_discovery_succeeds_under_bare_macos_finder_path() {
        // Simulate Finder/Dock-launched SilicoKit.app with bare PATH=/usr/bin:/bin.
        let bare = OsStr::new("/usr/bin:/bin");

        // Standard macOS search directories MUST include Homebrew & user bins.
        let search_dirs = standard_cli_search_dirs();
        assert!(search_dirs.contains(&PathBuf::from("/opt/homebrew/bin")));
        assert!(search_dirs.contains(&PathBuf::from("/usr/local/bin")));

        // Augmented PATH for child processes MUST include the binary's parent dir & /opt/homebrew/bin.
        let aug = augmented_cli_path(Some(Path::new("/opt/homebrew/bin/codex")));
        let aug_dirs: Vec<PathBuf> = std::env::split_paths(&aug).collect();
        assert_eq!(aug_dirs.first(), Some(&PathBuf::from("/opt/homebrew/bin")));
        assert!(aug_dirs.contains(&PathBuf::from("/usr/bin")));

        // If Homebrew `codex` is installed on this host, bare Finder PATH MUST still discover it!
        if Path::new("/opt/homebrew/bin/codex").is_file() {
            let found = resolve_cli_binary_in("codex", Some(bare));
            assert_eq!(found, Some(PathBuf::from("/opt/homebrew/bin/codex")));
        }
    }

    #[test]
    fn codex_cli_args_match_official_flags_for_modes_reasoning_and_resume() {
        let offline = OfflineModeGuard::new(false);
        let scrubber = SecretScrubber::default();

        // Fresh Ask turn -> read-only sandbox + -C + --skip-git-repo-check + model + reasoning effort
        let ask_cli = CliAgentProvider::new(
            CliHarnessKind::Codex,
            "/tmp/silicokit-proj",
            offline.clone(),
            scrubber.clone(),
        )
        .with_mode(AgentMode::Ask);
        let req = AgentTurnRequest {
            model_id: "o3".into(),
            messages: vec![ChatMessage {
                role: MessageRole::User,
                content: "Explain ESM-2 pooling".into(),
                tool_call_id: None,
                tool_name: None,
                untrusted: false,
            }],
            tools: vec![],
            resume_thread_id: None,
            max_tokens: None,
            reasoning_effort: Some("high".into()),
        };
        let args = ask_cli.build_cli_args(&req);
        assert_eq!(args[0], "exec");
        assert!(args.contains(&"--json".to_string()));
        assert!(args.contains(&"--skip-git-repo-check".to_string()));
        assert!(args.windows(2).any(|w| w == ["-C", "/tmp/silicokit-proj"]));
        assert!(args.windows(2).any(|w| w == ["-s", "read-only"]));
        assert!(args.windows(2).any(|w| w == ["-m", "o3"]));
        assert!(args
            .windows(2)
            .any(|w| w == ["-c", "model_reasoning_effort=\"high\""]));

        // Agent mode -> workspace-write sandbox; cli-default omits -m; invalid effort ignored
        let agent_cli = CliAgentProvider::new(
            CliHarnessKind::Codex,
            "/tmp/silicokit-proj",
            offline.clone(),
            scrubber.clone(),
        )
        .with_mode(AgentMode::Agent);
        let req_default = AgentTurnRequest {
            model_id: "cli-default".into(),
            reasoning_effort: Some("invalid_flag_injection".into()),
            ..req.clone()
        };
        let agent_args = agent_cli.build_cli_args(&req_default);
        assert!(agent_args.windows(2).any(|w| w == ["-s", "workspace-write"]));
        assert!(!agent_args.contains(&"-m".to_string()));
        assert!(!agent_args
            .iter()
            .any(|a| a.contains("invalid_flag_injection")));

        // Resume turn -> `codex exec resume --json --skip-git-repo-check -c sandbox_mode=... <tid> <prompt>`
        let req_resume = AgentTurnRequest {
            model_id: "cli-default".into(),
            resume_thread_id: Some("01a24d82-9b88-7ae2-be2d-93026d6ca578".into()),
            reasoning_effort: Some("medium".into()),
            ..req
        };
        let resume_args = ask_cli.build_cli_args(&req_resume);
        assert_eq!(resume_args[0], "exec");
        assert_eq!(resume_args[1], "resume");
        assert!(resume_args
            .windows(2)
            .any(|w| w == ["-c", "sandbox_mode=\"read-only\""]));
        assert!(resume_args
            .windows(2)
            .any(|w| w == ["-c", "model_reasoning_effort=\"medium\""]));
        assert!(!resume_args.contains(&"-C".to_string()));
        assert!(resume_args.contains(&"01a24d82-9b88-7ae2-be2d-93026d6ca578".to_string()));
    }

    #[tokio::test]
    async fn codex_cli_auth_probe_streaming_dedup_and_cancellation() {
        let tmp = tempfile::TempDir::new().unwrap();
        let offline = OfflineModeGuard::new(false);
        let scrubber = SecretScrubber::default();

        // 1. Authenticated mock codex CLI emits real Codex 0.171.0 JSONL event shapes
        let mock_codex = tmp.path().join("mock_codex.sh");
        std::fs::write(
            &mock_codex,
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "codex-cli 0.171.0-mock"
  exit 0
fi
if [ "$1" = "login" ] && [ "$2" = "status" ]; then
  echo "Logged in using ChatGPT"
  exit 0
fi
echo '{"type":"thread.started","thread_id":"01a24d82-mock-thread"}'
echo '{"type":"turn.started"}'
echo '{"type":"item.completed","item":{"id":"r0","type":"reasoning","text":"internal thinking"}}'
echo '{"type":"item.updated","item":{"id":"m1","type":"agent_message","text":"Hello "}}'
echo '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"Hello scientist"}}'
echo '{"type":"item.completed","item":{"id":"c1","type":"command_execution","command":"ls","status":"completed","exit_code":0,"aggregated_output":"a.fasta"}}'
echo '{"type":"turn.completed","usage":{"input_tokens":100,"output_tokens":12}}'
"#,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&mock_codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let cli = CliAgentProvider::new(
            CliHarnessKind::Codex,
            tmp.path(),
            offline.clone(),
            scrubber.clone(),
        )
        .with_binary(&mock_codex)
        .with_mode(AgentMode::Ask);

        let status = cli.discover_status().await;
        assert_eq!(status.auth_status, ProviderAuthStatus::Authenticated);
        assert_eq!(status.verification_state, VerificationState::LiveVerified);
        assert!(status.notes.contains("Logged in using ChatGPT"));

        let (tx, mut rx) = mpsc::channel(32);
        cli.stream_turn(
            AgentTurnRequest {
                model_id: "cli-default".into(),
                messages: vec![ChatMessage {
                    role: MessageRole::User,
                    content: "hi".into(),
                    tool_call_id: None,
                    tool_name: None,
                    untrusted: false,
                }],
                tools: vec![],
                resume_thread_id: None,
                max_tokens: None,
                reasoning_effort: Some("low".into()),
            },
            tx,
            CancellationToken::new(),
        )
        .await
        .expect("stream turn");

        let mut text = String::new();
        let mut thread_id = None;
        let mut tool_seen = false;
        let mut usage_seen = false;
        while let Some(ev) = rx.recv().await {
            match ev {
                AgentStreamEvent::TextDelta { text: t } => text.push_str(&t),
                AgentStreamEvent::SessionId { external_thread_id } => {
                    thread_id = Some(external_thread_id)
                }
                AgentStreamEvent::ToolCall { call } if call.name == "codex_shell" => {
                    tool_seen = true
                }
                AgentStreamEvent::Usage { usage } if usage.total_tokens == Some(112) => {
                    usage_seen = true
                }
                _ => {}
            }
        }
        assert_eq!(text, "Hello scientist");
        assert_eq!(thread_id.as_deref(), Some("01a24d82-mock-thread"));
        assert!(tool_seen);
        assert!(usage_seen);

        // 2. Cancellation cleanly kills a slow streaming subprocess
        let slow_codex = tmp.path().join("slow_codex.sh");
        std::fs::write(
            &slow_codex,
            r#"#!/bin/sh
echo '{"type":"thread.started","thread_id":"01a24d82-slow"}'
echo '{"type":"item.updated","item":{"id":"m1","type":"agent_message","text":"Starting..."}}'
sleep 15
echo '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"Should not finish"}}'
"#,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&slow_codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let slow_cli = CliAgentProvider::new(CliHarnessKind::Codex, tmp.path(), offline, scrubber)
            .with_binary(&slow_codex);
        let cancel = CancellationToken::new();
        let cancel_trigger = cancel.clone();
        let (tx2, mut rx2) = mpsc::channel(16);
        let turn_handle = tokio::spawn(async move {
            slow_cli
                .stream_turn(
                    AgentTurnRequest {
                        model_id: "cli-default".into(),
                        messages: vec![ChatMessage {
                            role: MessageRole::User,
                            content: "long task".into(),
                            tool_call_id: None,
                            tool_name: None,
                            untrusted: false,
                        }],
                        tools: vec![],
                        resume_thread_id: None,
                        max_tokens: None,
                        reasoning_effort: None,
                    },
                    tx2,
                    cancel,
                )
                .await
        });
        // Wait until first delta arrives, then cancel mid-stream
        while let Some(ev) = rx2.recv().await {
            if matches!(ev, AgentStreamEvent::TextDelta { .. }) {
                cancel_trigger.cancel();
                break;
            }
        }
        let res = tokio::time::timeout(Duration::from_secs(3), turn_handle)
            .await
            .expect("cancel must not hang")
            .expect("join");
        assert!(matches!(res, Err(WorkerError::Cancelled)));
    }
}
