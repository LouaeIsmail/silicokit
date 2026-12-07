use chrono::Utc;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::json;
use silicokit_core::bundle::{
    export_project_bundle, import_project_bundle, inspect_bundle, BundleExportOptions,
    BundleImportLimits, BundleImportOptions, BundleModelReference, SecretExportPolicy,
};
use silicokit_core::coverage::{
    prefill_compatible_experiment_draft, CoverageCatalogSource, CoverageEntry, CoverageIndex,
    CoverageMatchStatus, CoverageQuery, MANDATORY_COVERAGE_DISCLAIMER,
};
use silicokit_core::domain::*;
use silicokit_core::error::CoreError;
use silicokit_core::storage::sha256_bytes;
use silicokit_core::store::ProjectStore;
use silicokit_core::workflow::{
    compute_workflow_canonical_hash, diff_workflow_revisions, select_subgraph,
    validate_workflow_dag, NodeCheckpointState, WorkflowCheckpoint,
};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::Path;
use tar::{Builder, EntryType, Header};
use tempfile::tempdir;

#[test]
fn t08_coverage_index_exact_partial_no_match_unknown_disclaimer_and_draft_prefill() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("coverage.sqlite");
    let mut index = CoverageIndex::open(&db_path).expect("open coverage index");
    assert!(index.fts5_enabled());

    let source = CoverageCatalogSource {
        source_id: "scperturb_v1_4".into(),
        name: "scPerturb Harmonized Catalog".into(),
        source_url: "https://scperturb.org/".into(),
        revision: "rev-2026-01-sha9f21".into(),
        license: "CC-BY-4.0".into(),
        refreshed_at: Utc::now(),
        record_count: 0,
    };

    let entries = vec![
        CoverageEntry {
            id: "cov_k562_tp53".into(),
            source_id: "scperturb_v1_4".into(),
            source_revision: "rev-2026-01-sha9f21".into(),
            accession: "GSE264667".into(),
            cell_context: "K562".into(),
            perturbation: "TP53".into(),
            perturbation_modality: "crispr_genetic".into(),
            assay: "Perturb-seq scRNA-seq".into(),
            organism: "Homo sapiens".into(),
            dose: None,
            timepoint: Some("7d".into()),
            cell_count: Some(1240),
            license: "CC-BY-4.0".into(),
            publication_doi: Some("10.1016/j.cell.2022.05.013".into()),
            publication_title: Some("Mapping information-rich genotype-phenotype landscapes".into()),
            source_url: Some("https://scperturb.org/".into()),
            metadata: BTreeMap::new(),
        },
        CoverageEntry {
            id: "cov_mouse_atac".into(),
            source_id: "scperturb_v1_4".into(),
            source_revision: "rev-2026-01-sha9f21".into(),
            accession: "GSE999999".into(),
            cell_context: "mESC".into(),
            perturbation: "Sox2".into(),
            perturbation_modality: "crispr_genetic".into(),
            assay: "scATAC-seq".into(),
            organism: "Mus musculus".into(),
            dose: None,
            timepoint: Some("48h".into()),
            cell_count: Some(800),
            license: "CC-BY-4.0".into(),
            publication_doi: None,
            publication_title: Some("Mouse chromatin accessibility perturbation".into()),
            source_url: None,
            metadata: BTreeMap::new(),
        },
    ];

    let saved_src = index
        .upsert_catalog_snapshot(source, &entries)
        .expect("upsert snapshot");
    assert_eq!(saved_src.record_count, 2);

    // 1. Exact match
    let exact = index
        .search(&CoverageQuery {
            cell_context: Some("K562".into()),
            perturbation: Some("TP53".into()),
            assay: Some("Perturb-seq scRNA-seq".into()),
            timepoint: Some("7d".into()),
            ..Default::default()
        })
        .expect("exact search");
    assert_eq!(exact.overall_status, CoverageMatchStatus::MeasuredExact);
    assert_eq!(exact.hits.len(), 1);
    assert_eq!(exact.disclaimer, MANDATORY_COVERAGE_DISCLAIMER);

    // 2. Partial match (same perturbation TP53, different cell line A549)
    let partial = index
        .search(&CoverageQuery {
            cell_context: Some("A549".into()),
            perturbation: Some("TP53".into()),
            ..Default::default()
        })
        .expect("partial search");
    assert_eq!(partial.overall_status, CoverageMatchStatus::MeasuredPartial);
    assert_eq!(partial.hits.len(), 1);
    assert!(!partial.hits[0].mismatches.is_empty());

    // 3. No indexed match (with explicit non-novelty disclaimer!)
    let none = index
        .search(&CoverageQuery {
            cell_context: Some("HeLa".into()),
            perturbation: Some("UNINDEXED_GENE_XYZ".into()),
            ..Default::default()
        })
        .expect("no match");
    assert_eq!(none.overall_status, CoverageMatchStatus::NoIndexedMatch);
    assert!(none.hits.is_empty());
    assert!(none.disclaimer.contains("does NOT establish biological novelty"));

    // 4. Unknown query (unmapped/empty identifier)
    let unk = index
        .search(&CoverageQuery {
            perturbation: Some("unknown".into()),
            ..Default::default()
        })
        .expect("unknown");
    assert_eq!(unk.overall_status, CoverageMatchStatus::Unknown);

    // 5. FTS5 free-text search
    let fts = index
        .search(&CoverageQuery {
            free_text: Some("genotype".into()),
            ..Default::default()
        })
        .expect("fts");
    assert_eq!(fts.hits.len(), 1);
    assert_eq!(fts.hits[0].entry.accession, "GSE264667");

    // 6. Compatible manual experiment draft prefill
    let compat_draft = prefill_compatible_experiment_draft(&entries[0]);
    assert!(compat_draft.compatible);
    assert_eq!(compat_draft.adapter_id.as_deref(), Some("cellgemma-e4b"));
    assert_eq!(compat_draft.decoder_id.as_deref(), Some("nadig/replogle"));

    // Mouse scATAC entry must NOT pretend to be CellGemma-compatible!
    let incompat_draft = prefill_compatible_experiment_draft(&entries[1]);
    assert!(!incompat_draft.compatible);
    assert!(incompat_draft.adapter_id.is_none());
}

fn build_sample_workflow(project_id: &str) -> WorkflowRevision {
    let mut rev = WorkflowRevision {
        id: new_id("wrev"),
        schema_version: SCHEMA_VERSION,
        project_id: project_id.into(),
        workflow_id: "wf_main".into(),
        version_num: 1,
        parent_revision_id: None,
        name: "Perturbation Pipeline".into(),
        description: None,
        nodes: vec![
            WorkflowNode {
                node_id: "input".into(),
                kind: WorkflowNodeKind::Input,
                label: "K562 Controls".into(),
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
            },
            WorkflowNode {
                node_id: "infer".into(),
                kind: WorkflowNodeKind::AdapterInference,
                label: "CellGemma Inference".into(),
                adapter_id: Some("cellgemma-e4b".into()),
                model_revision_id: Some("mrev_1".into()),
                compute_target_id: Some("local".into()),
                config: BTreeMap::from([("decoder_id".into(), json!("nadig/replogle"))]),
                input_ports: vec![InputPort {
                    port_id: "controls".into(),
                    semantic_type: "AnnDataPerturbationMatrix".into(),
                    required: true,
                }],
                output_ports: vec![OutputPort {
                    port_id: "expr".into(),
                    semantic_type: "ContinuousExpressionPrediction".into(),
                }],
                position: NodePosition { x: 200.0, y: 0.0 },
            },
            WorkflowNode {
                node_id: "eval".into(),
                kind: WorkflowNodeKind::Evaluation,
                label: "Delta Evaluation".into(),
                adapter_id: None,
                model_revision_id: None,
                compute_target_id: None,
                config: BTreeMap::new(),
                input_ports: vec![InputPort {
                    port_id: "pred".into(),
                    semantic_type: "ContinuousExpressionPrediction".into(),
                    required: true,
                }],
                output_ports: vec![OutputPort {
                    port_id: "report".into(),
                    semantic_type: "EvaluationReport".into(),
                }],
                position: NodePosition { x: 400.0, y: 0.0 },
            },
        ],
        edges: vec![
            WorkflowEdge {
                edge_id: "e1".into(),
                source_node_id: "input".into(),
                source_port_id: "matrix".into(),
                target_node_id: "infer".into(),
                target_port_id: "controls".into(),
            },
            WorkflowEdge {
                edge_id: "e2".into(),
                source_node_id: "infer".into(),
                source_port_id: "expr".into(),
                target_node_id: "eval".into(),
                target_port_id: "pred".into(),
            },
        ],
        canonical_hash: String::new(),
        created_at: Utc::now(),
    };
    rev.canonical_hash = compute_workflow_canonical_hash(&rev);
    rev
}

#[test]
fn t09_workflow_dag_validation_cycles_ports_subgraph_checkpoint_and_diff() {
    let wf = build_sample_workflow("proj_1");
    let report = validate_workflow_dag(&wf).expect("validate valid dag");
    assert!(report.valid);
    assert_eq!(report.topological_order, vec!["input", "infer", "eval"]);

    // Subgraph selection for `infer` only includes `input` + `infer` (not `eval`).
    let sub = select_subgraph(&wf, &["infer".into()]).expect("subgraph");
    assert_eq!(sub.execution_order, vec!["input", "infer"]);

    // Checkpoint & resume
    let mut ckpt = WorkflowCheckpoint::initialize(wf.id.clone(), report.topological_order.clone());
    ckpt.record_node_state(
        "input",
        NodeCheckpointState::Completed,
        Some("run_1".into()),
        vec!["art_1".into()],
        None,
    );
    ckpt.record_node_state(
        "infer",
        NodeCheckpointState::Cached,
        Some("run_2".into()),
        vec!["art_2".into()],
        None,
    );
    assert_eq!(ckpt.remaining_nodes_for_resume(), vec!["eval"]);

    // Branch & config diff detects downstream impacted nodes
    let mut wf_v2 = wf.clone();
    wf_v2.id = new_id("wrev");
    wf_v2.version_num = 2;
    wf_v2.nodes[1]
        .config
        .insert("decoder_id".into(), json!("norman"));
    let diff = diff_workflow_revisions(&wf, &wf_v2);
    assert_eq!(diff.changed_nodes.len(), 1);
    assert_eq!(diff.downstream_impacted_nodes, vec!["eval", "infer"]);

    // Incompatible semantic port connection rejected!
    let mut bad_ports = wf.clone();
    bad_ports.nodes[0].output_ports[0].semantic_type = "EmbeddingMatrix".into();
    let bad_report = validate_workflow_dag(&bad_ports).expect("report issues");
    assert!(!bad_report.valid);
    assert!(bad_report
        .issues
        .iter()
        .any(|i| i.code == "INCOMPATIBLE_PORT_TYPES"));

    // Cycle rejected with GraphCycle!
    let mut cyclic = wf.clone();
    cyclic.edges.push(WorkflowEdge {
        edge_id: "e_cycle".into(),
        source_node_id: "eval".into(),
        source_port_id: "report".into(),
        target_node_id: "input".into(),
        target_port_id: "nonexistent".into(),
    });
    assert!(matches!(
        validate_workflow_dag(&cyclic),
        Err(CoreError::GraphCycle(_))
    ));
}

#[test]
fn t09_portable_bundle_roundtrip_secret_stripping_licensing_and_security() {
    let dir = tempdir().expect("tempdir");
    let src_proj = dir.path().join("src-proj");
    let bundle_path = dir.path().join("transfer.silicokit-bundle.tar.gz");
    let fresh_dest = dir.path().join("fresh-workspace");

    let mut store = ProjectStore::create(
        &src_proj,
        "Transferable Study",
        "Portable bundle test",
        vec!["w5".into()],
    )
    .expect("create src");
    let pid = store.project_id().to_string();

    // Add a licensed dataset (redistributable) and a restricted dataset (NOT redistributable).
    let ds_open = Dataset {
        id: new_id("ds"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        name: "Open Licensed Fixture".into(),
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
    store.upsert_dataset(&ds_open).unwrap();
    let drev_open_id = new_id("drev");
    let art_open = store
        .store_artifact_bytes(
            None,
            Some(drev_open_id.clone()),
            ArtifactKind::DatasetRaw,
            "text/csv",
            DataOrigin::Synthetic,
            "outputs/open.csv",
            b"gene,val\nTP53,1.5\n",
            BTreeMap::new(),
        )
        .unwrap();
    store
        .insert_dataset_revision(&DatasetRevision {
            id: drev_open_id,
            schema_version: SCHEMA_VERSION,
            dataset_id: ds_open.id.clone(),
            parent_revision_id: None,
            version_num: 1,
            format: DatasetFormat::Csv,
            artifact_id: art_open.id.clone(),
            row_count: 1,
            col_count: 2,
            is_sparse: false,
            feature_namespace: Some(FeatureNamespace::HgncSymbol),
            normalization_state: NormalizationState::Cp10kLog1p,
            replicate_unit: Some(ReplicateUnit::Well),
            transform_recipe: vec![],
            missing_fraction: Some(0.0),
            metadata_summary: BTreeMap::new(),
            checksum_sha256: art_open.cas_sha256.clone(),
            created_at: Utc::now(),
        })
        .unwrap();

    let ds_restricted = Dataset {
        id: new_id("ds"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        name: "Restricted Cohort".into(),
        description: None,
        source_kind: DatasetSourceKind::LocalImport,
        accession: None,
        license: "Restricted-No-Redistribution".into(),
        redistribution_allowed: false,
        source_url: None,
        citation_doi: None,
        data_origin: DataOrigin::Measured,
        organism: Some("Homo sapiens".into()),
        assay: Some("scRNA-seq".into()),
        created_at: Utc::now(),
    };
    store.upsert_dataset(&ds_restricted).unwrap();
    let drev_rest_id = new_id("drev");
    let art_rest = store
        .store_artifact_bytes(
            None,
            Some(drev_rest_id.clone()),
            ArtifactKind::DatasetRaw,
            "text/csv",
            DataOrigin::Measured,
            "outputs/restricted.csv",
            b"private_patient_data\n",
            BTreeMap::new(),
        )
        .unwrap();
    store
        .insert_dataset_revision(&DatasetRevision {
            id: drev_rest_id,
            schema_version: SCHEMA_VERSION,
            dataset_id: ds_restricted.id.clone(),
            parent_revision_id: None,
            version_num: 1,
            format: DatasetFormat::Csv,
            artifact_id: art_rest.id.clone(),
            row_count: 1,
            col_count: 1,
            is_sparse: false,
            feature_namespace: None,
            normalization_state: NormalizationState::RawCounts,
            replicate_unit: None,
            transform_recipe: vec![],
            missing_fraction: Some(0.0),
            metadata_summary: BTreeMap::new(),
            checksum_sha256: art_rest.cas_sha256.clone(),
            created_at: Utc::now(),
        })
        .unwrap();

    // Plant synthetic secret tokens inside a note to test BOTH RejectOnMatch and RedactAndStrip!
    store
        .save_note(
            "scratch-debug",
            "Debug Note",
            "Accidental leak: hf_TestTokenSecret12345678 and sk-ant-SecretKey9999999999 and MY_CUSTOM_SECRET_999",
        )
        .unwrap();

    let model_ref = BundleModelReference {
        model_revision_id: "mrev_cg".into(),
        adapter_id: "cellgemma-e4b".into(),
        variant_id: "official-bf16".into(),
        upstream_repo_id: "google/cellgemma-e4b".into(),
        upstream_commit_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        precision: "bfloat16".into(),
        quantization_label: None,
        file_digests: BTreeMap::new(),
    };
    let env_lock = EnvironmentLock {
        id: "env_1".into(),
        schema_version: SCHEMA_VERSION,
        name: "py312".into(),
        python_version: "3.12.8".into(),
        platform_triple: "aarch64-apple-darwin".into(),
        uv_lock_sha256: sha256_bytes(b"lock"),
        lockfile_relative_path: "uv.lock".into(),
        venv_path: Some("/Users/secretuser/Library/SilicoKit/venv".into()),
        packages: vec![],
        created_at: Utc::now(),
    };

    // 1. Strict RejectOnMatch aborts export on secret leak!
    let strict_err = export_project_bundle(
        &store,
        &bundle_path,
        &BundleExportOptions {
            include_licensed_data: true,
            model_references: vec![model_ref.clone()],
            environment_locks: vec![env_lock.clone()],
            secret_policy: SecretExportPolicy::RejectOnMatch,
            extra_secrets: vec!["MY_CUSTOM_SECRET_999".into()],
        },
    );
    assert!(matches!(strict_err, Err(CoreError::SecretLeakDetected { .. })));

    // 2. RedactAndStrip strips all secrets, local venv_path, root_path, weights, and restricted dataset!
    let exported = export_project_bundle(
        &store,
        &bundle_path,
        &BundleExportOptions {
            include_licensed_data: true,
            model_references: vec![model_ref],
            environment_locks: vec![env_lock],
            secret_policy: SecretExportPolicy::RedactAndStrip,
            extra_secrets: vec!["MY_CUSTOM_SECRET_999".into()],
        },
    )
    .expect("export redacted bundle");
    assert!(!exported.manifest.includes_model_weights);
    assert!(exported.manifest.secrets_stripped_count >= 3);
    assert!(exported.manifest.environment_locks[0].venv_path.is_none());

    // Inspect verifies checksums cleanly.
    let inspection =
        inspect_bundle(&bundle_path, BundleImportLimits::default()).expect("inspect");
    assert!(inspection.checksums_valid);

    // Import without trust approval MUST be rejected without writing to fresh_dest!
    let untrusted = import_project_bundle(
        &bundle_path,
        &fresh_dest,
        &BundleImportOptions {
            trust_approved: false,
            limits: BundleImportLimits::default(),
        },
    );
    assert!(matches!(untrusted, Err(CoreError::Validation(_))));
    assert!(!fresh_dest.exists());

    // Approved import into fresh workspace succeeds and rebuilds SQLite cleanly.
    let imported = import_project_bundle(
        &bundle_path,
        &fresh_dest,
        &BundleImportOptions {
            trust_approved: true,
            limits: BundleImportLimits::default(),
        },
    )
    .expect("import approved");
    assert_eq!(imported.project.name, "Transferable Study");
    assert!(imported.project.root_path.ends_with("fresh-workspace"));

    let imported_store = ProjectStore::open(&fresh_dest).expect("open imported");
    // Open licensed dataset CAS blob present; restricted dataset CAS blob excluded!
    assert!(imported_store.cas().contains(&art_open.cas_sha256));
    assert!(!imported_store.cas().contains(&art_rest.cas_sha256));

    // Verify ZERO secrets survived into imported workspace!
    let note_text = fs::read_to_string(fresh_dest.join("notes/scratch-debug.md")).unwrap();
    assert!(!note_text.contains("hf_TestTokenSecret12345678"));
    assert!(!note_text.contains("sk-ant-SecretKey9999999999"));
    assert!(!note_text.contains("MY_CUSTOM_SECRET_999"));
    assert!(note_text.contains("[REDACTED_SECRET]"));
}

fn write_crafted_tar_gz(path: &Path, entries: Vec<(&str, EntryType, &[u8], Option<&str>)>) {
    let f = File::create(path).unwrap();
    let gz = GzEncoder::new(f, Compression::best());
    let mut builder = Builder::new(gz);
    for (name, etype, data, link_target) in entries {
        let mut h = Header::new_gnu();
        h.set_entry_type(etype);
        h.set_mode(0o755);
        h.set_size(data.len() as u64);
        if let Some(target) = link_target {
            h.set_link_name(target).unwrap();
        }
        // Write raw path bytes into header directly for traversal tests.
        let name_bytes = name.as_bytes();
        let header_mut = h.as_gnu_mut().unwrap();
        let copy_len = name_bytes.len().min(header_mut.name.len());
        header_mut.name[..copy_len].copy_from_slice(&name_bytes[..copy_len]);
        h.set_cksum();
        builder.append(&h, data).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap();
}

#[test]
fn t09_hardened_bundle_import_blocks_traversal_symlinks_bombs_and_bad_checksums() {
    let dir = tempdir().expect("tempdir");

    // 1. Path traversal (`../../escape.txt`)
    let traversal_archive = dir.path().join("traversal.tar.gz");
    write_crafted_tar_gz(
        &traversal_archive,
        vec![("../../escape.txt", EntryType::Regular, b"pwned", None)],
    );
    let err = inspect_bundle(&traversal_archive, BundleImportLimits::default());
    assert!(matches!(err, Err(CoreError::ArchiveUnsafe(_))));

    // 2. Symlink entry rejected
    let symlink_archive = dir.path().join("symlink.tar.gz");
    write_crafted_tar_gz(
        &symlink_archive,
        vec![("notes/link.md", EntryType::Symlink, b"", Some("/etc/passwd"))],
    );
    let err = inspect_bundle(&symlink_archive, BundleImportLimits::default());
    assert!(matches!(err, Err(CoreError::ArchiveUnsafe(_))));

    // 3. Compression bomb rejected (2 MiB of zeros compresses > 500:1)
    let bomb_archive = dir.path().join("bomb.tar.gz");
    let zeros = vec![0u8; 2 * 1024 * 1024];
    write_crafted_tar_gz(
        &bomb_archive,
        vec![("payload.bin", EntryType::Regular, &zeros, None)],
    );
    let err = inspect_bundle(&bomb_archive, BundleImportLimits::default());
    assert!(matches!(err, Err(CoreError::ArchiveUnsafe(_))));

    // 4. Tampered checksum rejected with ChecksumMismatch
    let tampered_archive = dir.path().join("tampered.tar.gz");
    let fake_manifest = json!({
        "schema_version": 1,
        "bundle_format": "silicokit-bundle.tar.gz",
        "silicokit_version": "0.1.0",
        "project_id": "proj_1",
        "project_name": "Tampered",
        "created_at": Utc::now(),
        "includes_licensed_data": false,
        "includes_model_weights": false,
        "model_references": [],
        "environment_locks": [],
        "included_files": ["bundle_manifest.json"],
        "total_uncompressed_bytes": 10,
        "secrets_stripped_count": 0
    });
    let manifest_bytes = serde_json::to_vec(&fake_manifest).unwrap();
    let wrong_sha = sha256_bytes(b"different-content");
    let checksums = format!("{wrong_sha}  bundle_manifest.json\n");
    write_crafted_tar_gz(
        &tampered_archive,
        vec![
            ("bundle_manifest.json", EntryType::Regular, &manifest_bytes, None),
            ("checksums.sha256", EntryType::Regular, checksums.as_bytes(), None),
        ],
    );
    let err = inspect_bundle(&tampered_archive, BundleImportLimits::default());
    assert!(matches!(err, Err(CoreError::ChecksumMismatch { .. })));
}
