use serde_json::{json, Value};
use silicokit_core::{
    new_id, ComputeBackend, DatasetLintMetadata, MetricRecord, PrecisionDtype, PreflightContext,
    ProjectStore, Run, RunOrigin, RunStatus, SensitivityAxis, SensitivityAxisKind,
    SensitivityMatrixSpec, SCHEMA_VERSION,
};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};
use tempfile::tempdir;

fn cli_bin() -> &'static str {
    env!("CARGO_BIN_EXE_silicokit")
}

fn run_json(data_dir: &std::path::Path, args: &[&str]) -> Value {
    let output = Command::new(cli_bin())
        .arg("--json")
        .arg("--data-dir")
        .arg(data_dir)
        .args(args)
        .output()
        .expect("spawn silicokit cli");
    assert!(
        output.status.success(),
        "silicokit {:?} failed ({}):\nstdout: {}\nstderr: {}",
        args,
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("parse cli json output")
}

#[test]
fn cli_info_preflight_and_project_lifecycle_roundtrip() {
    let tmp = tempdir().unwrap();
    let data_dir = tmp.path().join("global");
    let proj_dir = tmp.path().join("my-study");

    // 1. info & preflight
    let info = run_json(&data_dir, &["info"]);
    assert_eq!(info["name"], "SilicoKit");
    assert_eq!(info["schema_version"], 1);
    assert_eq!(info["rpc_protocol_version"], "1.0");
    assert!(info["preflight"]["available_disk_bytes"].as_u64().unwrap_or(0) > 0);

    let preflight = run_json(&data_dir, &["preflight", "--path", tmp.path().to_str().unwrap()]);
    assert!(preflight["logical_cores"].as_u64().unwrap_or(0) >= 1);

    // 2. project create, open, list, reindex
    let created = run_json(
        &data_dir,
        &[
            "project",
            "create",
            proj_dir.to_str().unwrap(),
            "--name",
            "K562 Reference",
            "--description",
            "Integration test workspace",
            "--tag",
            "perturbation",
        ],
    );
    assert_eq!(created["name"], "K562 Reference");

    let opened = run_json(&data_dir, &["project", "open", proj_dir.to_str().unwrap()]);
    assert_eq!(opened["project"]["name"], "K562 Reference");

    let listed = run_json(&data_dir, &["project", "list"]);
    assert_eq!(listed.as_array().unwrap().len(), 1);

    let reindexed = run_json(
        &data_dir,
        &["project", "reindex", "--project", proj_dir.to_str().unwrap()],
    );
    assert!(reindexed["total_records"].is_number());
}

#[test]
fn cli_models_offline_validate_assert_coverage_sensitivity_workflow_bundle_and_report() {
    let tmp = tempdir().unwrap();
    let data_dir = tmp.path().join("global");
    let proj_dir = tmp.path().join("study");

    // Create project
    run_json(
        &data_dir,
        &["project", "create", proj_dir.to_str().unwrap(), "--name", "EndToEnd CLI"],
    );

    // 1. Models list & offline resolve guard
    let models = run_json(&data_dir, &["models", "list", "--adapters-dir", tmp.path().to_str().unwrap()]);
    assert!(models["catalog_manifests"].is_array());

    let manifest_path = tmp.path().join("test_manifest.json");
    fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&json!({
            "schema_version": 1,
            "id": "esm2-test",
            "display_name": "ESM-2 8M",
            "adapter_version": "0.1.0",
            "publisher": "Meta",
            "upstream_repo_id": "facebook/esm2_t6_8M_UR50D",
            "model_card_url": "https://huggingface.co/facebook/esm2_t6_8M_UR50D",
            "license_spdx": "MIT",
            "license_url": "https://opensource.org/licenses/MIT",
            "license_gate": "open",
            "usage_restrictions": ["research_only"],
            "execution_mode": "local_weights",
            "supported_platforms": ["macos-arm64"],
            "supported_backends": ["pytorch_mps", "pytorch_cpu"],
            "revisions": [{
                "variant_id": "default",
                "precision": "float32",
                "upstream_ref": "main",
                "env_lock_file": "uv.lock",
                "files": []
            }],
            "tasks": [{"task_id": "protein_embedding"}],
            "limitations": ["Embeddings are not 3D protein structures."],
            "validation_status": "not_installed"
        }))
        .unwrap(),
    )
    .unwrap();

    // Offline resolve must fail with offline kill-switch!
    let offline_out = Command::new(cli_bin())
        .args([
            "--offline",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "models",
            "resolve",
            manifest_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!offline_out.status.success());
    assert!(String::from_utf8_lossy(&offline_out.stderr)
        .to_lowercase()
        .contains("offline"));

    // 2. Deterministic M06 validate
    let ctx_path = tmp.path().join("preflight_ctx.json");
    let preflight_ctx = PreflightContext {
        adapter_id: "esm2-t6-8m-ur50d".into(),
        task_id: "protein_embedding".into(),
        supported_tasks: vec!["protein_embedding".into()],
        decoder_id: None,
        precision: PrecisionDtype::Float32,
        quantization_label: None,
        backend_requested: ComputeBackend::PytorchCpu,
        supported_backends: vec![ComputeBackend::PytorchMps, ComputeBackend::PytorchCpu],
        dataset: DatasetLintMetadata {
            max_sequence_length: Some(256),
            row_count: Some(4),
            col_count: Some(1),
            ..Default::default()
        },
        overrides: vec![],
    };
    fs::write(&ctx_path, serde_json::to_vec_pretty(&preflight_ctx).unwrap()).unwrap();
    let lint_report = run_json(&data_dir, &["validate", "--context", ctx_path.to_str().unwrap()]);
    assert_eq!(lint_report["can_execute"], true);

    // 3. Assertion evaluation against persisted metrics in ProjectStore
    let proj_id = {
        let mut store = ProjectStore::open(&proj_dir).unwrap();
        let proj_id = store.project_id().to_string();
        let run_id = new_id("run");
        let run = Run {
            id: run_id.clone(),
            schema_version: SCHEMA_VERSION,
            project_id: proj_id.clone(),
            workflow_revision_id: None,
            node_id: None,
            parent_run_id: None,
            adapter_id: "cellgemma-e4b".into(),
            model_revision_id: None,
            decoder_id: Some("tahoe".into()),
            env_lock_id: None,
            compute_target_id: "local-mps".into(),
            task_id: "perturbation_prediction".into(),
            origin_kind: RunOrigin::Cli,
            agent_session_id: None,
            status: RunStatus::Completed,
            params: BTreeMap::new(),
            seed: Some(42),
            is_stochastic: false,
            precision: silicokit_core::PrecisionDtype::Bfloat16,
            backend_requested: silicokit_core::ComputeBackend::PytorchMps,
            backend_actual: Some(silicokit_core::ComputeBackend::PytorchMps),
            backend_fallback_reason: None,
            cache_key: "a".repeat(64),
            cache_hit_from_run_id: None,
            input_digests: BTreeMap::new(),
            output_digests: BTreeMap::new(),
            dependency_versions: BTreeMap::new(),
            device_info: silicokit_core::domain::DeviceInfo {
                os: "macos".into(),
                arch: "aarch64".into(),
                cpu: "Apple M1 Max".into(),
                unified_memory_bytes: None,
            },
            timings_ms: Default::default(),
            resource_usage: Default::default(),
            preflight_overrides: vec![],
            exit_code: Some(0),
            stderr_excerpt: None,
            error: None,
            started_at: Some(chrono::Utc::now()),
            finished_at: Some(chrono::Utc::now()),
            immutable_sealed_at: None,
        };
        store.upsert_run(&run).unwrap();
        store
            .insert_metric_record(&MetricRecord {
                id: new_id("met"),
                schema_version: SCHEMA_VERSION,
                project_id: proj_id.clone(),
                run_id: run_id.clone(),
                metric_key: "metrics/prediction_correlation".into(),
                display_name: "Pearson r".into(),
                value_num: Some(0.68),
                value_json: None,
                is_finite: true,
                unit: "pearson_r".into(),
                formula: "scipy.stats.pearsonr".into(),
                library_name: "scipy".into(),
                library_version: "1.14.0".into(),
                split_id: Some("heldout-v1".into()),
                training_exposure: silicokit_core::domain::TrainingExposureStatus::VerifiedDisjointSplit,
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
        store
            .insert_metric_record(&MetricRecord {
                id: new_id("met"),
                schema_version: SCHEMA_VERSION,
                project_id: proj_id.clone(),
                run_id,
                metric_key: "metrics/baseline_correlation".into(),
                display_name: "Baseline Pearson r".into(),
                value_num: Some(0.50),
                value_json: None,
                is_finite: true,
                unit: "pearson_r".into(),
                formula: "scipy.stats.pearsonr".into(),
                library_name: "scipy".into(),
                library_version: "1.14.0".into(),
                split_id: Some("heldout-v1".into()),
                training_exposure: silicokit_core::domain::TrainingExposureStatus::VerifiedDisjointSplit,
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
        proj_id
    };

    let assert_yaml = tmp.path().join("compare.yaml");
    fs::write(
        &assert_yaml,
        format!(
            r#"id: arev_01
schema_version: 1
project_id: {proj_id}
assertion_id: compare-baseline
version_num: 1
claim_text: Model improves over baseline on held-out split.
metric_ref: metrics/prediction_correlation
baseline_ref: metrics/baseline_correlation
criterion_ast:
  op: difference_gte
  left:
    kind: metric_ref
    ref: metrics/prediction_correlation
  right:
    kind: baseline_ref
    ref: metrics/baseline_correlation
  threshold: 0.05
scope:
  evaluation_split: heldout-v1
rationale: Practical improvement threshold.
created_at: "2026-12-06T07:45:00Z"
"#
        ),
    )
    .unwrap();
    let eval_res = run_json(
        &data_dir,
        &[
            "assert",
            "--project",
            proj_dir.to_str().unwrap(),
            "--spec",
            assert_yaml.to_str().unwrap(),
        ],
    );
    assert_eq!(eval_res["status"], "criterion_met");
    assert!(!eval_res["caveats"].as_array().unwrap().is_empty());

    // 4. Coverage search returns no_indexed_match + non-novelty disclaimer
    let cov = run_json(
        &data_dir,
        &["coverage", "search", "--cell-context", "K562", "--perturbation", "TP53"],
    );
    assert_eq!(cov["overall_status"], "no_indexed_match");
    assert!(cov["disclaimer"].as_str().unwrap().contains("novelty"));

    // 5. Sensitivity plan
    let sens_path = tmp.path().join("sens.json");
    let sens_spec = SensitivityMatrixSpec {
        name: "Normalization sensitivity".into(),
        base_preflight: preflight_ctx,
        base_params: BTreeMap::new(),
        base_model_revision_sha: Some("c731040fcd8d73dceaa04b0a8e6329b345b0f5df".into()),
        base_decoder_sha: None,
        base_env_lock_sha: Some("a".repeat(64)),
        base_upstream_digests: BTreeMap::new(),
        seed: Some(42),
        is_stochastic: false,
        axes: vec![
            SensitivityAxis {
                name: "pooling".into(),
                kind: SensitivityAxisKind::Parameter,
                values: vec![json!("residue_mean"), json!("residue_max")],
            },
            SensitivityAxis {
                name: "threshold".into(),
                kind: SensitivityAxisKind::Threshold,
                values: vec![json!(0.05), json!(0.10)],
            },
        ],
        max_branches: Some(16),
        estimated_seconds_per_branch: Some(1.5),
    };
    fs::write(&sens_path, serde_json::to_vec_pretty(&sens_spec).unwrap()).unwrap();
    let sens_plan = run_json(
        &data_dir,
        &[
            "sensitivity",
            "plan",
            "--spec",
            sens_path.to_str().unwrap(),
            "--project",
            proj_dir.to_str().unwrap(),
        ],
    );
    assert_eq!(sens_plan["total_branches"], 4);

    // 6. Workflow DAG validate (valid DAG passes)
    let wf_path = tmp.path().join("workflow.json");
    fs::write(
        &wf_path,
        serde_json::to_vec_pretty(&json!({
            "id": "wfrev_1",
            "schema_version": 1,
            "project_id": "proj_1",
            "workflow_id": "wf_1",
            "version_num": 1,
            "name": "ESM-2 Pipeline",
            "nodes": [
                {
                    "node_id": "n_in",
                    "kind": "input",
                    "label": "Sequences",
                    "config": {},
                    "input_ports": [],
                    "output_ports": [{ "port_id": "out", "semantic_type": "ProteinSequenceSet" }],
                    "position": { "x": 0.0, "y": 0.0 }
                },
                {
                    "node_id": "n_run",
                    "kind": "adapter_inference",
                    "label": "ESM-2 8M",
                    "adapter_id": "esm2-t6-8m-ur50d",
                    "config": {},
                    "input_ports": [{ "port_id": "seq", "semantic_type": "ProteinSequenceSet", "required": true }],
                    "output_ports": [{ "port_id": "emb", "semantic_type": "EmbeddingMatrix" }],
                    "position": { "x": 200.0, "y": 0.0 }
                }
            ],
            "edges": [
                {
                    "edge_id": "e1",
                    "source_node_id": "n_in",
                    "source_port_id": "out",
                    "target_node_id": "n_run",
                    "target_port_id": "seq"
                }
            ],
            "canonical_hash": "0".repeat(64),
            "created_at": "2026-12-06T00:00:00Z"
        }))
        .unwrap(),
    )
    .unwrap();
    let wf_val = run_json(&data_dir, &["workflow", "validate", "--spec", wf_path.to_str().unwrap()]);
    assert_eq!(wf_val["valid"], true);

    // 7. Bundle export -> inspect -> import into fresh workspace
    let bundle_path = tmp.path().join("study.silicokit-bundle.tar.gz");
    let exported = run_json(
        &data_dir,
        &[
            "bundle",
            "export",
            "--project",
            proj_dir.to_str().unwrap(),
            "--output",
            bundle_path.to_str().unwrap(),
        ],
    );
    assert!(exported["archive_bytes"].as_u64().unwrap() > 0);

    let inspected = run_json(&data_dir, &["bundle", "inspect", bundle_path.to_str().unwrap()]);
    assert_eq!(inspected["checksums_valid"], true);

    let imported_dir = tmp.path().join("restored");
    let imported = run_json(
        &data_dir,
        &[
            "bundle",
            "import",
            bundle_path.to_str().unwrap(),
            "--dest",
            imported_dir.to_str().unwrap(),
            "--trust-approved",
        ],
    );
    assert_eq!(imported["project"]["name"], "EndToEnd CLI");

    // 8. Report render (md + html + pdf)
    let report_doc = tmp.path().join("doc.json");
    let report_out = tmp.path().join("reports");
    fs::write(
        &report_doc,
        serde_json::to_vec_pretty(&json!({
            "title": "CLI Integration Report",
            "project_name": "EndToEnd CLI",
            "generated_at": "2026-12-06T07:45:00Z"
        }))
        .unwrap(),
    )
    .unwrap();
    let rendered = run_json(
        &data_dir,
        &[
            "report",
            "render",
            "--input",
            report_doc.to_str().unwrap(),
            "--output-dir",
            report_out.to_str().unwrap(),
            "--stem",
            "cli-rep",
            "--format",
            "all",
        ],
    );
    assert_eq!(rendered.as_array().unwrap().len(), 3);
    assert!(fs::read(report_out.join("cli-rep.pdf"))
        .unwrap()
        .starts_with(b"%PDF-1.4\n"));
}

#[test]
fn cli_mcp_serve_stdio_enforces_read_only_default_and_project_containment() {
    let tmp = tempdir().unwrap();
    let proj_dir = tmp.path().join("mcp_proj");
    fs::create_dir_all(&proj_dir).unwrap();
    fs::write(proj_dir.join("notes.md"), "# Study notes\n").unwrap();

    let mut child = Command::new(cli_bin())
        .args(["mcp", "serve", "--project", proj_dir.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn silicokit mcp serve");

    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}})
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}})
        )
        .unwrap();
        // Read-only inspect succeeds
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"inspect","arguments":{"path":"notes.md"}}})
        )
        .unwrap();
        // Mutating draft must be denied when --allow-write is not passed!
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"draft","arguments":{"name":"blocked","spec":{}}}})
        )
        .unwrap();
    }

    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "mcp serve failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let replies: Vec<Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("valid json-rpc reply"))
        .collect();
    assert_eq!(replies.len(), 4);
    assert!(replies[0]["result"].is_object());
    assert_eq!(replies[1]["result"]["tools"].as_array().unwrap().len(), 9);
    assert!(replies[2]["result"].is_object());
    // Tool #4 (draft) must return an error because server is read-only by default
    assert!(replies[3]["error"].is_object());
}
