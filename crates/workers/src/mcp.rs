use crate::compute::OfflineModeGuard;
use crate::error::{Result, WorkerError};
use crate::redact::{ensure_contained_path, truncate_utf8, SecretScrubber};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use silicokit_security::{PermissionScope, SecretStore};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;
use uuid::Uuid;

pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
pub const MCP_TOOL_SCHEMA_VERSION: &str = "1.0.0";
pub const DEFAULT_MCP_MAX_OUTPUT_BYTES: usize = 65_536;

// ============================================================================
// MCP Client Configuration, Registry & Untrusted Tool Output Tagging
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum McpTransportConfig {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env_allowlist: HashMap<String, String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        working_dir: Option<PathBuf>,
    },
    /// 2025 MCP Streamable HTTP transport (`/mcp` unified endpoint).
    StreamableHttp {
        endpoint_url: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        auth_secret_account: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub server_id: String,
    pub display_name: String,
    pub transport: McpTransportConfig,
    /// Disabled by default — never auto-spawns or auto-executes remote `npx`/`uvx` commands.
    pub enabled: bool,
    pub allowed_scopes: Vec<PermissionScope>,
    /// Explicitly disabled tool names on this server.
    #[serde(default)]
    pub disabled_tools: HashSet<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terms_url: Option<String>,
    pub terms_acknowledged: bool,
}

impl McpServerConfig {
    /// Pre-configured optional BioMCP template (ADR-013, M13).
    /// Disabled by default until user reviews permissions and upstream terms.
    pub fn biomcp_template() -> Self {
        Self {
            server_id: "biomcp".into(),
            display_name: "BioMCP (Biomedical Literature & Trials)".into(),
            transport: McpTransportConfig::Stdio {
                command: "uvx".into(),
                args: vec!["biomcp-python".into(), "run".into()],
                env_allowlist: HashMap::new(),
                working_dir: None,
            },
            enabled: false,
            allowed_scopes: vec![PermissionScope::NetworkDownload],
            disabled_tools: HashSet::new(),
            terms_url: Some("https://github.com/genomoncology/biomcp".into()),
            terms_acknowledged: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolDescriptor {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "inputSchema", default)]
    pub input_schema: Value,
    #[serde(default)]
    pub schema_version: Option<String>,
}

/// Every MCP tool response is explicitly tagged as untrusted external data so downstream
/// prompts or agents can never elevate tool results into privileged instructions (SEC-04).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UntrustedMcpOutput {
    pub untrusted: bool,
    pub trust_boundary: String,
    pub server_id: String,
    pub tool_name: String,
    pub content: Value,
    pub is_error: bool,
    pub truncated: bool,
    pub retrieved_at: DateTime<Utc>,
}

#[derive(Clone, Default)]
pub struct McpRegistry {
    servers: Arc<RwLock<HashMap<String, McpServerConfig>>>,
}

impl McpRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_defaults() -> Self {
        let reg = Self::new();
        reg.register(McpServerConfig::biomcp_template());
        reg
    }

    pub fn register(&self, cfg: McpServerConfig) {
        if let Ok(mut map) = self.servers.write() {
            map.insert(cfg.server_id.clone(), cfg);
        }
    }

    pub fn get(&self, server_id: &str) -> Option<McpServerConfig> {
        self.servers.read().ok().and_then(|m| m.get(server_id).cloned())
    }

    pub fn list(&self) -> Vec<McpServerConfig> {
        let mut out: Vec<_> = self
            .servers
            .read()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        out.sort_by(|a, b| a.server_id.cmp(&b.server_id));
        out
    }

    pub fn set_enabled(&self, server_id: &str, enabled: bool, terms_acknowledged: bool) -> Result<()> {
        let mut map = self
            .servers
            .write()
            .map_err(|_| WorkerError::Protocol("mcp registry lock poisoned".into()))?;
        let entry = map
            .get_mut(server_id)
            .ok_or_else(|| WorkerError::NotFound(format!("MCP server '{server_id}'")))?;
        if enabled && entry.terms_url.is_some() && !terms_acknowledged && !entry.terms_acknowledged {
            return Err(WorkerError::ApprovalRequired {
                action: format!("enable_mcp:{server_id}"),
                reason: "Upstream terms acknowledgment required before enabling MCP server".into(),
            });
        }
        entry.enabled = enabled;
        if terms_acknowledged {
            entry.terms_acknowledged = true;
        }
        Ok(())
    }

    pub fn set_tool_enabled(&self, server_id: &str, tool_name: &str, enabled: bool) -> Result<()> {
        let mut map = self
            .servers
            .write()
            .map_err(|_| WorkerError::Protocol("mcp registry lock poisoned".into()))?;
        let entry = map
            .get_mut(server_id)
            .ok_or_else(|| WorkerError::NotFound(format!("MCP server '{server_id}'")))?;
        if enabled {
            entry.disabled_tools.remove(tool_name);
        } else {
            entry.disabled_tools.insert(tool_name.to_string());
        }
        Ok(())
    }
}

// ============================================================================
// MCP Client Implementation (stdio + 2025 Streamable HTTP)
// ============================================================================

enum ActiveTransport {
    Stdio {
        child: Child,
        stdin: ChildStdin,
        stdout: BufReader<ChildStdout>,
    },
    StreamableHttp {
        endpoint_url: String,
        client: reqwest::Client,
        auth_secret_account: Option<String>,
        session_id: Option<String>,
    },
}

pub struct McpClient {
    config: McpServerConfig,
    transport: Mutex<ActiveTransport>,
    secrets: Arc<dyn SecretStore>,
    offline: OfflineModeGuard,
    scrubber: SecretScrubber,
    max_output_bytes: usize,
    server_info: RwLock<Option<Value>>,
}

impl McpClient {
    /// Connects to an explicitly enabled MCP server and completes the `initialize` handshake.
    pub async fn connect(
        config: McpServerConfig,
        secrets: Arc<dyn SecretStore>,
        offline: OfflineModeGuard,
        scrubber: SecretScrubber,
    ) -> Result<Self> {
        if !config.enabled {
            return Err(WorkerError::ApprovalRequired {
                action: format!("connect_mcp:{}", config.server_id),
                reason: format!(
                    "MCP server '{}' is disabled; user must explicitly enable it first",
                    config.server_id
                ),
            });
        }
        if config.terms_url.is_some() && !config.terms_acknowledged {
            return Err(WorkerError::ApprovalRequired {
                action: format!("connect_mcp:{}", config.server_id),
                reason: format!(
                    "MCP server '{}' requires upstream terms acknowledgment before connecting",
                    config.server_id
                ),
            });
        }

        let transport = match &config.transport {
            McpTransportConfig::Stdio {
                command,
                args,
                env_allowlist,
                working_dir,
            } => {
                let mut cmd = Command::new(command);
                cmd.args(args)
                    .env_clear()
                    .env(
                        "PATH",
                        std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()),
                    )
                    .envs(env_allowlist.iter())
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .kill_on_drop(true);
                if let Ok(home) = std::env::var("HOME") {
                    cmd.env("HOME", home);
                }
                if let Some(dir) = working_dir {
                    cmd.current_dir(dir);
                }
                #[cfg(unix)]
                cmd.process_group(0);

                let mut child = cmd.spawn()?;
                let stdin = child
                    .stdin
                    .take()
                    .ok_or_else(|| WorkerError::Protocol("MCP stdio stdin unavailable".into()))?;
                let stdout = child
                    .stdout
                    .take()
                    .ok_or_else(|| WorkerError::Protocol("MCP stdio stdout unavailable".into()))?;
                ActiveTransport::Stdio {
                    child,
                    stdin,
                    stdout: BufReader::new(stdout),
                }
            }
            McpTransportConfig::StreamableHttp {
                endpoint_url,
                auth_secret_account,
            } => {
                offline.check_url_allowed("mcp streamable http connect", endpoint_url)?;
                let mut builder = reqwest::Client::builder()
                    .timeout(Duration::from_secs(60))
                    .user_agent(format!("SilicoKit-MCP/{}", env!("CARGO_PKG_VERSION")));
                if let Ok(parsed) = url::Url::parse(endpoint_url) {
                    if parsed
                        .host_str()
                        .map(crate::compute::is_loopback_host)
                        .unwrap_or(false)
                    {
                        builder = builder.no_proxy();
                    }
                }
                let client = builder
                    .build()
                    .map_err(|e| WorkerError::Transport(e.to_string()))?;
                ActiveTransport::StreamableHttp {
                    endpoint_url: endpoint_url.clone(),
                    client,
                    auth_secret_account: auth_secret_account.clone(),
                    session_id: None,
                }
            }
        };

        let mcp = Self {
            config,
            transport: Mutex::new(transport),
            secrets,
            offline,
            scrubber,
            max_output_bytes: DEFAULT_MCP_MAX_OUTPUT_BYTES,
            server_info: RwLock::new(None),
        };

        let init_result = mcp
            .send_rpc(
                "initialize",
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": {
                        "name": "SilicoKit",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
            )
            .await?;

        if let Ok(mut guard) = mcp.server_info.write() {
            *guard = Some(init_result);
        }

        // Send notifications/initialized (best effort)
        let _ = mcp
            .send_notification("notifications/initialized", json!({}))
            .await;

        Ok(mcp)
    }

    pub fn server_info(&self) -> Option<Value> {
        self.server_info.read().ok().and_then(|g| g.clone())
    }

    pub async fn session_id(&self) -> Option<String> {
        let guard = self.transport.lock().await;
        match &*guard {
            ActiveTransport::StreamableHttp { session_id, .. } => session_id.clone(),
            ActiveTransport::Stdio { .. } => None,
        }
    }

    pub async fn list_tools(&self) -> Result<Vec<McpToolDescriptor>> {
        let res = self.send_rpc("tools/list", json!({})).await?;
        let arr = res
            .get("tools")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut tools = Vec::with_capacity(arr.len());
        for item in arr {
            if let Ok(desc) = serde_json::from_value::<McpToolDescriptor>(item) {
                tools.push(desc);
            }
        }
        Ok(tools)
    }

    /// Invokes a tool on the connected MCP server after checking per-tool enablement
    /// and per-server permission scope, tagging the output as strictly untrusted.
    pub async fn call_tool(
        &self,
        tool_name: &str,
        arguments: Value,
        required_scope: PermissionScope,
    ) -> Result<UntrustedMcpOutput> {
        if self.config.disabled_tools.contains(tool_name) {
            return Err(WorkerError::ApprovalDenied {
                action: format!("mcp:{}:{tool_name}", self.config.server_id),
                reason: format!("Tool '{tool_name}' is explicitly disabled for server '{}'", self.config.server_id),
            });
        }
        if !self.config.allowed_scopes.contains(&required_scope) {
            return Err(WorkerError::ApprovalDenied {
                action: format!("mcp:{}:{tool_name}", self.config.server_id),
                reason: format!(
                    "MCP server '{}' does not have permission scope '{required_scope:?}'",
                    self.config.server_id
                ),
            });
        }

        let res = self
            .send_rpc(
                "tools/call",
                json!({
                    "name": tool_name,
                    "arguments": arguments
                }),
            )
            .await?;

        let is_error = res
            .get("isError")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let raw_content = res.get("content").cloned().unwrap_or(res);
        let redacted = self.scrubber.redact_json(&raw_content);
        let serialized = serde_json::to_string(&redacted).unwrap_or_default();
        let (final_content, truncated) = if serialized.len() > self.max_output_bytes {
            (
                json!({
                    "truncated_text": truncate_utf8(&serialized, self.max_output_bytes),
                    "original_bytes": serialized.len()
                }),
                true,
            )
        } else {
            (redacted, false)
        };

        Ok(UntrustedMcpOutput {
            untrusted: true,
            trust_boundary: "external_mcp_tool_output_untrusted_data_only".into(),
            server_id: self.config.server_id.clone(),
            tool_name: tool_name.to_string(),
            content: final_content,
            is_error,
            truncated,
            retrieved_at: Utc::now(),
        })
    }

    pub async fn close(&self) {
        let mut guard = self.transport.lock().await;
        if let ActiveTransport::Stdio { child, .. } = &mut *guard {
            if let Some(pid) = child.id() {
                let _ = crate::rpc::signal_process_group(pid, "TERM");
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
    }

    async fn send_notification(&self, method: &str, params: Value) -> Result<()> {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        });
        let mut guard = self.transport.lock().await;
        match &mut *guard {
            ActiveTransport::Stdio { stdin, .. } => {
                let line = format!("{}\n", serde_json::to_string(&msg)?);
                stdin.write_all(line.as_bytes()).await?;
                stdin.flush().await?;
                Ok(())
            }
            ActiveTransport::StreamableHttp {
                endpoint_url,
                client,
                auth_secret_account,
                session_id,
            } => {
                self.offline
                    .check_url_allowed("mcp notification", endpoint_url)?;
                let mut req = client
                    .post(endpoint_url.as_str())
                    .header("Content-Type", "application/json")
                    .header("Accept", "application/json, text/event-stream")
                    .header("MCP-Protocol-Version", MCP_PROTOCOL_VERSION);
                if let Some(ref sid) = session_id {
                    req = req.header("Mcp-Session-Id", sid);
                }
                if let Some(ref acc) = auth_secret_account {
                    if let Ok(tok) = self.secrets.get_secret(acc) {
                        self.scrubber.register_secret(tok.as_str());
                        req = req.bearer_auth(tok.as_str());
                    }
                }
                let _ = req.json(&msg).send().await;
                Ok(())
            }
        }
    }

    async fn send_rpc(&self, method: &str, params: Value) -> Result<Value> {
        let req_id = format!("mcp_{}", Uuid::new_v4().simple());
        let msg = json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params
        });

        let mut guard = self.transport.lock().await;
        match &mut *guard {
            ActiveTransport::Stdio { stdin, stdout, .. } => {
                let line = format!("{}\n", serde_json::to_string(&msg)?);
                stdin.write_all(line.as_bytes()).await?;
                stdin.flush().await?;

                let mut resp_line = String::new();
                loop {
                    resp_line.clear();
                    let n = stdout.read_line(&mut resp_line).await?;
                    if n == 0 {
                        return Err(WorkerError::Protocol(
                            "MCP stdio server closed stdout before responding".into(),
                        ));
                    }
                    let trimmed = resp_line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let val: Value = serde_json::from_str(trimmed)?;
                    // Skip server notifications until we get the matching response id
                    if val.get("id").and_then(|v| v.as_str()) != Some(req_id.as_str()) {
                        continue;
                    }
                    return unwrap_jsonrpc_response(val, &self.scrubber);
                }
            }
            ActiveTransport::StreamableHttp {
                endpoint_url,
                client,
                auth_secret_account,
                session_id,
            } => {
                self.offline
                    .check_url_allowed("mcp streamable http rpc", endpoint_url)?;
                let mut req = client
                    .post(endpoint_url.as_str())
                    .header("Content-Type", "application/json")
                    .header("Accept", "application/json, text/event-stream")
                    .header("MCP-Protocol-Version", MCP_PROTOCOL_VERSION);
                if let Some(ref sid) = session_id {
                    req = req.header("Mcp-Session-Id", sid);
                }
                if let Some(ref acc) = auth_secret_account {
                    let tok = self.secrets.get_secret(acc).map_err(|_| WorkerError::Auth {
                        provider: format!("mcp:{}", self.config.server_id),
                        message: format!("Missing secret for MCP account '{acc}'"),
                    })?;
                    self.scrubber.register_secret(tok.as_str());
                    req = req.bearer_auth(tok.as_str());
                }

                let resp = req
                    .json(&msg)
                    .send()
                    .await
                    .map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?;

                let status = resp.status();
                if status.as_u16() == 401 || status.as_u16() == 403 {
                    return Err(WorkerError::Auth {
                        provider: format!("mcp:{}", self.config.server_id),
                        message: format!("HTTP {} from MCP endpoint", status.as_u16()),
                    });
                }
                if let Some(sid_hdr) = resp.headers().get("mcp-session-id") {
                    if let Ok(s) = sid_hdr.to_str() {
                        *session_id = Some(s.to_string());
                    }
                }
                let content_type = resp
                    .headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let body = resp
                    .text()
                    .await
                    .map_err(|e| WorkerError::Transport(self.scrubber.redact(&e.to_string())))?;

                if !status.is_success() {
                    return Err(WorkerError::Transport(self.scrubber.redact(&format!(
                        "HTTP {}: {}",
                        status.as_u16(),
                        truncate_utf8(&body, 512)
                    ))));
                }

                if content_type.contains("text/event-stream") {
                    // Parse SSE frames for the JSON-RPC response matching `req_id`
                    for line in body.lines() {
                        if let Some(data) = line.strip_prefix("data:") {
                            let trimmed = data.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                                if val.get("id").and_then(|v| v.as_str()) == Some(req_id.as_str()) {
                                    return unwrap_jsonrpc_response(val, &self.scrubber);
                                }
                            }
                        }
                    }
                    Err(WorkerError::Protocol(
                        "MCP Streamable HTTP SSE response contained no matching JSON-RPC id".into(),
                    ))
                } else {
                    let val: Value = serde_json::from_str(&body)?;
                    unwrap_jsonrpc_response(val, &self.scrubber)
                }
            }
        }
    }
}

fn unwrap_jsonrpc_response(val: Value, scrubber: &SecretScrubber) -> Result<Value> {
    if let Some(err) = val.get("error").filter(|v| !v.is_null()) {
        let code = err
            .get("code")
            .and_then(|v| v.as_i64())
            .map(|c| format!("MCP_{c}"))
            .unwrap_or_else(|| "MCP_ERROR".into());
        let message = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("MCP server error");
        return Err(WorkerError::Rpc {
            code,
            message: scrubber.redact(message),
            recoverable: true,
            remediation: None,
            details: err.get("data").map(|d| scrubber.redact_json(d)),
        });
    }
    Ok(val.get("result").cloned().unwrap_or(Value::Null))
}

// ============================================================================
// Scoped MCP Server (`McpServer` invoked by `silicokit mcp serve`)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerPolicy {
    pub project_root: PathBuf,
    /// Read-only by default (ADR-013, Threat Model §2.5).
    pub allow_write: bool,
    /// Compute execution disabled by default.
    pub allow_compute: bool,
    pub offline_mode: bool,
}

impl McpServerPolicy {
    pub fn read_only(project_root: impl Into<PathBuf>) -> Self {
        Self {
            project_root: project_root.into(),
            allow_write: false,
            allow_compute: false,
            offline_mode: true,
        }
    }
}

#[async_trait]
pub trait McpEngineBackend: Send + Sync {
    async fn inspect(&self, root: &Path, args: &Value) -> Result<Value>;
    async fn validate(&self, root: &Path, args: &Value) -> Result<Value>;
    async fn draft(&self, root: &Path, args: &Value) -> Result<Value>;
    async fn run(&self, root: &Path, args: &Value) -> Result<Value>;
    async fn poll(&self, root: &Path, args: &Value) -> Result<Value>;
    async fn cancel(&self, root: &Path, args: &Value) -> Result<Value>;
    async fn metrics(&self, root: &Path, args: &Value) -> Result<Value>;
    async fn assertions(&self, root: &Path, args: &Value) -> Result<Value>;
    async fn export(&self, root: &Path, args: &Value) -> Result<Value>;
}

/// Default project-scoped filesystem backend for `McpServer`.
#[derive(Default)]
pub struct LocalProjectMcpBackend {
    runs: RwLock<HashMap<String, Value>>,
}

impl LocalProjectMcpBackend {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl McpEngineBackend for LocalProjectMcpBackend {
    async fn inspect(&self, root: &Path, args: &Value) -> Result<Value> {
        let rel = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        let target = ensure_contained_path(root, Path::new(rel))?;
        if target.is_dir() {
            let mut entries = Vec::new();
            for entry in std::fs::read_dir(&target)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().to_string();
                let meta = entry.metadata()?;
                entries.push(json!({
                    "name": name,
                    "is_dir": meta.is_dir(),
                    "byte_size": meta.len()
                }));
            }
            entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
            Ok(json!({
                "kind": "directory",
                "relative_path": rel,
                "entries": entries
            }))
        } else if target.is_file() {
            let meta = std::fs::metadata(&target)?;
            let preview_bytes = meta.len().min(4096) as usize;
            let raw = std::fs::read(&target)?;
            let preview = String::from_utf8_lossy(&raw[..preview_bytes.min(raw.len())]).to_string();
            Ok(json!({
                "kind": "file",
                "relative_path": rel,
                "byte_size": meta.len(),
                "preview": preview
            }))
        } else {
            Err(WorkerError::NotFound(format!("path '{rel}' not found inside project")))
        }
    }

    async fn validate(&self, root: &Path, args: &Value) -> Result<Value> {
        let rel = args
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| WorkerError::Validation("validate requires 'path'".into()))?;
        let target = ensure_contained_path(root, Path::new(rel))?;
        if !target.is_file() {
            return Ok(json!({
                "valid": false,
                "diagnostics": [{ "severity": "error", "message": format!("File '{rel}' does not exist") }]
            }));
        }
        let meta = std::fs::metadata(&target)?;
        Ok(json!({
            "valid": meta.len() > 0,
            "relative_path": rel,
            "byte_size": meta.len(),
            "diagnostics": if meta.len() == 0 {
                json!([{ "severity": "error", "message": "File is empty" }])
            } else {
                json!([])
            }
        }))
    }

    async fn draft(&self, root: &Path, args: &Value) -> Result<Value> {
        let name = args
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| WorkerError::Validation("draft requires 'name'".into()))?;
        if name.contains('/') || name.contains('\\') || name.contains("..") {
            return Err(WorkerError::PathOutsideRoot {
                root: root.display().to_string(),
                candidate: name.to_string(),
            });
        }
        let drafts_dir = root.join("drafts");
        std::fs::create_dir_all(&drafts_dir)?;
        let out_path = ensure_contained_path(root, &PathBuf::from("drafts").join(format!("{name}.json")))?;
        let spec = args.get("spec").cloned().unwrap_or_else(|| json!({}));
        std::fs::write(&out_path, serde_json::to_vec_pretty(&spec)?)?;
        Ok(json!({
            "status": "draft_saved",
            "relative_path": format!("drafts/{name}.json")
        }))
    }

    async fn run(&self, _root: &Path, args: &Value) -> Result<Value> {
        let run_id = format!("run_{}", Uuid::new_v4().simple());
        let adapter_id = args
            .get("adapter_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| WorkerError::Validation("run requires 'adapter_id'".into()))?;
        let record = json!({
            "run_id": run_id,
            "adapter_id": adapter_id,
            "status": "queued",
            "created_at": Utc::now().to_rfc3339()
        });
        if let Ok(mut map) = self.runs.write() {
            map.insert(run_id.clone(), record.clone());
        }
        Ok(record)
    }

    async fn poll(&self, _root: &Path, args: &Value) -> Result<Value> {
        let run_id = args
            .get("run_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| WorkerError::Validation("poll requires 'run_id'".into()))?;
        let rec = self
            .runs
            .read()
            .ok()
            .and_then(|m| m.get(run_id).cloned())
            .ok_or_else(|| WorkerError::NotFound(format!("run '{run_id}'")))?;
        Ok(rec)
    }

    async fn cancel(&self, _root: &Path, args: &Value) -> Result<Value> {
        let run_id = args
            .get("run_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| WorkerError::Validation("cancel requires 'run_id'".into()))?;
        let mut map = self
            .runs
            .write()
            .map_err(|_| WorkerError::Protocol("runs lock poisoned".into()))?;
        let rec = map
            .get_mut(run_id)
            .ok_or_else(|| WorkerError::NotFound(format!("run '{run_id}'")))?;
        rec["status"] = json!("cancelled");
        Ok(rec.clone())
    }

    async fn metrics(&self, root: &Path, args: &Value) -> Result<Value> {
        let rel = args
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or(".silicokit/records/metrics");
        let target = ensure_contained_path(root, Path::new(rel))?;
        if !target.exists() {
            return Ok(json!({ "metrics": [] }));
        }
        let mut records = Vec::new();
        if target.is_dir() {
            for entry in std::fs::read_dir(&target)? {
                let entry = entry?;
                if entry.path().extension().and_then(|e| e.to_str()) == Some("json") {
                    let text = std::fs::read_to_string(entry.path())?;
                    if let Ok(val) = serde_json::from_str::<Value>(&text) {
                        records.push(val);
                    }
                }
            }
        }
        Ok(json!({ "metrics": records }))
    }

    async fn assertions(&self, root: &Path, args: &Value) -> Result<Value> {
        let rel = args
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or(".silicokit/records/assertions");
        let target = ensure_contained_path(root, Path::new(rel))?;
        if !target.exists() {
            return Ok(json!({ "assertions": [] }));
        }
        let mut records = Vec::new();
        if target.is_dir() {
            for entry in std::fs::read_dir(&target)? {
                let entry = entry?;
                if entry.path().extension().and_then(|e| e.to_str()) == Some("json") {
                    let text = std::fs::read_to_string(entry.path())?;
                    if let Ok(val) = serde_json::from_str::<Value>(&text) {
                        records.push(val);
                    }
                }
            }
        }
        Ok(json!({ "assertions": records }))
    }

    async fn export(&self, root: &Path, args: &Value) -> Result<Value> {
        let out_rel = args
            .get("output_path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| WorkerError::Validation("export requires 'output_path'".into()))?;
        let out_path = ensure_contained_path(root, Path::new(out_rel))?;
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let payload = args.get("content").cloned().unwrap_or_else(|| json!({}));
        let bytes = serde_json::to_vec_pretty(&payload)?;
        std::fs::write(&out_path, &bytes)?;
        Ok(json!({
            "output_path": out_rel,
            "byte_size": bytes.len()
        }))
    }
}

/// Canonical SilicoKit MCP Server (`silicokit mcp serve`).
pub struct McpServer {
    policy: McpServerPolicy,
    backend: Arc<dyn McpEngineBackend>,
    scrubber: SecretScrubber,
}

impl McpServer {
    pub fn new(
        policy: McpServerPolicy,
        backend: Arc<dyn McpEngineBackend>,
        scrubber: SecretScrubber,
    ) -> Self {
        Self {
            policy,
            backend,
            scrubber,
        }
    }

    pub fn tool_schemas() -> Vec<McpToolDescriptor> {
        vec![
            McpToolDescriptor {
                name: "inspect".into(),
                description: "Inspect project files, datasets, or artifact metadata within the project root (read-only).".into(),
                schema_version: Some(MCP_TOOL_SCHEMA_VERSION.into()),
                input_schema: json!({
                    "type": "object",
                    "properties": { "path": { "type": "string", "description": "Project-relative path" } },
                    "additionalProperties": false
                }),
            },
            McpToolDescriptor {
                name: "validate".into(),
                description: "Validate a dataset or experiment manifest inside the project root (read-only).".into(),
                schema_version: Some(MCP_TOOL_SCHEMA_VERSION.into()),
                input_schema: json!({
                    "type": "object",
                    "required": ["path"],
                    "properties": { "path": { "type": "string" } },
                    "additionalProperties": false
                }),
            },
            McpToolDescriptor {
                name: "draft".into(),
                description: "Save a validated experiment draft under project drafts/ (requires --allow-write).".into(),
                schema_version: Some(MCP_TOOL_SCHEMA_VERSION.into()),
                input_schema: json!({
                    "type": "object",
                    "required": ["name", "spec"],
                    "properties": {
                        "name": { "type": "string" },
                        "spec": { "type": "object" }
                    },
                    "additionalProperties": false
                }),
            },
            McpToolDescriptor {
                name: "run".into(),
                description: "Start a scientific model run through the SilicoKit engine (requires --allow-compute).".into(),
                schema_version: Some(MCP_TOOL_SCHEMA_VERSION.into()),
                input_schema: json!({
                    "type": "object",
                    "required": ["adapter_id"],
                    "properties": {
                        "adapter_id": { "type": "string" },
                        "task_id": { "type": "string" },
                        "params": { "type": "object" }
                    },
                    "additionalProperties": false
                }),
            },
            McpToolDescriptor {
                name: "poll".into(),
                description: "Poll status and progress of an existing run (read-only).".into(),
                schema_version: Some(MCP_TOOL_SCHEMA_VERSION.into()),
                input_schema: json!({
                    "type": "object",
                    "required": ["run_id"],
                    "properties": { "run_id": { "type": "string" } },
                    "additionalProperties": false
                }),
            },
            McpToolDescriptor {
                name: "cancel".into(),
                description: "Cancel an active run (requires --allow-compute).".into(),
                schema_version: Some(MCP_TOOL_SCHEMA_VERSION.into()),
                input_schema: json!({
                    "type": "object",
                    "required": ["run_id"],
                    "properties": { "run_id": { "type": "string" } },
                    "additionalProperties": false
                }),
            },
            McpToolDescriptor {
                name: "metrics".into(),
                description: "Read computed MetricRecord entries inside the project (read-only).".into(),
                schema_version: Some(MCP_TOOL_SCHEMA_VERSION.into()),
                input_schema: json!({
                    "type": "object",
                    "properties": { "path": { "type": "string" } },
                    "additionalProperties": false
                }),
            },
            McpToolDescriptor {
                name: "assertions".into(),
                description: "Read executable AssertionRevision and AssertionEvaluation records (read-only).".into(),
                schema_version: Some(MCP_TOOL_SCHEMA_VERSION.into()),
                input_schema: json!({
                    "type": "object",
                    "properties": { "path": { "type": "string" } },
                    "additionalProperties": false
                }),
            },
            McpToolDescriptor {
                name: "export".into(),
                description: "Export a report or table inside the project root (requires --allow-write).".into(),
                schema_version: Some(MCP_TOOL_SCHEMA_VERSION.into()),
                input_schema: json!({
                    "type": "object",
                    "required": ["output_path"],
                    "properties": {
                        "output_path": { "type": "string" },
                        "content": { "type": "object" }
                    },
                    "additionalProperties": false
                }),
            },
        ]
    }

    /// Processes a single JSON-RPC 2.0 request and returns an optional response
    /// (`None` for notifications without `id`).
    pub async fn handle_message(&self, msg: Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications (no id) produce no response
        id.as_ref()?;

        let response = match method {
            "initialize" => Ok(json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {
                    "tools": { "listChanged": false }
                },
                "serverInfo": {
                    "name": "silicokit-mcp",
                    "version": env!("CARGO_PKG_VERSION"),
                    "schemaVersion": MCP_TOOL_SCHEMA_VERSION
                },
                "policy": {
                    "allow_write": self.policy.allow_write,
                    "allow_compute": self.policy.allow_compute,
                    "offline_mode": self.policy.offline_mode
                }
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": Self::tool_schemas() })),
            "tools/call" => self.handle_tool_call(&params).await,
            other => Err((-32601, format!("Method not found: {other}"), None)),
        };

        Some(match response {
            Ok(result) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": result
            }),
            Err((code, message, data)) => {
                let mut err_obj = json!({
                    "code": code,
                    "message": self.scrubber.redact(&message)
                });
                if let Some(d) = data {
                    err_obj["data"] = self.scrubber.redact_json(&d);
                }
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": err_obj
                })
            }
        })
    }

    async fn handle_tool_call(
        &self,
        params: &Value,
    ) -> std::result::Result<Value, (i32, String, Option<Value>)> {
        let name = params
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| (-32602, "tools/call requires 'name'".into(), None))?;
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        // Enforce scoped authorization before dispatching
        match name {
            "draft" | "export" if !self.policy.allow_write => {
                return Err((
                    -32003,
                    format!("Tool '{name}' requires write authorization (--allow-write)"),
                    Some(json!({ "code": "APPROVAL_REQUIRED", "scope": "write_project" })),
                ));
            }
            "run" | "cancel" if !self.policy.allow_compute => {
                return Err((
                    -32003,
                    format!("Tool '{name}' requires compute authorization (--allow-compute)"),
                    Some(json!({ "code": "APPROVAL_REQUIRED", "scope": "run_local_worker" })),
                ));
            }
            _ => {}
        }

        let root = &self.policy.project_root;
        let res = match name {
            "inspect" => self.backend.inspect(root, &args).await,
            "validate" => self.backend.validate(root, &args).await,
            "draft" => self.backend.draft(root, &args).await,
            "run" => self.backend.run(root, &args).await,
            "poll" => self.backend.poll(root, &args).await,
            "cancel" => self.backend.cancel(root, &args).await,
            "metrics" => self.backend.metrics(root, &args).await,
            "assertions" => self.backend.assertions(root, &args).await,
            "export" => self.backend.export(root, &args).await,
            other => {
                return Err((-32602, format!("Unknown MCP tool '{other}'"), None));
            }
        };

        match res {
            Ok(payload) => Ok(json!({
                "content": [{
                    "type": "text",
                    "text": serde_json::to_string(&payload).unwrap_or_default()
                }],
                "structuredContent": payload,
                "isError": false
            })),
            Err(err) => {
                let structured = err.to_structured();
                let rpc_code = match err {
                    WorkerError::PathOutsideRoot { .. } => -32004,
                    WorkerError::ApprovalRequired { .. } | WorkerError::ApprovalDenied { .. } => {
                        -32003
                    }
                    _ => -32000,
                };
                Err((
                    rpc_code,
                    structured.message.clone(),
                    serde_json::to_value(structured).ok(),
                ))
            }
        }
    }

    /// Runs the newline-delimited JSON-RPC 2.0 MCP server loop over arbitrary async streams
    /// (stdin/stdout in `silicokit mcp serve`, or in-memory duplex streams in integration tests).
    pub async fn serve_streams<R, W>(&self, reader: R, mut writer: W) -> Result<()>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let mut lines = reader.lines();
        while let Some(line) = lines.next_line().await? {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let parsed = match serde_json::from_str::<Value>(trimmed) {
                Ok(v) => v,
                Err(e) => {
                    let err_resp = json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": { "code": -32700, "message": format!("Parse error: {e}") }
                    });
                    writer
                        .write_all(format!("{}\n", serde_json::to_string(&err_resp)?).as_bytes())
                        .await?;
                    writer.flush().await?;
                    continue;
                }
            };
            if let Some(resp) = self.handle_message(parsed).await {
                writer
                    .write_all(format!("{}\n", serde_json::to_string(&resp)?).as_bytes())
                    .await?;
                writer.flush().await?;
            }
        }
        Ok(())
    }
}
