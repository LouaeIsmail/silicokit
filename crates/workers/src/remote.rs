use crate::compute::OfflineModeGuard;
use crate::error::{Result, WorkerError};
use crate::redact::{ensure_contained_path, SecretScrubber};
use crate::rpc::{
    read_framed_message, write_framed_message, CancellationToken, FramingMode, JsonRpcRequest,
    ProjectScope, RpcMethod, WorkerHandle, WorkerSpawnConfig, JSONRPC_VERSION,
    RPC_PROTOCOL_VERSION,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::server::WebPkiClientVerifier;
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;
use tokio::io::BufReader;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio_rustls::{TlsAcceptor, TlsConnector};
use uuid::Uuid;

#[allow(deprecated)]
fn ensure_rustls_ring_provider() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

// ============================================================================
// Upload Manifest Preview & Explicit Egress Approval (ADR-016, T13)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadFileEntry {
    pub relative_path: String,
    pub byte_size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadManifestPreview {
    pub destination_host: String,
    pub files: Vec<UploadFileEntry>,
    pub total_bytes: u64,
    pub manifest_sha256: String,
    pub generated_at: DateTime<Utc>,
}

/// Computes an exact, user-inspectable upload manifest strictly contained within `project_root`.
pub fn build_upload_manifest(
    project_root: &Path,
    relative_files: &[PathBuf],
    destination_host: impl Into<String>,
) -> Result<UploadManifestPreview> {
    let dest = destination_host.into();
    let mut entries = Vec::with_capacity(relative_files.len());
    let mut total_bytes: u64 = 0;

    for rel in relative_files {
        let safe = ensure_contained_path(project_root, rel)?;
        if !safe.is_file() {
            return Err(WorkerError::NotFound(format!(
                "upload file '{}' does not exist inside project root",
                rel.display()
            )));
        }
        let bytes = std::fs::read(&safe)?;
        let digest = hex::encode(Sha256::digest(&bytes));
        let size = bytes.len() as u64;
        total_bytes = total_bytes.saturating_add(size);
        entries.push(UploadFileEntry {
            relative_path: rel.to_string_lossy().replace('\\', "/"),
            byte_size: size,
            sha256: digest,
        });
    }
    entries.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    let canonical = serde_json::to_vec(&json!({
        "destination_host": dest,
        "files": entries,
        "total_bytes": total_bytes
    }))?;
    let manifest_sha256 = hex::encode(Sha256::digest(&canonical));

    Ok(UploadManifestPreview {
        destination_host: dest,
        files: entries,
        total_bytes,
        manifest_sha256,
        generated_at: Utc::now(),
    })
}

#[derive(Clone, Default)]
pub struct UploadApprovalLedger {
    approved: Arc<RwLock<HashMap<String, (String, String)>>>, // approval_id -> (dest_host, manifest_sha256)
}

impl UploadApprovalLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn approve(&self, preview: &UploadManifestPreview) -> String {
        let id = format!("upl_{}", Uuid::new_v4().simple());
        if let Ok(mut map) = self.approved.write() {
            map.insert(
                id.clone(),
                (
                    preview.destination_host.clone(),
                    preview.manifest_sha256.clone(),
                ),
            );
        }
        id
    }

    pub fn verify(
        &self,
        approval_id: Option<&str>,
        preview: &UploadManifestPreview,
    ) -> Result<()> {
        let Some(id) = approval_id else {
            return Err(WorkerError::ApprovalRequired {
                action: format!("remote_upload:{}", preview.destination_host),
                reason: format!(
                    "Explicit user approval required before uploading {} file(s) ({} bytes) to '{}'",
                    preview.files.len(),
                    preview.total_bytes,
                    preview.destination_host
                ),
            });
        };
        let matched = self
            .approved
            .read()
            .ok()
            .and_then(|m| m.get(id).cloned())
            .map(|(host, sha)| host == preview.destination_host && sha == preview.manifest_sha256)
            .unwrap_or(false);
        if !matched {
            return Err(WorkerError::ApprovalRequired {
                action: format!("remote_upload:{}", preview.destination_host),
                reason: "Upload approval ID missing or does not match exact file manifest SHA-256".into(),
            });
        }
        Ok(())
    }
}

// ============================================================================
// Remote Handshake & Compatibility Contract
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteHandshakeExpectation {
    pub expected_schema_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_adapter_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_model_revision_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_env_lock_sha: Option<String>,
}

impl Default for RemoteHandshakeExpectation {
    fn default() -> Self {
        Self {
            expected_schema_version: 1,
            expected_adapter_id: None,
            expected_model_revision_sha: None,
            expected_env_lock_sha: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteWorkerCapabilities {
    pub protocol_version: String,
    pub schema_version: u32,
    pub worker_version: String,
    pub platform: String,
    pub gpu_label: Option<String>,
    pub vram_bytes: Option<u64>,
    pub workspace_jail_path: String,
    #[serde(default)]
    pub adapters: Vec<String>,
    #[serde(default)]
    pub model_revision_shas: HashMap<String, String>,
    #[serde(default)]
    pub env_lock_shas: HashMap<String, String>,
}

pub fn verify_remote_handshake(
    caps: &RemoteWorkerCapabilities,
    expect: &RemoteHandshakeExpectation,
) -> Result<()> {
    if caps.protocol_version != RPC_PROTOCOL_VERSION {
        return Err(WorkerError::CompatibilityMismatch(format!(
            "Remote worker protocol version '{}' != expected '{}'",
            caps.protocol_version, RPC_PROTOCOL_VERSION
        )));
    }
    if caps.schema_version != expect.expected_schema_version {
        return Err(WorkerError::CompatibilityMismatch(format!(
            "Remote worker schema version {} != expected {}",
            caps.schema_version, expect.expected_schema_version
        )));
    }
    if caps.workspace_jail_path.trim().is_empty() || caps.workspace_jail_path == "/" {
        return Err(WorkerError::CompatibilityMismatch(
            "Remote worker must declare a non-root workspace_jail_path".into(),
        ));
    }
    if let Some(ref adapter_id) = expect.expected_adapter_id {
        if !caps.adapters.contains(adapter_id) {
            return Err(WorkerError::CompatibilityMismatch(format!(
                "Remote worker does not have adapter '{adapter_id}' installed"
            )));
        }
        if let Some(ref exp_sha) = expect.expected_model_revision_sha {
            let actual = caps.model_revision_shas.get(adapter_id);
            if actual != Some(exp_sha) {
                return Err(WorkerError::CompatibilityMismatch(format!(
                    "Remote adapter '{adapter_id}' model revision SHA mismatch (expected {exp_sha}, got {actual:?})"
                )));
            }
        }
        if let Some(ref exp_env) = expect.expected_env_lock_sha {
            let actual = caps.env_lock_shas.get(adapter_id);
            if actual != Some(exp_env) {
                return Err(WorkerError::CompatibilityMismatch(format!(
                    "Remote adapter '{adapter_id}' env lock SHA mismatch (expected {exp_env}, got {actual:?})"
                )));
            }
        }
    }
    Ok(())
}

// ============================================================================
// 1. Authenticated SSH Tunnel Remote Worker Transport
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshRemoteConfig {
    pub host: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<PathBuf>,
    pub remote_command: Vec<String>,
    pub connect_timeout_secs: u64,
    /// Optional binary override (defaults to `/usr/bin/ssh`; injectable in tests).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh_binary_override: Option<PathBuf>,
}

impl SshRemoteConfig {
    pub fn new(host: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            user: None,
            port: None,
            identity_file: None,
            remote_command: vec![
                "silicokit".into(),
                "worker".into(),
                "serve".into(),
                "--stdio".into(),
            ],
            connect_timeout_secs: 15,
            ssh_binary_override: None,
        }
    }

    /// Constructs hardened SSH arguments (`BatchMode=yes`, `StrictHostKeyChecking=yes`).
    /// Never disables host key checking!
    pub fn build_ssh_args(&self) -> Vec<String> {
        let mut args = vec![
            "-o".to_string(),
            "BatchMode=yes".to_string(),
            "-o".to_string(),
            "StrictHostKeyChecking=yes".to_string(),
            "-o".to_string(),
            format!("ConnectTimeout={}", self.connect_timeout_secs.max(1)),
        ];
        if let Some(port) = self.port {
            args.push("-p".to_string());
            args.push(port.to_string());
        }
        if let Some(ref key) = self.identity_file {
            args.push("-i".to_string());
            args.push(key.display().to_string());
        }
        let target = match &self.user {
            Some(u) if !u.trim().is_empty() => format!("{u}@{}", self.host),
            _ => self.host.clone(),
        };
        args.push(target);
        args.extend(self.remote_command.iter().cloned());
        args
    }
}

pub struct SshRemoteWorker {
    pub host: String,
    handle: WorkerHandle,
    pub capabilities: RemoteWorkerCapabilities,
}

impl SshRemoteWorker {
    pub async fn connect(
        config: SshRemoteConfig,
        working_dir: impl Into<PathBuf>,
        expectation: &RemoteHandshakeExpectation,
        offline: &OfflineModeGuard,
    ) -> Result<Self> {
        offline.check_network_allowed("ssh remote worker connect", Some(&config.host))?;

        let (program, args) = match &config.ssh_binary_override {
            Some(custom) => (custom.clone(), config.remote_command.clone()),
            None => (PathBuf::from("/usr/bin/ssh"), config.build_ssh_args()),
        };

        let mut spawn_cfg = WorkerSpawnConfig::new(program, args, working_dir);
        spawn_cfg.offline_mode = false;
        spawn_cfg.framing = FramingMode::Ndjson;

        let handle = WorkerHandle::spawn(spawn_cfg).await?;
        let val = handle
            .call_raw(
                RpcMethod::Handshake,
                None,
                json!({
                    "client_version": env!("CARGO_PKG_VERSION"),
                    "expected_schema_version": expectation.expected_schema_version,
                    "expected_adapter_id": expectation.expected_adapter_id,
                }),
                Some(Duration::from_secs(config.connect_timeout_secs.max(5))),
                None,
            )
            .await?;

        let caps: RemoteWorkerCapabilities = serde_json::from_value(val)?;
        if let Err(err) = verify_remote_handshake(&caps, expectation) {
            let _ = handle.shutdown().await;
            return Err(err);
        }

        Ok(Self {
            host: config.host,
            handle,
            capabilities: caps,
        })
    }

    pub fn handle(&self) -> &WorkerHandle {
        &self.handle
    }

    pub async fn shutdown(&self) -> Result<()> {
        let _ = self.handle.shutdown().await?;
        Ok(())
    }
}

// ============================================================================
// 2. Mutual TLS (mTLS) Remote Worker Server & Client (Zero Unauthenticated Listen)
// ============================================================================

#[derive(Debug, Clone)]
pub struct MtlsServerConfig {
    pub bind_addr: SocketAddr,
    /// Must be explicitly enabled to bind non-loopback addresses (still strictly mTLS!).
    pub allow_non_loopback_bind: bool,
    pub ca_cert_pem: Vec<u8>,
    pub server_cert_pem: Vec<u8>,
    pub server_key_pem: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct MtlsClientConfig {
    pub host: String,
    pub port: u16,
    /// DNS name or IP for TLS SNI / certificate verification (e.g. `"localhost"` or `"gpu-box.lab"`).
    pub server_name: String,
    pub ca_cert_pem: Vec<u8>,
    pub client_cert_pem: Vec<u8>,
    pub client_key_pem: Vec<u8>,
    pub retry_policy: RetryPolicy,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub backoff_ms: u64,
    pub request_timeout_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 2,
            backoff_ms: 150,
            request_timeout_ms: 15_000,
        }
    }
}

#[async_trait]
pub trait RemoteRpcHandler: Send + Sync {
    async fn handle(&self, req: JsonRpcRequest) -> Result<Value>;
}

/// Default mTLS remote worker handler exposing verified handshake, health, capabilities, and run.
pub struct DefaultRemoteWorkerHandler {
    pub capabilities: RemoteWorkerCapabilities,
    pub fail_first_n_runs: std::sync::atomic::AtomicU32,
}

impl DefaultRemoteWorkerHandler {
    pub fn new(capabilities: RemoteWorkerCapabilities) -> Self {
        Self {
            capabilities,
            fail_first_n_runs: std::sync::atomic::AtomicU32::new(0),
        }
    }
}

#[async_trait]
impl RemoteRpcHandler for DefaultRemoteWorkerHandler {
    async fn handle(&self, req: JsonRpcRequest) -> Result<Value> {
        match req.method {
            RpcMethod::Handshake => Ok(serde_json::to_value(&self.capabilities)?),
            RpcMethod::Health => Ok(json!({
                "alive": true,
                "rss_bytes": 0,
                "active_jobs": [],
                "loaded_models": self.capabilities.adapters,
                "uptime_ms": 1
            })),
            RpcMethod::Capabilities => Ok(json!({
                "adapters": self.capabilities.adapters,
                "installed_packages": {}
            })),
            RpcMethod::Run => {
                let remaining = self.fail_first_n_runs.load(std::sync::atomic::Ordering::SeqCst);
                if remaining > 0 {
                    self.fail_first_n_runs
                        .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    return Err(WorkerError::Transport("simulated transient remote disconnect".into()));
                }
                Ok(json!({
                    "status": "completed",
                    "backend_actual": "remote_cuda",
                    "artifacts": [],
                    "metrics": [],
                    "timings_ms": { "total": 1 },
                    "resource_usage": {}
                }))
            }
            RpcMethod::Cancel => Ok(json!({ "acknowledged": true, "state": "cancelled" })),
            other => Err(WorkerError::Rpc {
                code: "NOT_IMPLEMENTED".into(),
                message: format!("Remote handler does not implement '{}'", other.as_str()),
                recoverable: true,
                remediation: None,
                details: None,
            }),
        }
    }
}

pub struct MtlsRemoteServer {
    local_addr: SocketAddr,
    stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl MtlsRemoteServer {
    /// Starts an authenticated mutual-TLS remote worker server.
    /// Unauthenticated connections are rejected at the TLS handshake layer by `WebPkiClientVerifier`.
    pub async fn start(
        config: MtlsServerConfig,
        handler: Arc<dyn RemoteRpcHandler>,
        scrubber: SecretScrubber,
    ) -> Result<Self> {
        ensure_rustls_ring_provider();

        if !config.bind_addr.ip().is_loopback() && !config.allow_non_loopback_bind {
            return Err(WorkerError::ApprovalRequired {
                action: "remote_worker_bind_non_loopback".into(),
                reason: format!(
                    "Refusing to bind non-loopback address {} without explicit allow_non_loopback_bind=true",
                    config.bind_addr
                ),
            });
        }

        let ca_certs = parse_pem_certs(&config.ca_cert_pem)?;
        if ca_certs.is_empty() {
            return Err(WorkerError::Validation(
                "mTLS server requires at least one CA certificate for client authentication".into(),
            ));
        }
        let mut client_roots = RootCertStore::empty();
        for cert in ca_certs {
            client_roots
                .add(cert)
                .map_err(|e| WorkerError::Auth {
                    provider: "mtls_server".into(),
                    message: format!("Invalid client CA cert: {e}"),
                })?;
        }
        let verifier = WebPkiClientVerifier::builder(Arc::new(client_roots))
            .build()
            .map_err(|e| WorkerError::Auth {
                provider: "mtls_server".into(),
                message: format!("Failed to construct mTLS client verifier: {e}"),
            })?;

        let server_certs = parse_pem_certs(&config.server_cert_pem)?;
        let server_key = parse_pem_private_key(&config.server_key_pem)?;

        let tls_cfg = ServerConfig::builder()
            .with_client_cert_verifier(verifier)
            .with_single_cert(server_certs, server_key)
            .map_err(|e| WorkerError::Auth {
                provider: "mtls_server".into(),
                message: format!("Invalid mTLS server certificate/key: {e}"),
            })?;

        let acceptor = TlsAcceptor::from(Arc::new(tls_cfg));
        let listener = TcpListener::bind(config.bind_addr).await?;
        let local_addr = listener.local_addr()?;
        let stop = CancellationToken::new();
        let stop_bg = stop.clone();

        let task = tokio::spawn(async move {
            loop {
                let accept_res = tokio::select! {
                    r = listener.accept() => r,
                    _ = stop_bg.cancelled() => break,
                };
                let Ok((tcp, _peer)) = accept_res else {
                    continue;
                };
                let acceptor_conn = acceptor.clone();
                let handler_conn = Arc::clone(&handler);
                let scrubber_conn = scrubber.clone();

                tokio::spawn(async move {
                    let Ok(tls_stream) = acceptor_conn.accept(tcp).await else {
                        // Unauthenticated or invalid client cert rejected during TLS handshake
                        return;
                    };
                    let (read_half, mut write_half) = tokio::io::split(tls_stream);
                    let mut reader = BufReader::new(read_half);

                    while let Ok(Some(val)) =
                        read_framed_message(&mut reader, FramingMode::Ndjson).await
                    {
                        let req = match serde_json::from_value::<JsonRpcRequest>(val) {
                            Ok(r) => r,
                            Err(e) => {
                                let err_msg = json!({
                                    "jsonrpc": JSONRPC_VERSION,
                                    "protocol_version": RPC_PROTOCOL_VERSION,
                                    "id": "",
                                    "error": {
                                        "code": -32600,
                                        "message": format!("Invalid request: {e}"),
                                        "data": { "code": "VALIDATION_ERROR", "recoverable": true }
                                    }
                                });
                                let _ = write_framed_message(
                                    &mut write_half,
                                    &err_msg,
                                    FramingMode::Ndjson,
                                )
                                .await;
                                continue;
                            }
                        };
                        let req_id = req.id.clone();
                        let reply = match handler_conn.handle(req).await {
                            Ok(result) => json!({
                                "jsonrpc": JSONRPC_VERSION,
                                "protocol_version": RPC_PROTOCOL_VERSION,
                                "id": req_id,
                                "result": result
                            }),
                            Err(err) => {
                                let structured = err.to_structured();
                                json!({
                                    "jsonrpc": JSONRPC_VERSION,
                                    "protocol_version": RPC_PROTOCOL_VERSION,
                                    "id": req_id,
                                    "error": {
                                        "code": -32000,
                                        "message": scrubber_conn.redact(&structured.message),
                                        "data": structured
                                    }
                                })
                            }
                        };
                        if write_framed_message(&mut write_half, &reply, FramingMode::Ndjson)
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                });
            }
        });

        Ok(Self {
            local_addr,
            stop,
            task,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub async fn shutdown(self) {
        self.stop.cancel();
        let _ = self.task.await;
    }
}

type ClientTlsStream = tokio_rustls::client::TlsStream<TcpStream>;

pub struct MtlsRemoteClient {
    config: MtlsClientConfig,
    connector: TlsConnector,
    offline: OfflineModeGuard,
    scrubber: SecretScrubber,
    connection: Mutex<Option<ClientTlsStream>>,
    capabilities: RwLock<Option<RemoteWorkerCapabilities>>,
}

impl MtlsRemoteClient {
    pub fn new(
        config: MtlsClientConfig,
        offline: OfflineModeGuard,
        scrubber: SecretScrubber,
    ) -> Result<Self> {
        ensure_rustls_ring_provider();

        let ca_certs = parse_pem_certs(&config.ca_cert_pem)?;
        let mut roots = RootCertStore::empty();
        for cert in ca_certs {
            roots.add(cert).map_err(|e| WorkerError::Auth {
                provider: "mtls_client".into(),
                message: format!("Invalid CA cert: {e}"),
            })?;
        }
        let client_certs = parse_pem_certs(&config.client_cert_pem)?;
        let client_key = parse_pem_private_key(&config.client_key_pem)?;

        let tls_cfg = ClientConfig::builder()
            .with_root_certificates(roots)
            .with_client_auth_cert(client_certs, client_key)
            .map_err(|e| WorkerError::Auth {
                provider: "mtls_client".into(),
                message: format!("Invalid mTLS client cert/key: {e}"),
            })?;

        Ok(Self {
            config,
            connector: TlsConnector::from(Arc::new(tls_cfg)),
            offline,
            scrubber,
            connection: Mutex::new(None),
            capabilities: RwLock::new(None),
        })
    }

    /// Connects with mutual TLS and performs mandatory version/schema/revision handshake.
    pub async fn connect_and_handshake(
        &self,
        expectation: &RemoteHandshakeExpectation,
    ) -> Result<RemoteWorkerCapabilities> {
        self.offline
            .check_network_allowed("mtls remote worker connect", Some(&self.config.host))?;

        self.establish_connection().await?;
        let val = self
            .call_once(
                RpcMethod::Handshake,
                None,
                json!({
                    "client_version": env!("CARGO_PKG_VERSION"),
                    "expected_schema_version": expectation.expected_schema_version,
                    "expected_adapter_id": expectation.expected_adapter_id
                }),
            )
            .await?;

        let caps: RemoteWorkerCapabilities = serde_json::from_value(val)?;
        verify_remote_handshake(&caps, expectation)?;
        if let Ok(mut guard) = self.capabilities.write() {
            *guard = Some(caps.clone());
        }
        Ok(caps)
    }

    /// Verifies explicit upload manifest approval before transmitting any job referencing project files.
    pub async fn submit_approved_run(
        &self,
        project_scope: ProjectScope,
        upload_preview: &UploadManifestPreview,
        approval_id: Option<&str>,
        ledger: &UploadApprovalLedger,
        run_params: Value,
    ) -> Result<Value> {
        self.offline
            .check_network_allowed("mtls remote submit_run", Some(&self.config.host))?;
        ledger.verify(approval_id, upload_preview)?;

        let mut payload = run_params;
        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "upload_manifest".into(),
                serde_json::to_value(upload_preview)?,
            );
        }
        self.call_with_retry(RpcMethod::Run, Some(project_scope), payload)
            .await
    }

    /// Invokes an RPC call with automatic bounded reconnect/retry on transient disconnects.
    pub async fn call_with_retry(
        &self,
        method: RpcMethod,
        scope: Option<ProjectScope>,
        params: Value,
    ) -> Result<Value> {
        self.offline
            .check_network_allowed("mtls remote rpc", Some(&self.config.host))?;

        let max_attempts = self.config.retry_policy.max_retries + 1;
        let mut last_err: Option<WorkerError> = None;
        for attempt in 1..=max_attempts {
            match self.call_once(method, scope.clone(), params.clone()).await {
                Ok(val) => return Ok(val),
                Err(err) => {
                    let retryable = matches!(
                        err,
                        WorkerError::Transport(_)
                            | WorkerError::Spawn(_)
                            | WorkerError::Timeout(_)
                    ) || matches!(&err, WorkerError::Rpc { recoverable: true, .. });

                    // Drop potentially dead socket before retry
                    *self.connection.lock().await = None;

                    if !retryable || attempt == max_attempts {
                        return Err(err);
                    }
                    last_err = Some(err);
                    tokio::time::sleep(Duration::from_millis(
                        self.config.retry_policy.backoff_ms * u64::from(attempt),
                    ))
                    .await;
                    let _ = self.establish_connection().await;
                }
            }
        }
        Err(last_err.unwrap_or_else(|| WorkerError::Transport("remote call failed".into())))
    }

    pub async fn disconnect(&self) {
        *self.connection.lock().await = None;
    }

    async fn establish_connection(&self) -> Result<()> {
        let addr = format!("{}:{}", self.config.host, self.config.port);
        let tcp = tokio::time::timeout(
            Duration::from_millis(self.config.retry_policy.request_timeout_ms),
            TcpStream::connect(&addr),
        )
        .await
        .map_err(|_| WorkerError::Timeout(self.config.retry_policy.request_timeout_ms))?
        .map_err(|e| WorkerError::Transport(format!("TCP connect to {addr} failed: {e}")))?;

        let server_name = ServerName::try_from(self.config.server_name.clone()).map_err(|e| {
            WorkerError::Validation(format!(
                "Invalid TLS server_name '{}': {e}",
                self.config.server_name
            ))
        })?;

        let tls = tokio::time::timeout(
            Duration::from_millis(self.config.retry_policy.request_timeout_ms),
            self.connector.connect(server_name, tcp),
        )
        .await
        .map_err(|_| WorkerError::Timeout(self.config.retry_policy.request_timeout_ms))?
        .map_err(|e| WorkerError::Auth {
            provider: "mtls_client".into(),
            message: format!("mTLS handshake failed: {e}"),
        })?;

        *self.connection.lock().await = Some(tls);
        Ok(())
    }

    async fn call_once(
        &self,
        method: RpcMethod,
        scope: Option<ProjectScope>,
        params: Value,
    ) -> Result<Value> {
        let mut guard = self.connection.lock().await;
        if guard.is_none() {
            drop(guard);
            self.establish_connection().await?;
            guard = self.connection.lock().await;
        }
        let stream = guard
            .as_mut()
            .ok_or_else(|| WorkerError::Transport("mTLS stream not connected".into()))?;

        let req = JsonRpcRequest::new(method, scope, params);
        let req_id = req.id.clone();
        let req_val = serde_json::to_value(&req)?;

        let timeout_dur = Duration::from_millis(self.config.retry_policy.request_timeout_ms);
        let (read_half, mut write_half) = tokio::io::split(stream);
        tokio::time::timeout(
            timeout_dur,
            write_framed_message(&mut write_half, &req_val, FramingMode::Ndjson),
        )
        .await
        .map_err(|_| WorkerError::Timeout(self.config.retry_policy.request_timeout_ms))??;

        let mut reader = BufReader::new(read_half);
        let resp_opt = tokio::time::timeout(
            timeout_dur,
            read_framed_message(&mut reader, FramingMode::Ndjson),
        )
        .await
        .map_err(|_| WorkerError::Timeout(self.config.retry_policy.request_timeout_ms))??;

        let resp = resp_opt.ok_or_else(|| {
            WorkerError::Transport("Remote mTLS worker closed connection unexpectedly".into())
        })?;

        if resp.get("id").and_then(|v| v.as_str()) != Some(req_id.as_str()) {
            return Err(WorkerError::Protocol(
                "Remote mTLS response id mismatch".into(),
            ));
        }

        if let Some(err) = resp.get("error").filter(|v| !v.is_null()) {
            let msg = err
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("remote RPC error");
            let code = err
                .pointer("/data/code")
                .and_then(|v| v.as_str())
                .unwrap_or("INTERNAL_ERROR");
            let recoverable = err
                .pointer("/data/recoverable")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            return Err(WorkerError::Rpc {
                code: code.to_string(),
                message: self.scrubber.redact(msg),
                recoverable,
                remediation: err
                    .pointer("/data/remediation")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                details: err.pointer("/data/details").cloned(),
            });
        }

        Ok(resp.get("result").cloned().unwrap_or(Value::Null))
    }
}

fn parse_pem_certs(pem: &[u8]) -> Result<Vec<CertificateDer<'static>>> {
    let mut certs = Vec::new();
    for item in CertificateDer::pem_slice_iter(pem) {
        let cert = item.map_err(|e| WorkerError::Auth {
            provider: "mtls".into(),
            message: format!("Failed to parse PEM certificate: {e}"),
        })?;
        certs.push(cert);
    }
    Ok(certs)
}

fn parse_pem_private_key(pem: &[u8]) -> Result<PrivateKeyDer<'static>> {
    PrivateKeyDer::from_pem_slice(pem).map_err(|e| WorkerError::Auth {
        provider: "mtls".into(),
        message: format!("Failed to parse PEM private key: {e}"),
    })
}
