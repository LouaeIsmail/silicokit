use crate::domain::{
    new_id, AssertionEvaluation, AssertionRevision, AssertionStatus, CriterionNode, EntityId,
    MetricRecord, Operand, SetOperand, Sha256Hex, SCHEMA_VERSION,
};
use crate::error::{CoreError, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const MAX_CRITERION_AST_DEPTH: usize = 16;

pub const MANDATORY_ASSERTION_CAVEAT: &str =
    "Computational criterion evaluated within declared split and tolerance; not statistical proof or biological validation.";

/// Explicit allowlist of trusted registered custom evaluators (no arbitrary eval ever).
pub const REGISTERED_EVALUATORS: &[&str] = &[
    "builtin.delta_pearson_improvement",
    "builtin.top_k_deg_overlap",
    "builtin.reproducibility_tolerance",
    "builtin.bootstrap_ci_above_zero",
];

/// Validates a `CriterionNode` AST statically before saving or evaluating.
/// Rejects NaN/Inf constants, negative tolerances, empty combinators, excessive nesting,
/// invalid identifier references, and unregistered custom evaluators.
pub fn validate_criterion_ast(node: &CriterionNode) -> Result<()> {
    validate_node_depth(node, 0)
}

fn validate_node_depth(node: &CriterionNode, depth: usize) -> Result<()> {
    if depth > MAX_CRITERION_AST_DEPTH {
        return Err(CoreError::Validation(format!(
            "criterion AST exceeds max nesting depth of {MAX_CRITERION_AST_DEPTH}"
        )));
    }
    match node {
        CriterionNode::Gt { left, right }
        | CriterionNode::Gte { left, right }
        | CriterionNode::Lt { left, right }
        | CriterionNode::Lte { left, right } => {
            validate_operand(left)?;
            validate_operand(right)?;
        }
        CriterionNode::Eq { left, right, tol } | CriterionNode::Neq { left, right, tol } => {
            validate_operand(left)?;
            validate_operand(right)?;
            if let Some(t) = tol {
                if !t.is_finite() || *t < 0.0 {
                    return Err(CoreError::Validation(format!(
                        "tolerance must be finite and >= 0, got {t}"
                    )));
                }
            }
        }
        CriterionNode::WithinTolerance {
            left,
            right,
            tolerance,
        } => {
            validate_operand(left)?;
            validate_operand(right)?;
            if !tolerance.is_finite() || *tolerance < 0.0 {
                return Err(CoreError::Validation(format!(
                    "within_tolerance requires finite tolerance >= 0, got {tolerance}"
                )));
            }
        }
        CriterionNode::DifferenceGte {
            left,
            right,
            threshold,
        }
        | CriterionNode::DifferenceLte {
            left,
            right,
            threshold,
        }
        | CriterionNode::RatioGte {
            left,
            right,
            threshold,
        }
        | CriterionNode::RatioLte {
            left,
            right,
            threshold,
        } => {
            validate_operand(left)?;
            validate_operand(right)?;
            if !threshold.is_finite() {
                return Err(CoreError::Validation("threshold must be finite".into()));
            }
        }
        CriterionNode::InRange {
            value, min, max, ..
        } => {
            validate_operand(value)?;
            if !min.is_finite() || !max.is_finite() || min > max {
                return Err(CoreError::Validation(format!(
                    "invalid range [{min}, {max}]"
                )));
            }
        }
        CriterionNode::IsFinite { value } => {
            validate_operand(value)?;
        }
        CriterionNode::SetOverlapGte {
            left,
            right,
            threshold,
            ..
        } => {
            validate_set_operand(left)?;
            validate_set_operand(right)?;
            if !threshold.is_finite() || !(0.0..=1.0).contains(threshold) {
                return Err(CoreError::Validation(format!(
                    "set_overlap_gte threshold must be in [0.0, 1.0], got {threshold}"
                )));
            }
        }
        CriterionNode::StatTestSupported {
            p_value_ref,
            alpha,
            test_name,
            min_independent_replicates,
            ..
        } => {
            validate_ref_key(p_value_ref)?;
            if !alpha.is_finite() || *alpha <= 0.0 || *alpha >= 1.0 {
                return Err(CoreError::Validation(format!(
                    "alpha must be finite in (0, 1), got {alpha}"
                )));
            }
            if test_name.trim().is_empty() {
                return Err(CoreError::Validation("test_name cannot be empty".into()));
            }
            if *min_independent_replicates < 2 {
                return Err(CoreError::Validation(
                    "min_independent_replicates must be >= 2".into(),
                ));
            }
        }
        CriterionNode::All { children } | CriterionNode::Any { children } => {
            if children.is_empty() {
                return Err(CoreError::Validation(
                    "logical combinator (all/any) requires at least one child".into(),
                ));
            }
            for child in children {
                validate_node_depth(child, depth + 1)?;
            }
        }
        CriterionNode::Not { child } => {
            validate_node_depth(child, depth + 1)?;
        }
        CriterionNode::RegisteredEvaluator { evaluator_id, .. } => {
            if !REGISTERED_EVALUATORS.contains(&evaluator_id.as_str()) {
                return Err(CoreError::Validation(format!(
                    "unregistered evaluator '{evaluator_id}' is forbidden (arbitrary code execution is not allowed)"
                )));
            }
        }
    }
    Ok(())
}

fn validate_operand(op: &Operand) -> Result<()> {
    match op {
        Operand::MetricRef { metric_ref } => validate_ref_key(metric_ref),
        Operand::BaselineRef { baseline_ref } => validate_ref_key(baseline_ref),
        Operand::Constant { value } => {
            if !value.is_finite() {
                return Err(CoreError::Validation(
                    "constant operand must be finite".into(),
                ));
            }
            Ok(())
        }
    }
}

fn validate_set_operand(op: &SetOperand) -> Result<()> {
    match op {
        SetOperand::MetricSetRef { metric_ref } => validate_ref_key(metric_ref),
        SetOperand::BaselineSetRef { baseline_ref } => validate_ref_key(baseline_ref),
        SetOperand::ConstantSet { items } => {
            if items.is_empty() {
                return Err(CoreError::Validation(
                    "constant set operand cannot be empty".into(),
                ));
            }
            Ok(())
        }
    }
}

fn validate_ref_key(key: &str) -> Result<()> {
    if key.is_empty()
        || key.len() > 256
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.'))
    {
        return Err(CoreError::Validation(format!(
            "invalid metric/baseline reference '{key}'"
        )));
    }
    Ok(())
}

/// Parses an `AssertionRevision` from YAML and validates its criterion AST.
pub fn parse_assertion_yaml(yaml_str: &str) -> Result<AssertionRevision> {
    let rev: AssertionRevision = serde_yaml::from_str(yaml_str)?;
    validate_criterion_ast(&rev.criterion_ast)?;
    Ok(rev)
}

/// Context passed to the deterministic assertion evaluator.
#[derive(Debug, Default)]
pub struct EvaluationContext<'a> {
    pub run_id: Option<EntityId>,
    pub metrics: HashMap<String, &'a MetricRecord>,
    pub baselines: HashMap<String, &'a MetricRecord>,
    pub dependency_digests: BTreeMap<String, Sha256Hex>,
}

impl<'a> EvaluationContext<'a> {
    pub fn from_records(
        run_id: Option<EntityId>,
        metrics: &'a [MetricRecord],
        baselines: &'a [MetricRecord],
        dependency_digests: BTreeMap<String, Sha256Hex>,
    ) -> Self {
        let mut m_map = HashMap::new();
        for m in metrics {
            m_map.insert(m.metric_key.clone(), m);
        }
        let mut b_map = HashMap::new();
        for b in baselines {
            b_map.insert(b.metric_key.clone(), b);
        }
        Self {
            run_id,
            metrics: m_map,
            baselines: b_map,
            dependency_digests,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TriState {
    True,
    False,
    Inconclusive,
}

/// Evaluates an `AssertionRevision` deterministically against immutable `MetricRecord`s.
/// Guarantees:
/// - Never executes arbitrary code.
/// - Any NaN, Inf, missing operand, unmet `min_denominator_n`, scope/split mismatch, or
///   pseudoreplication violation produces `AssertionStatus::Inconclusive`.
/// - Always attaches `MANDATORY_ASSERTION_CAVEAT`.
pub fn evaluate_assertion(
    revision: &AssertionRevision,
    ctx: &EvaluationContext<'_>,
) -> AssertionEvaluation {
    let mut caveats: Vec<String> = revision.caveats.clone();
    if !caveats.iter().any(|c| c == MANDATORY_ASSERTION_CAVEAT) {
        caveats.push(MANDATORY_ASSERTION_CAVEAT.to_string());
    }

    if let Err(err) = validate_criterion_ast(&revision.criterion_ast) {
        caveats.push(format!("ast_validation_error: {err}"));
        return AssertionEvaluation {
            id: new_id("aeval"),
            schema_version: SCHEMA_VERSION,
            project_id: revision.project_id.clone(),
            assertion_revision_id: revision.id.clone(),
            run_id: ctx.run_id.clone(),
            status: AssertionStatus::Error,
            observed_value: None,
            baseline_value: None,
            computed_delta: None,
            caveats,
            dependency_digests: ctx.dependency_digests.clone(),
            evaluated_at: Utc::now(),
            stale_since: None,
            stale_reason: None,
        };
    }

    let primary_metric = ctx.metrics.get(&revision.metric_ref).copied();
    let baseline_metric = revision
        .baseline_ref
        .as_deref()
        .and_then(|k| ctx.baselines.get(k).copied().or_else(|| ctx.metrics.get(k).copied()));

    let observed_value = primary_metric.and_then(|m| {
        m.value_num
            .map(Value::from)
            .or_else(|| m.value_json.clone())
    });
    let baseline_value = baseline_metric.and_then(|m| {
        m.value_num
            .map(Value::from)
            .or_else(|| m.value_json.clone())
    });
    let computed_delta = match (
        primary_metric.and_then(|m| m.value_num),
        baseline_metric.and_then(|m| m.value_num),
    ) {
        (Some(o), Some(b)) if o.is_finite() && b.is_finite() => Some(o - b),
        _ => None,
    };

    // Scope & denominator parity checks before running predicate.
    let mut scope_inconclusive = false;
    if let Some(m) = primary_metric {
        if let Some(ref req_split) = revision.scope.evaluation_split {
            if m.split_id.as_deref() != Some(req_split.as_str()) {
                caveats.push(format!(
                    "scope_split_mismatch: expected '{}', metric has {:?}",
                    req_split, m.split_id
                ));
                scope_inconclusive = true;
            }
        }
        if let Some(ref req_genes) = revision.scope.gene_set {
            if m.gene_set_label.as_deref() != Some(req_genes.as_str()) {
                caveats.push(format!(
                    "scope_gene_set_mismatch: expected '{}', metric has {:?}",
                    req_genes, m.gene_set_label
                ));
                scope_inconclusive = true;
            }
        }
        if let Some(min_n) = revision.scope.min_denominator_n {
            if m.denominator_n < min_n {
                caveats.push(format!(
                    "insufficient_denominator: metric denominator_n={} < min_denominator_n={min_n}",
                    m.denominator_n
                ));
                scope_inconclusive = true;
            }
        }
    }

    if let (Some(m), Some(b)) = (primary_metric, baseline_metric) {
        if m.split_id != b.split_id {
            caveats.push(format!(
                "baseline_split_mismatch: metric split {:?} != baseline split {:?}",
                m.split_id, b.split_id
            ));
            scope_inconclusive = true;
        }
        if m.normalization_state.is_some()
            && b.normalization_state.is_some()
            && m.normalization_state != b.normalization_state
        {
            caveats.push(format!(
                "baseline_normalization_mismatch: metric {:?} != baseline {:?}",
                m.normalization_state, b.normalization_state
            ));
            scope_inconclusive = true;
        }
        if m.gene_set_label.is_some()
            && b.gene_set_label.is_some()
            && m.gene_set_label != b.gene_set_label
        {
            caveats.push(format!(
                "baseline_gene_set_mismatch: metric {:?} != baseline {:?}",
                m.gene_set_label, b.gene_set_label
            ));
            scope_inconclusive = true;
        }
    }

    let status = if scope_inconclusive {
        AssertionStatus::Inconclusive
    } else {
        match eval_node(&revision.criterion_ast, ctx, &mut caveats) {
            TriState::True => AssertionStatus::CriterionMet,
            TriState::False => AssertionStatus::CriterionNotMet,
            TriState::Inconclusive => AssertionStatus::Inconclusive,
        }
    };

    AssertionEvaluation {
        id: new_id("aeval"),
        schema_version: SCHEMA_VERSION,
        project_id: revision.project_id.clone(),
        assertion_revision_id: revision.id.clone(),
        run_id: ctx.run_id.clone(),
        status,
        observed_value,
        baseline_value,
        computed_delta,
        caveats,
        dependency_digests: ctx.dependency_digests.clone(),
        evaluated_at: Utc::now(),
        stale_since: None,
        stale_reason: None,
    }
}

fn eval_node(
    node: &CriterionNode,
    ctx: &EvaluationContext<'_>,
    caveats: &mut Vec<String>,
) -> TriState {
    match node {
        CriterionNode::Gt { left, right } => compare_binary(left, right, ctx, caveats, |l, r| l > r),
        CriterionNode::Gte { left, right } => {
            compare_binary(left, right, ctx, caveats, |l, r| l >= r)
        }
        CriterionNode::Lt { left, right } => compare_binary(left, right, ctx, caveats, |l, r| l < r),
        CriterionNode::Lte { left, right } => {
            compare_binary(left, right, ctx, caveats, |l, r| l <= r)
        }
        CriterionNode::Eq { left, right, tol } => {
            let eps = tol.unwrap_or(1e-12);
            compare_binary(left, right, ctx, caveats, |l, r| (l - r).abs() <= eps)
        }
        CriterionNode::Neq { left, right, tol } => {
            let eps = tol.unwrap_or(1e-12);
            compare_binary(left, right, ctx, caveats, |l, r| (l - r).abs() > eps)
        }
        CriterionNode::WithinTolerance {
            left,
            right,
            tolerance,
        } => compare_binary(left, right, ctx, caveats, |l, r| (l - r).abs() <= *tolerance),
        CriterionNode::DifferenceGte {
            left,
            right,
            threshold,
        } => compare_binary(left, right, ctx, caveats, |l, r| (l - r) >= *threshold),
        CriterionNode::DifferenceLte {
            left,
            right,
            threshold,
        } => compare_binary(left, right, ctx, caveats, |l, r| (l - r) <= *threshold),
        CriterionNode::RatioGte {
            left,
            right,
            threshold,
        } => eval_ratio(left, right, ctx, caveats, |ratio| ratio >= *threshold),
        CriterionNode::RatioLte {
            left,
            right,
            threshold,
        } => eval_ratio(left, right, ctx, caveats, |ratio| ratio <= *threshold),
        CriterionNode::InRange {
            value,
            min,
            max,
            inclusive_min,
            inclusive_max,
        } => match resolve_numeric(value, ctx, caveats) {
            Some(v) => {
                let lo = if *inclusive_min { v >= *min } else { v > *min };
                let hi = if *inclusive_max { v <= *max } else { v < *max };
                if lo && hi {
                    TriState::True
                } else {
                    TriState::False
                }
            }
            None => TriState::Inconclusive,
        },
        CriterionNode::IsFinite { value } => match resolve_raw_numeric(value, ctx) {
            Some(Some(v)) if v.is_finite() => TriState::True,
            Some(_) => TriState::False,
            None => {
                caveats.push("missing_operand_for_is_finite".into());
                TriState::Inconclusive
            }
        },
        CriterionNode::SetOverlapGte {
            left,
            right,
            threshold,
            use_jaccard,
        } => {
            let Some(s_left) = resolve_set(left, ctx, caveats) else {
                return TriState::Inconclusive;
            };
            let Some(s_right) = resolve_set(right, ctx, caveats) else {
                return TriState::Inconclusive;
            };
            if s_left.is_empty() || s_right.is_empty() {
                caveats.push("empty_set_operand_inconclusive".into());
                return TriState::Inconclusive;
            }
            let intersection = s_left.intersection(&s_right).count() as f64;
            let score = if *use_jaccard {
                let union = s_left.union(&s_right).count() as f64;
                if union == 0.0 {
                    return TriState::Inconclusive;
                }
                intersection / union
            } else {
                let denom = s_left.len().min(s_right.len()) as f64;
                intersection / denom
            };
            if score >= *threshold {
                TriState::True
            } else {
                TriState::False
            }
        }
        CriterionNode::StatTestSupported {
            p_value_ref,
            alpha,
            test_name,
            min_independent_replicates,
            require_fdr_adjusted,
        } => {
            let Some(rec) = ctx.metrics.get(p_value_ref).copied() else {
                caveats.push(format!("missing_stat_metric: '{p_value_ref}'"));
                return TriState::Inconclusive;
            };
            if rec.replicate_unit == "cell_only_pseudoreplicate" || rec.replicate_unit == "none" {
                caveats.push(format!(
                    "pseudoreplication_guard: test '{test_name}' rejected because replicate_unit is '{}'",
                    rec.replicate_unit
                ));
                return TriState::Inconclusive;
            }
            if rec.denominator_n < *min_independent_replicates {
                caveats.push(format!(
                    "insufficient_replicates: n={} < required {min_independent_replicates} for '{test_name}'",
                    rec.denominator_n
                ));
                return TriState::Inconclusive;
            }
            if *require_fdr_adjusted
                && !rec.metric_key.to_ascii_lowercase().contains("fdr")
                && !rec.metric_key.to_ascii_lowercase().contains("adj")
                && !rec.formula.to_ascii_lowercase().contains("benjamini")
            {
                caveats.push(format!(
                    "fdr_adjustment_required: metric '{}' does not declare FDR/BH adjustment",
                    rec.metric_key
                ));
                return TriState::Inconclusive;
            }
            match rec.value_num {
                Some(p) if rec.is_finite && p.is_finite() && (0.0..=1.0).contains(&p) => {
                    if p <= *alpha {
                        TriState::True
                    } else {
                        TriState::False
                    }
                }
                _ => {
                    caveats.push(format!("nonfinite_or_invalid_p_value: '{p_value_ref}'"));
                    TriState::Inconclusive
                }
            }
        }
        CriterionNode::All { children } => {
            let mut saw_inconclusive = false;
            for c in children {
                match eval_node(c, ctx, caveats) {
                    TriState::False => return TriState::False,
                    TriState::Inconclusive => saw_inconclusive = true,
                    TriState::True => {}
                }
            }
            if saw_inconclusive {
                TriState::Inconclusive
            } else {
                TriState::True
            }
        }
        CriterionNode::Any { children } => {
            let mut saw_inconclusive = false;
            for c in children {
                match eval_node(c, ctx, caveats) {
                    TriState::True => return TriState::True,
                    TriState::Inconclusive => saw_inconclusive = true,
                    TriState::False => {}
                }
            }
            if saw_inconclusive {
                TriState::Inconclusive
            } else {
                TriState::False
            }
        }
        CriterionNode::Not { child } => match eval_node(child, ctx, caveats) {
            TriState::True => TriState::False,
            TriState::False => TriState::True,
            TriState::Inconclusive => TriState::Inconclusive,
        },
        CriterionNode::RegisteredEvaluator {
            evaluator_id,
            params,
        } => eval_registered(evaluator_id, params, ctx, caveats),
    }
}

fn eval_registered(
    evaluator_id: &str,
    params: &BTreeMap<String, Value>,
    ctx: &EvaluationContext<'_>,
    caveats: &mut Vec<String>,
) -> TriState {
    match evaluator_id {
        "builtin.bootstrap_ci_above_zero" => {
            let Some(key) = params.get("metric_ref").and_then(|v| v.as_str()) else {
                caveats.push("registered_evaluator missing metric_ref".into());
                return TriState::Inconclusive;
            };
            let Some(rec) = ctx.metrics.get(key).copied() else {
                caveats.push(format!("missing metric '{key}'"));
                return TriState::Inconclusive;
            };
            let Some(ref ci) = rec.uncertainty else {
                caveats.push(format!("metric '{key}' has no bootstrap CI interval"));
                return TriState::Inconclusive;
            };
            if !ci.ci_low.is_finite() || !ci.ci_high.is_finite() {
                caveats.push("nonfinite CI bounds".into());
                return TriState::Inconclusive;
            }
            if ci.ci_low > 0.0 {
                TriState::True
            } else {
                TriState::False
            }
        }
        _ => {
            caveats.push(format!(
                "registered evaluator '{evaluator_id}' requires external worker execution result"
            ));
            TriState::Inconclusive
        }
    }
}

fn compare_binary<F>(
    left: &Operand,
    right: &Operand,
    ctx: &EvaluationContext<'_>,
    caveats: &mut Vec<String>,
    cmp: F,
) -> TriState
where
    F: FnOnce(f64, f64) -> bool,
{
    let Some(l) = resolve_numeric(left, ctx, caveats) else {
        return TriState::Inconclusive;
    };
    let Some(r) = resolve_numeric(right, ctx, caveats) else {
        return TriState::Inconclusive;
    };
    if cmp(l, r) {
        TriState::True
    } else {
        TriState::False
    }
}

fn eval_ratio<F>(
    left: &Operand,
    right: &Operand,
    ctx: &EvaluationContext<'_>,
    caveats: &mut Vec<String>,
    cmp: F,
) -> TriState
where
    F: FnOnce(f64) -> bool,
{
    let Some(l) = resolve_numeric(left, ctx, caveats) else {
        return TriState::Inconclusive;
    };
    let Some(r) = resolve_numeric(right, ctx, caveats) else {
        return TriState::Inconclusive;
    };
    if r.abs() < f64::EPSILON {
        caveats.push("ratio_denominator_zero_inconclusive".into());
        return TriState::Inconclusive;
    }
    let ratio = l / r;
    if !ratio.is_finite() {
        caveats.push("ratio_nonfinite_inconclusive".into());
        return TriState::Inconclusive;
    }
    if cmp(ratio) {
        TriState::True
    } else {
        TriState::False
    }
}

fn resolve_numeric(
    op: &Operand,
    ctx: &EvaluationContext<'_>,
    caveats: &mut Vec<String>,
) -> Option<f64> {
    match op {
        Operand::Constant { value } => {
            if value.is_finite() {
                Some(*value)
            } else {
                caveats.push("nonfinite_constant_operand".into());
                None
            }
        }
        Operand::MetricRef { metric_ref } => match ctx.metrics.get(metric_ref).copied() {
            Some(rec) => match rec.value_num {
                Some(v) if rec.is_finite && v.is_finite() => Some(v),
                _ => {
                    caveats.push(format!("nonfinite_metric_value: '{metric_ref}'"));
                    None
                }
            },
            None => {
                caveats.push(format!("missing_metric: '{metric_ref}'"));
                None
            }
        },
        Operand::BaselineRef { baseline_ref } => {
            let rec = ctx
                .baselines
                .get(baseline_ref)
                .copied()
                .or_else(|| ctx.metrics.get(baseline_ref).copied());
            match rec {
                Some(r) => match r.value_num {
                    Some(v) if r.is_finite && v.is_finite() => Some(v),
                    _ => {
                        caveats.push(format!("nonfinite_baseline_value: '{baseline_ref}'"));
                        None
                    }
                },
                None => {
                    caveats.push(format!("missing_baseline: '{baseline_ref}'"));
                    None
                }
            }
        }
    }
}

fn resolve_raw_numeric(op: &Operand, ctx: &EvaluationContext<'_>) -> Option<Option<f64>> {
    match op {
        Operand::Constant { value } => Some(Some(*value)),
        Operand::MetricRef { metric_ref } => ctx.metrics.get(metric_ref).map(|r| {
            if r.is_finite {
                r.value_num
            } else {
                Some(f64::NAN)
            }
        }),
        Operand::BaselineRef { baseline_ref } => ctx
            .baselines
            .get(baseline_ref)
            .or_else(|| ctx.metrics.get(baseline_ref))
            .map(|r| if r.is_finite { r.value_num } else { Some(f64::NAN) }),
    }
}

fn resolve_set(
    op: &SetOperand,
    ctx: &EvaluationContext<'_>,
    caveats: &mut Vec<String>,
) -> Option<HashSet<String>> {
    match op {
        SetOperand::ConstantSet { items } => Some(items.iter().cloned().collect()),
        SetOperand::MetricSetRef { metric_ref } => {
            extract_string_set(ctx.metrics.get(metric_ref).copied(), metric_ref, caveats)
        }
        SetOperand::BaselineSetRef { baseline_ref } => {
            let rec = ctx
                .baselines
                .get(baseline_ref)
                .copied()
                .or_else(|| ctx.metrics.get(baseline_ref).copied());
            extract_string_set(rec, baseline_ref, caveats)
        }
    }
}

fn extract_string_set(
    rec: Option<&MetricRecord>,
    key: &str,
    caveats: &mut Vec<String>,
) -> Option<HashSet<String>> {
    let Some(r) = rec else {
        caveats.push(format!("missing_set_metric: '{key}'"));
        return None;
    };
    let Some(Value::Array(arr)) = r.value_json.as_ref() else {
        caveats.push(format!("metric '{key}' does not contain a JSON array of set items"));
        return None;
    };
    let mut set = HashSet::with_capacity(arr.len());
    for v in arr {
        if let Some(s) = v.as_str() {
            set.insert(s.to_string());
        }
    }
    Some(set)
}

/// Diff between two historical evaluations of an assertion (e.g., before and after threshold edit or upstream rerun).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvaluationDiff {
    pub previous_evaluation_id: EntityId,
    pub current_evaluation_id: EntityId,
    pub previous_status: AssertionStatus,
    pub current_status: AssertionStatus,
    pub status_changed: bool,
    pub observed_changed: bool,
    pub delta_change: Option<f64>,
    pub summary: Value,
}

pub fn diff_evaluations(
    previous: &AssertionEvaluation,
    current: &AssertionEvaluation,
) -> EvaluationDiff {
    let status_changed = previous.status != current.status;
    let observed_changed = previous.observed_value != current.observed_value;
    let delta_change = match (previous.computed_delta, current.computed_delta) {
        (Some(a), Some(b)) if a.is_finite() && b.is_finite() => Some(b - a),
        _ => None,
    };
    EvaluationDiff {
        previous_evaluation_id: previous.id.clone(),
        current_evaluation_id: current.id.clone(),
        previous_status: previous.status,
        current_status: current.status,
        status_changed,
        observed_changed,
        delta_change,
        summary: json!({
            "previous_revision_id": previous.assertion_revision_id,
            "current_revision_id": current.assertion_revision_id,
            "previous_status": previous.status,
            "current_status": current.status,
            "observed_changed": observed_changed,
        }),
    }
}
