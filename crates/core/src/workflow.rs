use crate::domain::{
    canonical_json_sha256, EntityId, Sha256Hex, WorkflowNodeKind, WorkflowRevision,
};
use crate::error::{CoreError, Result};
use crate::evidence::topological_sort;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// Canonical semantic port types per ADR-008.
pub const KNOWN_SEMANTIC_PORT_TYPES: &[&str] = &[
    "AnnDataPerturbationMatrix",
    "ProteinSequenceSet",
    "MoleculeSmilesTable",
    "GenomicIntervalSet",
    "ResidualTokenRanking",
    "ContinuousExpressionPrediction",
    "EmbeddingMatrix",
    "ScalarPropertyPrediction",
    "EvaluationReport",
    "AssertionResultSet",
    "ExportBundle",
    "AnyArtifact",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowValidationIssue {
    pub code: String,
    pub message: String,
    pub node_id: Option<String>,
    pub edge_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowValidationReport {
    pub valid: bool,
    pub topological_order: Vec<String>,
    pub canonical_hash: Sha256Hex,
    pub issues: Vec<WorkflowValidationIssue>,
}

/// Checks whether two semantic port types are compatible without an intervening transform node.
/// Strict semantic compatibility prevents invalid cross-model chaining (e.g., `EmbeddingMatrix`
/// cannot connect directly to `ContinuousExpressionPrediction`).
pub fn are_semantic_ports_compatible(source_type: &str, target_type: &str) -> bool {
    if source_type == target_type {
        return true;
    }
    if target_type == "AnyArtifact" {
        return true;
    }
    false
}

/// Computes a deterministic canonical hash of a `WorkflowRevision`'s structure (nodes + edges).
pub fn compute_workflow_canonical_hash(rev: &WorkflowRevision) -> Sha256Hex {
    let mut nodes_sorted = rev.nodes.clone();
    nodes_sorted.sort_by(|a, b| a.node_id.cmp(&b.node_id));
    let mut edges_sorted = rev.edges.clone();
    edges_sorted.sort_by(|a, b| a.edge_id.cmp(&b.edge_id));
    canonical_json_sha256(&json!({
        "nodes": nodes_sorted,
        "edges": edges_sorted
    }))
}

/// Validates a typed workflow DAG (M11 / ADR-008):
/// - Rejects duplicate node/edge IDs, dangling node/port references, self-loops, cycles.
/// - Enforces strict semantic port type compatibility on every edge.
/// - Verifies every required input port has an incoming connection (unless node is `Input`).
pub fn validate_workflow_dag(rev: &WorkflowRevision) -> Result<WorkflowValidationReport> {
    let mut issues = Vec::new();
    let mut node_map = HashMap::new();

    for node in &rev.nodes {
        if node.node_id.trim().is_empty() {
            issues.push(WorkflowValidationIssue {
                code: "EMPTY_NODE_ID".into(),
                message: "Workflow node has an empty node_id".into(),
                node_id: None,
                edge_id: None,
            });
            continue;
        }
        if node_map.insert(node.node_id.as_str(), node).is_some() {
            issues.push(WorkflowValidationIssue {
                code: "DUPLICATE_NODE_ID".into(),
                message: format!("Duplicate workflow node_id '{}'", node.node_id),
                node_id: Some(node.node_id.clone()),
                edge_id: None,
            });
        }
    }

    let mut seen_edges = HashSet::new();
    let mut connected_inputs: HashSet<(&str, &str)> = HashSet::new();
    let mut dag_edges: Vec<(String, String)> = Vec::with_capacity(rev.edges.len());

    for edge in &rev.edges {
        if !seen_edges.insert(edge.edge_id.as_str()) {
            issues.push(WorkflowValidationIssue {
                code: "DUPLICATE_EDGE_ID".into(),
                message: format!("Duplicate workflow edge_id '{}'", edge.edge_id),
                node_id: None,
                edge_id: Some(edge.edge_id.clone()),
            });
        }
        if edge.source_node_id == edge.target_node_id {
            return Err(CoreError::GraphCycle(edge.source_node_id.clone()));
        }

        let Some(src_node) = node_map.get(edge.source_node_id.as_str()) else {
            issues.push(WorkflowValidationIssue {
                code: "DANGLING_SOURCE_NODE".into(),
                message: format!("Edge '{}' references missing source node '{}'", edge.edge_id, edge.source_node_id),
                node_id: Some(edge.source_node_id.clone()),
                edge_id: Some(edge.edge_id.clone()),
            });
            continue;
        };
        let Some(dst_node) = node_map.get(edge.target_node_id.as_str()) else {
            issues.push(WorkflowValidationIssue {
                code: "DANGLING_TARGET_NODE".into(),
                message: format!("Edge '{}' references missing target node '{}'", edge.edge_id, edge.target_node_id),
                node_id: Some(edge.target_node_id.clone()),
                edge_id: Some(edge.edge_id.clone()),
            });
            continue;
        };

        let src_port = src_node
            .output_ports
            .iter()
            .find(|p| p.port_id == edge.source_port_id);
        let dst_port = dst_node
            .input_ports
            .iter()
            .find(|p| p.port_id == edge.target_port_id);

        match (src_port, dst_port) {
            (None, _) => issues.push(WorkflowValidationIssue {
                code: "MISSING_SOURCE_PORT".into(),
                message: format!(
                    "Source node '{}' has no output port '{}'",
                    src_node.node_id, edge.source_port_id
                ),
                node_id: Some(src_node.node_id.clone()),
                edge_id: Some(edge.edge_id.clone()),
            }),
            (_, None) => issues.push(WorkflowValidationIssue {
                code: "MISSING_TARGET_PORT".into(),
                message: format!(
                    "Target node '{}' has no input port '{}'",
                    dst_node.node_id, edge.target_port_id
                ),
                node_id: Some(dst_node.node_id.clone()),
                edge_id: Some(edge.edge_id.clone()),
            }),
            (Some(sp), Some(dp)) => {
                if !are_semantic_ports_compatible(&sp.semantic_type, &dp.semantic_type) {
                    issues.push(WorkflowValidationIssue {
                        code: "INCOMPATIBLE_PORT_TYPES".into(),
                        message: format!(
                            "Incompatible semantic port connection on edge '{}': {}.{} ({}) -> {}.{} ({}); insert an explicit Transform node if a valid bridge exists.",
                            edge.edge_id,
                            src_node.node_id,
                            sp.port_id,
                            sp.semantic_type,
                            dst_node.node_id,
                            dp.port_id,
                            dp.semantic_type
                        ),
                        node_id: Some(dst_node.node_id.clone()),
                        edge_id: Some(edge.edge_id.clone()),
                    });
                }
                connected_inputs.insert((dst_node.node_id.as_str(), dp.port_id.as_str()));
            }
        }

        dag_edges.push((edge.source_node_id.clone(), edge.target_node_id.clone()));
    }

    // Verify all required input ports on non-Input nodes are wired.
    for node in &rev.nodes {
        if node.kind == WorkflowNodeKind::Input {
            continue;
        }
        for port in &node.input_ports {
            if port.required && !connected_inputs.contains(&(node.node_id.as_str(), port.port_id.as_str()))
            {
                issues.push(WorkflowValidationIssue {
                    code: "UNCONNECTED_REQUIRED_PORT".into(),
                    message: format!(
                        "Required input port '{}.{}' ({}) is not connected",
                        node.node_id, port.port_id, port.semantic_type
                    ),
                    node_id: Some(node.node_id.clone()),
                    edge_id: None,
                });
            }
        }
    }

    let node_ids: Vec<String> = rev.nodes.iter().map(|n| n.node_id.clone()).collect();
    let topological_order = topological_sort(&node_ids, &dag_edges)?;
    let canonical_hash = compute_workflow_canonical_hash(rev);

    Ok(WorkflowValidationReport {
        valid: issues.is_empty(),
        topological_order,
        canonical_hash,
        issues,
    })
}

/// Execution plan for running a selected node or subgraph (all transitive upstream ancestors in topological order).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubgraphPlan {
    pub requested_targets: Vec<String>,
    pub execution_order: Vec<String>,
}

pub fn select_subgraph(rev: &WorkflowRevision, target_node_ids: &[String]) -> Result<SubgraphPlan> {
    let report = validate_workflow_dag(rev)?;
    if !report.valid {
        return Err(CoreError::Validation(format!(
            "cannot select subgraph on invalid workflow DAG: {} issue(s)",
            report.issues.len()
        )));
    }

    let node_set: HashSet<&str> = rev.nodes.iter().map(|n| n.node_id.as_str()).collect();
    for target in target_node_ids {
        if !node_set.contains(target.as_str()) {
            return Err(CoreError::NotFound {
                kind: "workflow_node".into(),
                id: target.clone(),
            });
        }
    }

    let mut parents: HashMap<&str, Vec<&str>> = HashMap::new();
    for edge in &rev.edges {
        parents
            .entry(edge.target_node_id.as_str())
            .or_default()
            .push(edge.source_node_id.as_str());
    }

    let mut needed: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<&str> = VecDeque::new();
    for t in target_node_ids {
        if needed.insert(t.as_str()) {
            queue.push_back(t.as_str());
        }
    }
    while let Some(curr) = queue.pop_front() {
        if let Some(ps) = parents.get(curr) {
            for &p in ps {
                if needed.insert(p) {
                    queue.push_back(p);
                }
            }
        }
    }

    let execution_order: Vec<String> = report
        .topological_order
        .into_iter()
        .filter(|id| needed.contains(id.as_str()))
        .collect();

    Ok(SubgraphPlan {
        requested_targets: target_node_ids.to_vec(),
        execution_order,
    })
}

// ---------------------------------------------------------------------------
// Checkpointing & Resume Support (M11)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeCheckpointState {
    Pending,
    Cached,
    Running,
    Completed,
    Failed,
    Cancelled,
    SkippedUpstreamFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeCheckpointEntry {
    pub node_id: String,
    pub state: NodeCheckpointState,
    pub run_id: Option<EntityId>,
    pub output_artifact_ids: Vec<EntityId>,
    pub error_message: Option<String>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowCheckpoint {
    pub workflow_revision_id: EntityId,
    pub execution_order: Vec<String>,
    pub nodes: BTreeMap<String, NodeCheckpointEntry>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl WorkflowCheckpoint {
    pub fn initialize(workflow_revision_id: EntityId, execution_order: Vec<String>) -> Self {
        let now = Utc::now();
        let mut nodes = BTreeMap::new();
        for node_id in &execution_order {
            nodes.insert(
                node_id.clone(),
                NodeCheckpointEntry {
                    node_id: node_id.clone(),
                    state: NodeCheckpointState::Pending,
                    run_id: None,
                    output_artifact_ids: Vec::new(),
                    error_message: None,
                    updated_at: now,
                },
            );
        }
        Self {
            workflow_revision_id,
            execution_order,
            nodes,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn record_node_state(
        &mut self,
        node_id: &str,
        state: NodeCheckpointState,
        run_id: Option<EntityId>,
        output_artifact_ids: Vec<EntityId>,
        error_message: Option<String>,
    ) {
        let now = Utc::now();
        self.updated_at = now;
        if let Some(entry) = self.nodes.get_mut(node_id) {
            entry.state = state;
            if run_id.is_some() {
                entry.run_id = run_id;
            }
            if !output_artifact_ids.is_empty() {
                entry.output_artifact_ids = output_artifact_ids;
            }
            entry.error_message = error_message;
            entry.updated_at = now;
        }
    }

    /// Returns nodes that still need execution on resume (skipping already `Completed`/`Cached` nodes).
    pub fn remaining_nodes_for_resume(&self) -> Vec<String> {
        self.execution_order
            .iter()
            .filter(|id| {
                !matches!(
                    self.nodes.get(*id).map(|e| e.state),
                    Some(NodeCheckpointState::Completed | NodeCheckpointState::Cached)
                )
            })
            .cloned()
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Workflow Branch & Config Diff (M11)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeConfigChange {
    pub node_id: String,
    pub field: String,
    pub before: Value,
    pub after: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowDiff {
    pub left_revision_id: EntityId,
    pub right_revision_id: EntityId,
    pub added_nodes: Vec<String>,
    pub removed_nodes: Vec<String>,
    pub changed_nodes: Vec<NodeConfigChange>,
    pub added_edges: Vec<String>,
    pub removed_edges: Vec<String>,
    pub downstream_impacted_nodes: Vec<String>,
}

pub fn diff_workflow_revisions(left: &WorkflowRevision, right: &WorkflowRevision) -> WorkflowDiff {
    let left_nodes: HashMap<&str, _> = left.nodes.iter().map(|n| (n.node_id.as_str(), n)).collect();
    let right_nodes: HashMap<&str, _> = right.nodes.iter().map(|n| (n.node_id.as_str(), n)).collect();

    let mut added_nodes = Vec::new();
    let mut removed_nodes = Vec::new();
    let mut changed_nodes = Vec::new();
    let mut modified_roots: HashSet<String> = HashSet::new();

    for (id, rn) in &right_nodes {
        match left_nodes.get(id) {
            None => {
                added_nodes.push((*id).to_string());
                modified_roots.insert((*id).to_string());
            }
            Some(ln) => {
                if ln.adapter_id != rn.adapter_id {
                    changed_nodes.push(NodeConfigChange {
                        node_id: (*id).to_string(),
                        field: "adapter_id".into(),
                        before: serde_json::to_value(&ln.adapter_id).unwrap_or(Value::Null),
                        after: serde_json::to_value(&rn.adapter_id).unwrap_or(Value::Null),
                    });
                    modified_roots.insert((*id).to_string());
                }
                if ln.model_revision_id != rn.model_revision_id {
                    changed_nodes.push(NodeConfigChange {
                        node_id: (*id).to_string(),
                        field: "model_revision_id".into(),
                        before: serde_json::to_value(&ln.model_revision_id).unwrap_or(Value::Null),
                        after: serde_json::to_value(&rn.model_revision_id).unwrap_or(Value::Null),
                    });
                    modified_roots.insert((*id).to_string());
                }
                if ln.config != rn.config {
                    changed_nodes.push(NodeConfigChange {
                        node_id: (*id).to_string(),
                        field: "config".into(),
                        before: serde_json::to_value(&ln.config).unwrap_or(Value::Null),
                        after: serde_json::to_value(&rn.config).unwrap_or(Value::Null),
                    });
                    modified_roots.insert((*id).to_string());
                }
            }
        }
    }

    for id in left_nodes.keys() {
        if !right_nodes.contains_key(id) {
            removed_nodes.push((*id).to_string());
        }
    }

    let left_edges: HashSet<&str> = left.edges.iter().map(|e| e.edge_id.as_str()).collect();
    let right_edges: HashSet<&str> = right.edges.iter().map(|e| e.edge_id.as_str()).collect();
    let mut added_edges: Vec<String> = right_edges
        .difference(&left_edges)
        .map(|s| (*s).to_string())
        .collect();
    let mut removed_edges: Vec<String> = left_edges
        .difference(&right_edges)
        .map(|s| (*s).to_string())
        .collect();

    // Forward BFS on right graph to find downstream nodes impacted by modifications.
    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
    for edge in &right.edges {
        adj.entry(edge.source_node_id.as_str())
            .or_default()
            .push(edge.target_node_id.as_str());
    }
    let mut impacted = modified_roots.clone();
    let mut queue: VecDeque<String> = modified_roots.into_iter().collect();
    while let Some(curr) = queue.pop_front() {
        if let Some(nexts) = adj.get(curr.as_str()) {
            for &nxt in nexts {
                if impacted.insert(nxt.to_string()) {
                    queue.push_back(nxt.to_string());
                }
            }
        }
    }

    added_nodes.sort();
    removed_nodes.sort();
    added_edges.sort();
    removed_edges.sort();
    let mut downstream_impacted_nodes: Vec<String> = impacted.into_iter().collect();
    downstream_impacted_nodes.sort();

    WorkflowDiff {
        left_revision_id: left.id.clone(),
        right_revision_id: right.id.clone(),
        added_nodes,
        removed_nodes,
        changed_nodes,
        added_edges,
        removed_edges,
        downstream_impacted_nodes,
    }
}
