use crate::error::{Result, WorkerError};
use crate::redact::{SecretScrubber, StderrRingBuffer};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{broadcast, oneshot, watch, Mutex};
use uuid::Uuid;

pub const RPC_PROTOCOL_VERSION: &str = "1.0";
pub const JSONRPC_VERSION: &str = "2.0";
pub const MAX_RPC_FRAME_BYTES: usize = 4 * 1024 * 1024; // 4 MiB per ADR-004
pub const DEFAULT_EVENT_BUFFER_CAPACITY: usize = 2_048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FramingMode {
    /// Newline-delimited JSON (`\n` terminated, canonical per ADR-004).
    Ndjson,
    /// LSP-style `Content-Length: <bytes>\r\n\r\n<body>` framing.
    ContentLength,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RpcMethod {
    Handshake,
    Capabilities,
    Preflight,
    Install,
    Validate,
    Run,
    Cancel,
    Inspect,
    Evaluate,
    Export,
    Health,
}

impl RpcMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Handshake => "handshake",
            Self::Capabilities => "capabilities",
            Self::Preflight => "preflight",
            Self::Install => "install",
            Self::Validate => "validate",
            Self::Run => "run",
            Self::Cancel => "cancel",
            Self::Inspect => "inspect",
            Self::Evaluate => "evaluate",
            Self::Export => "export",
            Self::Health => "health",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectScope {
    pub project_id: String,
    pub project_root: PathBuf,
    pub offline_mode: bool,
}

/// Canonical JSON-RPC 2.0 request envelope matching `docs/contracts-spec.md` §3.1.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub protocol_version: String,
    pub id: String,
    pub method: RpcMethod,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_scope: Option<ProjectScope>,
    pub params: Value,
}

impl JsonRpcRequest {
    pub fn new(method: RpcMethod, project_scope: Option<ProjectScope>, params: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            protocol_version: RPC_PROTOCOL_VERSION.to_string(),
            id: format!("req_{}", Uuid::new_v4().simple()),
            method,
            project_scope,
            params,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcErrorData {
    #[serde(default = "default_error_code")]
    pub code: String,
    #[serde(default = "default_recoverable")]
    pub recoverable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

fn default_error_code() -> String {
    "INTERNAL_ERROR".to_string()
}

fn default_recoverable() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcErrorObject {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<JsonRpcErrorData>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    #[serde(default = "default_jsonrpc")]
    pub jsonrpc: String,
    #[serde(default = "default_protocol_version")]
    pub protocol_version: String,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcErrorObject>,
}

fn default_jsonrpc() -> String {
    JSONRPC_VERSION.to_string()
}

fn default_protocol_version() -> String {
    RPC_PROTOCOL_VERSION.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceSample {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rss_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_memory_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f64>,
}

/// Canonical JSON-RPC 2.0 stream notification payload (`method == "event"`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerStreamEvent {
    pub seq: u64,
    pub job_id: String,
    pub phase: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default)]
    pub artifact_refs: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_sample: Option<ResourceSample>,
    #[serde(default = "Utc::now")]
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcNotification {
    #[serde(default = "default_jsonrpc")]
    pub jsonrpc: String,
    #[serde(default = "default_protocol_version")]
    pub protocol_version: String,
    pub method: String,
    pub params: WorkerStreamEvent,
}

// ============================================================================
// Backward-compatible legacy RPC structs kept for existing callers/tests
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcRequest {
    pub version: String,
    pub request_id: String,
    pub method: RpcMethod,
    pub project_scope: Option<String>,
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcErrorBody {
    pub code: String,
    pub message: String,
    pub recoverable: bool,
    pub details: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcResponse {
    pub version: String,
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcErrorBody>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcStreamEvent {
    pub version: String,
    pub seq: u64,
    pub job_id: String,
    pub phase: String,
    pub progress: Option<f64>,
    pub message: Option<String>,
    pub artifact_refs: Vec<String>,
}

// ============================================================================
// Typed Params & Results for all 11 mandatory RPC methods (contracts-spec §3.2)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandshakeParams {
    pub client_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_adapter_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay_since_seq: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeviceCapabilities {
    #[serde(default)]
    pub mps_available: bool,
    #[serde(default)]
    pub mlx_available: bool,
    #[serde(default)]
    pub cpu_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandshakeResult {
    #[serde(default)]
    pub worker_version: String,
    pub protocol_version: String,
    pub python_version: String,
    pub platform: String,
    #[serde(default)]
    pub devices: DeviceCapabilities,
    #[serde(default)]
    pub replayed_events: Vec<WorkerStreamEvent>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CapabilitiesParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adapter_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CapabilitiesResult {
    #[serde(default)]
    pub adapters: Vec<Value>,
    #[serde(default)]
    pub installed_packages: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreflightParams {
    pub adapter_id: String,
    pub task_id: String,
    pub model_revision: Value,
    pub params: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dataset_ref: Option<Value>,
    pub compute_backend: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LintDiagnostic {
    pub rule_id: String,
    pub severity: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreflightResult {
    pub passed: bool,
    #[serde(default)]
    pub diagnostics: Vec<LintDiagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_peak_memory_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_peak_disk_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallParams {
    pub adapter_id: String,
    pub model_revision: Value,
    pub artifact_dir: PathBuf,
    pub run_smoke_test: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallResult {
    pub verified: bool,
    pub smoke_test_passed: bool,
    #[serde(default)]
    pub timings_ms: HashMap<String, u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak_rss_bytes: Option<u64>,
    #[serde(default)]
    pub diagnostics: Vec<LintDiagnostic>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidateParams {
    pub dataset_ref: Value,
    pub format: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema_expectation: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidateResult {
    pub valid: bool,
    #[serde(default)]
    pub row_count: u64,
    #[serde(default)]
    pub col_count: u64,
    #[serde(default)]
    pub is_sparse: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature_namespace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normalization_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing_fraction: Option<f64>,
    #[serde(default)]
    pub diagnostics: Vec<LintDiagnostic>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunParams {
    pub job_id: String,
    pub adapter_id: String,
    pub task_id: String,
    pub model_revision: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decoder_id: Option<String>,
    pub params: Value,
    pub inputs: Value,
    pub output_dir: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    pub precision: String,
    pub backend: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunResult {
    pub status: String,
    pub backend_actual: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend_fallback_reason: Option<String>,
    #[serde(default)]
    pub artifacts: Vec<Value>,
    #[serde(default)]
    pub metrics: Vec<Value>,
    #[serde(default)]
    pub timings_ms: HashMap<String, u64>,
    #[serde(default)]
    pub resource_usage: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CancelParams {
    pub job_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CancelResult {
    pub acknowledged: bool,
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectPage {
    pub offset: u64,
    pub limit: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectParams {
    pub artifact_path: PathBuf,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<InspectPage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downsample_max_points: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<Value>>,
    #[serde(default)]
    pub total_rows: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plot_series: Option<Value>,
    #[serde(default)]
    pub downsampled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downsampling_method: Option<String>,
    #[serde(default)]
    pub metadata: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvaluateParams {
    pub job_id: String,
    pub pred_artifact: Value,
    pub obs_dataset_ref: Value,
    pub split_spec: Value,
    pub baseline_spec: Value,
    pub metrics_requested: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blinded_commit_hash: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvaluateResult {
    #[serde(default)]
    pub metrics: Vec<Value>,
    #[serde(default)]
    pub baseline_metrics: Vec<Value>,
    #[serde(default)]
    pub leakage_checks: Value,
    #[serde(default)]
    pub caveats: Vec<String>,
    #[serde(default)]
    pub artifacts: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportParams {
    pub job_id: String,
    pub source_artifacts: Vec<Value>,
    pub format: String,
    pub output_path: PathBuf,
    #[serde(default)]
    pub options: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportResult {
    pub output_path: PathBuf,
    pub sha256: String,
    pub byte_size: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HealthParams {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthResult {
    pub alive: bool,
    #[serde(default)]
    pub rss_bytes: u64,
    #[serde(default)]
    pub active_jobs: Vec<String>,
    #[serde(default)]
    pub loaded_models: Vec<String>,
    #[serde(default)]
    pub uptime_ms: u64,
}

// ============================================================================
// Framing helpers (NDJSON and Content-Length) with 4 MiB hard cap
// ============================================================================

pub async fn write_framed_message<W: AsyncWrite + Unpin>(
    writer: &mut W,
    payload: &Value,
    mode: FramingMode,
) -> Result<()> {
    let encoded = serde_json::to_vec(payload)?;
    if encoded.len() > MAX_RPC_FRAME_BYTES {
        return Err(WorkerError::FrameTooLarge {
            size: encoded.len(),
            max: MAX_RPC_FRAME_BYTES,
        });
    }
    match mode {
        FramingMode::Ndjson => {
            writer.write_all(&encoded).await?;
            writer.write_all(b"\n").await?;
        }
        FramingMode::ContentLength => {
            let header = format!("Content-Length: {}\r\n\r\n", encoded.len());
            writer.write_all(header.as_bytes()).await?;
            writer.write_all(&encoded).await?;
        }
    }
    writer.flush().await?;
    Ok(())
}

/// Reads a single framed JSON message (supporting both NDJSON and Content-Length).
/// Returns `Ok(None)` on clean EOF.
pub async fn read_framed_message<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    mode: FramingMode,
) -> Result<Option<Value>> {
    match mode {
        FramingMode::Ndjson => {
            let mut buf = Vec::new();
            loop {
                buf.clear();
                let mut total = 0usize;
                loop {
                    let available = reader.fill_buf().await?;
                    if available.is_empty() {
                        if total == 0 {
                            return Ok(None);
                        }
                        break;
                    }
                    if let Some(pos) = available.iter().position(|&b| b == b'\n') {
                        let slice = &available[..pos];
                        total += slice.len();
                        if total > MAX_RPC_FRAME_BYTES {
                            return Err(WorkerError::FrameTooLarge {
                                size: total,
                                max: MAX_RPC_FRAME_BYTES,
                            });
                        }
                        buf.extend_from_slice(slice);
                        reader.consume(pos + 1);
                        break;
                    } else {
                        let len = available.len();
                        total += len;
                        if total > MAX_RPC_FRAME_BYTES {
                            return Err(WorkerError::FrameTooLarge {
                                size: total,
                                max: MAX_RPC_FRAME_BYTES,
                            });
                        }
                        buf.extend_from_slice(available);
                        reader.consume(len);
                    }
                }
                let line = std::str::from_utf8(&buf)
                    .map_err(|e| WorkerError::Protocol(format!("invalid UTF-8 frame: {e}")))?
                    .trim();
                if line.is_empty() {
                    continue;
                }
                let val: Value = serde_json::from_str(line)?;
                return Ok(Some(val));
            }
        }
        FramingMode::ContentLength => {
            let mut content_length: Option<usize> = None;
            let mut header_line = String::new();
            loop {
                header_line.clear();
                let n = reader.read_line(&mut header_line).await?;
                if n == 0 {
                    if content_length.is_none() {
                        return Ok(None);
                    }
                    return Err(WorkerError::Protocol(
                        "unexpected EOF inside Content-Length headers".into(),
                    ));
                }
                let trimmed = header_line.trim();
                if trimmed.is_empty() {
                    if content_length.is_some() {
                        break;
                    }
                    continue;
                }
                if let Some((k, v)) = trimmed.split_once(':') {
                    if k.eq_ignore_ascii_case("Content-Length") {
                        let parsed = v.trim().parse::<usize>().map_err(|e| {
                            WorkerError::Protocol(format!("invalid Content-Length header: {e}"))
                        })?;
                        if parsed > MAX_RPC_FRAME_BYTES {
                            return Err(WorkerError::FrameTooLarge {
                                size: parsed,
                                max: MAX_RPC_FRAME_BYTES,
                            });
                        }
                        content_length = Some(parsed);
                    }
                }
            }
            let len = content_length.ok_or_else(|| {
                WorkerError::Protocol("missing Content-Length header".into())
            })?;
            let mut body = vec![0u8; len];
            reader.read_exact(&mut body).await?;
            let val: Value = serde_json::from_slice(&body)?;
            Ok(Some(val))
        }
    }
}

// ============================================================================
// Monotonic Event Ring Buffer (replay-from-seq)
// ============================================================================

#[derive(Clone)]
pub struct EventRingBuffer {
    inner: Arc<RwLock<HashMap<String, JobEventHistory>>>,
    per_job_capacity: usize,
}

struct JobEventHistory {
    last_seq: u64,
    events: VecDeque<WorkerStreamEvent>,
}

impl EventRingBuffer {
    pub fn new(per_job_capacity: usize) -> Self {
        Self {
            inner: Arc::new(RwLock::new(HashMap::new())),
            per_job_capacity: per_job_capacity.max(16),
        }
    }

    /// Records an event if its `seq` is strictly monotonic for that `job_id`.
    /// Returns `true` if accepted, `false` if duplicate/out-of-order.
    pub fn record(&self, event: WorkerStreamEvent) -> bool {
        if let Ok(mut map) = self.inner.write() {
            let history = map
                .entry(event.job_id.clone())
                .or_insert_with(|| JobEventHistory {
                    last_seq: 0,
                    events: VecDeque::with_capacity(self.per_job_capacity.min(256)),
                });
            if event.seq <= history.last_seq {
                return false;
            }
            history.last_seq = event.seq;
            if history.events.len() >= self.per_job_capacity {
                history.events.pop_front();
            }
            history.events.push_back(event);
            true
        } else {
            false
        }
    }

    pub fn last_seq(&self, job_id: &str) -> u64 {
        self.inner
            .read()
            .ok()
            .and_then(|m| m.get(job_id).map(|h| h.last_seq))
            .unwrap_or(0)
    }

    pub fn replay_since(&self, job_id: &str, since_seq: u64) -> Vec<WorkerStreamEvent> {
        self.inner
            .read()
            .ok()
            .and_then(|m| {
                m.get(job_id).map(|h| {
                    h.events
                        .iter()
                        .filter(|ev| ev.seq > since_seq)
                        .cloned()
                        .collect()
                })
            })
            .unwrap_or_default()
    }
}

// ============================================================================
// Cancellation Token & Scoped Child Process Environment Scrubber
// ============================================================================

#[derive(Clone)]
pub struct CancellationToken {
    tx: Arc<watch::Sender<bool>>,
    rx: watch::Receiver<bool>,
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancellationToken {
    pub fn new() -> Self {
        let (tx, rx) = watch::channel(false);
        Self {
            tx: Arc::new(tx),
            rx,
        }
    }

    pub fn cancel(&self) {
        let _ = self.tx.send(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    pub async fn cancelled(&self) {
        let mut rx = self.rx.clone();
        if *rx.borrow() {
            return;
        }
        while rx.changed().await.is_ok() {
            if *rx.borrow() {
                return;
            }
        }
    }
}

/// Strictly scrubbed child environment builder (ADR-004, Threat Model §2.1).
/// Never inherits host API keys (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`,
/// `AWS_*`, `GITHUB_TOKEN`, etc.).
#[derive(Debug, Clone)]
pub struct WorkerSpawnConfig {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub working_dir: PathBuf,
    pub venv_bin_dir: Option<PathBuf>,
    pub hf_home: Option<PathBuf>,
    pub offline_mode: bool,
    pub framing: FramingMode,
    pub default_timeout: Duration,
    pub cancel_grace_period: Duration,
    pub sigterm_grace_period: Duration,
    /// Optional single-purpose explicitly approved environment variables (never inherited).
    pub explicit_env: HashMap<String, String>,
    /// Secret values to redact from stderr/logs (never written to logs).
    pub registered_secrets: Vec<String>,
}

impl WorkerSpawnConfig {
    pub fn new(program: impl Into<PathBuf>, args: Vec<String>, working_dir: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args,
            working_dir: working_dir.into(),
            venv_bin_dir: None,
            hf_home: None,
            offline_mode: true,
            framing: FramingMode::Ndjson,
            default_timeout: Duration::from_secs(30),
            cancel_grace_period: Duration::from_secs(3),
            sigterm_grace_period: Duration::from_secs(5),
            explicit_env: HashMap::new(),
            registered_secrets: Vec::new(),
        }
    }

    /// Computes the exact scrubbed environment map applied after `env_clear()`.
    pub fn build_scrubbed_env(&self) -> HashMap<String, String> {
        let mut env = HashMap::new();
        let restricted_path = match &self.venv_bin_dir {
            Some(bin) => format!("{}:/usr/bin:/bin", bin.display()),
            None => "/usr/bin:/bin".to_string(),
        };
        env.insert("PATH".into(), restricted_path);

        if let Ok(home) = std::env::var("HOME") {
            env.insert("HOME".into(), home);
        }
        let tmp = std::env::temp_dir();
        env.insert("TMPDIR".into(), tmp.display().to_string());
        env.insert("PYTHONNOUSERSITE".into(), "1".into());
        env.insert("PYTHONDONTWRITEBYTECODE".into(), "1".into());
        env.insert("PYTORCH_ENABLE_MPS_FALLBACK".into(), "1".into());
        env.insert("PYTHONUNBUFFERED".into(), "1".into());
        if let Some(hf_home) = &self.hf_home {
            env.insert("HF_HOME".into(), hf_home.display().to_string());
        }
        if self.offline_mode {
            env.insert("HF_HUB_OFFLINE".into(), "1".into());
            env.insert("TRANSFORMERS_OFFLINE".into(), "1".into());
        }
        for (k, v) in &self.explicit_env {
            env.insert(k.clone(), v.clone());
        }
        env
    }
}

// ============================================================================
// WorkerHandle & Supervisor with Process-Group Escalation
// ============================================================================

type PendingMap = Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value>>>>>;

pub struct WorkerHandle {
    pid: Option<u32>,
    framing: FramingMode,
    stdin: Arc<Mutex<tokio::process::ChildStdin>>,
    child: Arc<Mutex<Child>>,
    pending: PendingMap,
    events_tx: broadcast::Sender<WorkerStreamEvent>,
    event_buffer: EventRingBuffer,
    stderr_buffer: StderrRingBuffer,
    scrubber: SecretScrubber,
    default_timeout: Duration,
    cancel_grace: Duration,
    sigterm_grace: Duration,
    alive: Arc<AtomicBool>,
    last_activity: Arc<RwLock<std::time::Instant>>,
}

impl WorkerHandle {
    /// Spawns an isolated Python (or compatible JSON-RPC 2.0) worker in its own POSIX process group
    /// with a strictly scrubbed environment and background stdout/stderr readers.
    pub async fn spawn(config: WorkerSpawnConfig) -> Result<Self> {
        let scrubber = SecretScrubber::new(config.registered_secrets.clone());
        let stderr_buffer = StderrRingBuffer::with_defaults(scrubber.clone());
        let event_buffer = EventRingBuffer::new(DEFAULT_EVENT_BUFFER_CAPACITY);

        let mut cmd = Command::new(&config.program);
        cmd.args(&config.args)
            .current_dir(&config.working_dir)
            .env_clear()
            .envs(config.build_scrubbed_env())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        #[cfg(unix)]
        {
            // Safe Rust stdlib `process_group(0)` puts child into its own pgid == pid (setpgid(0, 0)).
            cmd.process_group(0);
        }

        let mut child = cmd.spawn()?;
        let pid = child.id();

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| WorkerError::Protocol("failed to capture worker stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| WorkerError::Protocol("failed to capture worker stdout".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| WorkerError::Protocol("failed to capture worker stderr".into()))?;

        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let (events_tx, _) = broadcast::channel(512);
        let alive = Arc::new(AtomicBool::new(true));
        let last_activity = Arc::new(RwLock::new(std::time::Instant::now()));

        // Background stderr reader -> bounded redacted ring buffer
        {
            let stderr_buf = stderr_buffer.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr);
                let mut line = String::new();
                while let Ok(n) = reader.read_line(&mut line).await {
                    if n == 0 {
                        break;
                    }
                    stderr_buf.push_line(&line);
                    line.clear();
                }
            });
        }

        // Background stdout framed JSON-RPC reader
        {
            let pending_clone = pending.clone();
            let events_tx_clone = events_tx.clone();
            let event_buf_clone = event_buffer.clone();
            let stderr_buf_clone = stderr_buffer.clone();
            let scrubber_clone = scrubber.clone();
            let alive_clone = alive.clone();
            let last_activity_clone = last_activity.clone();
            let framing = config.framing;

            tokio::spawn(async move {
                let mut reader = BufReader::new(stdout);
                loop {
                    match read_framed_message(&mut reader, framing).await {
                        Ok(Some(msg)) => {
                            if let Ok(mut t) = last_activity_clone.write() {
                                *t = std::time::Instant::now();
                            }
                            dispatch_incoming_message(
                                msg,
                                &pending_clone,
                                &events_tx_clone,
                                &event_buf_clone,
                                &scrubber_clone,
                            )
                            .await;
                        }
                        Ok(None) => {
                            alive_clone.store(false, Ordering::SeqCst);
                            fail_all_pending(
                                &pending_clone,
                                None,
                                stderr_buf_clone.excerpt(4096),
                            )
                            .await;
                            break;
                        }
                        Err(err) => {
                            alive_clone.store(false, Ordering::SeqCst);
                            let mut map = pending_clone.lock().await;
                            let msg_str = scrubber_clone.redact(&err.to_string());
                            for (_, tx) in map.drain() {
                                let _ = tx.send(Err(WorkerError::Protocol(msg_str.clone())));
                            }
                            break;
                        }
                    }
                }
            });
        }

        Ok(Self {
            pid,
            framing: config.framing,
            stdin: Arc::new(Mutex::new(stdin)),
            child: Arc::new(Mutex::new(child)),
            pending,
            events_tx,
            event_buffer,
            stderr_buffer,
            scrubber,
            default_timeout: config.default_timeout,
            cancel_grace: config.cancel_grace_period,
            sigterm_grace: config.sigterm_grace_period,
            alive,
            last_activity,
        })
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub fn idle_duration(&self) -> Duration {
        self.last_activity
            .read()
            .map(|t| t.elapsed())
            .unwrap_or_default()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<WorkerStreamEvent> {
        self.events_tx.subscribe()
    }

    pub fn replay_events(&self, job_id: &str, since_seq: u64) -> Vec<WorkerStreamEvent> {
        self.event_buffer.replay_since(job_id, since_seq)
    }

    pub fn last_event_seq(&self, job_id: &str) -> u64 {
        self.event_buffer.last_seq(job_id)
    }

    pub fn stderr_lines(&self) -> Vec<String> {
        self.stderr_buffer.lines()
    }

    pub fn stderr_excerpt(&self, max_bytes: usize) -> String {
        self.stderr_buffer.excerpt(max_bytes)
    }

    /// Sends a typed JSON-RPC 2.0 request and awaits its response with timeout and cancellation support.
    pub async fn call_raw(
        &self,
        method: RpcMethod,
        project_scope: Option<ProjectScope>,
        params: Value,
        timeout: Option<Duration>,
        cancel: Option<&CancellationToken>,
    ) -> Result<Value> {
        if let Some(tok) = cancel {
            if tok.is_cancelled() {
                return Err(WorkerError::Cancelled);
            }
        }
        let req = JsonRpcRequest::new(method, project_scope, params);
        let req_id = req.id.clone();
        let req_val = serde_json::to_value(&req)?;

        let (tx, rx) = oneshot::channel();
        {
            let mut map = self.pending.lock().await;
            map.insert(req_id.clone(), tx);
        }

        {
            let mut stdin = self.stdin.lock().await;
            if let Err(err) = write_framed_message(&mut *stdin, &req_val, self.framing).await {
                let mut map = self.pending.lock().await;
                map.remove(&req_id);
                return Err(err);
            }
        }

        if let Ok(mut t) = self.last_activity.write() {
            *t = std::time::Instant::now();
        }

        let effective_timeout = timeout.unwrap_or(self.default_timeout);
        let timeout_ms = effective_timeout.as_millis() as u64;

        let outcome = if let Some(tok) = cancel {
            tokio::select! {
                res = rx => res.map_err(|_| WorkerError::Crashed {
                    exit_code: None,
                    stderr_excerpt: self.stderr_buffer.excerpt(4096),
                })?,
                _ = tokio::time::sleep(effective_timeout) => {
                    self.pending.lock().await.remove(&req_id);
                    Err(WorkerError::Timeout(timeout_ms))
                }
                _ = tok.cancelled() => {
                    self.pending.lock().await.remove(&req_id);
                    Err(WorkerError::Cancelled)
                }
            }
        } else {
            tokio::select! {
                res = rx => res.map_err(|_| WorkerError::Crashed {
                    exit_code: None,
                    stderr_excerpt: self.stderr_buffer.excerpt(4096),
                })?,
                _ = tokio::time::sleep(effective_timeout) => {
                    self.pending.lock().await.remove(&req_id);
                    Err(WorkerError::Timeout(timeout_ms))
                }
            }
        };

        if let Ok(mut t) = self.last_activity.write() {
            *t = std::time::Instant::now();
        }
        outcome
    }

    // ---- All 11 typed RPC methods ----

    pub async fn handshake(
        &self,
        scope: Option<ProjectScope>,
        params: HandshakeParams,
    ) -> Result<HandshakeResult> {
        let val = self
            .call_raw(
                RpcMethod::Handshake,
                scope,
                serde_json::to_value(params)?,
                None,
                None,
            )
            .await?;
        let mut res: HandshakeResult = serde_json::from_value(val)?;
        for ev in &res.replayed_events {
            let _ = self.event_buffer.record(ev.clone());
        }
        if res.protocol_version != RPC_PROTOCOL_VERSION {
            return Err(WorkerError::Protocol(format!(
                "worker protocol version mismatch: expected {}, got {}",
                RPC_PROTOCOL_VERSION, res.protocol_version
            )));
        }
        // Keep replayed events sorted monotonically
        res.replayed_events.sort_by_key(|e| e.seq);
        Ok(res)
    }

    pub async fn capabilities(
        &self,
        scope: Option<ProjectScope>,
        params: CapabilitiesParams,
    ) -> Result<CapabilitiesResult> {
        let val = self
            .call_raw(
                RpcMethod::Capabilities,
                scope,
                serde_json::to_value(params)?,
                None,
                None,
            )
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    pub async fn preflight(
        &self,
        scope: Option<ProjectScope>,
        params: PreflightParams,
    ) -> Result<PreflightResult> {
        let val = self
            .call_raw(
                RpcMethod::Preflight,
                scope,
                serde_json::to_value(params)?,
                None,
                None,
            )
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    pub async fn install(
        &self,
        scope: Option<ProjectScope>,
        params: InstallParams,
        timeout: Option<Duration>,
        cancel: Option<&CancellationToken>,
    ) -> Result<InstallResult> {
        let val = self
            .call_raw(
                RpcMethod::Install,
                scope,
                serde_json::to_value(params)?,
                timeout,
                cancel,
            )
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    pub async fn validate(
        &self,
        scope: Option<ProjectScope>,
        params: ValidateParams,
        timeout: Option<Duration>,
    ) -> Result<ValidateResult> {
        let val = self
            .call_raw(
                RpcMethod::Validate,
                scope,
                serde_json::to_value(params)?,
                timeout,
                None,
            )
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    pub async fn run(
        &self,
        scope: Option<ProjectScope>,
        params: RunParams,
        timeout: Option<Duration>,
        cancel: Option<&CancellationToken>,
    ) -> Result<RunResult> {
        let val = self
            .call_raw(
                RpcMethod::Run,
                scope,
                serde_json::to_value(params)?,
                timeout,
                cancel,
            )
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    pub async fn cancel(
        &self,
        scope: Option<ProjectScope>,
        params: CancelParams,
    ) -> Result<CancelResult> {
        let val = self
            .call_raw(
                RpcMethod::Cancel,
                scope,
                serde_json::to_value(params)?,
                Some(self.cancel_grace),
                None,
            )
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    pub async fn inspect(
        &self,
        scope: Option<ProjectScope>,
        params: InspectParams,
    ) -> Result<InspectResult> {
        let val = self
            .call_raw(
                RpcMethod::Inspect,
                scope,
                serde_json::to_value(params)?,
                None,
                None,
            )
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    pub async fn evaluate(
        &self,
        scope: Option<ProjectScope>,
        params: EvaluateParams,
        timeout: Option<Duration>,
        cancel: Option<&CancellationToken>,
    ) -> Result<EvaluateResult> {
        let val = self
            .call_raw(
                RpcMethod::Evaluate,
                scope,
                serde_json::to_value(params)?,
                timeout,
                cancel,
            )
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    pub async fn export(
        &self,
        scope: Option<ProjectScope>,
        params: ExportParams,
        timeout: Option<Duration>,
    ) -> Result<ExportResult> {
        let val = self
            .call_raw(
                RpcMethod::Export,
                scope,
                serde_json::to_value(params)?,
                timeout,
                None,
            )
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    pub async fn health(&self, scope: Option<ProjectScope>) -> Result<HealthResult> {
        let val = self
            .call_raw(RpcMethod::Health, scope, json!({}), None, None)
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    /// Escalating cancellation & process-group termination (ADR-004, SEC-07):
    /// 1. Send JSON-RPC `cancel` request (wait up to `cancel_grace`).
    /// 2. Send `SIGTERM` to `-pgid` (wait up to `sigterm_grace`).
    /// 3. Send `SIGKILL` to `-pgid` and reap child process.
    pub async fn cancel_and_terminate(
        &self,
        scope: Option<ProjectScope>,
        job_id: Option<&str>,
        reason: Option<&str>,
    ) -> Result<TerminationReport> {
        let mut rpc_cancel_ack = false;
        if let Some(jid) = job_id {
            if self.is_alive() {
                if let Ok(res) = self
                    .cancel(
                        scope,
                        CancelParams {
                            job_id: jid.to_string(),
                            reason: reason.map(|s| s.to_string()),
                        },
                    )
                    .await
                {
                    rpc_cancel_ack = res.acknowledged;
                }
            }
        }

        // Wait briefly for graceful exit if cancel was acknowledged
        if self.wait_for_exit(self.cancel_grace).await {
            self.alive.store(false, Ordering::SeqCst);
            return Ok(TerminationReport {
                rpc_cancel_acknowledged: rpc_cancel_ack,
                sent_sigterm: false,
                sent_sigkill: false,
                reaped: true,
            });
        }

        // Step 2: SIGTERM to entire process group
        let sent_sigterm = if let Some(pid) = self.pid {
            signal_process_group(pid, "TERM")
        } else {
            false
        };

        if self.wait_for_exit(self.sigterm_grace).await {
            self.alive.store(false, Ordering::SeqCst);
            return Ok(TerminationReport {
                rpc_cancel_acknowledged: rpc_cancel_ack,
                sent_sigterm,
                sent_sigkill: false,
                reaped: true,
            });
        }

        // Step 3: SIGKILL to entire process group + tokio child kill & wait
        let sent_sigkill = if let Some(pid) = self.pid {
            signal_process_group(pid, "KILL")
        } else {
            false
        };
        {
            let mut child = self.child.lock().await;
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        self.alive.store(false, Ordering::SeqCst);

        Ok(TerminationReport {
            rpc_cancel_acknowledged: rpc_cancel_ack,
            sent_sigterm,
            sent_sigkill,
            reaped: true,
        })
    }

    pub async fn shutdown(&self) -> Result<TerminationReport> {
        self.cancel_and_terminate(None, None, Some("shutdown")).await
    }

    async fn wait_for_exit(&self, budget: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + budget;
        loop {
            {
                let mut child = self.child.lock().await;
                match child.try_wait() {
                    Ok(Some(_)) => return true,
                    Ok(None) => {}
                    Err(_) => return true,
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    pub fn scrubber(&self) -> &SecretScrubber {
        &self.scrubber
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminationReport {
    pub rpc_cancel_acknowledged: bool,
    pub sent_sigterm: bool,
    pub sent_sigkill: bool,
    pub reaped: bool,
}

/// Sends a POSIX signal to process group `-pgid` safely without `unsafe` code
/// using `/bin/kill`. Falls back to signaling `pid` directly if group signal fails.
pub fn signal_process_group(pgid: u32, signal: &str) -> bool {
    let neg_pgid = format!("-{pgid}");
    let status = std::process::Command::new("/bin/kill")
        .args([&format!("-{signal}"), "--", &neg_pgid])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if matches!(status, Ok(s) if s.success()) {
        return true;
    }
    let fallback = std::process::Command::new("/bin/kill")
        .args([&format!("-{signal}"), &pgid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    matches!(fallback, Ok(s) if s.success())
}

/// Checks whether a process with `pid` is still alive using `/bin/kill -0`.
pub fn is_process_alive(pid: u32) -> bool {
    let status = std::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    matches!(status, Ok(s) if s.success())
}

async fn dispatch_incoming_message(
    msg: Value,
    pending: &PendingMap,
    events_tx: &broadcast::Sender<WorkerStreamEvent>,
    event_buffer: &EventRingBuffer,
    scrubber: &SecretScrubber,
) {
    // Stream notification (`method == "event"` and no `id`)
    if msg.get("id").is_none() && msg.get("request_id").is_none() {
        if msg.get("method").and_then(|v| v.as_str()) == Some("event") {
            if let Some(params) = msg.get("params") {
                if let Ok(mut event) = serde_json::from_value::<WorkerStreamEvent>(params.clone()) {
                    if let Some(ref m) = event.message {
                        event.message = Some(scrubber.redact(m));
                    }
                    if event_buffer.record(event.clone()) {
                        let _ = events_tx.send(event);
                    }
                }
            }
        }
        return;
    }

    // Response (canonical `id` or legacy `request_id`)
    let id = msg
        .get("id")
        .or_else(|| msg.get("request_id"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let Some(req_id) = id else {
        return;
    };

    let sender = {
        let mut map = pending.lock().await;
        map.remove(&req_id)
    };
    let Some(tx) = sender else {
        return;
    };

    if let Some(err_val) = msg.get("error").filter(|v| !v.is_null()) {
        // Parse canonical JSON-RPC 2.0 error or legacy error body
        if let Ok(obj) = serde_json::from_value::<JsonRpcErrorObject>(err_val.clone()) {
            let (code, recoverable, remediation, details) = match obj.data {
                Some(d) => (
                    d.code,
                    d.recoverable,
                    d.remediation.map(|r| scrubber.redact(&r)),
                    d.details.map(|v| scrubber.redact_json(&v)),
                ),
                None => (format!("RPC_{}", obj.code), true, None, None),
            };
            let _ = tx.send(Err(WorkerError::Rpc {
                code,
                message: scrubber.redact(&obj.message),
                recoverable,
                remediation,
                details,
            }));
            return;
        }
        if let Ok(legacy) = serde_json::from_value::<RpcErrorBody>(err_val.clone()) {
            let _ = tx.send(Err(WorkerError::Rpc {
                code: legacy.code,
                message: scrubber.redact(&legacy.message),
                recoverable: legacy.recoverable,
                remediation: None,
                details: legacy.details.map(|v| scrubber.redact_json(&v)),
            }));
            return;
        }
        let _ = tx.send(Err(WorkerError::Rpc {
            code: "INTERNAL_ERROR".into(),
            message: scrubber.redact(&err_val.to_string()),
            recoverable: true,
            remediation: None,
            details: None,
        }));
        return;
    }

    let result = msg.get("result").cloned().unwrap_or(Value::Null);
    let _ = tx.send(Ok(result));
}

async fn fail_all_pending(pending: &PendingMap, exit_code: Option<i32>, stderr_excerpt: String) {
    let mut map = pending.lock().await;
    for (_, tx) in map.drain() {
        let _ = tx.send(Err(WorkerError::Crashed {
            exit_code,
            stderr_excerpt: stderr_excerpt.clone(),
        }));
    }
}
