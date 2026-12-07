use serde_json::json;
use silicokit_core::domain::{
    AgentMode, AgentProviderId, AssertionScope, AssertionStatus, CitationSourceApi, ComputeBackend,
    CriterionNode, DataOrigin, MetricRecord, ModelInstallState, NodePosition, Operand, OutputPort,
    PrecisionDtype, TrainingExposureStatus, WorkflowNode, WorkflowNodeKind, SCHEMA_VERSION,
};
use silicokit_core::{new_id, ErrorCode};
use silicokit_desktop_lib::commands::models::{
    execute_install_pipeline, model_install_cancel_impl, models_list_impl, InstallPipelineOptions,
};
use silicokit_desktop_lib::commands::projects::{
    project_archive_impl, project_create_impl, project_duplicate_impl, project_file_read_impl,
    project_file_write_impl, project_layout_load_impl, project_layout_save_impl,
    project_list_recent_impl, project_open_example_impl, project_open_impl, project_reindex_impl,
    project_tree_list_impl,
};
use silicokit_desktop_lib::commands::runtime::{
    agent_provider_list_models_impl, agent_providers_discover_impl, agent_session_create_impl,
    compute_queue_status_impl, compute_targets_list_impl, computer_use_status_impl,
    computer_use_stop_all_impl, decode_base64, encode_base64, mcp_server_configure_impl,
    mcp_servers_list_impl, remote_worker_add_impl, remote_worker_test_impl, skills_list_impl,
};
use silicokit_desktop_lib::commands::science::{
    assertion_evaluate_impl, assertion_history_impl, assertion_upsert_impl, bundle_export_impl,
    bundle_import_impl, bundle_inspect_impl, citation_list_impl, citation_save_impl,
    coverage_search_impl, dataset_import_local_impl, dataset_prepare_impl, dataset_preview_impl,
    dataset_search_public_impl, evidence_graph_get_impl, experiment_preflight_impl,
    experiment_run_start_impl, literature_search_impl, report_generate_impl, run_cancel_impl,
    run_compare_impl, run_fork_draft_impl, run_get_impl, run_list_impl, sensitivity_compare_impl,
    sensitivity_preview_impl, sensitivity_run_impl, validation_commit_blinded_split_impl,
    workflow_save_impl, workflow_validate_impl,
};
use silicokit_desktop_lib::commands::system_secrets::{
    offline_mode_set_impl, runtime_status_impl, secret_store_delete_impl, secret_store_set_impl,
    secret_store_status_impl, secret_store_test_impl, settings_export_safe_impl,
    settings_get_impl, settings_import_safe_impl, settings_update_impl, system_preflight_impl,
};
use silicokit_desktop_lib::ipc_types::*;
use silicokit_desktop_lib::state::expand_tilde_path;
use silicokit_desktop_lib::{AppState, REGISTERED_IPC_COMMANDS};
use silicokit_installer::{
    CancellationToken as InstallCancelToken, HttpRequest, HttpResponse, HttpTransport,
    InstallStage, InstallerError, LicenseGate, ModelArtifactFile, ModelDownloader,
    ModelInstallQuote, ResolvedInstallPlan,
};
use silicokit_security::{SecretPersistenceMode, SecretStorageKind};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tempfile::tempdir;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn tauri_client_command_parity_and_strict_csp_config() {
    // Verify EVERY single invoke(...) command in apps/desktop/src/ipc/tauriClient.ts is registered in lib.rs!
    let client_ts = fs::read_to_string(repo_root().join("apps/desktop/src/ipc/tauriClient.ts"))
        .expect("read tauriClient.ts");
    let mut missing = Vec::new();
    for line in client_ts.lines() {
        if let Some(pos) = line.find("transport.invoke") {
            let after = &line[pos..];
            if let Some(q1) = after.find('"') {
                let rest = &after[q1 + 1..];
                if let Some(q2) = rest.find('"') {
                    let cmd = &rest[..q2];
                    if !REGISTERED_IPC_COMMANDS.contains(&cmd) {
                        missing.push(cmd.to_string());
                    }
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "Commands invoked in tauriClient.ts but missing from REGISTERED_IPC_COMMANDS: {missing:?}"
    );
    assert_eq!(REGISTERED_IPC_COMMANDS.len(), 94);

    // Ensure no #[tauri::command] handler exposes a leading-underscore parameter name (breaks JS arg key parity).
    let commands_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/commands");
    for entry in fs::read_dir(&commands_dir).expect("read commands dir") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let src = fs::read_to_string(&path).unwrap();
        let mut in_cmd_sig = false;
        for line in src.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("#[tauri::command") {
                in_cmd_sig = true;
                continue;
            }
            if in_cmd_sig {
                if trimmed.contains('{') {
                    in_cmd_sig = false;
                    continue;
                }
                if trimmed.starts_with('_') && trimmed.contains(':') {
                    panic!(
                        "Tauri command in {} declares leading-underscore parameter '{}'",
                        path.display(),
                        trimmed
                    );
                }
            }
        }
    }

    // Verify strict CSP, withGlobalTauri: false, assetProtocol disabled, minimal capabilities (SEC-05).
    let conf_raw = fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json"))
        .expect("read tauri.conf.json");
    let conf: serde_json::Value = serde_json::from_str(&conf_raw).expect("parse tauri.conf.json");
    assert_eq!(conf["app"]["withGlobalTauri"], json!(false));
    assert_eq!(conf["app"]["security"]["assetProtocol"]["enable"], json!(false));
    let csp = conf["app"]["security"]["csp"].as_str().expect("csp string");
    assert!(csp.contains("default-src 'self'"));
    assert!(csp.contains("script-src 'self'"));
    assert!(csp.contains("object-src 'none'"));

    let cap_raw = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("capabilities/default.json"),
    )
    .expect("read capabilities/default.json");
    assert!(!cap_raw.contains("fs:allow-all"));
    assert!(!cap_raw.contains("shell:allow-execute"));

    // Regression guard: ensure Tauri 2 `custom-protocol` feature is declared in Cargo.toml,
    // passed by `scripts/package-macos-dmg.sh` (preventing blank white screen from devUrl fallback),
    // and that `tauriClient.ts` detects Tauri 2 via `__TAURI_INTERNALS__` under `withGlobalTauri: false`.
    let cargo_toml =
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
            .expect("read desktop Cargo.toml");
    assert!(
        cargo_toml.contains(r#"custom-protocol = ["tauri/custom-protocol"]"#),
        "apps/desktop/src-tauri/Cargo.toml must declare custom-protocol = [\"tauri/custom-protocol\"]"
    );
    let dmg_script = fs::read_to_string(repo_root().join("scripts/package-macos-dmg.sh"))
        .expect("read scripts/package-macos-dmg.sh");
    assert!(
        dmg_script.contains("--features custom-protocol"),
        "scripts/package-macos-dmg.sh must compile silicokit-desktop with --features custom-protocol"
    );
    assert!(
        client_ts.contains("__TAURI_INTERNALS__"),
        "apps/desktop/src/ipc/tauriClient.ts must detect Tauri 2 via __TAURI_INTERNALS__ when withGlobalTauri is false"
    );
}

#[tokio::test]
async fn lazy_startup_secret_isolation_and_offline_kill_switch() {
    let dir = tempdir().expect("tempdir");
    let state = AppState::new_for_tests(dir.path().join("appdata"), repo_root());

    // 1. Strict lazy startup: zero active workers, zero PTYs, zero kernels, computer use disabled.
    let diag = runtime_status_impl(&state).expect("runtime_status");
    assert_eq!(diag.active_workers, 0);
    assert_eq!(diag.schema_version, SCHEMA_VERSION);
    assert!(!diag.offline_mode);
    assert!(state.terminals.lock().unwrap().is_empty());
    assert!(state.notebook_kernels.read().unwrap().is_empty());

    let cu = computer_use_status_impl(&state).expect("computer use status");
    assert!(!cu.enabled);
    assert!(!cu.active);

    // Real hardware preflight reports real host OS/arch.
    let preflight = system_preflight_impl(&state).expect("preflight");
    assert_eq!(preflight.os, std::env::consts::OS);
    assert_eq!(preflight.arch, std::env::consts::ARCH);

    // 2. Secret isolation (SEC-01): set secret in session-only mode, verify ZERO plaintext returned over IPC or written to settings/SQLite!
    let secret_val = "sk-ant-SuperSecretToken9876543210";
    let status = secret_store_set_impl(
        &state,
        "anthropic_api_key",
        secret_val,
        SecretPersistenceMode::SessionOnly,
    )
    .expect("set secret");
    assert!(status.configured);
    assert_eq!(status.storage, SecretStorageKind::SessionOnly);

    let all_statuses = secret_store_status_impl(&state).expect("statuses");
    let serialized_statuses = serde_json::to_string(&all_statuses).unwrap();
    assert!(!serialized_statuses.contains(secret_val));
    assert!(all_statuses["anthropic_api_key"].configured);

    let test_res = secret_store_test_impl(&state, "anthropic_api_key").expect("test secret");
    assert!(test_res.ok);
    assert!(!test_res.message.contains(secret_val));

    // Export safe settings -> zero secrets!
    let settings_export_path = dir.path().join("safe-settings.json");
    let exp = settings_export_safe_impl(&state, settings_export_path.to_str().unwrap())
        .expect("export safe settings");
    let exported_text = fs::read_to_string(&exp.output_path).unwrap();
    assert!(!exported_text.contains(secret_val));

    // Importing a settings file containing a secret key or token MUST be rejected!
    let bad_settings_path = dir.path().join("bad-settings.json");
    fs::write(
        &bad_settings_path,
        format!(r#"{{"theme":"dark","anthropic_api_key":"{secret_val}"}}"#),
    )
    .unwrap();
    assert!(settings_import_safe_impl(&state, bad_settings_path.to_str().unwrap()).is_err());

    // Delete secret -> status becomes unconfigured.
    let del = secret_store_delete_impl(&state, "anthropic_api_key").expect("delete secret");
    assert!(!del.configured);
    assert_eq!(del.storage, SecretStorageKind::None);

    // 3. Offline Mode kill-switch (SEC-06 / M15).
    assert!(offline_mode_set_impl(&state, true).expect("enable offline"));
    assert!(settings_get_impl(&state).unwrap().offline_mode);

    let pub_err = dataset_search_public_impl(&state, "geo", "K562", 10);
    assert_eq!(pub_err.unwrap_err().code, ErrorCode::OfflineModeBlocked);

    let lit_err = literature_search_impl(&state, CitationSourceApi::Pubmed, "perturbation", 5);
    assert_eq!(lit_err.unwrap_err().code, ErrorCode::OfflineModeBlocked);

    // Remote worker handshake blocked offline.
    let rem = remote_worker_add_impl(
        &state,
        RemoteWorkerConfig {
            name: "Lab GPU Box".into(),
            transport: "ssh".into(),
            host: "gpu.lab.local".into(),
            port: Some(22),
            username: Some("researcher".into()),
            workspace_jail_path: "/srv/silicokit".into(),
        },
    )
    .expect("add remote");
    let rem_err = remote_worker_test_impl(&state, &rem.id);
    assert_eq!(rem_err.unwrap_err().code, ErrorCode::OfflineModeBlocked);

    // Settings update & computer-use emergency stop.
    let updated = settings_update_impl(
        &state,
        AppSettingsPatch {
            theme: Some(ThemeMode::Dark),
            computer_use_enabled: Some(true),
            ..Default::default()
        },
    )
    .expect("update settings");
    assert_eq!(updated.theme, ThemeMode::Dark);
    assert!(computer_use_status_impl(&state).unwrap().enabled);
    computer_use_stop_all_impl(&state).expect("stop all");
    assert!(!computer_use_status_impl(&state).unwrap().enabled);

    // Compute targets & queue snapshot remain functional offline!
    let targets = compute_targets_list_impl(&state).expect("compute targets");
    assert!(targets.iter().any(|t| t.id == "local-pytorch-mps"));
    let queue = compute_queue_status_impl(&state).await.expect("queue status");
    assert_eq!(queue.max_concurrent_heavy_jobs, 1);
    assert!(queue.running_job_ids.is_empty());

    // Agent provider discovery is strictly separate from scientific models.
    let providers = agent_providers_discover_impl(&state).expect("discover providers");
    assert!(providers
        .iter()
        .any(|p| p.provider_id == AgentProviderId::AnthropicApi));
    let models =
        agent_provider_list_models_impl(&state, AgentProviderId::AnthropicApi).expect("list models");
    assert!(!models.is_empty());

    // MCP default BioMCP template starts disabled!
    let mcps = mcp_servers_list_impl(&state).expect("mcp list");
    assert!(mcps.iter().any(|m| m.server_id == "biomcp" && !m.enabled));
    let configured = mcp_server_configure_impl(
        &state,
        McpServerConfig {
            server_id: "local-test".into(),
            display_name: "Local Test MCP".into(),
            transport: "stdio".into(),
            command: Some("/bin/echo".into()),
            args: vec![],
            endpoint_url: None,
            enabled: false,
            allowed_scopes: vec!["read_only".into()],
            upstream_terms_note: None,
        },
    )
    .expect("configure mcp");
    assert_eq!(configured.server_id, "local-test");

    // Base64 helper roundtrip for PTY binary streaming.
    let encoded = encode_base64(b"hello silicokit\n");
    assert_eq!(decode_base64(&encoded).unwrap(), b"hello silicokit\n");
}

#[test]
fn end_to_end_desktop_ipc_project_datasets_experiments_assertions_reports_and_bundles() {
    let dir = tempdir().expect("tempdir");
    let state = AppState::new_for_tests(dir.path().join("appdata"), repo_root());

    // 1. Model catalog listing works offline from repo adapters/
    let _catalog = models_list_impl(&state, None).expect("models_list");

    // 2. Project workspace lifecycle (M02)
    let proj_path = dir.path().join("proj-one");
    let proj = project_create_impl(
        &state,
        CreateProjectRequest {
            name: "Desktop Integration Study".into(),
            root_path: proj_path.to_str().unwrap().into(),
            description: Some("End-to-end backend IPC test".into()),
            tags: Some(vec!["ipc".into(), "manual".into()]),
        },
    )
    .expect("create project");
    assert_eq!(project_list_recent_impl(&state).unwrap().len(), 1);

    // Safe contained file write/read + escape rejection
    let written = project_file_write_impl(&state, &proj.id, "notes/plan.md", "# Study Plan\n")
        .expect("write note");
    assert_eq!(written.relative_path, "notes/plan.md");
    let read_back =
        project_file_read_impl(&state, &proj.id, "notes/plan.md", None).expect("read note");
    assert_eq!(read_back.content, "# Study Plan\n");

    let escape = project_file_read_impl(&state, &proj.id, "../../etc/passwd", None);
    assert_eq!(escape.unwrap_err().code, ErrorCode::PathOutsideRoot);

    let internal_edit = project_file_write_impl(&state, &proj.id, ".silicokit/project.sqlite", "x");
    assert_eq!(internal_edit.unwrap_err().code, ErrorCode::ValidationError);

    // Normalized-path bypass regression tests (`./.silicokit/...`, `./project.silicokit.json`, `notes/../.silicokit/...`).
    let dot_slash_internal =
        project_file_write_impl(&state, &proj.id, "./.silicokit/project.sqlite", "x");
    assert_eq!(
        dot_slash_internal.unwrap_err().code,
        ErrorCode::ValidationError
    );
    let dot_slash_manifest =
        project_file_write_impl(&state, &proj.id, "./project.silicokit.json", "{}");
    assert_eq!(
        dot_slash_manifest.unwrap_err().code,
        ErrorCode::ValidationError
    );
    let traversal_internal =
        project_file_write_impl(&state, &proj.id, "notes/../.silicokit/project.sqlite", "x");
    assert_eq!(
        traversal_internal.unwrap_err().code,
        ErrorCode::PathOutsideRoot
    );

    // Layout save/load & tree list
    project_layout_save_impl(
        &state,
        &proj.id,
        SavedProjectLayout {
            open_tab_ids: vec!["experiment".into(), "results".into()],
            active_tab_id: Some("results".into()),
            sidebar_width: Some(300),
            scroll_positions: None,
        },
    )
    .expect("save layout");
    let loaded_layout = project_layout_load_impl(&state, &proj.id)
        .expect("load layout")
        .expect("some layout");
    assert_eq!(loaded_layout.active_tab_id.as_deref(), Some("results"));

    let tree = project_tree_list_impl(&state, &proj.id).expect("tree");
    assert_eq!(tree.len(), 6);

    // Skills discovery in project workspace
    fs::create_dir_all(proj_path.join("skills/qc-guide")).unwrap();
    fs::write(
        proj_path.join("skills/qc-guide/SKILL.md"),
        "---\nname: qc-guide\nversion: 1.0.0\nscope: project\ndescription: QC checklist\n---\nCheck controls.\n",
    )
    .unwrap();
    let skills = skills_list_impl(&state, &proj.id).expect("skills");
    assert_eq!(skills.len(), 1);
    assert!(!skills[0].reviewed_by_user);

    // 3. Local CSV dataset import, preview, prepare (and double-normalization guard!)
    let csv_src = dir.path().join("synthetic_counts.csv");
    fs::write(&csv_src, "gene,ctrl,pert\nTP53,10,25\nMYC,30,12\n").unwrap();
    let rev1 = dataset_import_local_impl(
        &state,
        &proj.id,
        csv_src.to_str().unwrap(),
        DatasetImportMeta {
            name: "Synthetic Counts".into(),
            description: Some("SYNTHETIC_TEST_FIXTURE".into()),
            data_origin: DataOrigin::Synthetic,
            license: "MIT".into(),
            redistribution_allowed: true,
            organism: Some("Homo sapiens".into()),
            assay: Some("scRNA-seq".into()),
            accession: None,
            source_url: None,
        },
    )
    .expect("import csv");
    let preview = dataset_preview_impl(
        &state,
        &proj.id,
        &rev1.id,
        PageRequest {
            offset: 0,
            limit: 10,
            ..Default::default()
        },
    )
    .expect("preview");
    assert_eq!(preview.columns, vec!["gene", "ctrl", "pert"]);
    assert_eq!(preview.total_rows, 2);

    let rev2 = dataset_prepare_impl(
        &state,
        &proj.id,
        &rev1.id,
        vec![TransformStepSpec {
            op: "cp10k_log1p".into(),
            params: BTreeMap::new(),
        }],
    )
    .expect("normalize once");
    assert_eq!(rev2.version_num, 2);
    // Double normalization MUST block!
    let double_norm = dataset_prepare_impl(
        &state,
        &proj.id,
        &rev2.id,
        vec![TransformStepSpec {
            op: "log1p".into(),
            params: BTreeMap::new(),
        }],
    );
    assert_eq!(double_norm.unwrap_err().code, ErrorCode::PreflightBlocked);

    // 4. Experiment M06 preflight, run start, fork, cancel, compare
    let mut bad_draft = ExperimentDraft {
        id: None,
        name: Some("Bad Decoder Test".into()),
        adapter_id: "cellgemma-e4b".into(),
        task_id: "perturbation_prediction".into(),
        model_revision_id: None,
        decoder_id: Some("tahoe".into()),
        compute_target_id: Some("local-pytorch-mps".into()),
        dataset_revision_id: Some(rev2.id.clone()),
        params: BTreeMap::from([
            ("perturbation_modality".into(), json!("crispr_genetic")),
            ("feature_namespace".into(), json!("hgnc_symbol")),
            ("has_matched_controls".into(), json!(true)),
            ("missing_fraction".into(), json!(0.0)),
            ("replicate_unit".into(), json!("well")),
            ("replicate_count".into(), json!(5)),
            ("confounder_columns_checked".into(), json!(true)),
        ]),
        seed: Some(42),
        precision: Some(PrecisionDtype::Bfloat16),
        backend_requested: Some(ComputeBackend::PytorchMps),
    };
    let pre_bad = experiment_preflight_impl(&state, &proj.id, &bad_draft, vec![]).expect("preflight");
    assert!(!pre_bad.can_execute);
    assert!(experiment_run_start_impl(&state, &proj.id, bad_draft.clone(), vec![]).is_err());

    // Fix decoder to nadig/replogle -> preflight passes and run starts cleanly!
    bad_draft.decoder_id = Some("nadig/replogle".into());
    let run1 =
        experiment_run_start_impl(&state, &proj.id, bad_draft.clone(), vec![]).expect("start run1");
    assert_eq!(run_list_impl(&state, &proj.id, None).unwrap().len(), 1);
    let forked = run_fork_draft_impl(&state, &proj.id, &run1.id).expect("fork");
    assert_eq!(forked.decoder_id.as_deref(), Some("nadig/replogle"));
    let mut run2_draft = bad_draft;
    run2_draft.params.insert("top_k".into(), json!(100));
    let run2 = experiment_run_start_impl(&state, &proj.id, run2_draft, vec![]).expect("start run2");
    let cmp = run_compare_impl(&state, &proj.id, &run1.id, &run2.id).expect("compare");
    assert!(cmp.param_diffs.iter().any(|d| d.key == "top_k"));
    run_cancel_impl(&state, &proj.id, &run1.id).expect("cancel run1");
    assert_eq!(
        run_get_impl(&state, &proj.id, &run1.id).unwrap().run.status,
        silicokit_core::RunStatus::Cancelled
    );

    // 5. Blinded split commit (rejects overlapping fit/eval, commits disjoint)
    let bad_split = validation_commit_blinded_split_impl(
        &state,
        &proj.id,
        BlindedSplitSpec {
            dataset_revision_id: rev2.id.clone(),
            split_name: "leaky".into(),
            fit_perturbation_ids: vec!["TP53".into()],
            eval_perturbation_ids: vec!["TP53".into()],
            replicate_unit: "well".into(),
            metrics_predeclared: vec!["delta_pearson".into()],
        },
    );
    assert_eq!(bad_split.unwrap_err().code, ErrorCode::PreflightBlocked);

    let good_split = validation_commit_blinded_split_impl(
        &state,
        &proj.id,
        BlindedSplitSpec {
            dataset_revision_id: rev2.id.clone(),
            split_name: "heldout-v1".into(),
            fit_perturbation_ids: vec!["TP53".into()],
            eval_perturbation_ids: vec!["MYC".into()],
            replicate_unit: "well".into(),
            metrics_predeclared: vec!["delta_pearson".into()],
        },
    )
    .expect("commit blinded");
    assert_eq!(good_split.commitment_sha256.len(), 64);

    // 6. Seed a real metric record, run assertions + evidence graph
    {
        let mut store = state.open_project_store_by_id(&proj.id).unwrap();
        store
            .insert_metric_record(&MetricRecord {
                id: new_id("met"),
                schema_version: SCHEMA_VERSION,
                project_id: proj.id.clone(),
                run_id: run2.id.clone(),
                metric_key: "metrics/delta_r".into(),
                display_name: "Delta r".into(),
                value_num: Some(0.64),
                value_json: None,
                is_finite: true,
                unit: "pearson_r".into(),
                formula: "pearsonr".into(),
                library_name: "scipy.stats".into(),
                library_version: "1.14".into(),
                split_id: Some("heldout-v1".into()),
                training_exposure: TrainingExposureStatus::VerifiedDisjointSplit,
                gene_set_label: Some("top50".into()),
                normalization_state: Some("cp10k_log1p".into()),
                denominator_n: 50,
                missing_n: 0,
                replicate_unit: "well".into(),
                uncertainty: None,
                caveats: vec![],
                artifact_id: None,
                created_at: chrono::Utc::now(),
            })
            .unwrap();
    }

    let arev = assertion_upsert_impl(
        &state,
        &proj.id,
        AssertionUpsertRequest {
            assertion_id: Some("asrt_main".into()),
            claim_text: "Delta Pearson r >= 0.50".into(),
            metric_ref: "metrics/delta_r".into(),
            baseline_ref: None,
            criterion_ast: CriterionNode::Gte {
                left: Operand::MetricRef {
                    metric_ref: "metrics/delta_r".into(),
                },
                right: Operand::Constant { value: 0.50 },
            },
            scope: AssertionScope {
                evaluation_split: Some("heldout-v1".into()),
                ..Default::default()
            },
            rationale: "Benchmark floor".into(),
            evaluator_id: None,
        },
    )
    .expect("upsert assertion");
    let aeval = assertion_evaluate_impl(&state, &proj.id, &arev.id).expect("evaluate assertion");
    assert_eq!(aeval.status, AssertionStatus::CriterionMet);
    assert_eq!(assertion_history_impl(&state, &proj.id, "asrt_main").unwrap().len(), 1);
    let graph = evidence_graph_get_impl(&state, &proj.id).expect("evidence graph");
    assert!(!graph.nodes.is_empty());

    // 7. Offline scientific reports: Markdown, XSS-escaped HTML, and valid %PDF-1.4!
    let md_art = report_generate_impl(
        &state,
        &proj.id,
        ReportRequest {
            title: "Validation <script>alert(1)</script>".into(),
            format: "markdown".into(),
            run_ids: vec![run2.id.clone()],
            assertion_ids: None,
            include_plots: None,
            output_relative_path: None,
        },
    )
    .expect("md report");
    assert_eq!(md_art.media_type, "text/markdown");

    let html_art = report_generate_impl(
        &state,
        &proj.id,
        ReportRequest {
            title: "Validation <script>alert(1)</script>".into(),
            format: "html".into(),
            run_ids: vec![run2.id.clone()],
            assertion_ids: None,
            include_plots: None,
            output_relative_path: None,
        },
    )
    .expect("html report");
    let html_body =
        String::from_utf8(state.open_project_store_by_id(&proj.id).unwrap().cas().read_bytes(&html_art.cas_sha256).unwrap()).unwrap();
    assert!(!html_body.contains("<script>alert(1)</script>"));
    assert!(html_body.contains("&lt;script&gt;"));

    let pdf_art = report_generate_impl(
        &state,
        &proj.id,
        ReportRequest {
            title: "Validation Report".into(),
            format: "pdf".into(),
            run_ids: vec![run2.id.clone()],
            assertion_ids: None,
            include_plots: None,
            output_relative_path: None,
        },
    )
    .expect("pdf report");
    let pdf_bytes = state
        .open_project_store_by_id(&proj.id)
        .unwrap()
        .cas()
        .read_bytes(&pdf_art.cas_sha256)
        .unwrap();
    assert!(pdf_bytes.starts_with(b"%PDF-1.4"));
    let pdf_str = String::from_utf8_lossy(&pdf_bytes);
    assert!(pdf_str.contains("xref"));
    assert!(pdf_str.contains("%%EOF"));

    // 8. Sensitivity preview/run/compare, Coverage search, Workflow validate/save, Citation save, Agent session
    let sens_spec = json!({
        "name": "Quick Sensitivity",
        "axes": [{ "name": "top_k", "kind": "parameter", "values": [20, 50] }]
    });
    let sens_prev = sensitivity_preview_impl(&state, &proj.id, sens_spec.clone()).expect("sens preview");
    assert_eq!(sens_prev.total_branches, 2);
    let sens_job = sensitivity_run_impl(&state, &proj.id, sens_spec).expect("sens run");
    let sens_cmp = sensitivity_compare_impl(&state, &proj.id, &sens_job.sensitivity_id).expect("sens cmp");
    assert_eq!(sens_cmp.branches.len(), 2);

    let cov = coverage_search_impl(&state, json!({ "perturbation": "TP53" })).expect("cov search");
    assert!(cov.disclaimer.contains("does NOT establish biological novelty"));

    let wf_draft = WorkflowRevisionDraft {
        workflow_id: None,
        name: "Simple Input DAG".into(),
        description: None,
        nodes: vec![WorkflowNode {
            node_id: "n1".into(),
            kind: WorkflowNodeKind::Input,
            label: "Input".into(),
            adapter_id: None,
            model_revision_id: None,
            compute_target_id: None,
            config: BTreeMap::new(),
            input_ports: vec![],
            output_ports: vec![OutputPort {
                port_id: "out".into(),
                semantic_type: "AnnDataPerturbationMatrix".into(),
            }],
            position: NodePosition { x: 0.0, y: 0.0 },
        }],
        edges: vec![],
    };
    assert!(workflow_validate_impl(&state, &proj.id, wf_draft.clone()).unwrap().valid);
    let saved_wf = workflow_save_impl(&state, &proj.id, wf_draft).expect("save wf");
    assert_eq!(saved_wf.version_num, 1);

    let cit = citation_save_impl(
        &state,
        &proj.id,
        IpcCitationDraft {
            doi: Some("10.1038/s41592-024-02201-0".into()),
            pmid: None,
            arxiv_id: None,
            title: "scPerturb".into(),
            authors: vec!["Peidli S".into()],
            venue: Some("Nature Methods".into()),
            year: Some(2024),
            url: None,
            source_api: CitationSourceApi::Crossref,
            license: Some("CC-BY-4.0".into()),
            notes: None,
            linked_entity_ids: vec![arev.id],
        },
    )
    .expect("save citation");
    assert_eq!(citation_list_impl(&state, &proj.id).unwrap().len(), 1);
    assert_eq!(cit.title, "scPerturb");

    let sess = agent_session_create_impl(
        &state,
        &proj.id,
        CreateAgentSessionRequest {
            provider_id: AgentProviderId::LocalOpenaiCompat,
            model_id: "local-default".into(),
            mode: AgentMode::Plan,
            title: Some("Review Plan".into()),
        },
    )
    .expect("create agent session");
    assert_eq!(sess.mode, AgentMode::Plan);

    // 9. Portable bundle export -> inspect -> import into fresh workspace + duplicate/archive/reindex
    let bundle_file = dir.path().join("desktop-export.silicokit-bundle.tar.gz");
    let exported = bundle_export_impl(
        &state,
        &proj.id,
        IpcBundleExportOptions {
            output_path: bundle_file.to_str().unwrap().into(),
            include_licensed_datasets: true,
            include_weights: false,
        },
    )
    .expect("export bundle");
    let insp = bundle_inspect_impl(&state, &exported.archive_path).expect("inspect bundle");
    assert!(insp.checksums_valid);

    let import_dest = dir.path().join("imported-fresh");
    assert!(bundle_import_impl(&state, &exported.archive_path, import_dest.to_str().unwrap(), false).is_err());
    let imported =
        bundle_import_impl(&state, &exported.archive_path, import_dest.to_str().unwrap(), true)
            .expect("import approved");
    assert_eq!(imported.name, "Desktop Integration Study");

    let dup = project_duplicate_impl(
        &state,
        &proj.id,
        "Duplicated Study",
        dir.path().join("dup-proj").to_str().unwrap(),
    )
    .expect("duplicate");
    assert_eq!(dup.name, "Duplicated Study");

    let archived = project_archive_impl(&state, &proj.id).expect("archive");
    assert!(archived.archived_at.is_some());
    let reopened = project_open_impl(&state, proj_path.to_str().unwrap()).expect("reopen");
    assert_eq!(reopened.id, proj.id);
    let reindexed = project_reindex_impl(&state, &proj.id).expect("reindex");
    assert!(reindexed.records_reindexed > 0);
}

struct MockStaticTransport {
    payloads: BTreeMap<String, Vec<u8>>,
}

impl HttpTransport for MockStaticTransport {
    fn get<'a>(
        &'a self,
        req: HttpRequest,
    ) -> Pin<
        Box<
            dyn std::future::Future<Output = silicokit_installer::Result<HttpResponse>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            if let Some(bytes) = self.payloads.get(&req.url) {
                let start = req.range_start.unwrap_or(0) as usize;
                let slice = if start < bytes.len() {
                    bytes[start..].to_vec()
                } else {
                    Vec::new()
                };
                let status = if req.range_start.is_some() && start < bytes.len() {
                    206
                } else {
                    200
                };
                let stream = futures_util::stream::iter(vec![Ok(slice)]);
                Ok(HttpResponse {
                    status,
                    stream: Box::pin(stream),
                })
            } else {
                let stream = futures_util::stream::iter(Vec::new());
                Ok(HttpResponse {
                    status: 404,
                    stream: Box::pin(stream),
                })
            }
        })
    }
}

fn build_mock_esm2_plan(
    config_bytes: &[u8],
    weights_bytes: &[u8],
) -> (ResolvedInstallPlan, Arc<MockStaticTransport>) {
    use sha2::{Digest, Sha256};
    let config_sha = hex::encode(Sha256::digest(config_bytes));
    let weights_sha = hex::encode(Sha256::digest(weights_bytes));
    let config_url = "https://mock.local/esm2/config.json".to_string();
    let weights_url = "https://mock.local/esm2/model.safetensors".to_string();

    let mut payloads = BTreeMap::new();
    payloads.insert(config_url.clone(), config_bytes.to_vec());
    payloads.insert(weights_url.clone(), weights_bytes.to_vec());

    let total = (config_bytes.len() + weights_bytes.len()) as u64;
    let plan = ResolvedInstallPlan {
        plan_id: "plan_mock_esm2".into(),
        adapter_id: "esm2-t6-8m".into(),
        variant_id: "official-fp32".into(),
        upstream_repo_id: Some("facebook/esm2_t6_8M_UR50D".into()),
        pinned_commit_sha: "c731040fcd8d73dceaa04b0a8e6329b345b0f5df".into(),
        resolved_at: chrono::Utc::now(),
        precision: "float32".into(),
        quantization_label: None,
        license_spdx: "MIT".into(),
        license_url: "https://github.com/facebookresearch/esm/blob/main/LICENSE".into(),
        license_gate: LicenseGate::Open,
        upstream_gated: false,
        files: vec![
            ModelArtifactFile {
                relative_path: "config.json".into(),
                download_url: config_url,
                byte_size: Some(config_bytes.len() as u64),
                sha256: Some(config_sha),
                is_safetensors: false,
                asset_group: "config".into(),
                decoder_name: None,
            },
            ModelArtifactFile {
                relative_path: "model.safetensors".into(),
                download_url: weights_url,
                byte_size: Some(weights_bytes.len() as u64),
                sha256: Some(weights_sha),
                is_safetensors: true,
                asset_group: "weights".into(),
                decoder_name: None,
            },
        ],
        quote: ModelInstallQuote {
            model_name: "ESM-2 (t6 8M UR50D)".into(),
            upstream_revision: "c731040fcd8d73dceaa04b0a8e6329b345b0f5df".into(),
            is_api_only: false,
            size_verified: true,
            total_download_bytes: Some(total),
            cached_bytes: 0,
            partial_bytes: 0,
            runtime_dependency_bytes: None,
            installed_footprint_bytes: Some(total),
            temporary_peak_bytes: Some(total * 2),
            available_disk_bytes: Some(10_000_000_000),
            estimated_peak_memory_min_bytes: Some(250_000_000),
            estimated_peak_memory_max_bytes: Some(650_000_000),
            gated_access_required: false,
            license: "MIT".into(),
        },
        unknown_size_reason: None,
        trust_remote_code: false,
    };
    (plan, Arc::new(MockStaticTransport { payloads }))
}

#[tokio::test]
async fn model_install_pipeline_progresses_all_stages_to_ready_and_updates_catalog() {
    let dir = tempdir().expect("tempdir");
    let state = AppState::new_for_tests(dir.path().join("appdata"), repo_root());
    let (plan, transport) = build_mock_esm2_plan(b"{\"model_type\":\"esm\"}", b"SAFETENSORS_MOCK");

    let events_log: Arc<Mutex<Vec<InstallProgressEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let log_cb = Arc::clone(&events_log);

    let record = execute_install_pipeline(
        InstallPipelineOptions {
            job_id: "dljob_full_ok".into(),
            plan,
            cas: state.model_cas().expect("cas"),
            data_root: state.data_root.clone(),
            repo_root: state.repo_root.clone(),
            accepted_license: true,
            hf_token: None,
            policy: Arc::clone(&state.policy),
            downloader: ModelDownloader::with_transport(transport),
            uv_override: None,
            smoke_python_override: Some(PathBuf::from("/usr/bin/python3")),
            smoke_args_override: Some(vec![
                "-c".into(),
                "import os, pathlib; assert pathlib.Path(os.environ['SILICOKIT_SMOKE_MODEL_DIR'], 'model.safetensors').is_file(); print('ok')".into(),
            ]),
            cancel: InstallCancelToken::new(),
        },
        move |ev| {
            log_cb.lock().unwrap().push(ev);
        },
    )
    .await
    .expect("install pipeline should reach Ready");

    assert_eq!(record.adapter_id, "esm2-t6-8m");
    assert!(record.smoke_test_passed);

    let stages: Vec<InstallStage> = events_log.lock().unwrap().iter().map(|e| e.stage).collect();
    assert!(stages.contains(&InstallStage::Resolve), "missing Resolve: {stages:?}");
    assert!(stages.contains(&InstallStage::Download), "missing Download: {stages:?}");
    assert!(stages.contains(&InstallStage::Verify), "missing Verify: {stages:?}");
    assert!(stages.contains(&InstallStage::Environment), "missing Environment: {stages:?}");
    assert!(stages.contains(&InstallStage::SmokeTest), "missing SmokeTest: {stages:?}");
    assert_eq!(stages.last(), Some(&InstallStage::Ready), "must terminate in Ready: {stages:?}");

    // Regression check: models_list MUST report Ready (not NotInstalled due to ledger key mismatch!)
    let catalog = models_list_impl(&state, None).expect("models_list");
    let esm2 = catalog
        .iter()
        .find(|m| m.manifest.id == "esm2-t6-8m")
        .expect("esm2 in catalog");
    assert_eq!(esm2.revisions[0].install_state, ModelInstallState::Ready);
}

#[tokio::test]
async fn model_install_pipeline_emits_failed_never_hangs_on_error() {
    let dir = tempdir().expect("tempdir");
    let state = AppState::new_for_tests(dir.path().join("appdata"), repo_root());
    let (plan, transport) = build_mock_esm2_plan(b"{}", b"WEIGHTS");

    let events_log: Arc<Mutex<Vec<InstallProgressEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let log_cb = Arc::clone(&events_log);

    let err = execute_install_pipeline(
        InstallPipelineOptions {
            job_id: "dljob_fail".into(),
            plan,
            cas: state.model_cas().expect("cas"),
            data_root: state.data_root.clone(),
            repo_root: state.repo_root.clone(),
            accepted_license: true,
            hf_token: None,
            policy: Arc::clone(&state.policy),
            downloader: ModelDownloader::with_transport(transport),
            uv_override: None,
            smoke_python_override: Some(PathBuf::from("/usr/bin/python3")),
            smoke_args_override: Some(vec![
                "-c".into(),
                "import sys; print('mock smoke failure', file=sys.stderr); sys.exit(1)".into(),
            ]),
            cancel: InstallCancelToken::new(),
        },
        move |ev| {
            log_cb.lock().unwrap().push(ev);
        },
    )
    .await
    .expect_err("failing smoke test must error");

    assert!(err.to_string().contains("mock smoke failure"));

    let captured = events_log.lock().unwrap();
    let last = captured.last().expect("at least one event emitted");
    assert_eq!(last.stage, InstallStage::Failed);
    assert!(
        last.error_message
            .as_deref()
            .unwrap_or("")
            .contains("mock smoke failure"),
        "expected error_message in Failed event: {last:?}"
    );
}

#[tokio::test]
async fn model_install_mid_flight_cancel_aborts_immediately_and_emits_cancelled() {
    let dir = tempdir().expect("tempdir");
    let state = AppState::new_for_tests(dir.path().join("appdata"), repo_root());
    let (plan, transport) = build_mock_esm2_plan(b"{}", b"WEIGHTS");

    let job_id = "dljob_cancel_midflight".to_string();
    let cancel = InstallCancelToken::new();
    state
        .install_cancels
        .write()
        .unwrap()
        .insert(job_id.clone(), cancel.clone());
    state
        .install_jobs
        .write()
        .unwrap()
        .insert(job_id.clone(), "esm2-t6-8m".into());

    let events_log: Arc<Mutex<Vec<InstallProgressEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let log_cb = Arc::clone(&events_log);
    let smoke_started = Arc::new(tokio::sync::Notify::new());
    let smoke_started_cb = Arc::clone(&smoke_started);

    let pipeline_task = tokio::spawn(execute_install_pipeline(
        InstallPipelineOptions {
            job_id: job_id.clone(),
            plan,
            cas: state.model_cas().expect("cas"),
            data_root: state.data_root.clone(),
            repo_root: state.repo_root.clone(),
            accepted_license: true,
            hf_token: None,
            policy: Arc::clone(&state.policy),
            downloader: ModelDownloader::with_transport(transport),
            uv_override: None,
            smoke_python_override: Some(PathBuf::from("/usr/bin/python3")),
            smoke_args_override: Some(vec!["-c".into(), "import time; time.sleep(30)".into()]),
            cancel,
        },
        move |ev| {
            if ev.stage == InstallStage::SmokeTest {
                smoke_started_cb.notify_one();
            }
            log_cb.lock().unwrap().push(ev);
        },
    ));

    // Wait until pipeline enters SmokeTest stage, then invoke live cancel IPC!
    tokio::time::timeout(std::time::Duration::from_secs(5), smoke_started.notified())
        .await
        .expect("pipeline reached smoke_test stage");

    let start_cancel = std::time::Instant::now();
    let cancelled_adapter = model_install_cancel_impl(&state, &job_id).expect("cancel active job");
    assert_eq!(cancelled_adapter, "esm2-t6-8m");

    let res = tokio::time::timeout(std::time::Duration::from_secs(3), pipeline_task)
        .await
        .expect("cancel must abort promptly (not wait 30s!)")
        .expect("task join");
    assert!(matches!(res, Err(InstallerError::Cancelled)));
    assert!(
        start_cancel.elapsed() < std::time::Duration::from_secs(3),
        "cancellation took too long: {:?}",
        start_cancel.elapsed()
    );

    let captured = events_log.lock().unwrap();
    assert_eq!(captured.last().map(|e| e.stage), Some(InstallStage::Cancelled));
}

#[test]
fn example_open_tilde_expansion_esm2_preflight_and_cli_discovery() {
    let dir = tempdir().expect("tempdir");
    let state = AppState::new_for_tests(dir.path().join("appdata"), repo_root());

    // Tilde expansion never leaves a literal `~` path (which fails on macOS read-only `/` cwd).
    let expanded = expand_tilde_path("~/SilicoKitProjects/esm2-ubiquitin-insulin");
    assert!(!expanded.starts_with("~"));
    assert!(expanded.ends_with("SilicoKitProjects/esm2-ubiquitin-insulin"));

    // Open ESM-2 example project (and re-open the same destination cleanly a second time!).
    let ex_dest = dir.path().join("example-esm2");
    let p1 = project_open_example_impl(&state, "esm2-ubiquitin-insulin", ex_dest.to_str().unwrap())
        .expect("open example first time");
    assert!(ex_dest.join("proteins_reference.fasta").is_file());
    let p2 = project_open_example_impl(&state, "esm2-ubiquitin-insulin", ex_dest.to_str().unwrap())
        .expect("re-open existing example cleanly");
    assert_eq!(p1.id, p2.id);

    // Deterministic preflight for ESM-2 example passes with can_execute == true!
    let esm2_draft = ExperimentDraft {
        id: None,
        name: Some("ESM-2 Reference".into()),
        adapter_id: "esm2-t6-8m".into(),
        task_id: "protein_embedding".into(),
        model_revision_id: None,
        decoder_id: None,
        compute_target_id: Some("local-pytorch-mps".into()),
        dataset_revision_id: None,
        params: BTreeMap::from([
            ("pooling".into(), json!("residue_mean")),
            ("length_policy".into(), json!("reject")),
            ("compute_projection".into(), json!("pca")),
            ("feature_namespace".into(), json!("iupac_amino_acid")),
            ("fasta_path".into(), json!("proteins_reference.fasta")),
        ]),
        seed: Some(42),
        precision: Some(PrecisionDtype::Float32),
        backend_requested: Some(ComputeBackend::PytorchMps),
    };
    let report = experiment_preflight_impl(&state, &p1.id, &esm2_draft, vec![]).expect("preflight");
    assert!(report.can_execute, "ESM-2 example preflight should be executable: {report:?}");
    assert_eq!(report.error_count, 0);

    // Also verify draft preflight works even before opening a project (`proj_draft`).
    let draft_report =
        experiment_preflight_impl(&state, "proj_draft", &esm2_draft, vec![]).expect("draft preflight");
    assert!(draft_report.can_execute);

    // Verify Homebrew Codex CLI is discovered by agent_providers_discover_impl when present.
    if Path::new("/opt/homebrew/bin/codex").is_file() {
        let providers = agent_providers_discover_impl(&state).expect("discover providers");
        let codex = providers
            .iter()
            .find(|p| p.provider_id == AgentProviderId::CodexCli)
            .expect("codex provider");
        assert_eq!(codex.cli_binary_found, Some(true));
        assert!(codex.auth_configured);
        assert!(
            codex.status_message.contains("/codex"),
            "expected resolved absolute codex binary path in status_message, got: {}",
            codex.status_message
        );
    }
}

#[test]
fn no_sync_tauri_command_calls_bare_tokio_spawn() {
    // Regression guard: synchronous `#[tauri::command]` handlers execute on the macOS AppKit main
    // thread outside any Tokio reactor, so calling bare `tokio::spawn` inside one panics at runtime.
    // All Tauri commands spawning background tasks MUST use `tauri::async_runtime::spawn` (or be async).
    let commands_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/commands");
    for entry in fs::read_dir(&commands_dir).expect("read commands dir") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let src = fs::read_to_string(&path).expect("read command source");
        let lines: Vec<&str> = src.lines().collect();
        let mut idx = 0usize;
        while idx < lines.len() {
            if lines[idx].trim().starts_with("#[tauri::command") {
                let mut sig_idx = idx + 1;
                while sig_idx < lines.len() && lines[sig_idx].trim().starts_with("#[") {
                    sig_idx += 1;
                }
                if sig_idx < lines.len() {
                    let sig_line = lines[sig_idx].trim();
                    let is_sync_cmd =
                        sig_line.starts_with("pub fn ") || sig_line.starts_with("fn ");
                    if is_sync_cmd {
                        let mut depth = 0i32;
                        let mut saw_brace = false;
                        let mut body_idx = sig_idx;
                        while body_idx < lines.len() {
                            let line = lines[body_idx];
                            if line.contains("tokio::spawn(") {
                                panic!(
                                    "Synchronous #[tauri::command] in {} (line {}) calls bare tokio::spawn — use tauri::async_runtime::spawn instead!",
                                    path.display(),
                                    body_idx + 1
                                );
                            }
                            for ch in line.chars() {
                                if ch == '{' {
                                    depth += 1;
                                    saw_brace = true;
                                } else if ch == '}' {
                                    depth -= 1;
                                }
                            }
                            if saw_brace && depth <= 0 {
                                break;
                            }
                            body_idx += 1;
                        }
                    }
                }
            }
            idx += 1;
        }
    }
}
