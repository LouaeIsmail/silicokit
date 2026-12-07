import type { EntityId } from "./primitives.js";

export const SEMANTIC_PORT_TYPES = [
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
  "GenericTable",
] as const;

export type SemanticPortType = (typeof SEMANTIC_PORT_TYPES)[number];

export type WorkflowNodeKind =
  | "input"
  | "preparation"
  | "transform"
  | "adapter_inference"
  | "analysis"
  | "baseline"
  | "evaluation"
  | "assertion"
  | "export";

export interface WorkflowPort {
  port_id: string;
  semantic_type: SemanticPortType;
  required?: boolean;
}

export interface WorkflowNode {
  node_id: string;
  kind: WorkflowNodeKind;
  label: string;
  adapter_id?: string | null;
  model_revision_id?: EntityId | null;
  compute_target_id?: EntityId | null;
  config: Record<string, unknown>;
  input_ports: WorkflowPort[];
  output_ports: WorkflowPort[];
  position: { x: number; y: number };
}

export interface WorkflowEdge {
  edge_id: string;
  source_node_id: string;
  source_port_id: string;
  target_node_id: string;
  target_port_id: string;
}

export interface WorkflowValidationIssue {
  code: "DUPLICATE_NODE" | "DUPLICATE_EDGE" | "UNKNOWN_NODE" | "UNKNOWN_PORT" | "PORT_TYPE_MISMATCH" | "CYCLE_DETECTED" | "MISSING_REQUIRED_INPUT";
  message: string;
  node_id?: string;
  edge_id?: string;
}

export interface WorkflowValidationReport {
  valid: boolean;
  topological_order: string[];
  issues: WorkflowValidationIssue[];
}

export function arePortsCompatible(
  sourceType: SemanticPortType,
  targetType: SemanticPortType,
): boolean {
  if (sourceType === targetType) {
    return true;
  }
  // Export nodes accepting GenericTable can consume structured tabular/report outputs,
  // but scientific model/analysis ports NEVER allow cross-domain implicit coercion.
  if (targetType === "GenericTable") {
    return (
      sourceType === "EvaluationReport" ||
      sourceType === "ScalarPropertyPrediction" ||
      sourceType === "ResidualTokenRanking" ||
      sourceType === "AssertionResultSet"
    );
  }
  return false;
}

export function validateWorkflowDag(
  nodes: readonly WorkflowNode[],
  edges: readonly WorkflowEdge[],
): WorkflowValidationReport {
  const issues: WorkflowValidationIssue[] = [];
  const nodeMap = new Map<string, WorkflowNode>();

  for (const node of nodes) {
    if (nodeMap.has(node.node_id)) {
      issues.push({
        code: "DUPLICATE_NODE",
        node_id: node.node_id,
        message: `Duplicate workflow node_id '${node.node_id}'.`,
      });
    } else {
      nodeMap.set(node.node_id, node);
    }
  }

  const edgeIds = new Set<string>();
  const adjacency = new Map<string, string[]>();
  const inDegree = new Map<string, number>();
  const satisfiedInputs = new Set<string>();

  for (const id of nodeMap.keys()) {
    adjacency.set(id, []);
    inDegree.set(id, 0);
  }

  for (const edge of edges) {
    if (edgeIds.has(edge.edge_id)) {
      issues.push({
        code: "DUPLICATE_EDGE",
        edge_id: edge.edge_id,
        message: `Duplicate workflow edge_id '${edge.edge_id}'.`,
      });
      continue;
    }
    edgeIds.add(edge.edge_id);

    const srcNode = nodeMap.get(edge.source_node_id);
    const dstNode = nodeMap.get(edge.target_node_id);
    if (!srcNode) {
      issues.push({
        code: "UNKNOWN_NODE",
        edge_id: edge.edge_id,
        message: `Edge '${edge.edge_id}' references unknown source_node_id '${edge.source_node_id}'.`,
      });
      continue;
    }
    if (!dstNode) {
      issues.push({
        code: "UNKNOWN_NODE",
        edge_id: edge.edge_id,
        message: `Edge '${edge.edge_id}' references unknown target_node_id '${edge.target_node_id}'.`,
      });
      continue;
    }

    const srcPort = srcNode.output_ports.find((p) => p.port_id === edge.source_port_id);
    const dstPort = dstNode.input_ports.find((p) => p.port_id === edge.target_port_id);

    if (!srcPort) {
      issues.push({
        code: "UNKNOWN_PORT",
        edge_id: edge.edge_id,
        node_id: srcNode.node_id,
        message: `Source port '${edge.source_port_id}' does not exist on node '${srcNode.node_id}'.`,
      });
    }
    if (!dstPort) {
      issues.push({
        code: "UNKNOWN_PORT",
        edge_id: edge.edge_id,
        node_id: dstNode.node_id,
        message: `Target port '${edge.target_port_id}' does not exist on node '${dstNode.node_id}'.`,
      });
    }
    if (srcPort && dstPort && !arePortsCompatible(srcPort.semantic_type, dstPort.semantic_type)) {
      issues.push({
        code: "PORT_TYPE_MISMATCH",
        edge_id: edge.edge_id,
        message: `Incompatible semantic ports: '${srcPort.semantic_type}' -> '${dstPort.semantic_type}'. Insert an explicit transform node.`,
      });
    }

    if (dstPort) {
      satisfiedInputs.add(`${dstNode.node_id}:${dstPort.port_id}`);
    }

    adjacency.get(srcNode.node_id)?.push(dstNode.node_id);
    inDegree.set(dstNode.node_id, (inDegree.get(dstNode.node_id) ?? 0) + 1);
  }

  for (const node of nodeMap.values()) {
    for (const port of node.input_ports) {
      if (port.required && !satisfiedInputs.has(`${node.node_id}:${port.port_id}`)) {
        issues.push({
          code: "MISSING_REQUIRED_INPUT",
          node_id: node.node_id,
          message: `Required input port '${port.port_id}' (${port.semantic_type}) on node '${node.node_id}' is unconnected.`,
        });
      }
    }
  }

  // Kahn's topological sort for cycle detection
  const queue: string[] = [];
  for (const [id, deg] of inDegree.entries()) {
    if (deg === 0) queue.push(id);
  }
  const topological_order: string[] = [];
  while (queue.length > 0) {
    const current = queue.shift();
    if (current === undefined) break;
    topological_order.push(current);
    for (const neighbor of adjacency.get(current) ?? []) {
      const nextDeg = (inDegree.get(neighbor) ?? 1) - 1;
      inDegree.set(neighbor, nextDeg);
      if (nextDeg === 0) queue.push(neighbor);
    }
  }

  if (topological_order.length !== nodeMap.size) {
    issues.push({
      code: "CYCLE_DETECTED",
      message: "Workflow graph contains a cycle; cyclic workflows are rejected.",
    });
  }

  return {
    valid: issues.length === 0,
    topological_order: topological_order.length === nodeMap.size ? topological_order : [],
    issues,
  };
}
