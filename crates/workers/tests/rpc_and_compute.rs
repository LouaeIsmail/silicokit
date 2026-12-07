use serde_json::{json, Value};
use silicokit_workers::compute::{
    BoundedJobQueue, ComputeBackend, ComputeTarget, ComputeTargetKind, ComputeTargetRegistry,
    ExecutionMode, IdleModelManager, JobPriority, JobSpec, MacOsResourceProbe, OfflineModeGuard,
    ProcessMetrics, QueueJobState, SystemResourceProbe,
};
use silicokit_workers::redact::{SecretScrubber, StderrRingBuffer};
use silicokit_workers::rpc::{
    is_process_alive, CancelParams, CapabilitiesParams, EvaluateParams, ExportParams, FramingMode,
    HandshakeParams, InspectPage, InspectParams, InstallParams, PreflightParams, ProjectScope,
    RunParams, ValidateParams, WorkerHandle, WorkerSpawnConfig, RPC_PROTOCOL_VERSION,
};
use silicokit_workers::{CancellationToken, WorkerError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;

const PYTHON_TEST_WORKER: &str = r#"
import json, os, signal, subprocess, sys, time

MODE = sys.argv[1] if len(sys.argv) > 1 else "ndjson"
EVENTS_LOG = []
SEQ = 0

def read_msg():
    if MODE == "ndjson":
        line = sys.stdin.readline()
        if not line:
            return None
        return json.loads(line)
    else:
        content_len = None
        while True:
            line = sys.stdin.readline()
            if not line:
                return None
            stripped = line.strip()
            if not stripped:
                if content_len is not None:
                    break
                continue
            if stripped.lower().startswith("content-length:"):
                content_len = int(stripped.split(":", 1)[1].strip())
        body = sys.stdin.read(content_len)
        return json.loads(body)

def write_msg(obj):
    raw = json.dumps(obj, separators=(",", ":"))
    if MODE == "ndjson":
        sys.stdout.write(raw + "\n")
    else:
        data = raw.encode("utf-8")
        sys.stdout.write(f"Content-Length: {len(data)}\r\n\r\n")
        sys.stdout.write(raw)
    sys.stdout.flush()

def emit_event(job_id, phase, progress, message, seq=None):
    global SEQ
    if seq is None:
        SEQ += 1
        seq = SEQ
    ev = {
        "seq": seq,
        "job_id": job_id,
        "phase": phase,
        "progress": progress,
        "message": message,
        "artifact_refs": [],
        "resource_sample": {"rss_bytes": 12345678},
        "timestamp": "2026-12-06T07:20:00Z"
    }
    EVENTS_LOG.append(ev)
    write_msg({
        "jsonrpc": "2.0",
        "protocol_version": "1.0",
        "method": "event",
        "params": ev
    })

while True:
    req = read_msg()
    if req is None:
        break
    req_id = req.get("id", "")
    method = req.get("method", "")
    params = req.get("params") or {}

    if method == "handshake":
        since = params.get("replay_since_seq")
        replayed = []
        if since is not None:
            replayed = [e for e in EVENTS_LOG if e["seq"] > since]
        write_msg({
            "jsonrpc": "2.0",
            "protocol_version": "1.0",
            "id": req_id,
            "result": {
                "worker_version": "0.1.0-test",
                "protocol_version": "1.0",
                "python_version": "3.12.0",
                "platform": "macos-arm64",
                "devices": {"mps_available": True, "mlx_available": False, "cpu_count": 10},
                "replayed_events": replayed
            }
        })
    elif method == "capabilities":
        write_msg({
            "jsonrpc": "2.0",
            "protocol_version": "1.0",
            "id": req_id,
            "result": {
                "adapters": [{"id": "esm2-t6-8m-ur50d"}],
                "installed_packages": {"env_keys": ",".join(sorted(os.environ.keys()))}
            }
        })
    elif method == "preflight":
        write_msg({
            "jsonrpc": "2.0",
            "protocol_version": "1.0",
            "id": req_id,
            "result": {
                "passed": True,
                "diagnostics": [],
                "estimated_peak_memory_bytes": 1024000,
                "estimated_peak_disk_bytes": 2048000
            }
        })
    elif method == "install":
        write_msg({
            "jsonrpc": "2.0",
            "protocol_version": "1.0",
            "id": req_id,
            "result": {
                "verified": True,
                "smoke_test_passed": True,
                "timings_ms": {"smoke": 12},
                "peak_rss_bytes": 50000000,
                "diagnostics": []
            }
        })
    elif method == "validate":
        write_msg({
            "jsonrpc": "2.0",
            "protocol_version": "1.0",
            "id": req_id,
            "result": {
                "valid": True,
                "row_count": 100,
                "col_count": 20,
                "is_sparse": True,
                "feature_namespace": "hgnc_symbol",
                "normalization_state": "cp10k_log1p",
                "missing_fraction": 0.0,
                "diagnostics": []
            }
        })
    elif method == "run":
        job_id = params.get("job_id", "job-1")
        sys.stderr.write("warning: leaking hf_abcdefghij1234567890 and sk-ant-secretvalue1234567890\n")
        sys.stderr.flush()
        emit_event(job_id, "prepare", 0.25, "Loaded dataset with Bearer topsecrettoken999")
        emit_event(job_id, "infer", 0.75, "Running model")
        # Deliberately emit duplicate seq=1 to test monotonic rejection
        emit_event(job_id, "duplicate", 0.1, "Duplicate seq", seq=1)
        emit_event(job_id, "finalize", 1.0, "Completed")
        if params.get("params", {}).get("hang_with_grandchild"):
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
            gc = subprocess.Popen([sys.executable, "-c", "import signal, time; signal.signal(signal.SIGTERM, signal.SIG_IGN); time.sleep(60)"])
            pid_file = params["params"]["grandchild_pid_file"]
            with open(pid_file, "w") as f:
                f.write(str(gc.pid))
            time.sleep(60)
        write_msg({
            "jsonrpc": "2.0",
            "protocol_version": "1.0",
            "id": req_id,
            "result": {
                "status": "completed",
                "backend_actual": params.get("backend", "pytorch_cpu"),
                "artifacts": [{"path": "out.parquet"}],
                "metrics": [],
                "timings_ms": {"total": 5},
                "resource_usage": {"peak_rss_bytes": 12345678}
            }
        })
    elif method == "cancel":
        write_msg({
            "jsonrpc": "2.0",
            "protocol_version": "1.0",
            "id": req_id,
            "result": {"acknowledged": True, "state": "cancelling"}
        })
    elif method == "inspect":
        write_msg({
            "jsonrpc": "2.0",
            "protocol_version": "1.0",
            "id": req_id,
            "result": {
                "columns": ["gene", "lfc"],
                "rows": [["TP53", 0.42]],
                "total_rows": 1,
                "downsampled": False,
                "metadata": {}
            }
        })
    elif method == "evaluate":
        write_msg({
            "jsonrpc": "2.0",
            "protocol_version": "1.0",
            "id": req_id,
            "result": {
                "metrics": [{"name": "pearson_r", "value": 0.81}],
                "baseline_metrics": [{"name": "zero_change", "value": 0.0}],
                "leakage_checks": {"passed": True},
                "caveats": ["SYNTHETIC_TEST_FIXTURE"],
                "artifacts": []
            }
        })
    elif method == "export":
        write_msg({
            "jsonrpc": "2.0",
            "protocol_version": "1.0",
            "id": req_id,
            "result": {
                "output_path": params.get("output_path", "export.csv"),
                "sha256": "a" * 64,
                "byte_size": 128
            }
        })
    elif method == "health":
        write_msg({
            "jsonrpc": "2.0",
            "protocol_version": "1.0",
            "id": req_id,
            "result": {
                "alive": True,
                "rss_bytes": 42000000,
                "active_jobs": [],
                "loaded_models": ["esm2-t6-8m-ur50d"],
                "uptime_ms": 100
            }
        })
"#;

fn write_test_worker(dir: &Path) -> PathBuf {
    let script = dir.join("test_worker.py");
    std::fs::write(&script, PYTHON_TEST_WORKER).expect("write python worker");
    script
}

#[tokio::test]
async fn rpc_all_11_methods_ndjson_streaming_replay_redaction_and_env_scrub() {
    let tmp = TempDir::new().unwrap();
    let script = write_test_worker(tmp.path());

    let mut cfg = WorkerSpawnConfig::new(
        "/usr/bin/python3",
        vec![script.display().to_string(), "ndjson".into()],
        tmp.path(),
    );
    cfg.offline_mode = true;
    cfg.framing = FramingMode::Ndjson;
    cfg.registered_secrets = vec!["custom-lab-secret-777".into()];

    // Verify scrubbed env explicitly excludes provider keys
    let scrubbed = cfg.build_scrubbed_env();
    assert_eq!(scrubbed.get("PYTHONNOUSERSITE").map(String::as_str), Some("1"));
    assert_eq!(scrubbed.get("HF_HUB_OFFLINE").map(String::as_str), Some("1"));
    assert!(!scrubbed.contains_key("OPENAI_API_KEY"));
    assert!(!scrubbed.contains_key("ANTHROPIC_API_KEY"));
    assert!(!scrubbed.contains_key("GEMINI_API_KEY"));

    let handle = WorkerHandle::spawn(cfg).await.expect("spawn worker");
    let scope = Some(ProjectScope {
        project_id: "proj_test".into(),
        project_root: tmp.path().to_path_buf(),
        offline_mode: true,
    });

    // 1. handshake
    let hs = handle
        .handshake(
            scope.clone(),
            HandshakeParams {
                client_version: "0.1.0".into(),
                expected_adapter_id: Some("esm2-t6-8m-ur50d".into()),
                replay_since_seq: None,
                job_id: None,
            },
        )
        .await
        .expect("handshake");
    assert_eq!(hs.protocol_version, RPC_PROTOCOL_VERSION);
    assert!(hs.devices.mps_available);

    // 2. capabilities + verify child process environment had zero provider keys
    let caps = handle
        .capabilities(scope.clone(), CapabilitiesParams::default())
        .await
        .expect("capabilities");
    let child_env_keys = caps.installed_packages.get("env_keys").unwrap();
    assert!(child_env_keys.contains("PYTHONNOUSERSITE"));
    assert!(child_env_keys.contains("HF_HUB_OFFLINE"));
    assert!(!child_env_keys.contains("OPENAI_API_KEY"));
    assert!(!child_env_keys.contains("ANTHROPIC_API_KEY"));
    assert!(!child_env_keys.contains("AWS_SECRET"));

    // 3. preflight
    let pre = handle
        .preflight(
            scope.clone(),
            PreflightParams {
                adapter_id: "esm2-t6-8m-ur50d".into(),
                task_id: "protein_embedding".into(),
                model_revision: json!({"variant": "fp32"}),
                params: json!({}),
                dataset_ref: None,
                compute_backend: "pytorch_cpu".into(),
            },
        )
        .await
        .expect("preflight");
    assert!(pre.passed);

    // 4. install
    let inst = handle
        .install(
            scope.clone(),
            InstallParams {
                adapter_id: "esm2-t6-8m-ur50d".into(),
                model_revision: json!({}),
                artifact_dir: tmp.path().to_path_buf(),
                run_smoke_test: true,
            },
            None,
            None,
        )
        .await
        .expect("install");
    assert!(inst.verified && inst.smoke_test_passed);

    // 5. validate
    let val = handle
        .validate(
            scope.clone(),
            ValidateParams {
                dataset_ref: json!({"path": "sample.h5ad"}),
                format: "h5ad".into(),
                schema_expectation: None,
            },
            None,
        )
        .await
        .expect("validate");
    assert!(val.valid && val.is_sparse);

    // 6. run (with streaming events + duplicate seq rejection + stderr secret redaction)
    let mut rx = handle.subscribe_events();
    let run_res = handle
        .run(
            scope.clone(),
            RunParams {
                job_id: "job_42".into(),
                adapter_id: "esm2-t6-8m-ur50d".into(),
                task_id: "protein_embedding".into(),
                model_revision: json!({}),
                decoder_id: None,
                params: json!({}),
                inputs: json!({}),
                output_dir: tmp.path().to_path_buf(),
                seed: Some(7),
                precision: "float32".into(),
                backend: "pytorch_cpu".into(),
            },
            None,
            None,
        )
        .await
        .expect("run");
    assert_eq!(run_res.status, "completed");

    // Verify monotonic event replay & secret redaction in stream messages
    let all_events = handle.replay_events("job_42", 0);
    assert_eq!(all_events.len(), 3, "duplicate seq=1 must be dropped");
    assert_eq!(all_events[0].seq, 1);
    assert_eq!(all_events[1].seq, 2);
    assert_eq!(all_events[2].seq, 3);
    assert!(!all_events[0].message.as_deref().unwrap_or("").contains("topsecrettoken999"));
    assert!(all_events[0].message.as_deref().unwrap_or("").contains("[REDACTED]"));

    let replayed_tail = handle.replay_events("job_42", 1);
    assert_eq!(replayed_tail.len(), 2);
    assert_eq!(replayed_tail[0].seq, 2);

    // Verify handshake replay-from-seq also returns missed events
    let hs_replay = handle
        .handshake(
            scope.clone(),
            HandshakeParams {
                client_version: "0.1.0".into(),
                expected_adapter_id: None,
                replay_since_seq: Some(1),
                job_id: Some("job_42".into()),
            },
        )
        .await
        .expect("handshake replay");
    assert!(hs_replay.replayed_events.len() >= 2);

    // Verify broadcast receiver received live events
    let first_live = rx.try_recv().expect("live event");
    assert_eq!(first_live.job_id, "job_42");

    // Give stderr task a moment to flush and verify secret redaction
    tokio::time::sleep(Duration::from_millis(50)).await;
    let stderr_excerpt = handle.stderr_excerpt(4096);
    assert!(!stderr_excerpt.contains("hf_abcdefghij1234567890"));
    assert!(!stderr_excerpt.contains("sk-ant-secretvalue1234567890"));
    assert!(stderr_excerpt.contains("[REDACTED]"));

    // 7. cancel
    let can = handle
        .cancel(
            scope.clone(),
            CancelParams {
                job_id: "job_42".into(),
                reason: Some("test".into()),
            },
        )
        .await
        .expect("cancel");
    assert!(can.acknowledged);

    // 8. inspect
    let insp = handle
        .inspect(
            scope.clone(),
            InspectParams {
                artifact_path: tmp.path().join("out.parquet"),
                kind: "table".into(),
                page: Some(InspectPage { offset: 0, limit: 10 }),
                filter: None,
                sort: None,
                downsample_max_points: None,
            },
        )
        .await
        .expect("inspect");
    assert_eq!(insp.total_rows, 1);

    // 9. evaluate
    let eval = handle
        .evaluate(
            scope.clone(),
            EvaluateParams {
                job_id: "job_42".into(),
                pred_artifact: json!({}),
                obs_dataset_ref: json!({}),
                split_spec: json!({}),
                baseline_spec: json!({}),
                metrics_requested: vec!["pearson_r".into()],
                blinded_commit_hash: None,
            },
            None,
            None,
        )
        .await
        .expect("evaluate");
    assert_eq!(eval.metrics.len(), 1);

    // 10. export
    let exp = handle
        .export(
            scope.clone(),
            ExportParams {
                job_id: "job_42".into(),
                source_artifacts: vec![],
                format: "csv".into(),
                output_path: tmp.path().join("export.csv"),
                options: json!({}),
            },
            None,
        )
        .await
        .expect("export");
    assert_eq!(exp.byte_size, 128);

    // 11. health
    let health = handle.health(scope).await.expect("health");
    assert!(health.alive);

    let report = handle.shutdown().await.expect("shutdown");
    assert!(report.reaped);
}

#[tokio::test]
async fn rpc_content_length_framing_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let script = write_test_worker(tmp.path());

    let mut cfg = WorkerSpawnConfig::new(
        "/usr/bin/python3",
        vec![script.display().to_string(), "content_length".into()],
        tmp.path(),
    );
    cfg.framing = FramingMode::ContentLength;
    let handle = WorkerHandle::spawn(cfg).await.expect("spawn cl worker");

    let hs = handle
        .handshake(
            None,
            HandshakeParams {
                client_version: "0.1.0".into(),
                expected_adapter_id: None,
                replay_since_seq: None,
                job_id: None,
            },
        )
        .await
        .expect("handshake over Content-Length");
    assert_eq!(hs.protocol_version, RPC_PROTOCOL_VERSION);

    let h = handle.health(None).await.expect("health over Content-Length");
    assert!(h.alive);
    let _ = handle.shutdown().await;
}

#[tokio::test]
async fn worker_process_group_kill_escalation_reaps_stubborn_grandchild_sec07() {
    let tmp = TempDir::new().unwrap();
    let script = write_test_worker(tmp.path());
    let gc_pid_file = tmp.path().join("grandchild.pid");

    let mut cfg = WorkerSpawnConfig::new(
        "/usr/bin/python3",
        vec![script.display().to_string(), "ndjson".into()],
        tmp.path(),
    );
    cfg.cancel_grace_period = Duration::from_millis(120);
    cfg.sigterm_grace_period = Duration::from_millis(150);

    let handle = Arc::new(WorkerHandle::spawn(cfg).await.expect("spawn"));
    let handle_run = Arc::clone(&handle);
    let pid_file_str = gc_pid_file.display().to_string();
    let out_dir = tmp.path().to_path_buf();

    let run_task = tokio::spawn(async move {
        handle_run
            .run(
                None,
                RunParams {
                    job_id: "job_hang".into(),
                    adapter_id: "test".into(),
                    task_id: "hang".into(),
                    model_revision: json!({}),
                    decoder_id: None,
                    params: json!({
                        "hang_with_grandchild": true,
                        "grandchild_pid_file": pid_file_str
                    }),
                    inputs: json!({}),
                    output_dir: out_dir,
                    seed: None,
                    precision: "float32".into(),
                    backend: "pytorch_cpu".into(),
                },
                Some(Duration::from_secs(30)),
                None,
            )
            .await
    });

    // Wait until grandchild PID is written
    let mut gc_pid = None;
    for _ in 0..40 {
        if let Ok(text) = std::fs::read_to_string(&gc_pid_file) {
            if let Ok(p) = text.trim().parse::<u32>() {
                gc_pid = Some(p);
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let gc_pid = gc_pid.expect("grandchild pid should be recorded");
    assert!(is_process_alive(gc_pid), "grandchild should be running before cancel");

    let term_report = handle
        .cancel_and_terminate(None, Some("job_hang"), Some("user cancelled"))
        .await
        .expect("terminate");
    assert!(term_report.sent_sigterm);
    assert!(term_report.sent_sigkill, "stubborn SIGTERM-ignoring process must escalate to SIGKILL");
    assert!(term_report.reaped);

    let _ = run_task.await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !is_process_alive(gc_pid),
        "grandchild process {gc_pid} must be killed by process-group SIGKILL (SEC-07)"
    );
}

#[test]
fn stderr_ring_buffer_bounds_and_redacts_all_secret_patterns() {
    let scrubber = SecretScrubber::new(["my-custom-secret-9999".to_string()]);
    let buf = StderrRingBuffer::new(5, 128, scrubber);
    for i in 0..10 {
        buf.push_line(&format!(
            "line {i} hf_tokenValue1234567890 sk-proj-abcdefghijklmnop123456 AIzaSyA12345678901234567890 my-custom-secret-9999"
        ));
    }
    assert_eq!(buf.len(), 5, "ring buffer must remain bounded to max_lines");
    let excerpt = buf.excerpt(4096);
    assert!(!excerpt.contains("hf_tokenValue1234567890"));
    assert!(!excerpt.contains("sk-proj-abcdefghijklmnop123456"));
    assert!(!excerpt.contains("AIzaSyA12345678901234567890"));
    assert!(!excerpt.contains("my-custom-secret-9999"));
    assert!(excerpt.contains("[REDACTED]"));
}

// ============================================================================
// Compute Target Registry, Offline Kill-Switch, Bounded Queue & Idle Unload
// ============================================================================

struct MockProbe {
    avail_mem: u64,
    avail_disk: u64,
}

impl SystemResourceProbe for MockProbe {
    fn total_memory_bytes(&self) -> Option<u64> {
        Some(64 * 1024 * 1024 * 1024)
    }
    fn available_memory_bytes(&self) -> Option<u64> {
        Some(self.avail_mem)
    }
    fn available_disk_bytes(&self, _path: &Path) -> Option<u64> {
        Some(self.avail_disk)
    }
    fn process_metrics(&self, pid: u32) -> Option<ProcessMetrics> {
        Some(ProcessMetrics {
            pid,
            rss_bytes: 128 * 1024 * 1024,
            cpu_percent: 12.5,
            state: "R".into(),
            sampled_at: chrono::Utc::now(),
        })
    }
    fn device_label(&self) -> String {
        "Mock Apple M1 Max (64 GB)".into()
    }
}

#[test]
fn compute_registry_enforces_adapter_compatibility_and_offline_kill_switch_sec06() {
    let real_probe = MacOsResourceProbe;
    // Verify real macOS hardware probe reads actual non-zero memory and disk
    assert!(real_probe.total_memory_bytes().unwrap_or(0) > 1024 * 1024 * 1024);
    assert!(real_probe.available_memory_bytes().unwrap_or(0) > 0);
    assert!(real_probe.available_disk_bytes(Path::new("/tmp")).unwrap_or(0) > 0);

    let reg = ComputeTargetRegistry::with_local_defaults(&real_probe);
    reg.register(ComputeTarget {
        id: "remote-gpu-1".into(),
        schema_version: 1,
        name: "Lab GPU Box".into(),
        kind: ComputeTargetKind::RemoteSshWorker,
        backend: ComputeBackend::RemoteCuda,
        host: Some("gpu-box.lab.local".into()),
        port: Some(22),
        max_concurrent_heavy_jobs: 2,
        available_memory_bytes: None,
        device_label: "NVIDIA A100".into(),
        requires_network: true,
        data_destination_label: "ssh://gpu-box.lab.local".into(),
        verified_at: None,
    });
    reg.register(ComputeTarget {
        id: "hosted-alphagenome".into(),
        schema_version: 1,
        name: "AlphaGenome Hosted API".into(),
        kind: ComputeTargetKind::HostedApi,
        backend: ComputeBackend::HostedApi,
        host: Some("api.alphagenome.example".into()),
        port: Some(443),
        max_concurrent_heavy_jobs: 4,
        available_memory_bytes: None,
        device_label: "Hosted API".into(),
        requires_network: true,
        data_destination_label: "https://api.alphagenome.example".into(),
        verified_at: None,
    });

    let offline = OfflineModeGuard::new(true);

    // Local compute works seamlessly in Offline Mode
    let local_ok = reg.resolve_for_adapter(
        "local-pytorch-mps",
        "cellgemma-e4b",
        ExecutionMode::LocalWeights,
        &[ComputeBackend::PytorchMps, ComputeBackend::PytorchCpu],
        &offline,
    );
    assert!(local_ok.is_ok());

    // Remote and API targets hard-blocked in Offline Mode (SEC-06)
    let remote_blocked = reg.resolve_for_adapter(
        "remote-gpu-1",
        "cellgemma-e4b",
        ExecutionMode::LocalWeights,
        &[ComputeBackend::RemoteCuda],
        &offline,
    );
    assert!(matches!(remote_blocked, Err(WorkerError::OfflineModeBlocked { .. })));

    let api_blocked = reg.resolve_for_adapter(
        "hosted-alphagenome",
        "alphagenome-api",
        ExecutionMode::HostedApi,
        &[ComputeBackend::HostedApi],
        &offline,
    );
    assert!(matches!(api_blocked, Err(WorkerError::OfflineModeBlocked { .. })));

    // Online: Hosted API rejected for LocalWeights adapter (no implicit cloud fallback!)
    offline.set_offline(false);
    let mismatch = reg.resolve_for_adapter(
        "hosted-alphagenome",
        "esm2-t6-8m-ur50d",
        ExecutionMode::LocalWeights,
        &[ComputeBackend::PytorchMps, ComputeBackend::HostedApi],
        &offline,
    );
    assert!(matches!(mismatch, Err(WorkerError::CompatibilityMismatch(_))));
}

#[tokio::test]
async fn bounded_job_queue_concurrency_priority_guards_retry_and_cancel() {
    let probe = Arc::new(MockProbe {
        avail_mem: 8 * 1024 * 1024 * 1024,  // 8 GiB
        avail_disk: 4 * 1024 * 1024 * 1024, // 4 GiB
    });
    let queue = Arc::new(BoundedJobQueue::new(16, 1, probe));
    assert_eq!(queue.max_concurrent_heavy(), 1);

    // 1. Pre-launch memory & disk guards
    let too_much_mem = JobSpec {
        job_id: "mem-fail".into(),
        target_id: "local-pytorch-mps".into(),
        priority: JobPriority::Normal,
        is_heavy_local: true,
        required_memory_bytes: 16 * 1024 * 1024 * 1024, // 16 GiB > 8 GiB
        required_disk_bytes: 0,
        disk_path: PathBuf::from("/tmp"),
        max_retries: 0,
        retry_backoff_ms: 10,
        safe_to_retry: false,
    };
    let mem_res: silicokit_workers::Result<()> = queue
        .run_job(
            too_much_mem,
            |_, _| Box::pin(async { Ok(()) }),
            |_| Box::pin(async {}),
        )
        .await;
    assert!(matches!(mem_res, Err(WorkerError::InsufficientMemory { .. })));

    let too_much_disk = JobSpec {
        job_id: "disk-fail".into(),
        target_id: "local-pytorch-mps".into(),
        priority: JobPriority::Normal,
        is_heavy_local: true,
        required_memory_bytes: 0,
        required_disk_bytes: 10 * 1024 * 1024 * 1024, // 10 GiB > 4 GiB
        disk_path: PathBuf::from("/tmp"),
        max_retries: 0,
        retry_backoff_ms: 10,
        safe_to_retry: false,
    };
    let disk_res: silicokit_workers::Result<()> = queue
        .run_job(
            too_much_disk,
            |_, _| Box::pin(async { Ok(()) }),
            |_| Box::pin(async {}),
        )
        .await;
    assert!(matches!(disk_res, Err(WorkerError::InsufficientDisk { .. })));

    // 2. Concurrency == 1 + Priority ordering (High beats Low while job-1 holds slot)
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let order = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));

    let q1 = Arc::clone(&queue);
    let a1 = Arc::clone(&active);
    let p1 = Arc::clone(&peak);
    let o1 = Arc::clone(&order);
    let j1 = tokio::spawn(async move {
        q1.run_job(
            JobSpec {
                job_id: "job-holder".into(),
                target_id: "local".into(),
                priority: JobPriority::Normal,
                is_heavy_local: true,
                required_memory_bytes: 1024,
                required_disk_bytes: 1024,
                disk_path: PathBuf::from("/tmp"),
                max_retries: 0,
                retry_backoff_ms: 10,
                safe_to_retry: false,
            },
            move |_, _| {
                let a = Arc::clone(&a1);
                let p = Arc::clone(&p1);
                let o = Arc::clone(&o1);
                Box::pin(async move {
                    let cur = a.fetch_add(1, Ordering::SeqCst) + 1;
                    p.fetch_max(cur, Ordering::SeqCst);
                    o.lock().await.push("job-holder".into());
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    a.fetch_sub(1, Ordering::SeqCst);
                    Ok(())
                })
            },
            |_| Box::pin(async {}),
        )
        .await
    });

    tokio::time::sleep(Duration::from_millis(25)).await;

    let q_low = Arc::clone(&queue);
    let a_low = Arc::clone(&active);
    let p_low = Arc::clone(&peak);
    let o_low = Arc::clone(&order);
    let j_low = tokio::spawn(async move {
        q_low
            .run_job(
                JobSpec {
                    job_id: "job-low".into(),
                    target_id: "local".into(),
                    priority: JobPriority::Low,
                    is_heavy_local: true,
                    required_memory_bytes: 1024,
                    required_disk_bytes: 0,
                    disk_path: PathBuf::from("/tmp"),
                    max_retries: 0,
                    retry_backoff_ms: 10,
                    safe_to_retry: false,
                },
                move |_, _| {
                    let a = Arc::clone(&a_low);
                    let p = Arc::clone(&p_low);
                    let o = Arc::clone(&o_low);
                    Box::pin(async move {
                        let cur = a.fetch_add(1, Ordering::SeqCst) + 1;
                        p.fetch_max(cur, Ordering::SeqCst);
                        o.lock().await.push("job-low".into());
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        a.fetch_sub(1, Ordering::SeqCst);
                        Ok(())
                    })
                },
                |_| Box::pin(async {}),
            )
            .await
    });

    tokio::time::sleep(Duration::from_millis(15)).await;

    let q_high = Arc::clone(&queue);
    let a_high = Arc::clone(&active);
    let p_high = Arc::clone(&peak);
    let o_high = Arc::clone(&order);
    let j_high = tokio::spawn(async move {
        q_high
            .run_job(
                JobSpec {
                    job_id: "job-high".into(),
                    target_id: "local".into(),
                    priority: JobPriority::High,
                    is_heavy_local: true,
                    required_memory_bytes: 1024,
                    required_disk_bytes: 0,
                    disk_path: PathBuf::from("/tmp"),
                    max_retries: 0,
                    retry_backoff_ms: 10,
                    safe_to_retry: false,
                },
                move |_, _| {
                    let a = Arc::clone(&a_high);
                    let p = Arc::clone(&p_high);
                    let o = Arc::clone(&o_high);
                    Box::pin(async move {
                        let cur = a.fetch_add(1, Ordering::SeqCst) + 1;
                        p.fetch_max(cur, Ordering::SeqCst);
                        o.lock().await.push("job-high".into());
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        a.fetch_sub(1, Ordering::SeqCst);
                        Ok(())
                    })
                },
                |_| Box::pin(async {}),
            )
            .await
    });

    j1.await.unwrap().unwrap();
    j_high.await.unwrap().unwrap();
    j_low.await.unwrap().unwrap();

    assert_eq!(peak.load(Ordering::SeqCst), 1, "only 1 heavy local job at a time");
    let seq = order.lock().await.clone();
    assert_eq!(seq, vec!["job-holder", "job-high", "job-low"]);

    // 3. Safe retry on transient failure
    let attempts = Arc::new(AtomicUsize::new(0));
    let att_clone = Arc::clone(&attempts);
    let retry_ok = queue
        .run_job(
            JobSpec {
                job_id: "job-retry".into(),
                target_id: "local".into(),
                priority: JobPriority::Normal,
                is_heavy_local: false,
                required_memory_bytes: 0,
                required_disk_bytes: 0,
                disk_path: PathBuf::from("/tmp"),
                max_retries: 2,
                retry_backoff_ms: 10,
                safe_to_retry: true,
            },
            move |attempt, _| {
                let c = Arc::clone(&att_clone);
                Box::pin(async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    if attempt == 1 {
                        Err(WorkerError::Timeout(100))
                    } else {
                        Ok("recovered".to_string())
                    }
                })
            },
            |_| Box::pin(async {}),
        )
        .await
        .expect("retry should recover");
    assert_eq!(retry_ok, "recovered");
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(
        queue.status("job-retry").unwrap().state,
        QueueJobState::Completed
    );

    // 4. Cancel running job triggers cleanup hook
    let cleaned = Arc::new(AtomicUsize::new(0));
    let cleaned_c = Arc::clone(&cleaned);
    let q_cancel = Arc::clone(&queue);
    let cancel_task = tokio::spawn(async move {
        q_cancel
            .run_job(
                JobSpec {
                    job_id: "job-cancel-me".into(),
                    target_id: "local".into(),
                    priority: JobPriority::Normal,
                    is_heavy_local: false,
                    required_memory_bytes: 0,
                    required_disk_bytes: 0,
                    disk_path: PathBuf::from("/tmp"),
                    max_retries: 0,
                    retry_backoff_ms: 10,
                    safe_to_retry: false,
                },
                |_, tok| {
                    Box::pin(async move {
                        tok.cancelled().await;
                        Err::<Value, WorkerError>(WorkerError::Cancelled)
                    })
                },
                move |_| {
                    let cc = Arc::clone(&cleaned_c);
                    Box::pin(async move {
                        cc.fetch_add(1, Ordering::SeqCst);
                    })
                },
            )
            .await
    });

    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(queue.cancel_job("job-cancel-me"));
    let res = cancel_task.await.unwrap();
    assert!(matches!(res, Err(WorkerError::Cancelled)));
    assert_eq!(cleaned.load(Ordering::SeqCst), 1, "cleanup must run on cancellation");
}

#[tokio::test]
async fn idle_model_auto_unload_reaps_idle_workers_only_t15() {
    let tmp = TempDir::new().unwrap();
    let script = write_test_worker(tmp.path());

    let cfg1 = WorkerSpawnConfig::new(
        "/usr/bin/python3",
        vec![script.display().to_string(), "ndjson".into()],
        tmp.path(),
    );
    let cfg2 = WorkerSpawnConfig::new(
        "/usr/bin/python3",
        vec![script.display().to_string(), "ndjson".into()],
        tmp.path(),
    );

    let w_idle = Arc::new(WorkerHandle::spawn(cfg1).await.unwrap());
    let w_busy = Arc::new(WorkerHandle::spawn(cfg2).await.unwrap());

    let mgr = Arc::new(IdleModelManager::new(Duration::from_millis(120)));
    mgr.register_worker("esm2-idle", Arc::clone(&w_idle)).await;
    mgr.register_worker("cellgemma-busy", Arc::clone(&w_busy)).await;
    mgr.mark_busy("cellgemma-busy", 1).await;

    let stop = CancellationToken::new();
    let reaper = mgr.start_auto_unload_loop(Duration::from_millis(40), stop.clone());

    tokio::time::sleep(Duration::from_millis(260)).await;
    stop.cancel();
    let _ = reaper.await;

    let loaded = mgr.loaded_models().await;
    assert!(!loaded.contains(&"esm2-idle".to_string()), "idle worker must be auto-unloaded");
    assert!(!w_idle.is_alive(), "unloaded idle worker process must be terminated");
    assert!(loaded.contains(&"cellgemma-busy".to_string()), "busy worker must stay loaded");
    assert!(w_busy.is_alive());

    let _ = w_busy.shutdown().await;
}
