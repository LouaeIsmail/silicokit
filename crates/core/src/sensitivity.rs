use crate::domain::{
    AssertionStatus, ComputeBackend, EntityId, MetricRecord, NormalizationState, PrecisionDtype,
    Sha256Hex,
};
use crate::error::{CoreError, Result};
use crate::evidence::{compute_canonical_cache_key, CanonicalCacheKeyInput};
use crate::linter::{run_preflight, PreflightContext, PreflightReport};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

pub const DEFAULT_MAX_SENSITIVITY_BRANCHES: usize = 64;
pub const HARD_MAX_SENSITIVITY_BRANCHES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensitivityAxisKind {
    Filtering,
    Normalization,
    FeatureIntersection,
    Threshold,
    ModelVersion,
    Parameter,
    DatasetRevision,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensitivityAxis {
    pub name: String,
    pub kind: SensitivityAxisKind,
    pub values: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensitivityMatrixSpec {
    pub name: String,
    pub base_preflight: PreflightContext,
    pub base_params: BTreeMap<String, Value>,
    pub base_model_revision_sha: Option<String>,
    pub base_decoder_sha: Option<String>,
    pub base_env_lock_sha: Option<String>,
    pub base_upstream_digests: BTreeMap<String, Sha256Hex>,
    pub seed: Option<u64>,
    pub is_stochastic: bool,
    pub axes: Vec<SensitivityAxis>,
    pub max_branches: Option<usize>,
    /// Optional estimated compute seconds per non-cached runnable branch for cost preview.
    pub estimated_seconds_per_branch: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchPlanStatus {
    Runnable,
    CachedReuse,
    PreflightBlocked,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedSensitivityBranch {
    pub branch_id: String,
    pub branch_index: usize,
    pub assignments: BTreeMap<String, Value>,
    pub resolved_params: BTreeMap<String, Value>,
    pub cache_key: Sha256Hex,
    pub cache_hit_run_id: Option<EntityId>,
    pub preflight: PreflightReport,
    pub status: BranchPlanStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensitivityPlan {
    pub name: String,
    pub total_branches: usize,
    pub max_branches_cap: usize,
    pub runnable_branches: usize,
    pub cached_reuse_branches: usize,
    pub blocked_branches: usize,
    pub estimated_compute_seconds: Option<f64>,
    pub branches: Vec<PlannedSensitivityBranch>,
}

/// Generates a bounded Cartesian sensitivity matrix plan (M10):
/// - Enforces hard branch cap BEFORE materializing combinations.
/// - Applies axis overrides to each branch's params & M06 preflight context.
/// - Runs deterministic M06 preflight per branch (preserving blocked branches explicitly).
/// - Computes canonical upstream cache keys and matches against `existing_cache_runs`.
pub fn plan_sensitivity_matrix(
    spec: &SensitivityMatrixSpec,
    existing_cache_runs: &HashMap<Sha256Hex, EntityId>,
) -> Result<SensitivityPlan> {
    if spec.axes.is_empty() {
        return Err(CoreError::Validation(
            "sensitivity matrix requires at least one variation axis".into(),
        ));
    }

    let cap = spec
        .max_branches
        .unwrap_or(DEFAULT_MAX_SENSITIVITY_BRANCHES)
        .min(HARD_MAX_SENSITIVITY_BRANCHES);
    if cap == 0 {
        return Err(CoreError::Validation(
            "max_branches cap must be >= 1".into(),
        ));
    }

    let mut total_combos: usize = 1;
    for axis in &spec.axes {
        if axis.name.trim().is_empty() {
            return Err(CoreError::Validation(
                "sensitivity axis name cannot be empty".into(),
            ));
        }
        if axis.values.is_empty() {
            return Err(CoreError::Validation(format!(
                "sensitivity axis '{}' has no values",
                axis.name
            )));
        }
        total_combos = total_combos
            .checked_mul(axis.values.len())
            .ok_or_else(|| CoreError::Validation("sensitivity Cartesian size overflow".into()))?;
        if total_combos > cap {
            return Err(CoreError::Validation(format!(
                "sensitivity matrix exceeds max_branches cap ({total_combos} > {cap}); narrow axes or raise cap up to {HARD_MAX_SENSITIVITY_BRANCHES}"
            )));
        }
    }

    let mut combinations: Vec<Vec<(String, SensitivityAxisKind, Value)>> = vec![Vec::new()];
    for axis in &spec.axes {
        let mut next = Vec::with_capacity(combinations.len() * axis.values.len());
        for existing in &combinations {
            for val in &axis.values {
                let mut row = existing.clone();
                row.push((axis.name.clone(), axis.kind, val.clone()));
                next.push(row);
            }
        }
        combinations = next;
    }

    let mut branches = Vec::with_capacity(combinations.len());
    let mut runnable_branches = 0usize;
    let mut cached_reuse_branches = 0usize;
    let mut blocked_branches = 0usize;

    for (idx, combo) in combinations.into_iter().enumerate() {
        let mut assignments = BTreeMap::new();
        let mut params = spec.base_params.clone();
        let mut preflight_ctx = spec.base_preflight.clone();
        let mut model_sha = spec.base_model_revision_sha.clone();
        let mut upstream = spec.base_upstream_digests.clone();

        for (axis_name, kind, val) in combo {
            assignments.insert(axis_name.clone(), val.clone());
            params.insert(axis_name.clone(), val.clone());
            apply_axis_to_context(
                kind,
                &axis_name,
                &val,
                &mut preflight_ctx,
                &mut model_sha,
                &mut upstream,
            );
        }

        let preflight = run_preflight(&preflight_ctx);
        let cache_key = compute_canonical_cache_key(&CanonicalCacheKeyInput {
            node_type: "sensitivity_branch".into(),
            adapter_id: preflight_ctx.adapter_id.clone(),
            model_revision_sha: model_sha,
            decoder_sha: spec.base_decoder_sha.clone(),
            env_lock_sha: spec.base_env_lock_sha.clone(),
            normalized_params: params.clone(),
            seed: spec.seed,
            is_stochastic: spec.is_stochastic,
            precision: preflight_ctx.precision,
            backend_actual: preflight_ctx.backend_requested,
            upstream_artifact_sha256s: upstream,
        });

        let cache_hit_run_id = if !spec.is_stochastic {
            existing_cache_runs.get(&cache_key).cloned()
        } else {
            None
        };

        let status = if !preflight.can_execute {
            blocked_branches += 1;
            BranchPlanStatus::PreflightBlocked
        } else if cache_hit_run_id.is_some() {
            cached_reuse_branches += 1;
            BranchPlanStatus::CachedReuse
        } else {
            runnable_branches += 1;
            BranchPlanStatus::Runnable
        };

        branches.push(PlannedSensitivityBranch {
            branch_id: format!("branch_{:03}", idx + 1),
            branch_index: idx,
            assignments,
            resolved_params: params,
            cache_key,
            cache_hit_run_id,
            preflight,
            status,
        });
    }

    let estimated_compute_seconds = spec
        .estimated_seconds_per_branch
        .map(|sec| sec * (runnable_branches as f64));

    Ok(SensitivityPlan {
        name: spec.name.clone(),
        total_branches: branches.len(),
        max_branches_cap: cap,
        runnable_branches,
        cached_reuse_branches,
        blocked_branches,
        estimated_compute_seconds,
        branches,
    })
}

fn apply_axis_to_context(
    kind: SensitivityAxisKind,
    axis_name: &str,
    val: &Value,
    ctx: &mut PreflightContext,
    model_sha: &mut Option<String>,
    upstream: &mut BTreeMap<String, Sha256Hex>,
) {
    match kind {
        SensitivityAxisKind::Normalization => {
            if let Some(s) = val.as_str() {
                if let Ok(state) = serde_json::from_value::<NormalizationState>(Value::String(s.into())) {
                    ctx.dataset.normalization_state = state;
                } else {
                    ctx.dataset.requested_normalization_op = Some(s.to_string());
                }
            }
        }
        SensitivityAxisKind::ModelVersion => {
            if let Some(s) = val.as_str() {
                *model_sha = Some(s.to_string());
            }
        }
        SensitivityAxisKind::DatasetRevision => {
            if let Some(s) = val.as_str() {
                upstream.insert(format!("dataset:{axis_name}"), s.to_string());
            }
        }
        SensitivityAxisKind::Parameter => {
            if axis_name == "decoder_id" {
                ctx.decoder_id = val.as_str().map(str::to_string);
            } else if axis_name == "precision" {
                if let Ok(p) = serde_json::from_value::<PrecisionDtype>(val.clone()) {
                    ctx.precision = p;
                }
            } else if axis_name == "backend" {
                if let Ok(b) = serde_json::from_value::<ComputeBackend>(val.clone()) {
                    ctx.backend_requested = b;
                }
            }
        }
        SensitivityAxisKind::Filtering
        | SensitivityAxisKind::FeatureIntersection
        | SensitivityAxisKind::Threshold => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchExecutionState {
    Completed,
    CachedReuse,
    PreflightBlocked,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensitivityBranchOutcome {
    pub branch_id: String,
    pub assignments: BTreeMap<String, Value>,
    pub state: BranchExecutionState,
    pub run_id: Option<EntityId>,
    pub error_message: Option<String>,
    pub metrics: Vec<MetricRecord>,
    pub assertion_statuses: BTreeMap<String, AssertionStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StabilityClassification {
    StableAcrossTestedVariations,
    SensitiveAcrossTestedVariations,
    InsufficientFiniteBranches,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricSensitivitySummary {
    pub metric_key: String,
    pub unit: String,
    pub finite_branch_count: usize,
    pub min_value: Option<f64>,
    pub max_value: Option<f64>,
    pub median_value: Option<f64>,
    pub spread: Option<f64>,
    pub shared_denominators: Vec<u64>,
    pub denominator_consistent: bool,
    pub stability: StabilityClassification,
    pub caveat: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensitivityComparisonRow {
    pub branch_id: String,
    pub state: BranchExecutionState,
    pub assignments: BTreeMap<String, Value>,
    pub metric_values: BTreeMap<String, Option<f64>>,
    pub denominators: BTreeMap<String, u64>,
    pub assertion_statuses: BTreeMap<String, AssertionStatus>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensitivityComparisonTable {
    pub total_branches: usize,
    pub completed_branches: usize,
    pub failed_or_blocked_branches: usize,
    pub rows: Vec<SensitivityComparisonRow>,
    pub metric_summaries: Vec<MetricSensitivitySummary>,
    pub disclaimer: String,
}

/// Aggregates sensitivity branch outcomes into a cross-branch comparison table (M10).
/// Explicitly preserves failed, cancelled, and preflight-blocked branches alongside completed ones,
/// surfaces denominators, and never claims causal invariance or universal robustness.
pub fn aggregate_sensitivity_results(
    outcomes: &[SensitivityBranchOutcome],
    stability_spread_threshold: f64,
) -> SensitivityComparisonTable {
    let mut rows = Vec::with_capacity(outcomes.len());
    let mut completed_branches = 0usize;
    let mut failed_or_blocked_branches = 0usize;
    let mut per_metric_vals: BTreeMap<String, (String, Vec<f64>, Vec<u64>)> = BTreeMap::new();

    for outcome in outcomes {
        match outcome.state {
            BranchExecutionState::Completed | BranchExecutionState::CachedReuse => {
                completed_branches += 1;
            }
            BranchExecutionState::PreflightBlocked
            | BranchExecutionState::Failed
            | BranchExecutionState::Cancelled => {
                failed_or_blocked_branches += 1;
            }
        }

        let mut metric_values = BTreeMap::new();
        let mut denominators = BTreeMap::new();
        for m in &outcome.metrics {
            let finite_val = m.value_num.filter(|v| m.is_finite && v.is_finite());
            metric_values.insert(m.metric_key.clone(), finite_val);
            denominators.insert(m.metric_key.clone(), m.denominator_n);
            let entry = per_metric_vals
                .entry(m.metric_key.clone())
                .or_insert_with(|| (m.unit.clone(), Vec::new(), Vec::new()));
            entry.2.push(m.denominator_n);
            if let Some(v) = finite_val {
                entry.1.push(v);
            }
        }

        rows.push(SensitivityComparisonRow {
            branch_id: outcome.branch_id.clone(),
            state: outcome.state,
            assignments: outcome.assignments.clone(),
            metric_values,
            denominators,
            assertion_statuses: outcome.assertion_statuses.clone(),
            error_message: outcome.error_message.clone(),
        });
    }

    let mut metric_summaries = Vec::with_capacity(per_metric_vals.len());
    for (metric_key, (unit, mut vals, mut denoms)) in per_metric_vals {
        denoms.sort_unstable();
        denoms.dedup();
        let denominator_consistent = denoms.len() <= 1;

        vals.sort_by(|a, b| a.total_cmp(b));
        let finite_branch_count = vals.len();
        let (min_value, max_value, median_value, spread, stability) = if finite_branch_count < 2 {
            (
                vals.first().copied(),
                vals.last().copied(),
                vals.first().copied(),
                None,
                StabilityClassification::InsufficientFiniteBranches,
            )
        } else {
            let min_v = vals[0];
            let max_v = vals[finite_branch_count - 1];
            let med = if finite_branch_count % 2 == 1 {
                vals[finite_branch_count / 2]
            } else {
                0.5 * (vals[finite_branch_count / 2 - 1] + vals[finite_branch_count / 2])
            };
            let sp = max_v - min_v;
            let cls = if sp <= stability_spread_threshold {
                StabilityClassification::StableAcrossTestedVariations
            } else {
                StabilityClassification::SensitiveAcrossTestedVariations
            };
            (Some(min_v), Some(max_v), Some(med), Some(sp), cls)
        };

        let caveat = if !denominator_consistent {
            "Denominator differs across tested branches; interpret cross-branch spreads cautiously. Stability reflects only tested variations, never causal invariance.".into()
        } else {
            "Classification reflects only the bounded variations tested in this matrix, not causal invariance or universal robustness.".into()
        };

        metric_summaries.push(MetricSensitivitySummary {
            metric_key,
            unit,
            finite_branch_count,
            min_value,
            max_value,
            median_value,
            spread,
            shared_denominators: denoms,
            denominator_consistent,
            stability,
            caveat,
        });
    }

    SensitivityComparisonTable {
        total_branches: outcomes.len(),
        completed_branches,
        failed_or_blocked_branches,
        rows,
        metric_summaries,
        disclaimer: "Sensitivity matrix compares only the declared variations above and preserves all failed/blocked branches; stability does not establish causal invariance or biological truth.".into(),
    }
}
