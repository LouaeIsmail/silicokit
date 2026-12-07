use chrono::Utc;
use serde_json::json;
use silicokit_core::assertions::{
    evaluate_assertion, parse_assertion_yaml, validate_criterion_ast, EvaluationContext,
    MANDATORY_ASSERTION_CAVEAT,
};
use silicokit_core::domain::*;
use silicokit_core::error::CoreError;
use silicokit_core::evidence::{
    compute_canonical_cache_key, propagate_stale_downstream, reevaluate_assertion_threshold_only,
    CanonicalCacheKeyInput,
};
use silicokit_core::linter::{
    run_preflight, DatasetLintMetadata, LintSeverity, PerturbationModality, PreflightContext,
};
use silicokit_core::sensitivity::{
    aggregate_sensitivity_results, plan_sensitivity_matrix, BranchExecutionState, BranchPlanStatus,
    SensitivityAxis, SensitivityAxisKind, SensitivityBranchOutcome, SensitivityMatrixSpec,
    StabilityClassification,
};
use silicokit_core::storage::sha256_bytes;
use silicokit_core::store::ProjectStore;
use std::collections::{BTreeMap, HashMap};
use tempfile::tempdir;

fn valid_cellgemma_preflight() -> PreflightContext {
    PreflightContext {
        adapter_id: "cellgemma-e4b".into(),
        task_id: "perturbation_prediction".into(),
        supported_tasks: vec!["perturbation_prediction".into()],
        decoder_id: Some("nadig/replogle".into()),
        precision: PrecisionDtype::Bfloat16,
        quantization_label: None,
        backend_requested: ComputeBackend::PytorchMps,
        supported_backends: vec![ComputeBackend::PytorchMps, ComputeBackend::PytorchCpu],
        dataset: DatasetLintMetadata {
            organism: Some("Homo sapiens".into()),
            assay: Some("Perturb-seq scRNA-seq".into()),
            cell_context: Some("K562".into()),
            perturbation_modality: Some(PerturbationModality::CrisprGenetic),
            feature_namespace: Some(FeatureNamespace::HgncSymbol),
            identifier_version: Some("HGNC-2025-01".into()),
            units: Some("log1p_cp10k".into()),
            normalization_state: NormalizationState::Cp10kLog1p,
            requested_normalization_op: None,
            comparison_normalization_state: Some(NormalizationState::Cp10kLog1p),
            has_matched_controls: Some(true),
            replicate_unit: Some(ReplicateUnit::Well),
            replicate_count: Some(6),
            missing_fraction: Some(0.01),
            row_count: Some(500),
            col_count: Some(19264),
            feature_vocab_overlap: Some(0.98),
            max_sequence_length: None,
            explicit_length_policy: None,
            train_perturbation_ids: Some(vec!["GENE_A".into(), "GENE_B".into()]),
            test_perturbation_ids: Some(vec!["GENE_C".into(), "GENE_D".into()]),
            train_cell_barcodes: Some(vec!["BC1".into(), "BC2".into()]),
            test_cell_barcodes: Some(vec!["BC3".into(), "BC4".into()]),
            confounder_columns_checked: true,
            detected_confounder_flags: vec![],
        },
        overrides: vec![],
    }
}

#[test]
fn t06_m06_linter_blocks_errors_allows_justified_warning_override_and_preserves_unknown() {
    // 1. Clean context passes with zero errors/warnings/unknowns.
    let clean = valid_cellgemma_preflight();
    let report = run_preflight(&clean);
    assert!(report.can_execute);
    assert_eq!(report.error_count, 0);
    assert_eq!(report.warning_count, 0);
    assert_eq!(report.unknown_count, 0);

    // 2. Decoder mismatch (tahoe drug decoder on CRISPRi) -> Error (cannot be overridden!).
    let mut bad_dec = clean.clone();
    bad_dec.decoder_id = Some("tahoe".into());
    bad_dec.overrides.push(PreflightOverride {
        rule_id: "M06-003".into(),
        justification: "Attempting to override an error must still fail".into(),
        approved_at: Utc::now(),
    });
    let dec_report = run_preflight(&bad_dec);
    assert!(!dec_report.can_execute);
    assert!(dec_report
        .findings
        .iter()
        .any(|f| f.rule_id == "M06-003" && f.severity == LintSeverity::Error));

    // 3. Leakage (train/test overlap), double normalization, unsafe quantization, wrong species -> Errors.
    let mut multi_err = clean.clone();
    multi_err.dataset.organism = Some("Mus musculus".into());
    multi_err.dataset.requested_normalization_op = Some("log1p".into());
    multi_err.dataset.test_perturbation_ids = Some(vec!["GENE_A".into(), "GENE_Z".into()]);
    multi_err.quantization_label = Some("naive-4bit".into());
    let multi_report = run_preflight(&multi_err);
    assert!(!multi_report.can_execute);
    assert!(multi_report.error_count >= 4);

    // 4. ESM-2 > 1022 residue sequence blocked unless explicit length policy chosen.
    let esm_ctx = PreflightContext {
        adapter_id: "esm2-t6-8m-ur50d".into(),
        task_id: "protein_embedding".into(),
        supported_tasks: vec!["protein_embedding".into()],
        decoder_id: None,
        precision: PrecisionDtype::Float32,
        quantization_label: None,
        backend_requested: ComputeBackend::PytorchMps,
        supported_backends: vec![ComputeBackend::PytorchMps, ComputeBackend::PytorchCpu],
        dataset: DatasetLintMetadata {
            feature_namespace: Some(FeatureNamespace::IupacAminoAcid),
            normalization_state: NormalizationState::NotApplicable,
            missing_fraction: Some(0.0),
            row_count: Some(4),
            col_count: Some(1),
            max_sequence_length: Some(1500),
            explicit_length_policy: None,
            confounder_columns_checked: true,
            ..Default::default()
        },
        overrides: vec![],
    };
    let esm_report = run_preflight(&esm_ctx);
    assert!(!esm_report.can_execute);
    assert!(esm_report
        .findings
        .iter()
        .any(|f| f.rule_id == "M06-011b" && f.severity == LintSeverity::Error));

    // 5. Warnings (pseudoreplication + elevated missingness) block without justification, pass with justification.
    let mut warn_ctx = clean.clone();
    warn_ctx.dataset.replicate_unit = Some(ReplicateUnit::CellOnlyPseudoreplicate);
    warn_ctx.dataset.missing_fraction = Some(0.12);
    let warn_blocked = run_preflight(&warn_ctx);
    assert!(!warn_blocked.can_execute);
    assert_eq!(warn_blocked.error_count, 0);
    assert_eq!(warn_blocked.unacknowledged_warning_ids.len(), 2);

    // Empty justification is NOT accepted.
    warn_ctx.overrides = vec![
        PreflightOverride {
            rule_id: "M06-007".into(),
            justification: "   ".into(),
            approved_at: Utc::now(),
        },
        PreflightOverride {
            rule_id: "M06-008".into(),
            justification: "Descriptive analysis only; missing genes filtered downstream.".into(),
            approved_at: Utc::now(),
        },
    ];
    assert!(!run_preflight(&warn_ctx).can_execute);

    warn_ctx.overrides[0].justification =
        "Descriptive perturbation deltas only; inferential p-values disabled.".into();
    let warn_approved = run_preflight(&warn_ctx);
    assert!(warn_approved.can_execute);
    assert_eq!(warn_approved.overridden_warning_ids.len(), 2);

    // 6. Unknown stays `unknown` (never silently converted to pass).
    let mut unk_ctx = clean.clone();
    unk_ctx.dataset.normalization_state = NormalizationState::Unknown;
    unk_ctx.dataset.units = None;
    unk_ctx.dataset.identifier_version = None;
    unk_ctx.dataset.confounder_columns_checked = false;
    let unk_report = run_preflight(&unk_ctx);
    assert!(unk_report.unknown_count >= 4);
    assert!(unk_report
        .findings
        .iter()
        .all(|f| f.severity == LintSeverity::Unknown || f.severity == LintSeverity::Error));
}

fn make_metric(
    project_id: &str,
    run_id: &str,
    key: &str,
    val: Option<f64>,
    is_finite: bool,
    split: Option<&str>,
    norm: Option<&str>,
    denom: u64,
    rep_unit: &str,
) -> MetricRecord {
    MetricRecord {
        id: new_id("met"),
        schema_version: SCHEMA_VERSION,
        project_id: project_id.into(),
        run_id: run_id.into(),
        metric_key: key.into(),
        display_name: key.into(),
        value_num: val,
        value_json: None,
        is_finite,
        unit: "dimensionless".into(),
        formula: "test_formula (benjamini-hochberg)".into(),
        library_name: "scipy.stats".into(),
        library_version: "1.14.1".into(),
        split_id: split.map(str::to_string),
        training_exposure: TrainingExposureStatus::VerifiedDisjointSplit,
        gene_set_label: Some("top50_deg".into()),
        normalization_state: norm.map(str::to_string),
        denominator_n: denom,
        missing_n: 0,
        replicate_unit: rep_unit.into(),
        uncertainty: Some(UncertaintyInterval {
            method: "bootstrap_percentile".into(),
            ci_low: 0.08,
            ci_high: 0.22,
            level: 0.95,
        }),
        caveats: vec![],
        artifact_id: None,
        created_at: Utc::now(),
    }
}

#[test]
fn t07_assertion_ast_validation_evaluation_inconclusive_and_no_arbitrary_eval() {
    // Reject unregistered evaluator (arbitrary code prohibition).
    let bad_eval = CriterionNode::RegisteredEvaluator {
        evaluator_id: "python.exec_arbitrary".into(),
        params: BTreeMap::new(),
    };
    assert!(matches!(
        validate_criterion_ast(&bad_eval),
        Err(CoreError::Validation(_))
    ));

    // Reject NaN constant, negative tolerance, empty All.
    assert!(validate_criterion_ast(&CriterionNode::Gte {
        left: Operand::MetricRef {
            metric_ref: "metrics/r".into()
        },
        right: Operand::Constant { value: f64::NAN }
    })
    .is_err());
    assert!(validate_criterion_ast(&CriterionNode::WithinTolerance {
        left: Operand::Constant { value: 1.0 },
        right: Operand::Constant { value: 1.0 },
        tolerance: -0.01
    })
    .is_err());
    assert!(validate_criterion_ast(&CriterionNode::All { children: vec![] }).is_err());

    // Reject excessive nesting depth (> 16).
    let mut deep = CriterionNode::IsFinite {
        value: Operand::Constant { value: 1.0 },
    };
    for _ in 0..20 {
        deep = CriterionNode::Not {
            child: Box::new(deep),
        };
    }
    assert!(validate_criterion_ast(&deep).is_err());

    // Evaluate rich combinator AST covering difference_gte, in_range, within_tolerance, set_overlap_gte, stat_test_supported, is_finite.
    let m_pred = make_metric(
        "proj_1",
        "run_1",
        "metrics/pred_r",
        Some(0.68),
        true,
        Some("heldout-v1"),
        Some("cp10k_log1p"),
        50,
        "well",
    );
    let m_base = make_metric(
        "proj_1",
        "run_1",
        "metrics/base_r",
        Some(0.51),
        true,
        Some("heldout-v1"),
        Some("cp10k_log1p"),
        50,
        "well",
    );
    let m_pval = make_metric(
        "proj_1",
        "run_1",
        "metrics/fdr_p",
        Some(0.012),
        true,
        Some("heldout-v1"),
        Some("cp10k_log1p"),
        8,
        "well",
    );
    let mut m_genes = make_metric(
        "proj_1",
        "run_1",
        "metrics/top_genes",
        None,
        true,
        Some("heldout-v1"),
        Some("cp10k_log1p"),
        4,
        "well",
    );
    m_genes.value_json = Some(json!(["TP53", "MYC", "CDKN1A", "BAX"]));

    let metrics = vec![m_pred.clone(), m_pval.clone(), m_genes.clone()];
    let baselines = vec![m_base.clone()];
    let ctx = EvaluationContext::from_records(
        Some("run_1".into()),
        &metrics,
        &baselines,
        BTreeMap::new(),
    );

    let rev = AssertionRevision {
        id: "arev_1".into(),
        schema_version: SCHEMA_VERSION,
        project_id: "proj_1".into(),
        assertion_id: "a_main".into(),
        version_num: 1,
        parent_revision_id: None,
        claim_text: "Model improves over baseline and overlaps observed top genes.".into(),
        metric_ref: "metrics/pred_r".into(),
        baseline_ref: Some("metrics/base_r".into()),
        criterion_ast: CriterionNode::All {
            children: vec![
                CriterionNode::DifferenceGte {
                    left: Operand::MetricRef {
                        metric_ref: "metrics/pred_r".into(),
                    },
                    right: Operand::BaselineRef {
                        baseline_ref: "metrics/base_r".into(),
                    },
                    threshold: 0.10,
                },
                CriterionNode::InRange {
                    value: Operand::MetricRef {
                        metric_ref: "metrics/pred_r".into(),
                    },
                    min: 0.0,
                    max: 1.0,
                    inclusive_min: true,
                    inclusive_max: true,
                },
                CriterionNode::WithinTolerance {
                    left: Operand::MetricRef {
                        metric_ref: "metrics/pred_r".into(),
                    },
                    right: Operand::Constant { value: 0.70 },
                    tolerance: 0.05,
                },
                CriterionNode::IsFinite {
                    value: Operand::MetricRef {
                        metric_ref: "metrics/pred_r".into(),
                    },
                },
                CriterionNode::SetOverlapGte {
                    left: SetOperand::MetricSetRef {
                        metric_ref: "metrics/top_genes".into(),
                    },
                    right: SetOperand::ConstantSet {
                        items: vec!["TP53".into(), "MYC".into(), "CDKN1A".into(), "MDM2".into()],
                    },
                    threshold: 0.60,
                    use_jaccard: true, // intersection 3 / union 5 = 0.60
                },
                CriterionNode::StatTestSupported {
                    p_value_ref: "metrics/fdr_p".into(),
                    alpha: 0.05,
                    test_name: "wilcoxon_signed_rank".into(),
                    min_independent_replicates: 5,
                    require_fdr_adjusted: true,
                },
                CriterionNode::RegisteredEvaluator {
                    evaluator_id: "builtin.bootstrap_ci_above_zero".into(),
                    params: BTreeMap::from([("metric_ref".into(), json!("metrics/pred_r"))]),
                },
            ],
        },
        scope: AssertionScope {
            evaluation_split: Some("heldout-v1".into()),
            aggregation: Some("per_condition_mean".into()),
            gene_set: Some("top50_deg".into()),
            min_denominator_n: Some(20),
        },
        rationale: "Research benchmark criterion".into(),
        evaluator_id: None,
        metric_implementation: Some("cell-eval".into()),
        metric_version: Some("0.4.0".into()),
        parameters: BTreeMap::new(),
        input_artifact_ids: vec![],
        caveats: vec![],
        created_at: Utc::now(),
    };

    // YAML roundtrip check
    let yaml = serde_yaml::to_string(&rev).expect("serialize yaml");
    let parsed = parse_assertion_yaml(&yaml).expect("parse yaml");
    assert_eq!(parsed.id, rev.id);

    let eval = evaluate_assertion(&rev, &ctx);
    assert_eq!(eval.status, AssertionStatus::CriterionMet);
    assert!(eval.caveats.iter().any(|c| c == MANDATORY_ASSERTION_CAVEAT));
    assert!((eval.computed_delta.unwrap() - 0.17).abs() < 1e-9);

    // Pseudoreplication forces StatTestSupported to Inconclusive!
    let pseudo_p = make_metric(
        "proj_1",
        "run_1",
        "metrics/fdr_p",
        Some(0.0001),
        true,
        Some("heldout-v1"),
        Some("cp10k_log1p"),
        5000,
        "cell_only_pseudoreplicate",
    );
    let pseudo_metrics = [m_pred.clone(), pseudo_p, m_genes];
    let pseudo_baselines = [m_base.clone()];
    let pseudo_ctx = EvaluationContext::from_records(
        Some("run_1".into()),
        &pseudo_metrics,
        &pseudo_baselines,
        BTreeMap::new(),
    );
    let pseudo_eval = evaluate_assertion(&rev, &pseudo_ctx);
    assert_eq!(pseudo_eval.status, AssertionStatus::Inconclusive);
    assert!(pseudo_eval
        .caveats
        .iter()
        .any(|c| c.contains("pseudoreplication_guard")));

    // Non-finite metric value yields Inconclusive (never silent false/pass).
    let nan_metric = make_metric(
        "proj_1",
        "run_1",
        "metrics/pred_r",
        None,
        false,
        Some("heldout-v1"),
        Some("cp10k_log1p"),
        50,
        "well",
    );
    let simple_rev = AssertionRevision {
        criterion_ast: CriterionNode::Gte {
            left: Operand::MetricRef {
                metric_ref: "metrics/pred_r".into(),
            },
            right: Operand::Constant { value: 0.5 },
        },
        baseline_ref: None,
        ..rev.clone()
    };
    let nan_metrics = [nan_metric];
    let nan_ctx = EvaluationContext::from_records(
        Some("run_1".into()),
        &nan_metrics,
        &[],
        BTreeMap::new(),
    );
    assert_eq!(
        evaluate_assertion(&simple_rev, &nan_ctx).status,
        AssertionStatus::Inconclusive
    );

    // Split mismatch between metric and baseline yields Inconclusive.
    let wrong_split_base = make_metric(
        "proj_1",
        "run_1",
        "metrics/base_r",
        Some(0.40),
        true,
        Some("different-split"),
        Some("cp10k_log1p"),
        50,
        "well",
    );
    let mismatch_metrics = [m_pred];
    let mismatch_baselines = [wrong_split_base];
    let mismatch_ctx = EvaluationContext::from_records(
        Some("run_1".into()),
        &mismatch_metrics,
        &mismatch_baselines,
        BTreeMap::new(),
    );
    let diff_rev = AssertionRevision {
        criterion_ast: CriterionNode::DifferenceGte {
            left: Operand::MetricRef {
                metric_ref: "metrics/pred_r".into(),
            },
            right: Operand::BaselineRef {
                baseline_ref: "metrics/base_r".into(),
            },
            threshold: 0.05,
        },
        ..rev
    };
    assert_eq!(
        evaluate_assertion(&diff_rev, &mismatch_ctx).status,
        AssertionStatus::Inconclusive
    );
}

#[test]
fn t07_evidence_stale_propagation_cycle_rejection_and_threshold_only_recompute() {
    let dir = tempdir().expect("tempdir");
    let mut store =
        ProjectStore::create(dir.path(), "Evidence DAG Test", "desc", vec![]).expect("create");
    let pid = store.project_id().to_string();

    let run_id = new_id("run");
    let run = Run {
        id: run_id.clone(),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        workflow_revision_id: None,
        node_id: None,
        parent_run_id: None,
        adapter_id: "cellgemma-e4b".into(),
        model_revision_id: Some("mrev_1".into()),
        decoder_id: Some("nadig/replogle".into()),
        env_lock_id: None,
        compute_target_id: "local".into(),
        task_id: "perturbation_prediction".into(),
        origin_kind: RunOrigin::ManualUi,
        agent_session_id: None,
        status: RunStatus::Completed,
        params: BTreeMap::new(),
        seed: Some(7),
        is_stochastic: false,
        precision: PrecisionDtype::Bfloat16,
        backend_requested: ComputeBackend::PytorchMps,
        backend_actual: Some(ComputeBackend::PytorchMps),
        backend_fallback_reason: None,
        cache_key: sha256_bytes(b"k1"),
        cache_hit_from_run_id: None,
        input_digests: BTreeMap::new(),
        output_digests: BTreeMap::new(),
        dependency_versions: BTreeMap::new(),
        device_info: DeviceInfo {
            os: "macos".into(),
            arch: "aarch64".into(),
            cpu: "M1 Max".into(),
            unified_memory_bytes: None,
        },
        timings_ms: RunTimingsMs::default(),
        resource_usage: ResourceUsage::default(),
        preflight_overrides: vec![],
        exit_code: Some(0),
        stderr_excerpt: None,
        error: None,
        started_at: Some(Utc::now()),
        finished_at: Some(Utc::now()),
        immutable_sealed_at: Some(Utc::now()),
    };
    store.upsert_run(&run).expect("upsert run");

    let m_pred = make_metric(
        &pid,
        &run_id,
        "metrics/delta_r",
        Some(0.60),
        true,
        Some("heldout-v1"),
        Some("cp10k_log1p"),
        50,
        "well",
    );
    let m_base = make_metric(
        &pid,
        &run_id,
        "metrics/baseline_r",
        Some(0.50),
        true,
        Some("heldout-v1"),
        Some("cp10k_log1p"),
        50,
        "well",
    );
    store.insert_metric_record(&m_pred).unwrap();
    store.insert_metric_record(&m_base).unwrap();

    let rev1 = AssertionRevision {
        id: new_id("arev"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        assertion_id: "assert_gain".into(),
        version_num: 1,
        parent_revision_id: None,
        claim_text: "Improves over baseline by >= 0.05".into(),
        metric_ref: "metrics/delta_r".into(),
        baseline_ref: Some("metrics/baseline_r".into()),
        criterion_ast: CriterionNode::DifferenceGte {
            left: Operand::MetricRef {
                metric_ref: "metrics/delta_r".into(),
            },
            right: Operand::BaselineRef {
                baseline_ref: "metrics/baseline_r".into(),
            },
            threshold: 0.05,
        },
        scope: AssertionScope {
            evaluation_split: Some("heldout-v1".into()),
            ..Default::default()
        },
        rationale: "Initial practical threshold".into(),
        evaluator_id: None,
        metric_implementation: None,
        metric_version: None,
        parameters: BTreeMap::new(),
        input_artifact_ids: vec![],
        caveats: vec![],
        created_at: Utc::now(),
    };
    store.insert_assertion_revision(&rev1).unwrap();

    let eval_metrics = [m_pred.clone()];
    let eval_baselines = [m_base.clone()];
    let eval_ctx = EvaluationContext::from_records(
        Some(run_id.clone()),
        &eval_metrics,
        &eval_baselines,
        BTreeMap::from([("dataset".into(), sha256_bytes(b"ds-v1"))]),
    );
    let eval1 = evaluate_assertion(&rev1, &eval_ctx);
    assert_eq!(eval1.status, AssertionStatus::CriterionMet);
    store.insert_assertion_evaluation(&eval1).unwrap();

    // Build evidence DAG: drev_1 -> run -> metric -> rev1 -> eval1
    let edges = vec![
        EvidenceEdge {
            id: new_id("edge"),
            schema_version: SCHEMA_VERSION,
            project_id: pid.clone(),
            source_kind: EvidenceSourceKind::DatasetRevision,
            source_id: "drev_1".into(),
            target_kind: EvidenceTargetKind::Run,
            target_id: run_id.clone(),
            edge_type: EvidenceEdgeType::InputTo,
            metadata: None,
            created_at: Utc::now(),
        },
        EvidenceEdge {
            id: new_id("edge"),
            schema_version: SCHEMA_VERSION,
            project_id: pid.clone(),
            source_kind: EvidenceSourceKind::Run,
            source_id: run_id.clone(),
            target_kind: EvidenceTargetKind::MetricRecord,
            target_id: m_pred.id.clone(),
            edge_type: EvidenceEdgeType::Produced,
            metadata: None,
            created_at: Utc::now(),
        },
        EvidenceEdge {
            id: new_id("edge"),
            schema_version: SCHEMA_VERSION,
            project_id: pid.clone(),
            source_kind: EvidenceSourceKind::MetricRecord,
            source_id: m_pred.id.clone(),
            target_kind: EvidenceTargetKind::AssertionRevision,
            target_id: rev1.id.clone(),
            edge_type: EvidenceEdgeType::EvaluatedBy,
            metadata: None,
            created_at: Utc::now(),
        },
        EvidenceEdge {
            id: new_id("edge"),
            schema_version: SCHEMA_VERSION,
            project_id: pid.clone(),
            source_kind: EvidenceSourceKind::AssertionRevision,
            source_id: rev1.id.clone(),
            target_kind: EvidenceTargetKind::AssertionEvaluation,
            target_id: eval1.id.clone(),
            edge_type: EvidenceEdgeType::EvaluatedBy,
            metadata: None,
            created_at: Utc::now(),
        },
    ];
    for e in &edges {
        store.insert_evidence_edge(e).unwrap();
    }

    // Cycle rejection: connecting eval1 -> drev_1 MUST fail with GraphCycle!
    let cycle_edge = EvidenceEdge {
        id: new_id("edge"),
        schema_version: SCHEMA_VERSION,
        project_id: pid.clone(),
        source_kind: EvidenceSourceKind::Run,
        source_id: run_id.clone(),
        target_kind: EvidenceTargetKind::DatasetRevision,
        target_id: "drev_1".into(),
        edge_type: EvidenceEdgeType::DerivedFrom,
        metadata: None,
        created_at: Utc::now(),
    };
    assert!(matches!(
        store.insert_evidence_edge(&cycle_edge),
        Err(CoreError::GraphCycle(_))
    ));

    // Threshold-only fast re-evaluation WITHOUT rerunning inference (tighten threshold 0.05 -> 0.20).
    let reeval = reevaluate_assertion_threshold_only(
        &mut store,
        &rev1.id,
        CriterionNode::DifferenceGte {
            left: Operand::MetricRef {
                metric_ref: "metrics/delta_r".into(),
            },
            right: Operand::BaselineRef {
                baseline_ref: "metrics/baseline_r".into(),
            },
            threshold: 0.20,
        },
        "Stricter practical threshold",
        &[m_pred],
        &[m_base],
    )
    .expect("threshold reeval");
    assert!(reeval.reused_existing_metrics);
    assert_eq!(reeval.new_revision.version_num, 2);
    assert_eq!(reeval.new_evaluation.status, AssertionStatus::CriterionNotMet);
    let diff = reeval.diff_from_previous.expect("diff present");
    assert!(diff.status_changed);
    assert!(!diff.observed_changed);
    assert_eq!(store.list_runs().unwrap().len(), 1); // No inference rerun!

    // Upstream dataset revision change propagates `stale` transitively to BOTH eval1 and eval2!
    let stale_report = propagate_stale_downstream(
        &mut store,
        "drev_1",
        "DatasetRevision drev_1 superseded by drev_2",
    )
    .expect("stale propagation");
    assert_eq!(stale_report.staled_evaluation_ids.len(), 2);

    let reloaded_e1 = store.get_assertion_evaluation(&eval1.id).unwrap();
    assert_eq!(reloaded_e1.status, AssertionStatus::Stale);
    assert!(reloaded_e1.stale_since.is_some());
    assert_eq!(reloaded_e1.observed_value, Some(json!(0.60))); // Historical value retained!

    let reloaded_e2 = store
        .get_assertion_evaluation(&reeval.new_evaluation.id)
        .unwrap();
    assert_eq!(reloaded_e2.status, AssertionStatus::Stale);
}

#[test]
fn t07_sensitivity_matrix_caps_preflight_cache_reuse_and_aggregation() {
    let base_preflight = valid_cellgemma_preflight();
    let base_params = BTreeMap::from([("top_k".into(), json!(50))]);

    // Precompute cache key for branch with decoder="nadig/replogle" & min_genes=200.
    let mut cached_params = base_params.clone();
    cached_params.insert("decoder_id".into(), json!("nadig/replogle"));
    cached_params.insert("min_genes".into(), json!(200));
    let cached_key = compute_canonical_cache_key(&CanonicalCacheKeyInput {
        node_type: "sensitivity_branch".into(),
        adapter_id: "cellgemma-e4b".into(),
        model_revision_sha: Some("sha_v1".into()),
        decoder_sha: Some("dec_sha".into()),
        env_lock_sha: Some("env_sha".into()),
        normalized_params: cached_params,
        seed: Some(42),
        is_stochastic: false,
        precision: PrecisionDtype::Bfloat16,
        backend_actual: ComputeBackend::PytorchMps,
        upstream_artifact_sha256s: BTreeMap::new(),
    });
    let mut cache_map = HashMap::new();
    cache_map.insert(cached_key, "run_cached_001".to_string());

    let spec = SensitivityMatrixSpec {
        name: "Decoder & Filter Sensitivity".into(),
        base_preflight,
        base_params,
        base_model_revision_sha: Some("sha_v1".into()),
        base_decoder_sha: Some("dec_sha".into()),
        base_env_lock_sha: Some("env_sha".into()),
        base_upstream_digests: BTreeMap::new(),
        seed: Some(42),
        is_stochastic: false,
        axes: vec![
            SensitivityAxis {
                name: "decoder_id".into(),
                kind: SensitivityAxisKind::Parameter,
                values: vec![json!("nadig/replogle"), json!("tahoe")], // tahoe is incompatible with CRISPR!
            },
            SensitivityAxis {
                name: "min_genes".into(),
                kind: SensitivityAxisKind::Filtering,
                values: vec![json!(200), json!(500)],
            },
        ],
        max_branches: Some(16),
        estimated_seconds_per_branch: Some(12.0),
    };

    let plan = plan_sensitivity_matrix(&spec, &cache_map).expect("plan");
    assert_eq!(plan.total_branches, 4);
    assert_eq!(plan.cached_reuse_branches, 1);
    assert_eq!(plan.runnable_branches, 1);
    assert_eq!(plan.blocked_branches, 2); // Both tahoe branches preflight-blocked!
    assert_eq!(plan.estimated_compute_seconds, Some(12.0));
    assert!(plan
        .branches
        .iter()
        .any(|b| b.status == BranchPlanStatus::CachedReuse
            && b.cache_hit_run_id.as_deref() == Some("run_cached_001")));

    // Cap guard rejects oversized Cartesian combinations.
    let mut capped_spec = spec.clone();
    capped_spec.max_branches = Some(2);
    assert!(matches!(
        plan_sensitivity_matrix(&capped_spec, &cache_map),
        Err(CoreError::Validation(_))
    ));

    // Aggregation preserves failed/blocked branches and classifies stability honestly.
    let m1 = make_metric(
        "p",
        "r1",
        "metrics/delta_r",
        Some(0.61),
        true,
        Some("heldout-v1"),
        Some("cp10k_log1p"),
        50,
        "well",
    );
    let m2 = make_metric(
        "p",
        "r2",
        "metrics/delta_r",
        Some(0.63),
        true,
        Some("heldout-v1"),
        Some("cp10k_log1p"),
        50,
        "well",
    );
    let outcomes = vec![
        SensitivityBranchOutcome {
            branch_id: "branch_001".into(),
            assignments: BTreeMap::from([("min_genes".into(), json!(200))]),
            state: BranchExecutionState::CachedReuse,
            run_id: Some("r1".into()),
            error_message: None,
            metrics: vec![m1],
            assertion_statuses: BTreeMap::from([("a1".into(), AssertionStatus::CriterionMet)]),
        },
        SensitivityBranchOutcome {
            branch_id: "branch_002".into(),
            assignments: BTreeMap::from([("min_genes".into(), json!(500))]),
            state: BranchExecutionState::Completed,
            run_id: Some("r2".into()),
            error_message: None,
            metrics: vec![m2],
            assertion_statuses: BTreeMap::from([("a1".into(), AssertionStatus::CriterionMet)]),
        },
        SensitivityBranchOutcome {
            branch_id: "branch_003".into(),
            assignments: BTreeMap::from([("decoder_id".into(), json!("tahoe"))]),
            state: BranchExecutionState::PreflightBlocked,
            run_id: None,
            error_message: Some("M06-003 decoder mismatch".into()),
            metrics: vec![],
            assertion_statuses: BTreeMap::new(),
        },
    ];

    let table = aggregate_sensitivity_results(&outcomes, 0.05);
    assert_eq!(table.total_branches, 3);
    assert_eq!(table.completed_branches, 2);
    assert_eq!(table.failed_or_blocked_branches, 1);
    assert_eq!(table.rows.len(), 3); // Failed/blocked branch preserved!
    assert_eq!(
        table.metric_summaries[0].stability,
        StabilityClassification::StableAcrossTestedVariations
    );
    assert!(table.metric_summaries[0].denominator_consistent);
    assert!(table.disclaimer.contains("causal invariance"));
}
