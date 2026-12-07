use crate::error::{Result, WorkerError};
use crate::rpc::{CancellationToken, WorkerHandle};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, Notify, Semaphore};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    LocalWeights,
    HostedApi,
    RemoteWorker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputeTargetKind {
    LocalAppleSilicon,
    RemoteSshWorker,
    RemoteMtlsWorker,
    HostedApi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputeBackend {
    PytorchMps,
    PytorchCpu,
    MlxBf16,
    MlxQuantizedPleSafe,
    RemoteCuda,
    RemoteMps,
    RemoteCpu,
    HostedApi,
}

impl ComputeBackend {
    pub fn is_local(&self) -> bool {
        matches!(
            self,
            Self::PytorchMps | Self::PytorchCpu | Self::MlxBf16 | Self::MlxQuantizedPleSafe
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputeTarget {
    pub id: String,
    pub schema_version: u32,
    pub name: String,
    pub kind: ComputeTargetKind,
    pub backend: ComputeBackend,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    pub max_concurrent_heavy_jobs: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_memory_bytes: Option<u64>,
    pub device_label: String,
    pub requires_network: bool,
    pub data_destination_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<DateTime<Utc>>,
}

impl ComputeTarget {
    pub fn local_apple_silicon(
        id: impl Into<String>,
        name: impl Into<String>,
        backend: ComputeBackend,
        device_label: impl Into<String>,
        available_memory_bytes: Option<u64>,
    ) -> Self {
        Self {
            id: id.into(),
            schema_version: 1,
            name: name.into(),
            kind: ComputeTargetKind::LocalAppleSilicon,
            backend,
            host: None,
            port: None,
            max_concurrent_heavy_jobs: 1,
            available_memory_bytes,
            device_label: device_label.into(),
            requires_network: false,
            data_destination_label: "Local device only".into(),
            verified_at: Some(Utc::now()),
        }
    }
}

/// Global/project Offline Mode kill-switch (M15, SEC-06).
#[derive(Clone, Default)]
pub struct OfflineModeGuard {
    offline: Arc<AtomicBool>,
}

impl OfflineModeGuard {
    pub fn new(offline: bool) -> Self {
        Self {
            offline: Arc::new(AtomicBool::new(offline)),
        }
    }

    pub fn is_offline(&self) -> bool {
        self.offline.load(AtomicOrdering::SeqCst)
    }

    pub fn set_offline(&self, offline: bool) {
        self.offline.store(offline, AtomicOrdering::SeqCst);
    }

    /// Blocks any non-loopback network operation when Offline Mode is enabled.
    pub fn check_network_allowed(&self, operation: &str, host: Option<&str>) -> Result<()> {
        if !self.is_offline() {
            return Ok(());
        }
        if let Some(h) = host {
            if is_loopback_host(h) {
                return Ok(());
            }
        }
        Err(WorkerError::OfflineModeBlocked {
            operation: operation.to_string(),
            reason: match host {
                Some(h) => format!(
                    "Offline mode is active; outbound network access to '{h}' is blocked. Local compute remains available."
                ),
                None => "Offline mode is active; network operations are blocked. Local compute remains available.".into(),
            },
        })
    }

    pub fn check_url_allowed(&self, operation: &str, raw_url: &str) -> Result<()> {
        let host = url::Url::parse(raw_url)
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_string()));
        self.check_network_allowed(operation, host.as_deref())
    }
}

pub fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim().trim_matches(|c| c == '[' || c == ']');
    trimmed.eq_ignore_ascii_case("localhost") || trimmed == "127.0.0.1" || trimmed == "::1"
}

/// Registry for compute targets, strictly independent of scientific adapter IDs and LLM providers.
#[derive(Clone, Default)]
pub struct ComputeTargetRegistry {
    targets: Arc<RwLock<HashMap<String, ComputeTarget>>>,
}

impl ComputeTargetRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Populates standard local Apple Silicon compute targets from real hardware probe.
    pub fn with_local_defaults(probe: &dyn SystemResourceProbe) -> Self {
        let reg = Self::new();
        let mem = probe.available_memory_bytes();
        let label = probe.device_label();
        reg.register(ComputeTarget::local_apple_silicon(
            "local-pytorch-mps",
            "Local PyTorch MPS",
            ComputeBackend::PytorchMps,
            label.clone(),
            mem,
        ));
        reg.register(ComputeTarget::local_apple_silicon(
            "local-mlx-bf16",
            "Local MLX (bf16)",
            ComputeBackend::MlxBf16,
            label.clone(),
            mem,
        ));
        reg.register(ComputeTarget::local_apple_silicon(
            "local-pytorch-cpu",
            "Local PyTorch CPU",
            ComputeBackend::PytorchCpu,
            label,
            mem,
        ));
        reg
    }

    pub fn register(&self, target: ComputeTarget) {
        if let Ok(mut map) = self.targets.write() {
            map.insert(target.id.clone(), target);
        }
    }

    pub fn remove(&self, target_id: &str) -> Option<ComputeTarget> {
        self.targets.write().ok().and_then(|mut m| m.remove(target_id))
    }

    pub fn get(&self, target_id: &str) -> Option<ComputeTarget> {
        self.targets.read().ok().and_then(|m| m.get(target_id).cloned())
    }

    pub fn list(&self) -> Vec<ComputeTarget> {
        let mut out: Vec<_> = self
            .targets
            .read()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Validates target compatibility with a scientific adapter and offline state.
    /// Never silently falls back to cloud or another backend!
    pub fn resolve_for_adapter(
        &self,
        target_id: &str,
        adapter_id: &str,
        adapter_execution_mode: ExecutionMode,
        supported_backends: &[ComputeBackend],
        offline: &OfflineModeGuard,
    ) -> Result<ComputeTarget> {
        let target = self
            .get(target_id)
            .ok_or_else(|| WorkerError::NotFound(format!("compute target '{target_id}'")))?;

        if target.requires_network {
            offline.check_network_allowed(
                &format!("compute target '{}'", target.name),
                target.host.as_deref(),
            )?;
        }

        if target.kind == ComputeTargetKind::HostedApi
            && adapter_execution_mode != ExecutionMode::HostedApi
        {
            return Err(WorkerError::CompatibilityMismatch(format!(
                "adapter '{adapter_id}' is a local-weights adapter and does not support hosted API target '{}'",
                target.name
            )));
        }

        if adapter_execution_mode == ExecutionMode::HostedApi
            && target.kind != ComputeTargetKind::HostedApi
        {
            return Err(WorkerError::CompatibilityMismatch(format!(
                "adapter '{adapter_id}' is an API-only adapter and requires a hosted API target, not '{}'",
                target.name
            )));
        }

        if !supported_backends.contains(&target.backend) {
            return Err(WorkerError::CompatibilityMismatch(format!(
                "adapter '{adapter_id}' does not support backend '{:?}' on target '{}'",
                target.backend, target.name
            )));
        }

        Ok(target)
    }
}

// ============================================================================
// System Resource Probe (Real macOS measurements, injectable for tests)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessMetrics {
    pub pid: u32,
    pub rss_bytes: u64,
    pub cpu_percent: f64,
    pub state: String,
    pub sampled_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostResourceSnapshot {
    pub total_memory_bytes: Option<u64>,
    pub available_memory_bytes: Option<u64>,
    pub available_disk_bytes: Option<u64>,
    pub device_label: String,
    pub sampled_at: DateTime<Utc>,
}

pub trait SystemResourceProbe: Send + Sync {
    fn total_memory_bytes(&self) -> Option<u64>;
    fn available_memory_bytes(&self) -> Option<u64>;
    fn available_disk_bytes(&self, path: &Path) -> Option<u64>;
    fn process_metrics(&self, pid: u32) -> Option<ProcessMetrics>;
    fn device_label(&self) -> String;

    fn snapshot(&self, disk_path: &Path) -> HostResourceSnapshot {
        HostResourceSnapshot {
            total_memory_bytes: self.total_memory_bytes(),
            available_memory_bytes: self.available_memory_bytes(),
            available_disk_bytes: self.available_disk_bytes(disk_path),
            device_label: self.device_label(),
            sampled_at: Utc::now(),
        }
    }
}

/// Real macOS resource probe reading `sysctl`, `vm_stat`, `df`, and `ps` (zero `unsafe`).
#[derive(Debug, Default, Clone)]
pub struct MacOsResourceProbe;

impl SystemResourceProbe for MacOsResourceProbe {
    fn total_memory_bytes(&self) -> Option<u64> {
        let out = Command::new("/usr/sbin/sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().ok()
    }

    fn available_memory_bytes(&self) -> Option<u64> {
        let out = Command::new("/usr/bin/vm_stat").output().ok()?;
        if !out.status.success() {
            return None;
        }
        parse_vm_stat_available_bytes(&String::from_utf8_lossy(&out.stdout))
    }

    fn available_disk_bytes(&self, path: &Path) -> Option<u64> {
        let target = if path.exists() {
            path
        } else {
            path.parent().unwrap_or_else(|| Path::new("/"))
        };
        let out = Command::new("/bin/df")
            .arg("-k")
            .arg(target)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        parse_df_k_available_bytes(&String::from_utf8_lossy(&out.stdout))
    }

    fn process_metrics(&self, pid: u32) -> Option<ProcessMetrics> {
        let out = Command::new("/bin/ps")
            .args(["-o", "rss=,pcpu=,state=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.lines().find(|l| !l.trim().is_empty())?;
        let mut parts = line.split_whitespace();
        let rss_kib = parts.next()?.parse::<u64>().ok()?;
        let cpu_percent = parts.next()?.parse::<f64>().ok()?;
        let state = parts.next().unwrap_or("?").to_string();
        Some(ProcessMetrics {
            pid,
            rss_bytes: rss_kib.saturating_mul(1024),
            cpu_percent,
            state,
            sampled_at: Utc::now(),
        })
    }

    fn device_label(&self) -> String {
        let brand = Command::new("/usr/sbin/sysctl")
            .args(["-n", "machdep.cpu.brand_string"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH));
        match self.total_memory_bytes() {
            Some(bytes) => {
                let gib = bytes / (1024 * 1024 * 1024);
                format!("{brand} ({gib} GB Unified Memory)")
            }
            None => brand,
        }
    }
}

pub fn parse_vm_stat_available_bytes(output: &str) -> Option<u64> {
    let mut page_size: u64 = 16_384;
    let mut available_pages: u64 = 0;
    let mut found_any = false;
    for line in output.lines() {
        if let Some(idx) = line.find("page size of ") {
            let rest = &line[idx + "page size of ".len()..];
            if let Some(num_str) = rest.split_whitespace().next() {
                if let Ok(ps) = num_str.parse::<u64>() {
                    page_size = ps;
                }
            }
        }
        let trimmed = line.trim();
        let is_reclaimable = trimmed.starts_with("Pages free:")
            || trimmed.starts_with("Pages inactive:")
            || trimmed.starts_with("Pages speculative:")
            || trimmed.starts_with("Pages purgeable:");
        if is_reclaimable {
            if let Some((_, rhs)) = trimmed.split_once(':') {
                let digits = rhs.trim().trim_end_matches('.');
                if let Ok(pages) = digits.parse::<u64>() {
                    available_pages = available_pages.saturating_add(pages);
                    found_any = true;
                }
            }
        }
    }
    found_any.then(|| available_pages.saturating_mul(page_size))
}

pub fn parse_df_k_available_bytes(output: &str) -> Option<u64> {
    let data_line = output.lines().nth(1)?;
    let cols: Vec<&str> = data_line.split_whitespace().collect();
    if cols.len() < 4 {
        return None;
    }
    let avail_kib = cols[3].parse::<u64>().ok()?;
    Some(avail_kib.saturating_mul(1024))
}

// ============================================================================
// Bounded Priority Job Queue with Pre-Launch Guards, Cancel, Retry & Cleanup
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobPriority {
    Low = 1,
    Normal = 2,
    High = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueJobState {
    Queued,
    Running,
    Retrying,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSpec {
    pub job_id: String,
    pub target_id: String,
    pub priority: JobPriority,
    pub is_heavy_local: bool,
    pub required_memory_bytes: u64,
    pub required_disk_bytes: u64,
    pub disk_path: PathBuf,
    pub max_retries: u32,
    pub retry_backoff_ms: u64,
    pub safe_to_retry: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobStatusRecord {
    pub job_id: String,
    pub target_id: String,
    pub priority: JobPriority,
    pub state: QueueJobState,
    pub attempts: u32,
    pub enqueued_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

struct PriorityEntry {
    priority: JobPriority,
    seq: u64,
    job_id: String,
}

impl PartialEq for PriorityEntry {
    fn eq(&self, other: &Self) -> bool {
        self.priority == other.priority && self.seq == other.seq
    }
}
impl Eq for PriorityEntry {}

impl PartialOrd for PriorityEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PriorityEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.priority
            .cmp(&other.priority)
            .then_with(|| other.seq.cmp(&self.seq)) // lower seq = FIFO within same priority
    }
}

pub type BoxedJobFuture<T> = Pin<Box<dyn Future<Output = Result<T>> + Send>>;

pub struct BoundedJobQueue {
    max_queued_jobs: usize,
    max_concurrent_heavy: usize,
    heavy_semaphore: Arc<Semaphore>,
    probe: Arc<dyn SystemResourceProbe>,
    queue: Arc<Mutex<BinaryHeap<PriorityEntry>>>,
    queue_notify: Arc<Notify>,
    seq_counter: AtomicU64,
    jobs: Arc<RwLock<HashMap<String, JobStatusRecord>>>,
    cancel_tokens: Arc<RwLock<HashMap<String, CancellationToken>>>,
}

impl BoundedJobQueue {
    /// Creates a bounded priority job queue. Defaults to `max_concurrent_heavy = 1`
    /// per ARCHITECTURE.md / M15 ("Default one heavy local inference at a time").
    pub fn new(
        max_queued_jobs: usize,
        max_concurrent_heavy: usize,
        probe: Arc<dyn SystemResourceProbe>,
    ) -> Self {
        let concurrency = max_concurrent_heavy.max(1);
        Self {
            max_queued_jobs: max_queued_jobs.max(1),
            max_concurrent_heavy: concurrency,
            heavy_semaphore: Arc::new(Semaphore::new(concurrency)),
            probe,
            queue: Arc::new(Mutex::new(BinaryHeap::new())),
            queue_notify: Arc::new(Notify::new()),
            seq_counter: AtomicU64::new(1),
            jobs: Arc::new(RwLock::new(HashMap::new())),
            cancel_tokens: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn default_local() -> Self {
        Self::new(64, 1, Arc::new(MacOsResourceProbe))
    }

    pub fn max_concurrent_heavy(&self) -> usize {
        self.max_concurrent_heavy
    }

    pub fn prelaunch_resource_check(&self, spec: &JobSpec) -> Result<()> {
        if spec.required_memory_bytes > 0 {
            if let Some(avail_mem) = self.probe.available_memory_bytes() {
                if avail_mem < spec.required_memory_bytes {
                    return Err(WorkerError::InsufficientMemory {
                        required_bytes: spec.required_memory_bytes,
                        available_bytes: avail_mem,
                    });
                }
            }
        }
        if spec.required_disk_bytes > 0 {
            if let Some(avail_disk) = self.probe.available_disk_bytes(&spec.disk_path) {
                if avail_disk < spec.required_disk_bytes {
                    return Err(WorkerError::InsufficientDisk {
                        path: spec.disk_path.display().to_string(),
                        required_bytes: spec.required_disk_bytes,
                        available_bytes: avail_disk,
                    });
                }
            }
        }
        Ok(())
    }

    pub fn status(&self, job_id: &str) -> Option<JobStatusRecord> {
        self.jobs.read().ok().and_then(|m| m.get(job_id).cloned())
    }

    pub fn list_jobs(&self) -> Vec<JobStatusRecord> {
        self.jobs
            .read()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn cancel_job(&self, job_id: &str) -> bool {
        let cancelled = if let Ok(tokens) = self.cancel_tokens.read() {
            if let Some(tok) = tokens.get(job_id) {
                tok.cancel();
                true
            } else {
                false
            }
        } else {
            false
        };
        if cancelled {
            if let Ok(mut jobs) = self.jobs.write() {
                if let Some(rec) = jobs.get_mut(job_id) {
                    if matches!(
                        rec.state,
                        QueueJobState::Queued | QueueJobState::Running | QueueJobState::Retrying
                    ) {
                        rec.state = QueueJobState::Cancelled;
                        rec.finished_at = Some(Utc::now());
                    }
                }
            }
            self.queue_notify.notify_waiters();
        }
        cancelled
    }

    /// Submits and executes a job respecting bounded queue capacity, priority order,
    /// heavy concurrency semaphore, pre-launch memory/disk guard, cancellation,
    /// safe retry/resume, and cleanup on cancel/failure.
    pub async fn run_job<T, F, C>(
        &self,
        spec: JobSpec,
        mut task_fn: F,
        mut cleanup_fn: C,
    ) -> Result<T>
    where
        F: FnMut(u32, CancellationToken) -> BoxedJobFuture<T>,
        C: FnMut(&str) -> Pin<Box<dyn Future<Output = ()> + Send>>,
    {
        // Enforce bounded queue capacity
        let seq = self.seq_counter.fetch_add(1, AtomicOrdering::SeqCst);
        let cancel_token = CancellationToken::new();
        {
            let mut q = self.queue.lock().await;
            if q.len() >= self.max_queued_jobs {
                return Err(WorkerError::QueueFull {
                    max_queued: self.max_queued_jobs,
                });
            }
            q.push(PriorityEntry {
                priority: spec.priority,
                seq,
                job_id: spec.job_id.clone(),
            });
        }

        if let Ok(mut tokens) = self.cancel_tokens.write() {
            tokens.insert(spec.job_id.clone(), cancel_token.clone());
        }
        if let Ok(mut jobs) = self.jobs.write() {
            jobs.insert(
                spec.job_id.clone(),
                JobStatusRecord {
                    job_id: spec.job_id.clone(),
                    target_id: spec.target_id.clone(),
                    priority: spec.priority,
                    state: QueueJobState::Queued,
                    attempts: 0,
                    enqueued_at: Utc::now(),
                    started_at: None,
                    finished_at: None,
                    last_error: None,
                },
            );
        }

        // Wait until this job is at the head of the priority queue (or cancelled)
        loop {
            if cancel_token.is_cancelled() {
                self.remove_from_queue(&spec.job_id).await;
                cleanup_fn(&spec.job_id).await;
                self.finish_job(&spec.job_id, QueueJobState::Cancelled, None);
                return Err(WorkerError::Cancelled);
            }

            let is_head = {
                let q = self.queue.lock().await;
                q.peek().map(|e| e.job_id == spec.job_id).unwrap_or(false)
            };

            if is_head {
                let permit = if spec.is_heavy_local {
                    tokio::select! {
                        p = self.heavy_semaphore.clone().acquire_owned() => Some(p.map_err(|_| WorkerError::Cancelled)?),
                        _ = cancel_token.cancelled() => {
                            self.remove_from_queue(&spec.job_id).await;
                            cleanup_fn(&spec.job_id).await;
                            self.finish_job(&spec.job_id, QueueJobState::Cancelled, None);
                            return Err(WorkerError::Cancelled);
                        }
                    }
                } else {
                    None
                };

                // Re-verify still head and pop
                let popped = {
                    let mut q = self.queue.lock().await;
                    if q.peek().map(|e| e.job_id == spec.job_id).unwrap_or(false) {
                        q.pop();
                        true
                    } else {
                        false
                    }
                };
                self.queue_notify.notify_waiters();

                if !popped {
                    drop(permit);
                    continue;
                }

                // Pre-launch memory & disk guard
                if let Err(err) = self.prelaunch_resource_check(&spec) {
                    cleanup_fn(&spec.job_id).await;
                    self.finish_job(&spec.job_id, QueueJobState::Failed, Some(err.to_string()));
                    drop(permit);
                    return Err(err);
                }

                // Execute with bounded safe retry/resume
                let mut attempt: u32 = 0;
                loop {
                    attempt += 1;
                    self.update_running(&spec.job_id, attempt);
                    if cancel_token.is_cancelled() {
                        cleanup_fn(&spec.job_id).await;
                        self.finish_job(&spec.job_id, QueueJobState::Cancelled, None);
                        drop(permit);
                        return Err(WorkerError::Cancelled);
                    }

                    match task_fn(attempt, cancel_token.clone()).await {
                        Ok(result) => {
                            self.finish_job(&spec.job_id, QueueJobState::Completed, None);
                            drop(permit);
                            return Ok(result);
                        }
                        Err(err) => {
                            let retryable = spec.safe_to_retry
                                && attempt <= spec.max_retries
                                && is_error_safe_to_retry(&err)
                                && !cancel_token.is_cancelled();

                            if retryable {
                                self.update_retrying(&spec.job_id, &err.to_string());
                                tokio::select! {
                                    _ = tokio::time::sleep(Duration::from_millis(spec.retry_backoff_ms)) => {}
                                    _ = cancel_token.cancelled() => {
                                        cleanup_fn(&spec.job_id).await;
                                        self.finish_job(&spec.job_id, QueueJobState::Cancelled, None);
                                        drop(permit);
                                        return Err(WorkerError::Cancelled);
                                    }
                                }
                                continue;
                            }

                            cleanup_fn(&spec.job_id).await;
                            let final_state = if matches!(err, WorkerError::Cancelled)
                                || cancel_token.is_cancelled()
                            {
                                QueueJobState::Cancelled
                            } else {
                                QueueJobState::Failed
                            };
                            self.finish_job(&spec.job_id, final_state, Some(err.to_string()));
                            drop(permit);
                            return Err(err);
                        }
                    }
                }
            }

            tokio::select! {
                _ = self.queue_notify.notified() => {}
                _ = cancel_token.cancelled() => {}
                _ = tokio::time::sleep(Duration::from_millis(20)) => {}
            }
        }
    }

    async fn remove_from_queue(&self, job_id: &str) {
        let mut q = self.queue.lock().await;
        let remaining: Vec<_> = q.drain().filter(|e| e.job_id != job_id).collect();
        for item in remaining {
            q.push(item);
        }
        self.queue_notify.notify_waiters();
    }

    fn update_running(&self, job_id: &str, attempt: u32) {
        if let Ok(mut jobs) = self.jobs.write() {
            if let Some(rec) = jobs.get_mut(job_id) {
                rec.state = QueueJobState::Running;
                rec.attempts = attempt;
                if rec.started_at.is_none() {
                    rec.started_at = Some(Utc::now());
                }
            }
        }
    }

    fn update_retrying(&self, job_id: &str, err_msg: &str) {
        if let Ok(mut jobs) = self.jobs.write() {
            if let Some(rec) = jobs.get_mut(job_id) {
                rec.state = QueueJobState::Retrying;
                rec.last_error = Some(err_msg.to_string());
            }
        }
    }

    fn finish_job(&self, job_id: &str, state: QueueJobState, err_msg: Option<String>) {
        if let Ok(mut jobs) = self.jobs.write() {
            if let Some(rec) = jobs.get_mut(job_id) {
                rec.state = state;
                rec.finished_at = Some(Utc::now());
                rec.last_error = err_msg;
            }
        }
        if let Ok(mut tokens) = self.cancel_tokens.write() {
            tokens.remove(job_id);
        }
    }
}

fn is_error_safe_to_retry(err: &WorkerError) -> bool {
    match err {
        WorkerError::Timeout(_) | WorkerError::Transport(_) | WorkerError::Crashed { .. } => true,
        WorkerError::Rpc { recoverable, .. } => *recoverable,
        _ => false,
    }
}

// ============================================================================
// Idle Model / Worker Auto-Unload Manager
// ============================================================================

struct ManagedWorkerEntry {
    handle: Arc<WorkerHandle>,
    model_key: String,
    registered_at: Instant,
    active_jobs: usize,
}

/// Manages loaded model workers and unloads them automatically after `idle_timeout`
/// to reclaim Apple Silicon unified memory (M15, T15).
pub struct IdleModelManager {
    idle_timeout: Duration,
    entries: Arc<Mutex<HashMap<String, ManagedWorkerEntry>>>,
}

impl IdleModelManager {
    pub fn new(idle_timeout: Duration) -> Self {
        Self {
            idle_timeout,
            entries: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn register_worker(&self, model_key: impl Into<String>, handle: Arc<WorkerHandle>) {
        let key = model_key.into();
        let mut map = self.entries.lock().await;
        map.insert(
            key.clone(),
            ManagedWorkerEntry {
                handle,
                model_key: key,
                registered_at: Instant::now(),
                active_jobs: 0,
            },
        );
    }

    pub async fn mark_busy(&self, model_key: &str, delta: isize) {
        let mut map = self.entries.lock().await;
        if let Some(entry) = map.get_mut(model_key) {
            if delta >= 0 {
                entry.active_jobs = entry.active_jobs.saturating_add(delta as usize);
            } else {
                entry.active_jobs = entry.active_jobs.saturating_sub(delta.unsigned_abs());
            }
        }
    }

    pub async fn loaded_models(&self) -> Vec<String> {
        let map = self.entries.lock().await;
        map.keys().cloned().collect()
    }

    /// Sweeps all idle workers whose idle duration >= `idle_timeout` and shuts them down cleanly.
    /// Returns the list of unloaded `model_key`s.
    pub async fn unload_idle_now(&self) -> Vec<String> {
        let to_unload: Vec<(String, Arc<WorkerHandle>)> = {
            let mut map = self.entries.lock().await;
            let mut expired_keys = Vec::new();
            for (k, entry) in map.iter() {
                if entry.active_jobs == 0
                    && entry.handle.idle_duration() >= self.idle_timeout
                    && entry.registered_at.elapsed() >= self.idle_timeout
                {
                    expired_keys.push(k.clone());
                }
            }
            let mut removed = Vec::new();
            for k in expired_keys {
                if let Some(e) = map.remove(&k) {
                    removed.push((e.model_key, e.handle));
                }
            }
            removed
        };

        let mut unloaded = Vec::with_capacity(to_unload.len());
        for (key, handle) in to_unload {
            let _ = handle.shutdown().await;
            unloaded.push(key);
        }
        unloaded
    }

    /// Spawns a periodic background reaper task controlled by a `CancellationToken`.
    pub fn start_auto_unload_loop(
        self: &Arc<Self>,
        poll_interval: Duration,
        stop: CancellationToken,
    ) -> tokio::task::JoinHandle<()> {
        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(poll_interval) => {
                        let _ = mgr.unload_idle_now().await;
                    }
                    _ = stop.cancelled() => {
                        break;
                    }
                }
            }
        })
    }
}
