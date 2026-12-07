# Canonical Schemas (JSON Schema Draft 2020-12)

This directory stores the JSON Schema Draft 2020-12 definitions used by SilicoKit. The schemas are consumed by the Rust core, TypeScript contracts, and Python workers. See ARCHITECTURE.md for the contract flow and CONTRIBUTING.md for change guidance.

| Schema File | Scope |
|---|---|
| `common.schema.json` | Primitives (`EntityId`, `TimestampUtc`, `Sha256Hex`, `RelativePath`, `SchemaVersion`, `ByteCount`), all canonical enums, and `StructuredError`. |
| `core-entities.schema.json` | All **18 core domain entities** (`Project`, `Dataset`, `DatasetRevision`, `AdapterManifest`, `ModelRevision`, `EnvironmentLock`, `ComputeTarget`, `WorkflowRevision`, `Run`, `Artifact`, `MetricRecord`, `AssertionRevision`, `AssertionEvaluation`, `EvidenceEdge`, `AgentSession`, `ToolInvocation`, `Approval`, `Citation`). |
| `model-registry-manifest.schema.json` | Scientific adapter & model registry manifests (`adapters/*/manifest.json`), variants, dynamic file lists, memory provenance, licensing/gating, and tasks JSON schemas. |
| `workflow-dag.schema.json` | Typed Workflow DAG revisions with semantic port types (`AnnDataPerturbationMatrix`, `ProteinSequenceSet`, `MoleculeSmilesTable`, `GenomicIntervalSet`, `ResidualTokenRanking`, `ContinuousExpressionPrediction`, `EmbeddingMatrix`, `ScalarPropertyPrediction`, `EvaluationReport`, `AssertionResultSet`, `ExportBundle`, `GenericTable`). |
| `assertion-ast.schema.json` | Safe, non-eval executable scientific Assertion AST (`CriterionNode`, `Operand`, `SetOperand`), `AssertionRevision`, and `AssertionEvaluation`. |
| `bundle-manifest.schema.json` | Portable project bundle manifest (`.silicokit.tar.zst` / `.silicokit-bundle.tar.gz`) enforcing `contains_secrets: false`, relative paths, SHA-256 inventory, model refs, and env locks. |
| `experiment-config.schema.json` | Manual/workflow `ExperimentDraft`, deterministic M06 `PreflightReport` / `LintDiagnostic` / `WarningOverride`, and M10 `SensitivityMatrixSpec`. |
| `rpc-protocol.schema.json` | Framed NDJSON JSON-RPC 2.0 envelopes (`JsonRpcRequest`, `JsonRpcResponse`, `JsonRpcStreamNotification`) and all 11 canonical worker methods. |
| `data-manifest.schema.json` | Dataset & fixture provenance manifests (`data_manifest.json`) enforcing license, redistribution flag, SHA-256 checksums, and explicit `synthetic_fixture` labeling. |
