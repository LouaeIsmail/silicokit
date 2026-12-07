use futures_util::stream;
use serde_json::json;
use sha2::{Digest, Sha256};
use silicokit_installer::{
    parse_df_pk_output, CancellationToken, ExecutionMode, HardwarePreflight, HfHubResolver,
    HttpRequest, HttpResponse, HttpTransport, InstallStage, InstallState, InstallerError,
    InstallerErrorCode, LicenseGate, MemoryRequirement, ModelArtifactFile, ModelCasStore,
    ModelDownloader, ModelInstallQuote, ModelRegistryManifest, ModelVariantSpec,
    ProvisionedEnvironment, UvEnvManager, ValidationStatus,
};
use silicokit_security::{PolicyEngine, Redactor};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tempfile::tempdir;

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex::encode(h.finalize())
}

#[derive(Clone)]
struct MockRoute {
    status: u16,
    body: Vec<u8>,
    support_range: bool,
    chunk_size: usize,
}

struct MockTransport {
    routes: HashMap<String, MockRoute>,
    range_requests_seen: Arc<AtomicUsize>,
    total_requests_seen: Arc<AtomicUsize>,
}

impl MockTransport {
    fn new(routes: HashMap<String, MockRoute>) -> Self {
        Self {
            routes,
            range_requests_seen: Arc::new(AtomicUsize::new(0)),
            total_requests_seen: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl HttpTransport for MockTransport {
    fn get<'a>(
        &'a self,
        req: HttpRequest,
    ) -> Pin<Box<dyn Future<Output = silicokit_installer::Result<HttpResponse>> + Send + 'a>> {
        Box::pin(async move {
            self.total_requests_seen.fetch_add(1, Ordering::SeqCst);
            let Some(route) = self.routes.get(&req.url) else {
                return Ok(HttpResponse {
                    status: 404,
                    stream: Box::pin(stream::iter(vec![Ok(b"not found".to_vec())])),
                });
            };

            if let (Some(start), true) = (req.range_start, route.support_range) {
                self.range_requests_seen.fetch_add(1, Ordering::SeqCst);
                let start_idx = start as usize;
                if start_idx >= route.body.len() {
                    return Ok(HttpResponse {
                        status: 416,
                        stream: Box::pin(stream::iter(Vec::new())),
                    });
                }
                let slice = route.body[start_idx..].to_vec();
                let chunk_size = route.chunk_size.max(1);
                let chunks: Vec<_> = slice
                    .chunks(chunk_size)
                    .map(|c| Ok(c.to_vec()))
                    .collect();
                return Ok(HttpResponse {
                    status: 206,
                    stream: Box::pin(stream::iter(chunks)),
                });
            }

            let chunk_size = route.chunk_size.max(1);
            let chunks: Vec<_> = route
                .body
                .chunks(chunk_size)
                .map(|c| Ok(c.to_vec()))
                .collect();
            Ok(HttpResponse {
                status: route.status,
                stream: Box::pin(stream::iter(chunks)),
            })
        })
    }
}

fn sample_manifest(
    id: &str,
    display_name: &str,
    repo: Option<&str>,
    mode: ExecutionMode,
    gate: LicenseGate,
    files: Vec<ModelArtifactFile>,
) -> ModelRegistryManifest {
    let mut mem = BTreeMap::new();
    mem.insert(
        "pytorch_mps".to_string(),
        MemoryRequirement {
            min_bytes: 1_000_000_000,
            max_bytes: 2_000_000_000,
            provenance: "measured_m1_max".to_string(),
        },
    );
    ModelRegistryManifest {
        schema_version: 1,
        id: id.to_string(),
        display_name: display_name.to_string(),
        adapter_version: "0.1.0".to_string(),
        publisher: "SilicoKit Test".to_string(),
        upstream_repo_id: repo.map(String::from),
        model_card_url: format!("https://huggingface.co/{}", repo.unwrap_or("api")),
        license_spdx: "Apache-2.0".to_string(),
        license_url: "https://www.apache.org/licenses/LICENSE-2.0".to_string(),
        license_gate: gate,
        usage_restrictions: vec!["research_only".to_string()],
        execution_mode: mode,
        supported_platforms: vec!["macos-arm64".to_string()],
        supported_backends: vec!["pytorch_mps".to_string(), "pytorch_cpu".to_string()],
        revisions: vec![ModelVariantSpec {
            variant_id: "default".to_string(),
            precision: "bfloat16".to_string(),
            quantization_label: None,
            upstream_ref: "main".to_string(),
            env_lock_file: "uv.lock".to_string(),
            files,
            optional_assets: vec![],
            runtime_dependency_bytes: Some(500_000),
            memory_requirements: mem,
            trust_remote_code: false,
        }],
        tasks: vec![json!({"task_id": "test_task"})],
        limitations: vec!["Research use only.".to_string()],
        validation_status: ValidationStatus::NotInstalled,
    }
}

#[test]
fn t02_real_apple_silicon_hardware_preflight_and_df_parser() {
    let dir = tempdir().unwrap();
    let preflight = HardwarePreflight::detect_for_path(dir.path(), None, false);

    assert_eq!(preflight.os, std::env::consts::OS);
    assert_eq!(preflight.arch, std::env::consts::ARCH);
    assert!(preflight.available_disk_bytes.unwrap_or(0) > 0);
    assert!(preflight.total_disk_bytes.unwrap_or(0) > 0);
    assert!(preflight.logical_cores.unwrap_or(0) >= 1);

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        assert!(preflight.is_apple_silicon);
        assert!(preflight.unified_memory_bytes.unwrap_or(0) >= 8_000_000_000);
        assert!(preflight
            .cpu_brand
            .as_deref()
            .unwrap_or("")
            .contains("Apple"));
        assert!(preflight.metal_supported);
        assert!(preflight.mps_capable);
        assert!(preflight
            .recommended_backends
            .contains(&"pytorch_mps".to_string()));
        assert!(preflight.uv_available);
    }

    let sample_df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/disk3s5 971350180 371200000 556000000 41% /System/Volumes/Data\n";
    let (total, avail) = parse_df_pk_output(sample_df);
    assert_eq!(total, Some(971_350_180 * 1024));
    assert_eq!(avail, Some(556_000_000 * 1024));
}

#[test]
fn t02_install_quote_labels_cover_all_required_states() {
    let mut quote = ModelInstallQuote {
        model_name: "CellGemma E4B".to_string(),
        upstream_revision: "6212145e0131d3744171739ea5232afc6aaa7c76".to_string(),
        is_api_only: false,
        size_verified: true,
        total_download_bytes: Some(15_605_677_626),
        cached_bytes: 0,
        partial_bytes: 0,
        runtime_dependency_bytes: Some(1_200_000_000),
        installed_footprint_bytes: Some(16_805_677_626),
        temporary_peak_bytes: Some(18_000_000_000),
        available_disk_bytes: Some(200_000_000_000),
        estimated_peak_memory_min_bytes: Some(16_000_000_000),
        estimated_peak_memory_max_bytes: Some(20_000_000_000),
        gated_access_required: false,
        license: "Apache-2.0".to_string(),
    };
    assert_eq!(quote.action_label(), "Install CellGemma E4B · 15.6 GB");

    quote.cached_bytes = 5_000_000_000;
    assert_eq!(quote.action_label(), "Resume · 10.6 GB remaining");

    quote.cached_bytes = 0;
    quote.partial_bytes = 2_605_677_626;
    assert_eq!(quote.action_label(), "Resume · 13.0 GB remaining");

    quote.size_verified = false;
    assert_eq!(quote.action_label(), "Calculate download size");

    quote.is_api_only = true;
    quote.total_download_bytes = Some(0);
    assert_eq!(quote.action_label(), "Connect");
}

#[tokio::test]
async fn t02_mock_hf_resolve_gated_unknown_api_only_and_offline() {
    let dir = tempdir().unwrap();
    let base = "https://mock-hf.local";
    let mut routes = HashMap::new();

    // 401 Unauthorized (missing HF token on gated model)
    routes.insert(
        format!("{base}/api/models/google/txgemma-2b-predict/revision/main?blobs=true"),
        MockRoute {
            status: 401,
            body: b"{\"error\":\"Unauthorized\"}".to_vec(),
            support_range: false,
            chunk_size: 4096,
        },
    );

    // 403 Forbidden (token present but HAI-DEF license not accepted)
    routes.insert(
        format!("{base}/api/models/google/txgemma-gated-403/revision/main?blobs=true"),
        MockRoute {
            status: 403,
            body: b"Access requires accepting Health AI Developer Foundations terms.".to_vec(),
            support_range: false,
            chunk_size: 4096,
        },
    );

    // 200 OK with missing size -> size_verified=false ("Calculate download size")
    routes.insert(
        format!("{base}/api/models/org/unknown-size-model/revision/main?blobs=true"),
        MockRoute {
            status: 200,
            body: serde_json::to_vec(&json!({
                "sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "gated": false,
                "siblings": [
                    { "rfilename": "model.safetensors" }
                ]
            }))
            .unwrap(),
            support_range: false,
            chunk_size: 4096,
        },
    );

    let transport = Arc::new(MockTransport::new(routes));
    let resolver = HfHubResolver::with_transport(base, transport.clone());

    // 1. Gated 401
    let m401 = sample_manifest(
        "txgemma",
        "TxGemma 2B Predict",
        Some("google/txgemma-2b-predict"),
        ExecutionMode::LocalWeights,
        LicenseGate::HfGated,
        vec![],
    );
    let err401 = resolver
        .resolve_install_plan(
            &m401,
            "default",
            &[],
            &HashSet::new(),
            &BTreeMap::new(),
            dir.path(),
            None,
            None,
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(err401.code(), InstallerErrorCode::AuthRequired);

    // 2. Gated 403
    let m403 = sample_manifest(
        "txgemma-403",
        "TxGemma 2B Predict",
        Some("google/txgemma-gated-403"),
        ExecutionMode::LocalWeights,
        LicenseGate::HfGated,
        vec![],
    );
    let err403 = resolver
        .resolve_install_plan(
            &m403,
            "default",
            &[],
            &HashSet::new(),
            &BTreeMap::new(),
            dir.path(),
            None,
            Some("hf_fake_token_1234567890"),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(err403.code(), InstallerErrorCode::LicenseGateRequired);

    // 3. Unknown size -> never invents a byte total
    let m_unknown = sample_manifest(
        "unknown-size",
        "Unknown Model",
        Some("org/unknown-size-model"),
        ExecutionMode::LocalWeights,
        LicenseGate::Open,
        vec![],
    );
    let plan_unknown = resolver
        .resolve_install_plan(
            &m_unknown,
            "default",
            &[],
            &HashSet::new(),
            &BTreeMap::new(),
            dir.path(),
            None,
            None,
            None,
        )
        .await
        .unwrap();
    assert!(!plan_unknown.quote.size_verified);
    assert_eq!(plan_unknown.quote.action_label(), "Calculate download size");
    assert!(plan_unknown.unknown_size_reason.is_some());

    // 4. API-only model -> Connect with 0 local weight bytes and zero network calls
    let reqs_before = transport.total_requests_seen.load(Ordering::SeqCst);
    let m_api = sample_manifest(
        "alphagenome-api",
        "AlphaGenome API",
        None,
        ExecutionMode::HostedApi,
        LicenseGate::ExternalApiKey,
        vec![],
    );
    let plan_api = resolver
        .resolve_install_plan(
            &m_api,
            "default",
            &[],
            &HashSet::new(),
            &BTreeMap::new(),
            dir.path(),
            None,
            None,
            None,
        )
        .await
        .unwrap();
    assert!(plan_api.quote.is_api_only);
    assert_eq!(plan_api.quote.total_download_bytes, Some(0));
    assert_eq!(plan_api.quote.action_label(), "Connect");
    assert_eq!(transport.total_requests_seen.load(Ordering::SeqCst), reqs_before);

    // 5. Offline kill-switch blocks HF resolve before any network call
    let policy = PolicyEngine::new(Arc::new(Redactor::default()));
    policy.set_offline_mode(true);
    let err_off = resolver
        .resolve_install_plan(
            &m_unknown,
            "default",
            &[],
            &HashSet::new(),
            &BTreeMap::new(),
            dir.path(),
            None,
            None,
            Some(&policy),
        )
        .await
        .unwrap_err();
    assert_eq!(err_off.code(), InstallerErrorCode::OfflineModeBlocked);
    assert_eq!(transport.total_requests_seen.load(Ordering::SeqCst), reqs_before);
}

#[tokio::test]
async fn t02_resumable_download_cancel_checksum_disk_shared_repair_uninstall_and_smoke_gate() {
    let dir = tempdir().unwrap();
    let cas = ModelCasStore::new(dir.path().join("data")).unwrap();
    let base = "https://mock-hf.local";

    let shared_bytes = b"shared-tokenizer-vocabulary-json-payload-0001".to_vec();
    let shared_sha = sha256_hex(&shared_bytes);

    let weights_a = vec![0x42u8; 64 * 1024]; // 64 KiB
    let weights_a_sha = sha256_hex(&weights_a);

    let weights_b = vec![0x99u8; 32 * 1024]; // 32 KiB
    let weights_b_sha = sha256_hex(&weights_b);

    let commit_a = "1111111111111111111111111111111111111111";
    let commit_b = "2222222222222222222222222222222222222222";

    let mut routes = HashMap::new();
    routes.insert(
        format!("{base}/api/models/test/model-a/revision/main?blobs=true"),
        MockRoute {
            status: 200,
            body: serde_json::to_vec(&json!({
                "sha": commit_a,
                "gated": false,
                "siblings": [
                    {
                        "rfilename": "tokenizer.json",
                        "size": shared_bytes.len(),
                        "lfs": { "size": shared_bytes.len(), "sha256": shared_sha }
                    },
                    {
                        "rfilename": "model.safetensors",
                        "size": weights_a.len(),
                        "lfs": { "size": weights_a.len(), "sha256": weights_a_sha }
                    }
                ]
            }))
            .unwrap(),
            support_range: false,
            chunk_size: 8192,
        },
    );
    routes.insert(
        format!("{base}/test/model-a/resolve/{commit_a}/tokenizer.json"),
        MockRoute {
            status: 200,
            body: shared_bytes.clone(),
            support_range: true,
            chunk_size: 16,
        },
    );
    routes.insert(
        format!("{base}/test/model-a/resolve/{commit_a}/model.safetensors"),
        MockRoute {
            status: 200,
            body: weights_a.clone(),
            support_range: true,
            chunk_size: 8192, // 8 chunks so mid-download cancel stops partway through!
        },
    );
    routes.insert(
        format!("{base}/api/models/test/model-b/revision/main?blobs=true"),
        MockRoute {
            status: 200,
            body: serde_json::to_vec(&json!({
                "sha": commit_b,
                "gated": false,
                "siblings": [
                    {
                        "rfilename": "tokenizer.json",
                        "size": shared_bytes.len(),
                        "lfs": { "size": shared_bytes.len(), "sha256": shared_sha }
                    },
                    {
                        "rfilename": "model.safetensors",
                        "size": weights_b.len(),
                        "lfs": { "size": weights_b.len(), "sha256": weights_b_sha }
                    }
                ]
            }))
            .unwrap(),
            support_range: false,
            chunk_size: 8192,
        },
    );
    routes.insert(
        format!("{base}/test/model-b/resolve/{commit_b}/model.safetensors"),
        MockRoute {
            status: 200,
            body: weights_b.clone(),
            support_range: true,
            chunk_size: 8192,
        },
    );
    routes.insert(
        format!("{base}/api/models/test/corrupt/revision/main?blobs=true"),
        MockRoute {
            status: 200,
            body: serde_json::to_vec(&json!({
                "sha": commit_a,
                "gated": false,
                "siblings": [
                    {
                        "rfilename": "model.safetensors",
                        "size": 10,
                        "lfs": { "size": 10, "sha256": "0".repeat(64) }
                    }
                ]
            }))
            .unwrap(),
            support_range: false,
            chunk_size: 4096,
        },
    );
    routes.insert(
        format!("{base}/test/corrupt/resolve/{commit_a}/model.safetensors"),
        MockRoute {
            status: 200,
            body: b"wrongbytes".to_vec(),
            support_range: true,
            chunk_size: 4096,
        },
    );

    let transport = Arc::new(MockTransport::new(routes));
    let resolver = HfHubResolver::with_transport(base, transport.clone());
    let dl = ModelDownloader::with_transport(transport.clone());
    let policy = PolicyEngine::new(Arc::new(Redactor::default()));

    // 1. Insufficient disk space rejected before any download
    let manifest_a = sample_manifest(
        "model-a",
        "Model A",
        Some("test/model-a"),
        ExecutionMode::LocalWeights,
        LicenseGate::TermsAcknowledgment,
        vec![],
    );
    let plan_a = resolver
        .resolve_install_plan(
            &manifest_a,
            "default",
            &[],
            &cas.existing_sha256_set(),
            &BTreeMap::new(),
            cas.root(),
            Some("pytorch_mps"),
            None,
            Some(&policy),
        )
        .await
        .unwrap();

    // Unaccepted license blocks download
    let lic_err = dl
        .download_plan(
            &plan_a,
            &cas,
            false,
            None,
            Some(&policy),
            &CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap_err();
    assert_eq!(lic_err.code(), InstallerErrorCode::LicenseGateRequired);

    // Insufficient disk blocks download
    let low_disk_dl = ModelDownloader::with_transport(transport.clone())
        .with_available_disk_override(100);
    let disk_err = low_disk_dl
        .download_plan(
            &plan_a,
            &cas,
            true,
            None,
            Some(&policy),
            &CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap_err();
    assert_eq!(disk_err.code(), InstallerErrorCode::InsufficientDisk);

    // 2. Corrupt checksum rejected and never committed to CAS
    let manifest_corrupt = sample_manifest(
        "corrupt",
        "Corrupt Model",
        Some("test/corrupt"),
        ExecutionMode::LocalWeights,
        LicenseGate::Open,
        vec![],
    );
    let plan_corrupt = resolver
        .resolve_install_plan(
            &manifest_corrupt,
            "default",
            &[],
            &cas.existing_sha256_set(),
            &BTreeMap::new(),
            cas.root(),
            None,
            None,
            Some(&policy),
        )
        .await
        .unwrap();
    let hash_err = dl
        .download_plan(
            &plan_corrupt,
            &cas,
            true,
            None,
            Some(&policy),
            &CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap_err();
    assert_eq!(hash_err.code(), InstallerErrorCode::ChecksumMismatch);
    assert!(!cas.has_verified_blob(&"0".repeat(64)));

    // 3. Mid-download cancellation preserves `.part`, then next resolve reports `Resume · ... remaining`
    // and next download sends HTTP Range (`206 Partial Content`) to finish cleanly!
    let cancel_token = CancellationToken::new();
    let cancel_clone = cancel_token.clone();
    let cancel_err = dl
        .download_plan(
            &plan_a,
            &cas,
            true,
            None,
            Some(&policy),
            &cancel_token,
            move |ev| {
                if ev.file_path.as_deref() == Some("model.safetensors")
                    && ev.stage == InstallStage::Download
                {
                    cancel_clone.cancel();
                }
            },
        )
        .await
        .unwrap_err();
    assert_eq!(cancel_err.code(), InstallerErrorCode::Cancelled);

    // Tokenizer already committed in CAS AND model.safetensors `.part` preserved!
    assert!(cas.has_verified_blob(&shared_sha));
    let plan_key_a = format!("model-a_{}", &commit_a[..12]);
    let partial_map = cas.partial_bytes_map(
        &plan_key_a,
        &["tokenizer.json".into(), "model.safetensors".into()],
    );
    assert!(partial_map.get("model.safetensors").copied().unwrap_or(0) > 0);

    let plan_a_resumed = resolver
        .resolve_install_plan(
            &manifest_a,
            "default",
            &[],
            &cas.existing_sha256_set(),
            &partial_map,
            cas.root(),
            Some("pytorch_mps"),
            None,
            Some(&policy),
        )
        .await
        .unwrap();
    assert!(plan_a_resumed.quote.action_label().starts_with("Resume · "));

    let mut saw_verify_stage = false;
    let installed_a = dl
        .download_plan(
            &plan_a_resumed,
            &cas,
            true,
            None,
            Some(&policy),
            &CancellationToken::new(),
            |ev| {
                if ev.stage == InstallStage::Verify {
                    saw_verify_stage = true;
                }
            },
        )
        .await
        .unwrap();
    assert!(saw_verify_stage);
    assert!(transport.range_requests_seen.load(Ordering::SeqCst) >= 1);
    // Download alone must NEVER mark a model `Ready`!
    assert_eq!(installed_a.install_state, InstallState::InstalledUnverified);
    assert!(!installed_a.smoke_test_passed);

    // 4. Smoke-test readiness gate transitions revision to `Ready` ONLY after smoke test passes!
    let repo_worker_python = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../workers/python/.venv/bin/python");
    let uv_mgr = UvEnvManager::new("uv", dir.path().join("uv_data")).unwrap();
    let mock_env = ProvisionedEnvironment {
        env_lock_id: "env_test01".into(),
        lock_sha256: "a".repeat(64),
        venv_path: repo_worker_python
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf(),
        python_executable: repo_worker_python,
        offline_mode: true,
    };
    let smoke_fail = uv_mgr
        .run_smoke_test_gate(
            &cas,
            &installed_a.revision_id,
            &mock_env,
            &["-c", "import sys; sys.exit(1)"],
        )
        .await;
    assert!(matches!(
        smoke_fail,
        Err(InstallerError::SmokeTestFailed { .. })
    ));
    assert_eq!(
        cas.load_ledger().unwrap().revisions[&installed_a.revision_id].install_state,
        InstallState::Failed
    );

    let smoke_ok = uv_mgr
        .run_smoke_test_gate(
            &cas,
            &installed_a.revision_id,
            &mock_env,
            &["-c", "print('smoke_ok')"],
        )
        .await
        .unwrap();
    assert!(smoke_ok.passed);
    assert_eq!(
        cas.load_ledger().unwrap().revisions[&installed_a.revision_id].install_state,
        InstallState::Ready
    );

    // 5. Shared-asset cache reuse: Model B reuses `tokenizer.json` from CAS with zero download!
    let manifest_b = sample_manifest(
        "model-b",
        "Model B",
        Some("test/model-b"),
        ExecutionMode::LocalWeights,
        LicenseGate::Open,
        vec![],
    );
    let plan_b = resolver
        .resolve_install_plan(
            &manifest_b,
            "default",
            &[],
            &cas.existing_sha256_set(),
            &BTreeMap::new(),
            cas.root(),
            None,
            None,
            Some(&policy),
        )
        .await
        .unwrap();
    assert_eq!(plan_b.quote.cached_bytes, shared_bytes.len() as u64);
    assert_eq!(
        plan_b.quote.remaining_download_bytes(),
        Some(weights_b.len() as u64)
    );
    let installed_b = dl
        .download_plan(
            &plan_b,
            &cas,
            true,
            None,
            Some(&policy),
            &CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();

    // 6. Verify/Repair detects healthy state and catches corruption cleanly
    let healthy = cas.verify_revision(&installed_a.revision_id).unwrap();
    assert!(healthy.healthy);
    assert_eq!(healthy.verified_files, 2);

    let blob_b_path = cas.cas_path(&weights_b_sha).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&blob_b_path, fs::Permissions::from_mode(0o644)).unwrap();
    }
    fs::write(&blob_b_path, b"corrupted").unwrap();
    let broken = cas.verify_revision(&installed_b.revision_id).unwrap();
    assert!(!broken.healthy);
    assert_eq!(broken.corrupted_files, vec!["model.safetensors"]);

    // 7. Safe uninstall preserves revisions referenced by runs AND preserves shared CAS blobs!
    let mut ledger = cas.load_ledger().unwrap();
    ledger
        .attach_run_reference(&installed_a.revision_id, "run_001")
        .unwrap();
    cas.save_ledger(&ledger).unwrap();

    let preview_a = cas.uninstall_preview(&installed_a.revision_id).unwrap();
    assert!(preview_a.blocked_by_runs);
    assert_eq!(preview_a.referenced_run_ids, vec!["run_001"]);
    assert_eq!(preview_a.shared_preserved_bytes, shared_bytes.len() as u64);
    assert_eq!(preview_a.reclaimable_bytes, weights_a.len() as u64);

    assert!(matches!(
        cas.uninstall_revision(&installed_a.revision_id, false),
        Err(InstallerError::RevisionInUse(_, _))
    ));

    let reclaimed = cas
        .uninstall_revision(&installed_a.revision_id, true)
        .unwrap();
    assert_eq!(reclaimed, weights_a.len() as u64);
    assert!(!cas.has_verified_blob(&weights_a_sha));
    assert!(cas.has_verified_blob(&shared_sha));
}

#[tokio::test]
async fn t02_manifest_validation_and_uv_env_error_handling() {
    let dir = tempdir().unwrap();

    // Reject path traversal inside manifest artifact relative_path.
    let bad_manifest = sample_manifest(
        "bad-path",
        "Bad Path Model",
        Some("test/bad"),
        ExecutionMode::LocalWeights,
        LicenseGate::Open,
        vec![ModelArtifactFile {
            relative_path: "../../escape.safetensors".to_string(),
            download_url: "https://example.invalid/x".to_string(),
            byte_size: Some(10),
            sha256: None,
            is_safetensors: true,
            asset_group: "weights".to_string(),
            decoder_name: None,
        }],
    );
    let manifest_path = dir.path().join("manifest.json");
    fs::write(&manifest_path, serde_json::to_vec(&bad_manifest).unwrap()).unwrap();
    let err = ModelRegistryManifest::load_from_file(&manifest_path).unwrap_err();
    assert_eq!(err.code(), InstallerErrorCode::ValidationError);

    // UvEnvManager returns structured error if pyproject/uv.lock is absent.
    let uv_mgr = UvEnvManager::new("uv", dir.path().join("uv_root")).unwrap();
    let empty_project = dir.path().join("empty_proj");
    fs::create_dir_all(&empty_project).unwrap();
    let env_err = uv_mgr
        .provision_project_env(&empty_project, true, None)
        .await
        .unwrap_err();
    assert_eq!(env_err.code(), InstallerErrorCode::ValidationError);
}

