use crate::domain::{
    ComputeBackend, FeatureNamespace, NormalizationState, PrecisionDtype, PreflightOverride,
    ReplicateUnit,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

pub const LINT_ENGINE_VERSION: &str = "1.0.0";

/// M06 severity taxonomy:
/// - `Error`: hard-blocks execution; cannot be overridden.
/// - `Warning`: blocks unless explicitly overridden by researcher with recorded justification.
/// - `Unknown`: missing/unverifiable precondition; NEVER coerced into a pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LintSeverity {
    Error,
    Warning,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LintFinding {
    pub rule_id: String,
    pub rule_version: String,
    pub category: String,
    pub severity: LintSeverity,
    pub message: String,
    pub evidence: BTreeMap<String, Value>,
    pub remediation: String,
    pub citation: String,
    pub limitations: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerturbationModality {
    SmallMolecule,
    CrisprGenetic,
    CytokineClinical,
    Other,
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DatasetLintMetadata {
    pub organism: Option<String>,
    pub assay: Option<String>,
    pub cell_context: Option<String>,
    pub perturbation_modality: Option<PerturbationModality>,
    pub feature_namespace: Option<FeatureNamespace>,
    pub identifier_version: Option<String>,
    pub units: Option<String>,
    pub normalization_state: NormalizationState,
    /// Set if the user's pipeline requests an additional normalization step (detects double-normalization).
    pub requested_normalization_op: Option<String>,
    /// Set during evaluation when comparing predicted vs observed normalization states.
    pub comparison_normalization_state: Option<NormalizationState>,
    pub has_matched_controls: Option<bool>,
    pub replicate_unit: Option<ReplicateUnit>,
    pub replicate_count: Option<u64>,
    pub missing_fraction: Option<f64>,
    pub row_count: Option<u64>,
    pub col_count: Option<u64>,
    /// Optional overlap fraction [0.0, 1.0] against expected adapter feature vocabulary.
    pub feature_vocab_overlap: Option<f64>,
    /// Sequence lengths (e.g. protein residues for ESM-2 1022 aa length guard).
    pub max_sequence_length: Option<usize>,
    pub explicit_length_policy: Option<String>,
    /// Split IDs and cell barcodes for train/test overlap and leakage auditing.
    pub train_perturbation_ids: Option<Vec<String>>,
    pub test_perturbation_ids: Option<Vec<String>>,
    pub train_cell_barcodes: Option<Vec<String>>,
    pub test_cell_barcodes: Option<Vec<String>>,
    /// Confounder metadata flags (e.g., batch/plate/donor columns present or correlated).
    pub confounder_columns_checked: bool,
    pub detected_confounder_flags: Vec<String>,
}

impl Default for NormalizationState {
    fn default() -> Self {
        NormalizationState::Unknown
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreflightContext {
    pub adapter_id: String,
    pub task_id: String,
    pub supported_tasks: Vec<String>,
    pub decoder_id: Option<String>,
    pub precision: PrecisionDtype,
    pub quantization_label: Option<String>,
    pub backend_requested: ComputeBackend,
    pub supported_backends: Vec<ComputeBackend>,
    pub dataset: DatasetLintMetadata,
    #[serde(default)]
    pub overrides: Vec<PreflightOverride>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreflightReport {
    pub engine_version: String,
    pub adapter_id: String,
    pub task_id: String,
    pub findings: Vec<LintFinding>,
    pub error_count: usize,
    pub warning_count: usize,
    pub unknown_count: usize,
    pub overridden_warning_ids: Vec<String>,
    pub unacknowledged_warning_ids: Vec<String>,
    /// True strictly when `error_count == 0` AND all warnings have a non-empty recorded override justification.
    /// Unknown findings are reported transparently and never coerced to "pass".
    pub can_execute: bool,
}

const CELLGEMMA_DRUG_DECODERS: &[&str] = &["tahoe", "l1000", "emeraldbay", "sciplex"];
const CELLGEMMA_CRISPR_DECODERS: &[&str] = &["nadig", "replogle", "nadig/replogle", "vcc", "norman"];
const CELLGEMMA_CYTOKINE_DECODERS: &[&str] = &["parse", "dong", "tisch"];

/// Runs deterministic M06 scientific preflight linting across all versioned rules.
/// AI suggestions never override deterministic checks; errors cannot be overridden.
pub fn run_preflight(ctx: &PreflightContext) -> PreflightReport {
    let mut findings = Vec::new();

    check_supported_task(ctx, &mut findings);
    check_assay_species_context(ctx, &mut findings);
    check_decoder_pairing(ctx, &mut findings);
    check_feature_space_and_id_version(ctx, &mut findings);
    check_units_and_normalization(ctx, &mut findings);
    check_controls(ctx, &mut findings);
    check_replicates(ctx, &mut findings);
    check_missingness(ctx, &mut findings);
    check_train_test_leakage(ctx, &mut findings);
    check_confounders(ctx, &mut findings);
    check_input_shape(ctx, &mut findings);
    check_precision_and_backend(ctx, &mut findings);

    let error_count = findings
        .iter()
        .filter(|f| f.severity == LintSeverity::Error)
        .count();
    let warning_count = findings
        .iter()
        .filter(|f| f.severity == LintSeverity::Warning)
        .count();
    let unknown_count = findings
        .iter()
        .filter(|f| f.severity == LintSeverity::Unknown)
        .count();

    let valid_overrides: HashSet<&str> = ctx
        .overrides
        .iter()
        .filter(|o| !o.justification.trim().is_empty())
        .map(|o| o.rule_id.as_str())
        .collect();

    let mut overridden_warning_ids = Vec::new();
    let mut unacknowledged_warning_ids = Vec::new();

    for f in findings.iter().filter(|f| f.severity == LintSeverity::Warning) {
        if valid_overrides.contains(f.rule_id.as_str()) {
            overridden_warning_ids.push(f.rule_id.clone());
        } else {
            unacknowledged_warning_ids.push(f.rule_id.clone());
        }
    }

    let can_execute = error_count == 0 && unacknowledged_warning_ids.is_empty();

    PreflightReport {
        engine_version: LINT_ENGINE_VERSION.to_string(),
        adapter_id: ctx.adapter_id.clone(),
        task_id: ctx.task_id.clone(),
        findings,
        error_count,
        warning_count,
        unknown_count,
        overridden_warning_ids,
        unacknowledged_warning_ids,
        can_execute,
    }
}

fn check_supported_task(ctx: &PreflightContext, out: &mut Vec<LintFinding>) {
    if ctx.supported_tasks.is_empty() {
        out.push(LintFinding {
            rule_id: "M06-001".into(),
            rule_version: "1.0.0".into(),
            category: "supported_task".into(),
            severity: LintSeverity::Unknown,
            message: format!(
                "Adapter '{}' declared no supported task list; task '{}' compatibility is unknown.",
                ctx.adapter_id, ctx.task_id
            ),
            evidence: BTreeMap::from([("task_id".into(), Value::String(ctx.task_id.clone()))]),
            remediation: "Refresh adapter manifest capabilities before executing.".into(),
            citation: "SilicoKit Adapter Contract (docs/contracts-spec.md §2.4)".into(),
            limitations: "Task check relies on declared adapter manifest schemas.".into(),
            field_path: Some("task_id".into()),
        });
    } else if !ctx.supported_tasks.iter().any(|t| t == &ctx.task_id) {
        out.push(LintFinding {
            rule_id: "M06-001".into(),
            rule_version: "1.0.0".into(),
            category: "supported_task".into(),
            severity: LintSeverity::Error,
            message: format!(
                "Task '{}' is not supported by adapter '{}'.",
                ctx.task_id, ctx.adapter_id
            ),
            evidence: BTreeMap::from([
                ("task_id".into(), Value::String(ctx.task_id.clone())),
                (
                    "supported_tasks".into(),
                    serde_json::to_value(&ctx.supported_tasks).unwrap_or(Value::Null),
                ),
            ]),
            remediation: "Select one of the adapter's supported tasks or switch scientific adapter.".into(),
            citation: "SilicoKit Adapter Contract (docs/contracts-spec.md §2.4)".into(),
            limitations: "Does not inspect task-specific parameter semantics beyond task ID.".into(),
            field_path: Some("task_id".into()),
        });
    }
}

fn check_assay_species_context(ctx: &PreflightContext, out: &mut Vec<LintFinding>) {
    let is_cellgemma = ctx.adapter_id.starts_with("cellgemma");
    match (&ctx.dataset.organism, &ctx.dataset.assay) {
        (None, _) | (_, None) if is_cellgemma => {
            out.push(LintFinding {
                rule_id: "M06-002".into(),
                rule_version: "1.0.0".into(),
                category: "assay_species_context".into(),
                severity: LintSeverity::Unknown,
                message: "Organism or assay metadata is missing; species/assay compatibility cannot be verified.".into(),
                evidence: BTreeMap::from([
                    ("organism".into(), serde_json::to_value(&ctx.dataset.organism).unwrap_or(Value::Null)),
                    ("assay".into(), serde_json::to_value(&ctx.dataset.assay).unwrap_or(Value::Null)),
                ]),
                remediation: "Record explicit organism (e.g., Homo sapiens) and assay metadata in dataset provenance.".into(),
                citation: "CellGemma Inference Specification (google/cellgemma-e4b)".into(),
                limitations: "Metadata-only check; does not inspect gene sequences directly.".into(),
                field_path: Some("dataset.organism".into()),
            });
        }
        (Some(org), Some(assay)) if is_cellgemma => {
            let org_l = org.to_ascii_lowercase();
            let is_human = org_l.contains("human") || org_l.contains("homo sapiens");
            if !is_human {
                out.push(LintFinding {
                    rule_id: "M06-002".into(),
                    rule_version: "1.0.0".into(),
                    category: "assay_species_context".into(),
                    severity: LintSeverity::Error,
                    message: format!(
                        "CellGemma requires human (Homo sapiens) protein-coding gene tokens, but dataset organism is '{org}'."
                    ),
                    evidence: BTreeMap::from([
                        ("organism".into(), Value::String(org.clone())),
                        ("assay".into(), Value::String(assay.clone())),
                    ]),
                    remediation: "Use a human single-cell transcriptomics dataset or switch to a species-compatible model.".into(),
                    citation: "CellGemma Inference Specification (google/cellgemma-e4b)".into(),
                    limitations: "Cross-species ortholog remapping is not performed implicitly.".into(),
                    field_path: Some("dataset.organism".into()),
                });
            }
            let assay_l = assay.to_ascii_lowercase();
            let supported_assay = assay_l.contains("rna")
                || assay_l.contains("scrna")
                || assay_l.contains("perturb")
                || assay_l.contains("transcript");
            if !supported_assay {
                out.push(LintFinding {
                    rule_id: "M06-002".into(),
                    rule_version: "1.0.0".into(),
                    category: "assay_species_context".into(),
                    severity: LintSeverity::Error,
                    message: format!(
                        "Assay '{assay}' is incompatible with CellGemma transcriptomic perturbation inference."
                    ),
                    evidence: BTreeMap::from([("assay".into(), Value::String(assay.clone()))]),
                    remediation: "Provide a single-cell or perturbation transcriptomic expression assay.".into(),
                    citation: "CellGemma Inference Specification (google/cellgemma-e4b)".into(),
                    limitations: "Evaluated against documented CellGemma assay scope.".into(),
                    field_path: Some("dataset.assay".into()),
                });
            }
        }
        _ => {}
    }
}

fn check_decoder_pairing(ctx: &PreflightContext, out: &mut Vec<LintFinding>) {
    if !ctx.adapter_id.starts_with("cellgemma") {
        return;
    }

    let Some(decoder) = ctx.decoder_id.as_deref() else {
        out.push(LintFinding {
            rule_id: "M06-003".into(),
            rule_version: "1.0.0".into(),
            category: "decoder_pairing".into(),
            severity: LintSeverity::Error,
            message: "CellGemma Stage 2 continuous reconstruction requires a matched dataset-specific decoder.".into(),
            evidence: BTreeMap::from([("decoder_id".into(), Value::Null)]),
            remediation: "Select an official CellGemma decoder matching your perturbation modality (e.g., tahoe, nadig/replogle, norman, parse).".into(),
            citation: "CellGemma Two-Stage Inference Pipeline (docs/scientific-methodology.md §1.1)".into(),
            limitations: "Stage 1 ranked residual tokens alone are not continuous expression values.".into(),
            field_path: Some("decoder_id".into()),
        });
        return;
    };

    let dec_l = decoder.to_ascii_lowercase();
    let decoder_modality = if CELLGEMMA_DRUG_DECODERS.iter().any(|d| *d == dec_l) {
        Some(PerturbationModality::SmallMolecule)
    } else if CELLGEMMA_CRISPR_DECODERS.iter().any(|d| *d == dec_l) {
        Some(PerturbationModality::CrisprGenetic)
    } else if CELLGEMMA_CYTOKINE_DECODERS.iter().any(|d| *d == dec_l) {
        Some(PerturbationModality::CytokineClinical)
    } else {
        None
    };

    let Some(expected_mod) = decoder_modality else {
        out.push(LintFinding {
            rule_id: "M06-003".into(),
            rule_version: "1.0.0".into(),
            category: "decoder_pairing".into(),
            severity: LintSeverity::Error,
            message: format!("Unrecognized CellGemma decoder '{decoder}'."),
            evidence: BTreeMap::from([("decoder_id".into(), Value::String(decoder.into()))]),
            remediation: "Select one of the 10 documented official decoders: tahoe, l1000, emeraldbay, sciplex, nadig/replogle, vcc, norman, parse, dong, tisch.".into(),
            citation: "CellGemma Two-Stage Inference Pipeline (docs/scientific-methodology.md §1.1)".into(),
            limitations: "Custom third-party decoders require explicit adapter registration.".into(),
            field_path: Some("decoder_id".into()),
        });
        return;
    };

    match ctx.dataset.perturbation_modality {
        None | Some(PerturbationModality::Unknown) => {
            out.push(LintFinding {
                rule_id: "M06-003".into(),
                rule_version: "1.0.0".into(),
                category: "decoder_pairing".into(),
                severity: LintSeverity::Unknown,
                message: format!(
                    "Perturbation modality is unknown; cannot verify pairing with decoder '{decoder}'."
                ),
                evidence: BTreeMap::from([("decoder_id".into(), Value::String(decoder.into()))]),
                remediation: "Declare perturbation_modality (small_molecule, crispr_genetic, or cytokine_clinical).".into(),
                citation: "CellGemma Two-Stage Inference Pipeline (docs/scientific-methodology.md §1.1)".into(),
                limitations: "Cannot infer modality reliably from arbitrary perturbation names.".into(),
                field_path: Some("dataset.perturbation_modality".into()),
            });
        }
        Some(actual_mod) if actual_mod != expected_mod => {
            out.push(LintFinding {
                rule_id: "M06-003".into(),
                rule_version: "1.0.0".into(),
                category: "decoder_pairing".into(),
                severity: LintSeverity::Error,
                message: format!(
                    "Decoder mismatch: decoder '{decoder}' expects {:?} perturbations, but dataset declares {:?}.",
                    expected_mod, actual_mod
                ),
                evidence: BTreeMap::from([
                    ("decoder_id".into(), Value::String(decoder.into())),
                    ("decoder_modality".into(), serde_json::to_value(expected_mod).unwrap_or(Value::Null)),
                    ("dataset_modality".into(), serde_json::to_value(actual_mod).unwrap_or(Value::Null)),
                ]),
                remediation: "Pair drug perturbations with tahoe/l1000/emeraldbay/sciplex, CRISPR perturbations with nadig/replogle/vcc/norman, and cytokines with parse/dong/tisch.".into(),
                citation: "CellGemma Two-Stage Inference Pipeline (docs/scientific-methodology.md §1.1)".into(),
                limitations: "Cross-modality decoder transfer is scientifically unsupported.".into(),
                field_path: Some("decoder_id".into()),
            });
        }
        _ => {}
    }
}

fn check_feature_space_and_id_version(ctx: &PreflightContext, out: &mut Vec<LintFinding>) {
    let expected_ns = if ctx.adapter_id.starts_with("cellgemma") {
        Some(FeatureNamespace::HgncSymbol)
    } else if ctx.adapter_id.starts_with("esm2") {
        Some(FeatureNamespace::IupacAminoAcid)
    } else if ctx.adapter_id.starts_with("txgemma") || ctx.adapter_id.starts_with("chemberta") {
        Some(FeatureNamespace::Smiles)
    } else if ctx.adapter_id.starts_with("alphagenome") {
        Some(FeatureNamespace::GenomicInterval)
    } else {
        None
    };

    if let Some(exp) = expected_ns {
        match ctx.dataset.feature_namespace {
            None | Some(FeatureNamespace::Unknown) => {
                out.push(LintFinding {
                    rule_id: "M06-004".into(),
                    rule_version: "1.0.0".into(),
                    category: "feature_space".into(),
                    severity: LintSeverity::Unknown,
                    message: format!(
                        "Dataset feature namespace is unknown; adapter '{}' expects {:?}.",
                        ctx.adapter_id, exp
                    ),
                    evidence: BTreeMap::from([(
                        "expected_namespace".into(),
                        serde_json::to_value(exp).unwrap_or(Value::Null),
                    )]),
                    remediation: "Declare and validate feature identifiers before execution (never guess gene/molecule IDs).".into(),
                    citation: "SilicoKit Data Preparation rules".into(),
                    limitations: "Does not perform implicit online ID remapping.".into(),
                    field_path: Some("dataset.feature_namespace".into()),
                });
            }
            Some(actual) if actual != exp => {
                out.push(LintFinding {
                    rule_id: "M06-004".into(),
                    rule_version: "1.0.0".into(),
                    category: "feature_space".into(),
                    severity: LintSeverity::Error,
                    message: format!(
                        "Feature space mismatch: adapter '{}' requires {:?}, but dataset provides {:?}.",
                        ctx.adapter_id, exp, actual
                    ),
                    evidence: BTreeMap::from([
                        ("expected_namespace".into(), serde_json::to_value(exp).unwrap_or(Value::Null)),
                        ("actual_namespace".into(), serde_json::to_value(actual).unwrap_or(Value::Null)),
                    ]),
                    remediation: "Apply an explicit, versioned feature-ID mapping transform node (e.g., Ensembl -> HGNC) prior to inference.".into(),
                    citation: "SilicoKit Data Preparation rules".into(),
                    limitations: "Many-to-many symbol mappings must be resolved explicitly in preparation.".into(),
                    field_path: Some("dataset.feature_namespace".into()),
                });
            }
            _ => {}
        }
    }

    if ctx.adapter_id.starts_with("cellgemma") && ctx.dataset.identifier_version.is_none() {
        out.push(LintFinding {
            rule_id: "M06-004b".into(),
            rule_version: "1.0.0".into(),
            category: "identifier_version".into(),
            severity: LintSeverity::Unknown,
            message: "Gene identifier release/version (e.g., HGNC/Ensembl release) is unrecorded.".into(),
            evidence: BTreeMap::new(),
            remediation: "Record the HGNC/Ensembl annotation version used to construct the dataset.".into(),
            citation: "HGNC Symbol Versioning Best Practices".into(),
            limitations: "Legacy alias drift cannot be detected without recorded release versions.".into(),
            field_path: Some("dataset.identifier_version".into()),
        });
    }

    if let Some(overlap) = ctx.dataset.feature_vocab_overlap {
        if !overlap.is_finite() || overlap <= 0.0 {
            out.push(LintFinding {
                rule_id: "M06-004c".into(),
                rule_version: "1.0.0".into(),
                category: "feature_space".into(),
                severity: LintSeverity::Error,
                message: "Zero overlap between dataset features and adapter vocabulary.".into(),
                evidence: BTreeMap::from([("feature_vocab_overlap".into(), Value::from(overlap))]),
                remediation: "Align gene symbols/features to the target decoder vocabulary.".into(),
                citation: "CellGemma Feature Vocabulary Alignment (docs/scientific-methodology.md §1.1)".into(),
                limitations: "Overlap fraction measures symbol intersection only.".into(),
                field_path: Some("dataset.feature_vocab_overlap".into()),
            });
        } else if overlap < 0.85 {
            out.push(LintFinding {
                rule_id: "M06-004c".into(),
                rule_version: "1.0.0".into(),
                category: "feature_space".into(),
                severity: LintSeverity::Warning,
                message: format!(
                    "Partial feature vocabulary overlap ({:.1}% < 85%); missing genes may degrade reconstruction.",
                    overlap * 100.0
                ),
                evidence: BTreeMap::from([("feature_vocab_overlap".into(), Value::from(overlap))]),
                remediation: "Inspect unmapped features or record explicit justification for partial vocabulary.".into(),
                citation: "CellGemma Feature Vocabulary Alignment (docs/scientific-methodology.md §1.1)".into(),
                limitations: "Impact depends on whether key perturbation-responsive genes are missing.".into(),
                field_path: Some("dataset.feature_vocab_overlap".into()),
            });
        }
    }
}

fn check_units_and_normalization(ctx: &PreflightContext, out: &mut Vec<LintFinding>) {
    let is_expression = ctx.adapter_id.starts_with("cellgemma")
        || ctx.task_id.contains("perturbation")
        || ctx.task_id.contains("eval");

    if is_expression && ctx.dataset.units.is_none() {
        out.push(LintFinding {
            rule_id: "M06-005u".into(),
            rule_version: "1.0.0".into(),
            category: "units".into(),
            severity: LintSeverity::Unknown,
            message: "Expression matrix units are unspecified; log-fold change scale cannot be verified.".into(),
            evidence: BTreeMap::new(),
            remediation: "Record explicit units (e.g., log1p_cp10k or raw_umi_counts) in dataset metadata.".into(),
            citation: "docs/scientific-methodology.md §1.3 (Log-Fold Change Definition)".into(),
            limitations: "Unit metadata is researcher-declared unless checked during raw import profiling.".into(),
            field_path: Some("dataset.units".into()),
        });
    }

    if is_expression && ctx.dataset.normalization_state == NormalizationState::Unknown {
        out.push(LintFinding {
            rule_id: "M06-005".into(),
            rule_version: "1.0.0".into(),
            category: "normalization".into(),
            severity: LintSeverity::Unknown,
            message: "Normalization state is unknown; cannot verify scale compatibility or prevent double-normalization.".into(),
            evidence: BTreeMap::new(),
            remediation: "Profile the dataset and explicitly set normalization_state (raw_counts, cp10k_log1p, etc.).".into(),
            citation: "ADR-009 & docs/scientific-methodology.md §4".into(),
            limitations: "Heuristic detection of log-transformed values can be ambiguous on sparse data.".into(),
            field_path: Some("dataset.normalization_state".into()),
        });
    }

    // Block double-normalization (ADR-009).
    if let Some(op) = ctx.dataset.requested_normalization_op.as_deref() {
        let op_l = op.to_ascii_lowercase();
        let is_norm_op = op_l.contains("log1p") || op_l.contains("normalize") || op_l.contains("cp10k");
        if is_norm_op
            && matches!(
                ctx.dataset.normalization_state,
                NormalizationState::Cp10kLog1p
                    | NormalizationState::Zscore
                    | NormalizationState::OtherNormalized
            )
        {
            out.push(LintFinding {
                rule_id: "M06-005b".into(),
                rule_version: "1.0.0".into(),
                category: "normalization".into(),
                severity: LintSeverity::Error,
                message: format!(
                    "Double-normalization blocked: requested '{op}' on data already in state {:?}.",
                    ctx.dataset.normalization_state
                ),
                evidence: BTreeMap::from([
                    ("requested_op".into(), Value::String(op.into())),
                    (
                        "current_state".into(),
                        serde_json::to_value(ctx.dataset.normalization_state).unwrap_or(Value::Null),
                    ),
                ]),
                remediation: "Start from the immutable raw_counts DatasetRevision or skip the duplicate normalization step.".into(),
                citation: "ADR-009 (Immutable Data Preparation)".into(),
                limitations: "Relies on recorded normalization_state metadata.".into(),
                field_path: Some("dataset.requested_normalization_op".into()),
            });
        }
    }

    // Block comparing raw counts against normalized expression in evaluation.
    if let Some(cmp_state) = ctx.dataset.comparison_normalization_state {
        if cmp_state != ctx.dataset.normalization_state
            && cmp_state != NormalizationState::NotApplicable
            && ctx.dataset.normalization_state != NormalizationState::NotApplicable
        {
            out.push(LintFinding {
                rule_id: "M06-005c".into(),
                rule_version: "1.0.0".into(),
                category: "normalization".into(),
                severity: LintSeverity::Error,
                message: format!(
                    "Normalization parity mismatch between predicted ({:?}) and observed ({:?}) expression.",
                    ctx.dataset.normalization_state, cmp_state
                ),
                evidence: BTreeMap::from([
                    ("primary_state".into(), serde_json::to_value(ctx.dataset.normalization_state).unwrap_or(Value::Null)),
                    ("comparison_state".into(), serde_json::to_value(cmp_state).unwrap_or(Value::Null)),
                ]),
                remediation: "Align both predicted and observed matrices to the same scale before computing delta metrics.".into(),
                citation: "SCIENTIFIC_MODELS.md (Metrics: do not compare raw counts with normalized expression)".into(),
                limitations: "Exact pseudocount and log-base parity should also be verified in artifact metadata.".into(),
                field_path: Some("dataset.comparison_normalization_state".into()),
            });
        }
    }
}

fn check_controls(ctx: &PreflightContext, out: &mut Vec<LintFinding>) {
    let requires_controls =
        ctx.adapter_id.starts_with("cellgemma") || ctx.task_id.contains("perturbation");
    if !requires_controls {
        return;
    }
    match ctx.dataset.has_matched_controls {
        Some(false) => out.push(LintFinding {
            rule_id: "M06-006".into(),
            rule_version: "1.0.0".into(),
            category: "controls".into(),
            severity: LintSeverity::Error,
            message: "Perturbation workflow requires matched unperturbed control profiles, but none are present.".into(),
            evidence: BTreeMap::from([("has_matched_controls".into(), Value::Bool(false))]),
            remediation: "Supply matched unperturbed/vehicle control expression vectors for the same cell context.".into(),
            citation: "docs/scientific-methodology.md §1.1 & §4.1".into(),
            limitations: "Does not verify biological equivalence of DMSO/non-targeting controls beyond annotation.".into(),
            field_path: Some("dataset.has_matched_controls".into()),
        }),
        None => out.push(LintFinding {
            rule_id: "M06-006".into(),
            rule_version: "1.0.0".into(),
            category: "controls".into(),
            severity: LintSeverity::Unknown,
            message: "Presence of matched unperturbed controls is unverified.".into(),
            evidence: BTreeMap::new(),
            remediation: "Verify control group annotation in dataset metadata before running perturbation prediction.".into(),
            citation: "docs/scientific-methodology.md §1.1 & §4.1".into(),
            limitations: "Control presence cannot be safely guessed from unlabeled rows.".into(),
            field_path: Some("dataset.has_matched_controls".into()),
        }),
        Some(true) => {}
    }
}

fn check_replicates(ctx: &PreflightContext, out: &mut Vec<LintFinding>) {
    match ctx.dataset.replicate_unit {
        None | Some(ReplicateUnit::None) => {
            if ctx.task_id.contains("eval") || ctx.task_id.contains("perturbation") {
                out.push(LintFinding {
                    rule_id: "M06-007".into(),
                    rule_version: "1.0.0".into(),
                    category: "replicate_metadata".into(),
                    severity: LintSeverity::Unknown,
                    message: "Independent replicate unit metadata is missing; statistical inference validity is unknown.".into(),
                    evidence: BTreeMap::new(),
                    remediation: "Annotate biological replicate unit (donor, well, batch, or condition).".into(),
                    citation: "Squair et al., Nature Communications 2021 (Pseudoreplication in single-cell DE); docs/scientific-methodology.md §4.3".into(),
                    limitations: "Does not infer sufficient sample size without a defined power design.".into(),
                    field_path: Some("dataset.replicate_unit".into()),
                });
            }
        }
        Some(ReplicateUnit::CellOnlyPseudoreplicate) => {
            out.push(LintFinding {
                rule_id: "M06-007".into(),
                rule_version: "1.0.0".into(),
                category: "replicate_metadata".into(),
                severity: LintSeverity::Warning,
                message: "Dataset contains cell-level pseudoreplicates only; inferential p-values will be suppressed to prevent false-positive inflation.".into(),
                evidence: BTreeMap::from([
                    ("replicate_unit".into(), Value::String("cell_only_pseudoreplicate".into())),
                    ("replicate_count".into(), serde_json::to_value(ctx.dataset.replicate_count).unwrap_or(Value::Null)),
                ]),
                remediation: "Aggregate by independent biological replicates (wells/donors) or acknowledge descriptive-only analysis.".into(),
                citation: "Squair et al., Nature Communications 2021; docs/scientific-methodology.md §4.3".into(),
                limitations: "Descriptive delta summaries remain valid; statistical significance testing does not.".into(),
                field_path: Some("dataset.replicate_unit".into()),
            });
        }
        Some(unit) => {
            if let Some(n) = ctx.dataset.replicate_count {
                if n < 3 {
                    out.push(LintFinding {
                        rule_id: "M06-007b".into(),
                        rule_version: "1.0.0".into(),
                        category: "replicate_metadata".into(),
                        severity: LintSeverity::Warning,
                        message: format!(
                            "Low biological replicate count (n = {n} for unit {:?}); inferential tests and bootstrap CIs are underpowered or suppressed.",
                            unit
                        ),
                        evidence: BTreeMap::from([
                            ("replicate_unit".into(), serde_json::to_value(unit).unwrap_or(Value::Null)),
                            ("replicate_count".into(), Value::from(n)),
                        ]),
                        remediation: "Interpret results descriptively or include additional independent biological replicates.".into(),
                        citation: "docs/scientific-methodology.md §4.3".into(),
                        limitations: "Having n >= 3 does NOT guarantee statistical power; power requires an explicit effect-size design.".into(),
                        field_path: Some("dataset.replicate_count".into()),
                    });
                }
            }
        }
    }
}

fn check_missingness(ctx: &PreflightContext, out: &mut Vec<LintFinding>) {
    match ctx.dataset.missing_fraction {
        None => {
            out.push(LintFinding {
                rule_id: "M06-008".into(),
                rule_version: "1.0.0".into(),
                category: "missingness".into(),
                severity: LintSeverity::Unknown,
                message: "Dataset missingness fraction has not been profiled yet.".into(),
                evidence: BTreeMap::new(),
                remediation: "Run dataset validation/profiling to compute exact missingness before modeling.".into(),
                citation: "SilicoKit Data Preparation rules".into(),
                limitations: "Distinguishes explicit NaN/null missingness from biological zero counts.".into(),
                field_path: Some("dataset.missing_fraction".into()),
            });
        }
        Some(frac) if !frac.is_finite() || frac < 0.0 || frac > 1.0 => {
            out.push(LintFinding {
                rule_id: "M06-008".into(),
                rule_version: "1.0.0".into(),
                category: "missingness".into(),
                severity: LintSeverity::Error,
                message: format!("Invalid or non-finite missingness fraction ({frac})."),
                evidence: BTreeMap::from([("missing_fraction".into(), Value::String(frac.to_string()))]),
                remediation: "Re-profile the dataset to obtain a valid finite missingness fraction in [0, 1].".into(),
                citation: "SilicoKit Preflight checks".into(),
                limitations: "Non-finite profiling metadata indicates corrupted or malformed inputs.".into(),
                field_path: Some("dataset.missing_fraction".into()),
            });
        }
        Some(frac) if frac > 0.50 => {
            out.push(LintFinding {
                rule_id: "M06-008".into(),
                rule_version: "1.0.0".into(),
                category: "missingness".into(),
                severity: LintSeverity::Error,
                message: format!("Excessive missingness ({:.1}% > 50%) blocks reliable inference.", frac * 100.0),
                evidence: BTreeMap::from([("missing_fraction".into(), Value::from(frac))]),
                remediation: "Filter missing features/observations explicitly in a DatasetRevision before running.".into(),
                citation: "SilicoKit Preflight checks".into(),
                limitations: "Threshold applies to NaN/null missingness, not sparse zero counts.".into(),
                field_path: Some("dataset.missing_fraction".into()),
            });
        }
        Some(frac) if frac > 0.05 => {
            out.push(LintFinding {
                rule_id: "M06-008".into(),
                rule_version: "1.0.0".into(),
                category: "missingness".into(),
                severity: LintSeverity::Warning,
                message: format!("Elevated missingness ({:.1}% > 5%) detected in input dataset.", frac * 100.0),
                evidence: BTreeMap::from([("missing_fraction".into(), Value::from(frac))]),
                remediation: "Document missing-value handling or filter incomplete rows/columns explicitly.".into(),
                citation: "SilicoKit Preflight checks".into(),
                limitations: "Missingness mechanism (MCAR vs MNAR) cannot be inferred from fraction alone.".into(),
                field_path: Some("dataset.missing_fraction".into()),
            });
        }
        Some(_) => {}
    }
}

fn check_train_test_leakage(ctx: &PreflightContext, out: &mut Vec<LintFinding>) {
    let has_split_info = ctx.dataset.train_perturbation_ids.is_some()
        || ctx.dataset.test_perturbation_ids.is_some()
        || ctx.dataset.train_cell_barcodes.is_some()
        || ctx.dataset.test_cell_barcodes.is_some();

    if !has_split_info {
        if ctx.task_id.contains("eval") || ctx.task_id.contains("valid") {
            out.push(LintFinding {
                rule_id: "M06-009".into(),
                rule_version: "1.0.0".into(),
                category: "train_test_leakage".into(),
                severity: LintSeverity::Unknown,
                message: "Train/fit and held-out split identifiers were not provided; split leakage cannot be audited.".into(),
                evidence: BTreeMap::new(),
                remediation: "Declare explicit fit_split and eval_split perturbation/barcode sets prior to evaluation.".into(),
                citation: "docs/scientific-methodology.md §4.2 (Mandatory Matched Baselines & Leakage Guard)".into(),
                limitations: "Even disjoint local splits do not rule out upstream model pretraining exposure.".into(),
                field_path: Some("dataset.train_perturbation_ids".into()),
            });
        }
        return;
    }

    if let (Some(train), Some(test)) = (
        ctx.dataset.train_perturbation_ids.as_ref(),
        ctx.dataset.test_perturbation_ids.as_ref(),
    ) {
        let train_set: HashSet<&str> = train.iter().map(String::as_str).collect();
        let mut overlap: Vec<String> = test
            .iter()
            .filter(|id| train_set.contains(id.as_str()))
            .cloned()
            .collect();
        overlap.sort();
        overlap.dedup();
        if !overlap.is_empty() {
            out.push(LintFinding {
                rule_id: "M06-009".into(),
                rule_version: "1.0.0".into(),
                category: "train_test_leakage".into(),
                severity: LintSeverity::Error,
                message: format!(
                    "Train/test perturbation overlap detected ({} shared IDs) — data leakage blocks evaluation.",
                    overlap.len()
                ),
                evidence: BTreeMap::from([
                    ("overlap_count".into(), Value::from(overlap.len())),
                    (
                        "sample_overlap_ids".into(),
                        serde_json::to_value(overlap.iter().take(10).collect::<Vec<_>>())
                            .unwrap_or(Value::Null),
                    ),
                ]),
                remediation: "Rebuild a strictly disjoint fit_split / eval_split partition before running baselines or evaluation.".into(),
                citation: "docs/scientific-methodology.md §4.2".into(),
                limitations: "Checks exact identifier overlap; synonymous compound/gene aliases require canonical ID mapping.".into(),
                field_path: Some("dataset.test_perturbation_ids".into()),
            });
        }
    }

    if let (Some(train_bc), Some(test_bc)) = (
        ctx.dataset.train_cell_barcodes.as_ref(),
        ctx.dataset.test_cell_barcodes.as_ref(),
    ) {
        let train_set: HashSet<&str> = train_bc.iter().map(String::as_str).collect();
        let overlap_count = test_bc
            .iter()
            .filter(|bc| train_set.contains(bc.as_str()))
            .count();
        if overlap_count > 0 {
            out.push(LintFinding {
                rule_id: "M06-009b".into(),
                rule_version: "1.0.0".into(),
                category: "train_test_leakage".into(),
                severity: LintSeverity::Error,
                message: format!(
                    "Cell barcode leakage detected: {overlap_count} barcodes appear in both train and test splits."
                ),
                evidence: BTreeMap::from([("barcode_overlap_count".into(), Value::from(overlap_count))]),
                remediation: "Ensure cell barcodes are strictly disjoint across train and held-out splits.".into(),
                citation: "docs/scientific-methodology.md §4.2".into(),
                limitations: "Requires unique cell barcodes across pooled libraries.".into(),
                field_path: Some("dataset.test_cell_barcodes".into()),
            });
        }
    }
}

fn check_confounders(ctx: &PreflightContext, out: &mut Vec<LintFinding>) {
    if !ctx.dataset.confounder_columns_checked {
        out.push(LintFinding {
            rule_id: "M06-010".into(),
            rule_version: "1.0.0".into(),
            category: "confounder_metadata".into(),
            severity: LintSeverity::Unknown,
            message: "Confounder metadata (batch, donor, plate, library) has not been inspected; confounding status is unknown.".into(),
            evidence: BTreeMap::new(),
            remediation: "Inspect batch/donor/plate alignment with perturbation labels in dataset metadata.".into(),
            citation: "SilicoKit Preflight checks; metadata alone cannot rule out confounding".into(),
            limitations: "Even when metadata shows no obvious batch alignment, unmeasured technical or biological confounders may still exist.".into(),
            field_path: Some("dataset.confounder_columns_checked".into()),
        });
    } else if !ctx.dataset.detected_confounder_flags.is_empty() {
        out.push(LintFinding {
            rule_id: "M06-010".into(),
            rule_version: "1.0.0".into(),
            category: "confounder_metadata".into(),
            severity: LintSeverity::Warning,
            message: format!(
                "Potential confounder metadata flags detected: {}.",
                ctx.dataset.detected_confounder_flags.join(", ")
            ),
            evidence: BTreeMap::from([(
                "flags".into(),
                serde_json::to_value(&ctx.dataset.detected_confounder_flags).unwrap_or(Value::Null),
            )]),
            remediation: "Stratify evaluation by batch/donor or explicitly document confounder limitations before proceeding.".into(),
            citation: "SilicoKit Preflight checks".into(),
            limitations: "Metadata screening detects declared covariate imbalance only; it cannot prove absence of hidden confounding.".into(),
            field_path: Some("dataset.detected_confounder_flags".into()),
        });
    }
}

fn check_input_shape(ctx: &PreflightContext, out: &mut Vec<LintFinding>) {
    if let (Some(rows), Some(cols)) = (ctx.dataset.row_count, ctx.dataset.col_count) {
        if rows == 0 || cols == 0 {
            out.push(LintFinding {
                rule_id: "M06-011".into(),
                rule_version: "1.0.0".into(),
                category: "input_shape".into(),
                severity: LintSeverity::Error,
                message: format!("Empty input matrix/table shape ({rows} x {cols}) cannot be executed."),
                evidence: BTreeMap::from([
                    ("row_count".into(), Value::from(rows)),
                    ("col_count".into(), Value::from(cols)),
                ]),
                remediation: "Verify input filtering criteria and supply non-empty inputs.".into(),
                citation: "SilicoKit Preflight checks".into(),
                limitations: "Shape check verifies non-zero dimensions only.".into(),
                field_path: Some("dataset.row_count".into()),
            });
        }
    }

    // ESM-2 max 1022 residue guard (docs/scientific-methodology.md §3).
    if ctx.adapter_id.starts_with("esm2") {
        if let Some(max_len) = ctx.dataset.max_sequence_length {
            if max_len > 1022 && ctx.dataset.explicit_length_policy.is_none() {
                out.push(LintFinding {
                    rule_id: "M06-011b".into(),
                    rule_version: "1.0.0".into(),
                    category: "input_shape".into(),
                    severity: LintSeverity::Error,
                    message: format!(
                        "Sequence length {max_len} exceeds ESM-2 maximum context of 1,022 residues (<cls> + <eos> occupy 2 of 1,024 tokens)."
                    ),
                    evidence: BTreeMap::from([
                        ("max_sequence_length".into(), Value::from(max_len)),
                        ("max_allowed".into(), Value::from(1022)),
                    ]),
                    remediation: "Select an explicit documented windowing or truncation policy (silent truncation is forbidden).".into(),
                    citation: "ESM-2 Model Card (facebook/esm2_t6_8M_UR50D); docs/scientific-methodology.md §3".into(),
                    limitations: "Windowing/truncation alters long-range residue context.".into(),
                    field_path: Some("dataset.max_sequence_length".into()),
                });
            }
        }
    }
}

fn check_precision_and_backend(ctx: &PreflightContext, out: &mut Vec<LintFinding>) {
    if !ctx.supported_backends.is_empty()
        && !ctx.supported_backends.contains(&ctx.backend_requested)
    {
        out.push(LintFinding {
            rule_id: "M06-012".into(),
            rule_version: "1.0.0".into(),
            category: "precision_and_backend".into(),
            severity: LintSeverity::Error,
            message: format!(
                "Requested backend {:?} is not supported by adapter '{}'.",
                ctx.backend_requested, ctx.adapter_id
            ),
            evidence: BTreeMap::from([
                ("backend_requested".into(), serde_json::to_value(ctx.backend_requested).unwrap_or(Value::Null)),
                ("supported_backends".into(), serde_json::to_value(&ctx.supported_backends).unwrap_or(Value::Null)),
            ]),
            remediation: "Choose a supported backend from the Compute picker.".into(),
            citation: "ADR-007 (Apple Silicon Backends)".into(),
            limitations: "Hardware runtime availability is verified separately at worker handshake.".into(),
            field_path: Some("backend_requested".into()),
        });
    }

    // Gemma 4 E4B PLE-safe quantization guard (docs/scientific-methodology.md §1.4).
    if ctx.adapter_id.starts_with("cellgemma") {
        if let Some(qlabel) = ctx.quantization_label.as_deref() {
            let ql = qlabel.to_ascii_lowercase();
            if !ql.contains("ple_safe") && !ql.contains("ple-safe") {
                out.push(LintFinding {
                    rule_id: "M06-012b".into(),
                    rule_version: "1.0.0".into(),
                    category: "precision_and_backend".into(),
                    severity: LintSeverity::Error,
                    message: format!(
                        "Quantization '{qlabel}' is unsafe for CellGemma E4B: Per-Layer Embeddings (embed*/per_layer_*) must remain in bfloat16."
                    ),
                    evidence: BTreeMap::from([("quantization_label".into(), Value::String(qlabel.into()))]),
                    remediation: "Use the reference bfloat16 PyTorch MPS backend or an explicitly labeled PLE-safe quantized variant.".into(),
                    citation: "docs/scientific-methodology.md §1.4 (Apple Silicon Precision & Quantization Policy)".into(),
                    limitations: "Even PLE-safe quantization requires parity comparison against bf16 reference.".into(),
                    field_path: Some("quantization_label".into()),
                });
            } else {
                out.push(LintFinding {
                    rule_id: "M06-012c".into(),
                    rule_version: "1.0.0".into(),
                    category: "precision_and_backend".into(),
                    severity: LintSeverity::Warning,
                    message: format!(
                        "Quantized variant '{qlabel}' selected instead of reference bfloat16; numerical parity against PyTorch bf16 reference should be reviewed."
                    ),
                    evidence: BTreeMap::from([
                        ("precision".into(), serde_json::to_value(ctx.precision).unwrap_or(Value::Null)),
                        ("quantization_label".into(), Value::String(qlabel.into())),
                    ]),
                    remediation: "Acknowledge quantized precision deviation or switch to reference bfloat16.".into(),
                    citation: "docs/scientific-methodology.md §1.4".into(),
                    limitations: "Quantization divergence can vary by cell context and perturbation.".into(),
                    field_path: Some("precision".into()),
                });
            }
        }
    }
}
