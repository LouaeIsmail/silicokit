use chrono::Utc;
use serde_json::{json, Value};
use silicokit_core::citations::{
    add_or_merge_citation, citations_for_entity, link_citation_to_entity, search_citations,
    AgentLiteratureSummary, CitationDraft,
};
use silicokit_core::domain::*;
use silicokit_core::error::CoreError;
use silicokit_core::storage::{sha256_bytes, Migration, ProjectLock};
use silicokit_core::store::{GlobalStore, ProjectStore};
use std::collections::BTreeMap;
use std::fs;
use std::sync::{Arc, Barrier};
use std::thread;
use tempfile::tempdir;

#[test]
fn t01_all_18_entities_crud_serde_and_dual_source_reindex() {
    let dir = tempdir().expect("tempdir");
    let proj_dir = dir.path().join("workspace-alpha");
    let global_dir = dir.path().join("global-store");

    let mut store = ProjectStore::create(
        &proj_dir,
        "CellGemma Validation Study",
        "Primary perturbation validation project",
        vec!["cellgemma".into(), "k562".into()],
    )
    .expect("create project");
    let pid = store.project_id().to_string();

    // Verify canonical snake_case wire format on enums (docs/contracts-spec.md).
    assert_eq!(
        serde_json::to_string(&AssertionStatus::CriterionMet).unwrap(),
        "\"criterion_met\""
    );
    assert_eq!(
        serde_json::to_string(&DataOrigin::ReferenceExample).unwrap(),
        "\"reference_example\""
    );
    assert_eq!(
        serde_json::to_string(&ComputeBackend::MlxQuantizedPleSafe).unwrap(),
        "\"mlx_quantized_ple_safe\""
    );
    assert_eq!(
        serde_json::to_string(&RunOrigin::ManualUi).unwrap(),
        "\"manual_ui\""
    );

    // Global store entities: AdapterManifest, ModelRevision, EnvironmentLock, ComputeTarget, RecentProjects, Settings
    let mut global = GlobalStore::open(&global_dir).expect("open global");
    let adapter = AdapterManifest {
        id: "cellgemma-e4b".into(),
        schema_version: SCHEMA_VERSION,
        display_name: "CellGemma E4B".into(),
        adapter_version: "1.0.0".into(),
        publisher: "Google".into(),
        upstream_repo_url: "https://huggingface.co/google/cellgemma-e4b".into(),
        model_card_url: "https://huggingface.co/google/cellgemma-e4b".into(),
        license_spdx: "Apache-2.0".into(),
        license_url: "https://www.apache.org/licenses/LICENSE-2.0".into(),
        license_gate: LicenseGate::Open,
        usage_restrictions: vec!["research_only".into(), "non_clinical".into()],
        execution_mode: ExecutionMode::LocalWeights,
        trust_level: TrustLevel::BuiltinVerified,
        supported_platforms: vec![SupportedPlatform::MacosArm64],
        supported_backends: vec![ComputeBackend::PytorchMps, ComputeBackend::PytorchCpu],
        tasks: vec![AdapterTaskSchema {
            task_id: "perturbation_prediction".into(),
            display_name: "Perturbation Prediction".into(),
            description: "Two-stage residual + decoder expression prediction".into(),
            input_port_type: "AnnDataPerturbationMatrix".into(),
            output_port_types: vec![
                "ResidualTokenRanking".into(),
                "ContinuousExpressionPrediction".into(),
            ],
            output_units: Some("log1p_cp10k".into()),
            parameters_json_schema: BTreeMap::new(),
            example_params: BTreeMap::new(),
        }],
        limitations: vec!["Research-only; no clinical predictions.".into()],
        validation_status: ValidationStatus::SmokeTested,
    };
    global.upsert_adapter_manifest(&adapter).expect("upsert adapter");
    assert_eq!(
        global.get_adapter_manifest("cellgemma-e4b").unwrap().display_name,
        "CellGemma E4B"
    );

    let env_lock = EnvironmentLock {
        id: new_id("env"),
        schema_version: SCHEMA_VERSION,
        name: "cellgemma-arm64-py312".into(),
        python_version: "3.12.8".into(),
        platform_triple: "aarch64-apple-darwin".into(),
        uv_lock_sha256: sha256_bytes(b"uv.lock-content"),
        lockfile_relative_path: "workers/python/uv.lock".into(),
        venv_path: Some("/Users/dev/Library/Application Support/SilicoKit/envs/abc".into()),
        packages: vec![LockedPackage {
            name: "torch".into(),
            version: "2.6.0".into(),
            license: Some("BSD-3-Clause".into()),
        }],
        created_at: Utc::now(),
    };
    global.upsert_environment_lock(&env_lock).expect("upsert env lock");

    let model_rev = ModelRevision {
        id: new_id("mrev"),
        schema_version: SCHEMA_VERSION,
        adapter_id: adapter.id.clone(),
        variant_id: "official-bf16".into(),
        precision: PrecisionDtype::Bfloat16,
        quantization_label: None,
        upstream_repo_id: "google/cellgemma-e4b".into(),
        upstream_commit_sha: "0123456789abcdef0123456789abcdef01234567".into(),
        resolved_at: Utc::now(),
        files: vec![ModelArtifactFile {
            relative_path: "model.safetensors".into(),
            download_url: "https://huggingface.co/google/cellgemma-e4b/resolve/main/model.safetensors".into(),
            byte_size: Some(1_024),
            sha256: Some(sha256_bytes(b"stub-weights-hash")),
            is_safetensors: true,
            asset_group: ModelAssetGroup::Weights,
            decoder_name: None,
        }],
        optional_assets: vec![],
        total_bytes: Some(1_024),
        runtime_download_bytes: Some(512),
        installed_disk_bytes: Some(1_536),
        temp_peak_disk_bytes: Some(2_048),
        estimated_peak_memory_bytes_by_backend: BTreeMap::from([(
            "pytorch_mps".into(),
            BackendMemoryEstimate {
                min_bytes: 12_000_000_000,
                max_bytes: 18_000_000_000,
                provenance: MemoryProvenance::MeasuredM1Max,
            },
        )]),
        env_lock_id: Some(env_lock.id.clone()),
        install_state: ModelInstallState::Ready,
        smoke_test_run_id: None,
        validation_status: ValidationStatus::SmokeTested,
        installed_at: Some(Utc::now()),
    };
    global.upsert_model_revision(&model_rev).expect("upsert model rev");
    assert_eq!(global.list_model_revisions(Some("cellgemma-e4b")).unwrap().len(), 1);

    let compute = ComputeTarget {
        id: new_id("comp"),
        schema_version: SCHEMA_VERSION,
        name: "Local Apple Silicon".into(),
        kind: ComputeTargetKind::LocalAppleSilicon,
        backend: ComputeBackend::PytorchMps,
        host: None,
        port: None,
        max_concurrent_heavy_jobs: 1,
        available_memory_bytes: Some(64_000_000_000),
        device_label: "Apple M1 Max (64 GB Unified Memory)".into(),
        requires_network: false,
        data_destination_label: "Local device only".into(),
        verified_at: Some(Utc::now()),
    };
    global.upsert_compute_target(&compute).expect("upsert compute");
    assert_eq!(global.list_compute_targets().unwrap().len(), 1);

    // Recent projects + non-secret settings guard
    let proj = store.get_project().unwrap();
    global.record_recent_project(&proj).expect("record recent");
    assert_eq!(global.list_recent_projects(false).unwrap().len(), 1);

    global.set_setting("ui.theme", &json!("dark")).expect("set theme");
    assert_eq!(global.get_setting("ui.theme").unwrap(), Some(json!("dark")));
    // Reject secret keys in SQLite settings_kv!
    let secret_err = global.set_setting("openai_api_key", &json!("sk-forbidden"));
    assert!(matches!(secret_err, Err(CoreError::SecretLeakDetected { .. })));

    // Project entities: Dataset, Artifact (CAS), DatasetRevision, WorkflowRevision, Run,
    // MetricRecord, AssertionRevision, AssertionEvaluation, EvidenceEdge, AgentSession,
    // Approval, ToolInvocation, Citation, AuditEvent.
    let dataset = Dataset {
        id: new_id("ds"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        name: "Synthetic K562 Fixture".into(),
        description: Some("SYNTHETIC_TEST_FIXTURE for T01 persistence".into()),
        source_kind: DatasetSourceKind::SyntheticFixture,
        accession: None,
        license: "MIT".into(),
        redistribution_allowed: true,
        source_url: None,
        citation_doi: None,
        data_origin: DataOrigin::Synthetic,
        organism: Some("Homo sapiens".into()),
        assay: Some("scRNA-seq".into()),
        created_at: Utc::now(),
    };
    store.upsert_dataset(&dataset).expect("upsert dataset");

    let raw_artifact = store
        .store_artifact_bytes(
            None,
            None,
            ArtifactKind::DatasetRaw,
            "text/csv",
            DataOrigin::Synthetic,
            "outputs/raw_fixture.csv",
            b"gene,ctrl,pert\nTP53,1.2,2.4\nMYC,3.1,1.0\n",
            BTreeMap::new(),
        )
        .expect("store raw artifact");

    let ds_rev = DatasetRevision {
        id: new_id("drev"),
        schema_version: SCHEMA_VERSION,
        dataset_id: dataset.id.clone(),
        parent_revision_id: None,
        version_num: 1,
        format: DatasetFormat::Csv,
        artifact_id: raw_artifact.id.clone(),
        row_count: 2,
        col_count: 3,
        is_sparse: false,
        feature_namespace: Some(FeatureNamespace::HgncSymbol),
        normalization_state: NormalizationState::Cp10kLog1p,
        replicate_unit: Some(ReplicateUnit::Well),
        transform_recipe: vec![],
        missing_fraction: Some(0.0),
        metadata_summary: BTreeMap::new(),
        checksum_sha256: raw_artifact.cas_sha256.clone(),
        created_at: Utc::now(),
    };
    store.insert_dataset_revision(&ds_rev).expect("insert ds rev");

    let wf = WorkflowRevision {
        id: new_id("wrev"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        workflow_id: new_id("wf"),
        version_num: 1,
        parent_revision_id: None,
        name: "Reference Perturbation DAG".into(),
        description: None,
        nodes: vec![WorkflowNode {
            node_id: "n_input".into(),
            kind: WorkflowNodeKind::Input,
            label: "Input Matrix".into(),
            adapter_id: None,
            model_revision_id: None,
            compute_target_id: None,
            config: BTreeMap::new(),
            input_ports: vec![],
            output_ports: vec![OutputPort {
                port_id: "matrix".into(),
                semantic_type: "AnnDataPerturbationMatrix".into(),
            }],
            position: NodePosition { x: 0.0, y: 0.0 },
        }],
        edges: vec![],
        canonical_hash: sha256_bytes(b"wf-v1"),
        created_at: Utc::now(),
    };
    store.insert_workflow_revision(&wf).expect("insert workflow");

    let run = Run {
        id: new_id("run"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        workflow_revision_id: Some(wf.id.clone()),
        node_id: Some("n_infer".into()),
        parent_run_id: None,
        adapter_id: adapter.id.clone(),
        model_revision_id: Some(model_rev.id.clone()),
        decoder_id: Some("nadig/replogle".into()),
        env_lock_id: Some(env_lock.id.clone()),
        compute_target_id: compute.id.clone(),
        task_id: "perturbation_prediction".into(),
        origin_kind: RunOrigin::ManualUi,
        agent_session_id: None,
        status: RunStatus::Running,
        params: BTreeMap::from([("seed".into(), json!(42))]),
        seed: Some(42),
        is_stochastic: false,
        precision: PrecisionDtype::Bfloat16,
        backend_requested: ComputeBackend::PytorchMps,
        backend_actual: Some(ComputeBackend::PytorchMps),
        backend_fallback_reason: None,
        cache_key: sha256_bytes(b"run-cache-key-1"),
        cache_hit_from_run_id: None,
        input_digests: BTreeMap::from([("dataset".into(), ds_rev.checksum_sha256.clone())]),
        output_digests: BTreeMap::new(),
        dependency_versions: BTreeMap::from([("torch".into(), "2.6.0".into())]),
        device_info: DeviceInfo {
            os: "macos".into(),
            arch: "aarch64".into(),
            cpu: "Apple M1 Max".into(),
            unified_memory_bytes: Some(64_000_000_000),
        },
        timings_ms: RunTimingsMs {
            total: Some(1200),
            ..Default::default()
        },
        resource_usage: ResourceUsage {
            peak_rss_bytes: Some(2_000_000_000),
            ..Default::default()
        },
        preflight_overrides: vec![],
        exit_code: Some(0),
        stderr_excerpt: None,
        error: None,
        started_at: Some(Utc::now()),
        finished_at: None,
        immutable_sealed_at: None,
    };
    store.upsert_run(&run).expect("insert run");
    let sealed = store.seal_run(&run.id, RunStatus::Completed).expect("seal run");
    assert!(sealed.immutable_sealed_at.is_some());

    // Sealed run cannot be directly mutated!
    let mut tampered_run = sealed.clone();
    tampered_run.exit_code = Some(99);
    assert!(matches!(
        store.upsert_run(&tampered_run),
        Err(CoreError::ImmutableRecord { .. })
    ));

    // Post-completion annotation goes cleanly to append-only audit_events.
    let audit = AuditEvent {
        id: new_id("aud"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        entity_kind: "run".into(),
        entity_id: run.id.clone(),
        event_type: "researcher_note".into(),
        actor: "researcher".into(),
        detail: BTreeMap::from([("note".into(), Value::String("Verified parity".into()))]),
        created_at: Utc::now(),
    };
    store.append_audit_event(&audit).expect("append audit");

    let metric = MetricRecord {
        id: new_id("met"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        run_id: run.id.clone(),
        metric_key: "metrics/delta_pearson_top50_deg".into(),
        display_name: "Delta Pearson r (Top-50 DEGs)".into(),
        value_num: Some(0.62),
        value_json: None,
        is_finite: true,
        unit: "pearson_r".into(),
        formula: "pearsonr(delta_pred, delta_obs)".into(),
        library_name: "scipy.stats".into(),
        library_version: "1.14.1".into(),
        split_id: Some("heldout-v1".into()),
        training_exposure: TrainingExposureStatus::VerifiedDisjointSplit,
        gene_set_label: Some("top50_deg".into()),
        normalization_state: Some("cp10k_log1p".into()),
        denominator_n: 50,
        missing_n: 0,
        replicate_unit: "well".into(),
        uncertainty: None,
        caveats: vec![],
        artifact_id: None,
        created_at: Utc::now(),
    };
    store.insert_metric_record(&metric).expect("insert metric");

    let assertion_rev = AssertionRevision {
        id: new_id("arev"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        assertion_id: "assert-delta-r".into(),
        version_num: 1,
        parent_revision_id: None,
        claim_text: "Delta Pearson r exceeds 0.50 on held-out split".into(),
        metric_ref: metric.metric_key.clone(),
        baseline_ref: None,
        criterion_ast: CriterionNode::Gte {
            left: Operand::MetricRef {
                metric_ref: metric.metric_key.clone(),
            },
            right: Operand::Constant { value: 0.50 },
        },
        scope: AssertionScope {
            evaluation_split: Some("heldout-v1".into()),
            aggregation: Some("per_condition_mean".into()),
            gene_set: Some("top50_deg".into()),
            min_denominator_n: Some(20),
        },
        rationale: "Minimum research threshold".into(),
        evaluator_id: None,
        metric_implementation: Some("scipy.stats.pearsonr".into()),
        metric_version: Some("1.14.1".into()),
        parameters: BTreeMap::new(),
        input_artifact_ids: vec![raw_artifact.id.clone()],
        caveats: vec![],
        created_at: Utc::now(),
    };
    store
        .insert_assertion_revision(&assertion_rev)
        .expect("insert assertion rev");

    let eval = AssertionEvaluation {
        id: new_id("aeval"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        assertion_revision_id: assertion_rev.id.clone(),
        run_id: Some(run.id.clone()),
        status: AssertionStatus::CriterionMet,
        observed_value: Some(json!(0.62)),
        baseline_value: None,
        computed_delta: None,
        caveats: vec![silicokit_core::MANDATORY_ASSERTION_CAVEAT.into()],
        dependency_digests: BTreeMap::from([("run".into(), run.cache_key.clone())]),
        evaluated_at: Utc::now(),
        stale_since: None,
        stale_reason: None,
    };
    store
        .insert_assertion_evaluation(&eval)
        .expect("insert assertion eval");

    let edge = EvidenceEdge {
        id: new_id("edge"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        source_kind: EvidenceSourceKind::Run,
        source_id: run.id.clone(),
        target_kind: EvidenceTargetKind::AssertionEvaluation,
        target_id: eval.id.clone(),
        edge_type: EvidenceEdgeType::EvaluatedBy,
        metadata: None,
        created_at: Utc::now(),
    };
    store.insert_evidence_edge(&edge).expect("insert edge");

    let session = AgentSession {
        id: new_id("sess"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        provider_id: AgentProviderId::AnthropicApi,
        transport_kind: TransportKind::DirectHttpSse,
        model_id: "claude-sonnet-4".into(),
        mode: AgentMode::Plan,
        title: "Validation Plan".into(),
        external_thread_id: None,
        status: AgentSessionStatus::Idle,
        capabilities: AgentCapabilities {
            tools: true,
            vision: true,
            streaming: true,
            resume: false,
            reasoning_config: true,
            context_window_tokens: Some(200_000),
        },
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };
    store.upsert_agent_session(&session).expect("upsert session");

    let approval = Approval {
        id: new_id("appr"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        subject_kind: ApprovalSubjectKind::ToolInvocation,
        subject_id: "tinv_1".into(),
        action_kind: "experiment_run_start".into(),
        risk_level: RiskLevel::HeavyCompute,
        payload_preview: BTreeMap::from([("adapter_id".into(), json!("cellgemma-e4b"))]),
        decision: ApprovalDecision::Approved,
        justification: Some("Approved local validation run".into()),
        decided_by: "user".into(),
        created_at: Utc::now(),
        decided_at: Some(Utc::now()),
        expires_at: None,
    };
    store.upsert_approval(&approval).expect("upsert approval");

    let tool_inv = ToolInvocation {
        id: new_id("tinv"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        session_id: session.id.clone(),
        tool_name: "experiment_run_start".into(),
        server_id: "silicokit_core".into(),
        risk_level: RiskLevel::HeavyCompute,
        args_redacted: BTreeMap::from([("adapter_id".into(), json!("cellgemma-e4b"))]),
        approval_id: Some(approval.id.clone()),
        status: ToolInvocationStatus::Completed,
        result_summary: Some(BTreeMap::from([("run_id".into(), json!(run.id))])),
        artifact_refs: vec![raw_artifact.id.clone()],
        started_at: Utc::now(),
        finished_at: Some(Utc::now()),
    };
    store.upsert_tool_invocation(&tool_inv).expect("upsert tool inv");

    // Literature citation deduplication (M14)
    let c1 = add_or_merge_citation(
        &mut store,
        CitationDraft {
            doi: Some("https://doi.org/10.1038/S41592-024-02201-0".into()),
            pmid: Some("PMID:38500001".into()),
            arxiv_id: None,
            title: "scPerturb: harmonized single-cell perturbation data".into(),
            authors: vec!["Peidli S".into()],
            venue: Some("Nature Methods".into()),
            year: Some(2024),
            url: Some("https://doi.org/10.1038/s41592-024-02201-0".into()),
            source_api: CitationSourceApi::Crossref,
            retrieved_at: None,
            license: Some("CC-BY-4.0".into()),
            local_artifact_id: None,
            notes: Some("Benchmark reference".into()),
            linked_entity_ids: vec![assertion_rev.id.clone()],
        },
    )
    .expect("add citation 1");

    // Duplicate DOI with different casing/prefix merges into the same citation record.
    let c1_merged = add_or_merge_citation(
        &mut store,
        CitationDraft {
            doi: Some("doi:10.1038/s41592-024-02201-0".into()),
            pmid: None,
            arxiv_id: None,
            title: "scPerturb: harmonized single-cell perturbation data".into(),
            authors: vec!["Peidli S".into()],
            venue: None,
            year: None,
            url: None,
            source_api: CitationSourceApi::Pubmed,
            retrieved_at: None,
            license: None,
            local_artifact_id: None,
            notes: Some("Merged notes".into()),
            linked_entity_ids: vec!["n_input".into()],
        },
    )
    .expect("merge duplicate citation");
    assert_eq!(c1.id, c1_merged.id);
    assert_eq!(store.list_citations().unwrap().len(), 1);
    assert_eq!(c1_merged.linked_entity_ids.len(), 2);

    let linked_node = link_citation_to_entity(&mut store, &c1.id, &wf.id).expect("link entity");
    assert!(linked_node.linked_entity_ids.contains(&wf.id));
    assert_eq!(citations_for_entity(&store, &wf.id).unwrap().len(), 1);
    assert_eq!(search_citations(&store, "scperturb").unwrap().len(), 1);

    let agent_summary = AgentLiteratureSummary::new(
        session.id.clone(),
        "claude-sonnet-4",
        vec![c1.id.clone()],
        "Summary of scPerturb benchmark.",
    );
    assert!(!agent_summary.is_primary_literature);

    // UI layout state & notes persistence across restart
    let layout = UiLayoutState {
        open_tabs: vec!["experiment".into(), "evidence".into()],
        active_tab: Some("evidence".into()),
        sidebar_collapsed: false,
        inspector_width_px: 380,
        scroll_positions: BTreeMap::from([("evidence".into(), 120.5)]),
        selections: BTreeMap::from([("run".into(), run.id.clone())]),
        updated_at: None,
    };
    store.save_ui_layout(&layout).expect("save layout");
    store
        .save_note("methods-draft", "Methods Notes", "## Protocol\nHeld-out split.")
        .expect("save note");

    // Simulate catastrophic SQLite loss: delete project.sqlite + WAL + SHM completely!
    let db_path = store.db_path().to_path_buf();
    drop(store);
    let _ = fs::remove_file(&db_path);
    let _ = fs::remove_file(db_path.with_extension("sqlite-wal"));
    let _ = fs::remove_file(db_path.with_extension("sqlite-shm"));
    assert!(!db_path.exists());

    // Reopen workspace: automatically rebuilds SQLite index cleanly from `.silicokit/records/`!
    let reopened = ProjectStore::open(&proj_dir).expect("reopen with auto-reindex");
    assert_eq!(reopened.get_project().unwrap().name, "CellGemma Validation Study");
    assert_eq!(reopened.list_datasets().unwrap().len(), 1);
    assert_eq!(reopened.list_dataset_revisions(&dataset.id).unwrap().len(), 1);
    assert_eq!(reopened.list_workflow_revisions().unwrap().len(), 1);
    assert_eq!(reopened.list_runs().unwrap().len(), 1);
    assert_eq!(reopened.list_artifacts().unwrap().len(), 1);
    assert_eq!(reopened.list_all_metrics().unwrap().len(), 1);
    assert_eq!(reopened.list_all_assertion_revisions().unwrap().len(), 1);
    assert_eq!(reopened.list_all_assertion_evaluations().unwrap().len(), 1);
    assert_eq!(reopened.list_evidence_edges().unwrap().len(), 1);
    assert_eq!(reopened.list_agent_sessions().unwrap().len(), 1);
    assert_eq!(reopened.list_approvals().unwrap().len(), 1);
    assert_eq!(reopened.list_tool_invocations_for_session(&session.id).unwrap().len(), 1);
    assert_eq!(reopened.list_citations().unwrap().len(), 1);
    assert_eq!(reopened.list_audit_events("run", &run.id).unwrap().len(), 1);
    assert_eq!(
        reopened.load_ui_layout().unwrap().unwrap().active_tab.as_deref(),
        Some("evidence")
    );
    assert_eq!(reopened.list_notes().unwrap().len(), 1);
}

#[test]
fn t01_workspace_duplicate_archive_migrations_gc_and_concurrent_flock() {
    let dir = tempdir().expect("tempdir");
    let proj_dir = dir.path().join("orig");
    let dup_dir = dir.path().join("duplicated");

    let mut store = ProjectStore::create(&proj_dir, "Original", "desc", vec!["tag1".into()])
        .expect("create");

    // Store one referenced artifact and one orphan CAS blob, then verify GC preview & execution.
    let art = store
        .store_artifact_bytes(
            None,
            None,
            ArtifactKind::ReportMarkdown,
            "text/markdown",
            DataOrigin::Computed,
            "outputs/summary.md",
            b"# Summary\n",
            BTreeMap::new(),
        )
        .expect("store artifact");
    let orphan = store
        .cas()
        .put_bytes(b"orphaned-blob-content", None)
        .expect("put orphan");

    let preview = store.gc_preview().expect("gc preview");
    assert_eq!(preview.referenced_blobs, 1);
    assert_eq!(preview.unreferenced_blobs.len(), 1);
    assert_eq!(preview.unreferenced_blobs[0].sha256, orphan.sha256);

    let gc_report = store.gc_execute().expect("gc execute");
    assert_eq!(gc_report.deleted_blobs, 1);
    assert!(store.cas().contains(&art.cas_sha256));
    assert!(!store.cas().contains(&orphan.sha256));

    // Duplicate & Archive
    let dup = store.duplicate("Branched Copy", &dup_dir).expect("duplicate");
    assert_eq!(dup.get_project().unwrap().name, "Branched Copy");
    assert_eq!(dup.list_artifacts().unwrap().len(), 1);

    let archived = store.archive_project().expect("archive");
    assert!(archived.archived_at.is_some());

    // Pre-migration automatic backup test
    let mig_report = store
        .run_additional_migrations(&[Migration {
            version: 2,
            name: "add_custom_index",
            sql: "CREATE INDEX IF NOT EXISTS idx_runs_task ON runs(task_id);",
        }])
        .expect("run v2 migration");
    assert_eq!(mig_report.previous_version, 1);
    assert_eq!(mig_report.current_version, 2);
    assert!(mig_report.backup_path.as_ref().is_some_and(|p| p.exists()));

    // Multi-threaded concurrent flock serialization test (app + CLI simultaneous writes)
    let barrier = Arc::new(Barrier::new(4));
    let mut handles = Vec::new();
    for i in 0..4 {
        let b = Arc::clone(&barrier);
        let p = proj_dir.clone();
        handles.push(thread::spawn(move || {
            b.wait();
            let mut s = ProjectStore::open(&p).expect("open concurrently");
            s.save_note(&format!("worker-{i}"), format!("Note {i}"), "Concurrent write")
                .expect("write note");
            let ds = Dataset {
                id: new_id("ds"),
                schema_version: SCHEMA_VERSION,
                project_id: s.project_id().to_string(),
                name: format!("Concurrent DS {i}"),
                description: None,
                source_kind: DatasetSourceKind::SyntheticFixture,
                accession: None,
                license: "MIT".into(),
                redistribution_allowed: true,
                source_url: None,
                citation_doi: None,
                data_origin: DataOrigin::Synthetic,
                organism: None,
                assay: None,
                created_at: Utc::now(),
            };
            s.upsert_dataset(&ds).expect("concurrent dataset write");
        }));
    }
    for h in handles {
        h.join().expect("thread join");
    }
    assert_eq!(store.list_notes().unwrap().len(), 4);
    assert_eq!(store.list_datasets().unwrap().len(), 4);
    // Also verify non-blocking lock contention explicitly on the lock file.
    let _exclusive = ProjectLock::try_acquire_exclusive(store.lock_path()).expect("lock");
    assert!(matches!(
        ProjectLock::try_acquire_exclusive(store.lock_path()),
        Err(CoreError::LockContention { .. })
    ));
}

#[test]
fn t01_parent_upsert_and_archive_never_cascade_delete_children() {
    let dir = tempdir().expect("tempdir");
    let mut store = ProjectStore::create(
        dir.path(),
        "Cascade Safety Study",
        "Verify ON CONFLICT DO UPDATE preserves child entities",
        vec!["v1".into()],
    )
    .expect("create");
    let pid = store.project_id().to_string();

    let ds = Dataset {
        id: new_id("ds"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        name: "Fixture DS".into(),
        description: None,
        source_kind: DatasetSourceKind::SyntheticFixture,
        accession: None,
        license: "MIT".into(),
        redistribution_allowed: true,
        source_url: None,
        citation_doi: None,
        data_origin: DataOrigin::Synthetic,
        organism: Some("Homo sapiens".into()),
        assay: Some("scRNA-seq".into()),
        created_at: Utc::now(),
    };
    store.upsert_dataset(&ds).expect("upsert ds");
    let art = store
        .store_artifact_bytes(
            None,
            None,
            ArtifactKind::DatasetRaw,
            "text/csv",
            DataOrigin::Synthetic,
            "outputs/ds.csv",
            b"a,b\n1,2\n",
            BTreeMap::new(),
        )
        .expect("store art");
    let rev = DatasetRevision {
        id: new_id("drev"),
        schema_version: SCHEMA_VERSION,
        dataset_id: ds.id.clone(),
        parent_revision_id: None,
        version_num: 1,
        format: DatasetFormat::Csv,
        artifact_id: art.id.clone(),
        row_count: 1,
        col_count: 2,
        is_sparse: false,
        feature_namespace: Some(FeatureNamespace::HgncSymbol),
        normalization_state: NormalizationState::RawCounts,
        replicate_unit: None,
        transform_recipe: vec![],
        missing_fraction: Some(0.0),
        metadata_summary: BTreeMap::new(),
        checksum_sha256: art.cas_sha256.clone(),
        created_at: Utc::now(),
    };
    store.insert_dataset_revision(&rev).expect("insert rev");

    // Updating project metadata, archiving project, and upserting dataset MUST preserve all children!
    store
        .update_project(Some("Renamed Study".into()), None, Some(vec!["v2".into()]), None)
        .expect("update project");
    store.archive_project().expect("archive project");
    let mut ds_updated = ds.clone();
    ds_updated.name = "Renamed DS".into();
    store.upsert_dataset(&ds_updated).expect("upsert updated ds");

    assert_eq!(store.list_datasets().unwrap().len(), 1);
    assert_eq!(store.list_datasets().unwrap()[0].name, "Renamed DS");
    assert_eq!(store.list_dataset_revisions(&ds.id).unwrap().len(), 1);
    assert_eq!(store.list_artifacts().unwrap().len(), 1);
}
