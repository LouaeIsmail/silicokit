pub mod assertions;
pub mod bundle;
pub mod citations;
pub mod coverage;
pub mod domain;
pub mod error;
pub mod evidence;
pub mod linter;
pub mod sensitivity;
pub mod storage;
pub mod store;
pub mod workflow;

pub use assertions::{
    diff_evaluations, evaluate_assertion, parse_assertion_yaml, validate_criterion_ast,
    EvaluationContext, EvaluationDiff, MANDATORY_ASSERTION_CAVEAT,
};
pub use bundle::{
    export_project_bundle, import_project_bundle, inspect_bundle, scan_and_strip_secrets,
    BundleExportOptions, BundleExportResult, BundleImportLimits, BundleImportOptions,
    BundleImportResult, BundleInspectionReport, BundleManifest, BundleModelReference,
    SecretExportPolicy,
};
pub use citations::{
    add_or_merge_citation, citations_for_entity, link_citation_to_entity, search_citations,
    AgentLiteratureSummary, CitationDraft,
};
pub use coverage::{
    prefill_compatible_experiment_draft, CompatibleExperimentDraft, CoverageCatalogSource,
    CoverageEntry, CoverageIndex, CoverageMatchHit, CoverageMatchStatus, CoverageQuery,
    CoverageSearchResult, MANDATORY_COVERAGE_DISCLAIMER,
};
pub use domain::{
    canonical_json_sha256, canonicalize_json, new_id, slugify, AdapterManifest, AgentSession,
    Approval, Artifact, AssertionEvaluation, AssertionRevision, AssertionStatus, AuditEvent,
    Citation, ComputeBackend, ComputeTarget, CriterionNode, DataOrigin, Dataset, DatasetRevision,
    EntityId, EnvironmentLock, EvidenceEdge, MetricRecord, ModelRevision, Operand, PrecisionDtype,
    Project, ProjectNote, RecentProjectEntry, Run, RunOrigin, RunStatus, SetOperand, Sha256Hex,
    ToolInvocation, UiLayoutState, WorkflowRevision, SCHEMA_VERSION,
};
pub use error::{CoreError, ErrorCode, Result, StructuredError};
pub use evidence::{
    compute_canonical_cache_key, propagate_stale_downstream, reevaluate_assertion_threshold_only,
    topological_sort, CanonicalCacheKeyInput, StalePropagationReport, ThresholdReevalOutcome,
};
pub use linter::{
    run_preflight, DatasetLintMetadata, LintFinding, LintSeverity, PerturbationModality,
    PreflightContext, PreflightReport, LINT_ENGINE_VERSION,
};
pub use sensitivity::{
    aggregate_sensitivity_results, plan_sensitivity_matrix, BranchExecutionState, BranchPlanStatus,
    MetricSensitivitySummary, PlannedSensitivityBranch, SensitivityAxis, SensitivityAxisKind,
    SensitivityBranchOutcome, SensitivityComparisonRow, SensitivityComparisonTable,
    SensitivityMatrixSpec, SensitivityPlan, StabilityClassification,
};
pub use storage::{
    atomic_write_bytes, default_global_data_dir, is_valid_sha256, open_global_db, open_project_db,
    resolve_contained_path, run_migrations, sha256_bytes, sha256_file, CasStore, CasStoredBlob,
    GcCandidate, GcPreview, GcReport, Migration, MigrationReport, ProjectLock,
};
pub use store::{GlobalStore, ProjectStore, ReindexReport};
pub use workflow::{
    are_semantic_ports_compatible, compute_workflow_canonical_hash, diff_workflow_revisions,
    select_subgraph, validate_workflow_dag, NodeCheckpointEntry, NodeCheckpointState,
    NodeConfigChange, SubgraphPlan, WorkflowCheckpoint, WorkflowDiff, WorkflowValidationIssue,
    WorkflowValidationReport, KNOWN_SEMANTIC_PORT_TYPES,
};
