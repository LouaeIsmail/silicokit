use crate::assertions::{
    diff_evaluations, evaluate_assertion, validate_criterion_ast, EvaluationContext, EvaluationDiff,
};
use crate::domain::{
    canonical_json_sha256, new_id, AssertionEvaluation, AssertionRevision, ComputeBackend,
    CriterionNode, EntityId, EvidenceEdge, EvidenceEdgeType, EvidenceSourceKind,
    EvidenceTargetKind, MetricRecord, PrecisionDtype, Sha256Hex, SCHEMA_VERSION,
};
use crate::error::{CoreError, Result};
use crate::store::ProjectStore;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use tracing::info;

/// Validates that a directed graph of node IDs -> downstream edges is acyclic (a DAG)
/// and returns a topological ordering.
pub fn topological_sort(nodes: &[String], edges: &[(String, String)]) -> Result<Vec<String>> {
    let mut indegree: HashMap<&str, usize> = nodes.iter().map(|n| (n.as_str(), 0)).collect();
    let mut adj: HashMap<&str, Vec<&str>> = nodes.iter().map(|n| (n.as_str(), Vec::new())).collect();

    for (src, dst) in edges {
        if let (Some(list), Some(deg)) = (adj.get_mut(src.as_str()), indegree.get_mut(dst.as_str()))
        {
            list.push(dst.as_str());
            *deg += 1;
        }
    }

    let mut queue: VecDeque<&str> = nodes
        .iter()
        .filter_map(|n| {
            let key = n.as_str();
            if indegree.get(key).copied() == Some(0) {
                Some(key)
            } else {
                None
            }
        })
        .collect();

    let mut order = Vec::with_capacity(nodes.len());
    while let Some(node) = queue.pop_front() {
        order.push(node.to_string());
        if let Some(neighbors) = adj.get(node) {
            for &next in neighbors {
                if let Some(deg) = indegree.get_mut(next) {
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push_back(next);
                    }
                }
            }
        }
    }

    if order.len() != nodes.len() {
        let visited: HashSet<&str> = order.iter().map(String::as_str).collect();
        let cycle_node = nodes
            .iter()
            .find(|n| !visited.contains(n.as_str()))
            .cloned()
            .unwrap_or_default();
        return Err(CoreError::GraphCycle(cycle_node));
    }

    Ok(order)
}

/// Canonical cache-key inputs per ADR-008.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CanonicalCacheKeyInput {
    pub node_type: String,
    pub adapter_id: String,
    pub model_revision_sha: Option<String>,
    pub decoder_sha: Option<String>,
    pub env_lock_sha: Option<String>,
    pub normalized_params: BTreeMap<String, Value>,
    pub seed: Option<u64>,
    pub is_stochastic: bool,
    pub precision: PrecisionDtype,
    pub backend_actual: ComputeBackend,
    pub upstream_artifact_sha256s: BTreeMap<String, Sha256Hex>,
}

/// Computes a deterministic SHA-256 canonical cache key over sorted JSON fields.
pub fn compute_canonical_cache_key(input: &CanonicalCacheKeyInput) -> Sha256Hex {
    let val = serde_json::to_value(input).unwrap_or_else(|_| json!({}));
    canonical_json_sha256(&val)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StalePropagationReport {
    pub root_changed_entity_id: EntityId,
    pub visited_entity_ids: Vec<EntityId>,
    pub staled_evaluation_ids: Vec<EntityId>,
    pub reason: String,
}

/// Traverses `evidence_edges` forward from `changed_entity_id` and marks every transitively
/// reachable `AssertionEvaluation` (and evaluations belonging to reachable `AssertionRevision`s
/// or `Run`s) as `AssertionStatus::Stale`, preserving all historical evaluation rows.
pub fn propagate_stale_downstream(
    store: &mut ProjectStore,
    changed_entity_id: &str,
    reason: impl Into<String>,
) -> Result<StalePropagationReport> {
    let reason = reason.into();
    let edges = store.list_evidence_edges()?;
    let mut adj: HashMap<&str, Vec<&EvidenceEdge>> = HashMap::new();
    for edge in &edges {
        adj.entry(edge.source_id.as_str()).or_default().push(edge);
    }

    let mut visited: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    visited.insert(changed_entity_id.to_string());
    queue.push_back(changed_entity_id.to_string());

    let mut reached_eval_ids: HashSet<String> = HashSet::new();
    let mut reached_assertion_rev_ids: HashSet<String> = HashSet::new();

    while let Some(curr) = queue.pop_front() {
        if let Some(outgoing) = adj.get(curr.as_str()) {
            for edge in outgoing {
                match edge.target_kind {
                    EvidenceTargetKind::AssertionEvaluation => {
                        reached_eval_ids.insert(edge.target_id.clone());
                    }
                    EvidenceTargetKind::AssertionRevision => {
                        reached_assertion_rev_ids.insert(edge.target_id.clone());
                    }
                    _ => {}
                }
                if visited.insert(edge.target_id.clone()) {
                    queue.push_back(edge.target_id.clone());
                }
            }
        }
    }

    // Include evaluations attached to any transitively reached AssertionRevision or Run.
    let all_evals = store.list_all_assertion_evaluations()?;
    for ev in &all_evals {
        if reached_assertion_rev_ids.contains(&ev.assertion_revision_id)
            || ev.run_id.as_ref().is_some_and(|rid| visited.contains(rid))
        {
            reached_eval_ids.insert(ev.id.clone());
        }
    }

    let now = Utc::now();
    let mut staled_evaluation_ids: Vec<EntityId> = reached_eval_ids.into_iter().collect();
    staled_evaluation_ids.sort();
    for eval_id in &staled_evaluation_ids {
        store.mark_evaluation_stale(eval_id, &reason, now)?;
    }

    let mut visited_list: Vec<EntityId> = visited.into_iter().collect();
    visited_list.sort();

    info!(
        root = changed_entity_id,
        staled = staled_evaluation_ids.len(),
        "propagated stale status across evidence DAG"
    );

    Ok(StalePropagationReport {
        root_changed_entity_id: changed_entity_id.to_string(),
        visited_entity_ids: visited_list,
        staled_evaluation_ids,
        reason,
    })
}

/// Outcome of a threshold-only assertion update: new `AssertionRevision`, new `AssertionEvaluation`
/// computed directly from existing immutable `MetricRecord`s (zero inference rerun), and optional diff.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThresholdReevalOutcome {
    pub new_revision: AssertionRevision,
    pub new_evaluation: AssertionEvaluation,
    pub diff_from_previous: Option<EvaluationDiff>,
    pub reused_existing_metrics: bool,
}

/// Creates a new `AssertionRevision` with an updated threshold/criterion AST and re-evaluates it
/// immediately against existing immutable `MetricRecord`s without rerunning upstream inference (M08/T07).
/// Historical revisions and evaluations are retained untouched for diffing.
pub fn reevaluate_assertion_threshold_only(
    store: &mut ProjectStore,
    previous_revision_id: &str,
    new_criterion_ast: CriterionNode,
    new_rationale: impl Into<String>,
    metrics: &[MetricRecord],
    baselines: &[MetricRecord],
) -> Result<ThresholdReevalOutcome> {
    validate_criterion_ast(&new_criterion_ast)?;
    let prev_rev = store.get_assertion_revision(previous_revision_id)?;
    let prev_evals = store.list_evaluations_for_revision(previous_revision_id)?;
    let prev_latest = prev_evals.last().cloned();

    let new_rev = AssertionRevision {
        id: new_id("arev"),
        schema_version: SCHEMA_VERSION,
        project_id: prev_rev.project_id.clone(),
        assertion_id: prev_rev.assertion_id.clone(),
        version_num: prev_rev.version_num + 1,
        parent_revision_id: Some(prev_rev.id.clone()),
        claim_text: prev_rev.claim_text.clone(),
        metric_ref: prev_rev.metric_ref.clone(),
        baseline_ref: prev_rev.baseline_ref.clone(),
        criterion_ast: new_criterion_ast,
        scope: prev_rev.scope.clone(),
        rationale: new_rationale.into(),
        evaluator_id: prev_rev.evaluator_id.clone(),
        metric_implementation: prev_rev.metric_implementation.clone(),
        metric_version: prev_rev.metric_version.clone(),
        parameters: prev_rev.parameters.clone(),
        input_artifact_ids: prev_rev.input_artifact_ids.clone(),
        caveats: prev_rev.caveats.clone(),
        created_at: Utc::now(),
    };
    store.insert_assertion_revision(&new_rev)?;

    let dep_digests = prev_latest
        .as_ref()
        .map(|e| e.dependency_digests.clone())
        .unwrap_or_default();
    let run_id = prev_latest.as_ref().and_then(|e| e.run_id.clone());

    let ctx = EvaluationContext::from_records(run_id, metrics, baselines, dep_digests);
    let new_eval = evaluate_assertion(&new_rev, &ctx);
    store.insert_assertion_evaluation(&new_eval)?;

    // Record lineage edges linking the new revision and evaluation without disturbing historical rows.
    let rev_edge = EvidenceEdge {
        id: new_id("edge"),
        schema_version: SCHEMA_VERSION,
        project_id: new_rev.project_id.clone(),
        source_kind: EvidenceSourceKind::AssertionRevision,
        source_id: prev_rev.id.clone(),
        target_kind: EvidenceTargetKind::AssertionRevision,
        target_id: new_rev.id.clone(),
        edge_type: EvidenceEdgeType::DerivedFrom,
        metadata: Some(BTreeMap::from([(
            "threshold_only_edit".into(),
            Value::Bool(true),
        )])),
        created_at: Utc::now(),
    };
    store.insert_evidence_edge(&rev_edge)?;

    let eval_edge = EvidenceEdge {
        id: new_id("edge"),
        schema_version: SCHEMA_VERSION,
        project_id: new_rev.project_id.clone(),
        source_kind: EvidenceSourceKind::AssertionRevision,
        source_id: new_rev.id.clone(),
        target_kind: EvidenceTargetKind::AssertionEvaluation,
        target_id: new_eval.id.clone(),
        edge_type: EvidenceEdgeType::EvaluatedBy,
        metadata: None,
        created_at: Utc::now(),
    };
    store.insert_evidence_edge(&eval_edge)?;

    let diff_from_previous = prev_latest.as_ref().map(|p| diff_evaluations(p, &new_eval));

    Ok(ThresholdReevalOutcome {
        new_revision: new_rev,
        new_evaluation: new_eval,
        diff_from_previous,
        reused_existing_metrics: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_dag() {
        let nodes = vec!["input".into(), "prep".into(), "run".into(), "assert".into()];
        let edges = vec![
            ("input".into(), "prep".into()),
            ("prep".into(), "run".into()),
            ("run".into(), "assert".into()),
        ];
        let order = topological_sort(&nodes, &edges).expect("valid dag");
        assert_eq!(order, vec!["input", "prep", "run", "assert"]);
    }

    #[test]
    fn rejects_cycle() {
        let nodes = vec!["a".into(), "b".into()];
        let edges = vec![("a".into(), "b".into()), ("b".into(), "a".into())];
        assert!(matches!(
            topological_sort(&nodes, &edges),
            Err(CoreError::GraphCycle(_))
        ));
    }
}
