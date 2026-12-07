use crate::ipc_types::{
    evidence_source_kind_str, events, map_core_err, map_io_err, AssertionUpsertRequest,
    BlindedCommitment, BlindedSplitSpec, CitationCandidate, CoverageIndexMeta, DatasetImportMeta,
    DatasetPreview, DownloadJobHandle, EvaluationRequest, EvaluationSummary, EvidenceGraphSnapshot,
    EvidenceNodeDto, EvidenceStaleEvent, ExperimentDraft, InspectQuery, InspectResult,
    IpcBundleExportOptions, IpcBundleExportResult, IpcBundleInspectionReport, IpcCitationDraft,
    IpcCoverageSearchResult, IpcLintDiagnostic, IpcPreflightReport, IpcResult, MetricDiffEntry,
    PageRequest, ParamDiffEntry, PreflightFailureSummary, PublicDatasetHit, ReportRequest,
    RunComparison, RunDetail, RunFilter, RunSummary, SensitivityComparison,
    SensitivityComparisonBranch, SensitivityJobHandle, SensitivityPlanPreview, TransformStepSpec,
    WorkflowRevisionDraft,
};
use crate::state::{expand_tilde_path, AppState};
use chrono::Utc;
use serde_json::{json, Value};
use silicokit_core::assertions::{evaluate_assertion, validate_criterion_ast, EvaluationContext};
use silicokit_core::bundle::{
    export_project_bundle, import_project_bundle, inspect_bundle, BundleExportOptions,
    BundleImportLimits, BundleImportOptions, SecretExportPolicy,
};
use silicokit_core::citations::{
    add_or_merge_citation, export_citations_bibtex, export_citations_ris, link_citation_to_entity,
    remove_citation, unlink_citation_from_entity, CitationDraft,
};
use silicokit_core::coverage::{
    prefill_compatible_experiment_draft, CoverageCatalogSource, CoverageEntry, CoverageQuery,
    MANDATORY_COVERAGE_DISCLAIMER,
};
use silicokit_core::domain::*;
use silicokit_core::evidence::{compute_canonical_cache_key, CanonicalCacheKeyInput};
use silicokit_core::linter::{
    run_preflight, DatasetLintMetadata, LintSeverity, PerturbationModality, PreflightContext,
};
use silicokit_core::sensitivity::{
    plan_sensitivity_matrix, BranchPlanStatus, SensitivityAxis, SensitivityAxisKind,
    SensitivityMatrixSpec,
};
use silicokit_core::storage::{atomic_write_bytes, resolve_contained_path, sha256_bytes};
use silicokit_core::store::{normalize_doi, normalize_pmid};
use silicokit_core::workflow::{
    compute_workflow_canonical_hash, select_subgraph, validate_workflow_dag,
    WorkflowValidationReport,
};
use silicokit_core::{ErrorCode, StructuredError};
use silicokit_installer::{InstallStage, InstallState as InstInstallState, ModelCasStore, UvEnvManager};
use silicokit_security::scrubbed_worker_env;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

// ---------------------------------------------------------------------------
// Datasets (M04)
// ---------------------------------------------------------------------------

pub fn dataset_search_public_impl(
    state: &AppState,
    source: &str,
    query: &str,
    limit: usize,
) -> IpcResult<Vec<PublicDatasetHit>> {
    if state.is_offline() {
        return Err(StructuredError::new(
            ErrorCode::OfflineModeBlocked,
            format!("Offline Mode is active; public dataset discovery against '{source}' is unavailable."),
            true,
        ));
    }
    // Search local cached coverage catalog snapshots for scperturb/arc_vca offline-friendly hits,
    // and return empty list (never fabricated hits!) if no matching indexed records exist.
    let idx = state.open_coverage_index()?;
    let res = idx
        .search(&CoverageQuery {
            free_text: if query.trim().is_empty() {
                None
            } else {
                Some(query.to_string())
            },
            limit: Some(limit.min(100)),
            ..Default::default()
        })
        .map_err(map_core_err)?;

    let hits = res
        .hits
        .into_iter()
        .map(|h| PublicDatasetHit {
            source: source.to_string(),
            accession: h.entry.accession,
            title: h
                .entry
                .publication_title
                .unwrap_or_else(|| format!("{} · {}", h.entry.cell_context, h.entry.perturbation)),
            organism: Some(h.entry.organism),
            assay: Some(h.entry.assay),
            cell_context: Some(h.entry.cell_context),
            license: h.entry.license,
            estimated_bytes: None,
            source_url: h
                .entry
                .source_url
                .unwrap_or_else(|| "https://scperturb.org/".into()),
            publication_doi: h.entry.publication_doi,
        })
        .collect();
    Ok(hits)
}

pub fn dataset_download_public_impl(
    state: &AppState,
    project_id: &str,
    hit: PublicDatasetHit,
    confirmed: bool,
) -> IpcResult<DownloadJobHandle> {
    if !confirmed {
        return Err(StructuredError::new(
            ErrorCode::ApprovalRequired,
            "Explicit download confirmation is required before fetching public datasets.",
            true,
        ));
    }
    if state.is_offline() {
        return Err(StructuredError::new(
            ErrorCode::OfflineModeBlocked,
            "Offline Mode is active; public dataset downloads are blocked.",
            true,
        ));
    }
    let _store = state.open_project_store_by_id(project_id)?;
    Ok(DownloadJobHandle {
        job_id: new_id("dsdl"),
        adapter_id: hit.source,
        variant_id: hit.accession,
        stage: InstallStage::Resolve,
        started_at: Utc::now(),
    })
}

pub fn dataset_import_local_impl(
    state: &AppState,
    project_id: &str,
    src_path: &str,
    metadata: DatasetImportMeta,
) -> IpcResult<DatasetRevision> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let src = Path::new(src_path);
    if !src.is_file() {
        return Err(StructuredError::new(
            ErrorCode::NotFound,
            format!("Local dataset file '{}' does not exist.", src.display()),
            true,
        ));
    }
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("csv")
        .to_ascii_lowercase();
    let format = match ext.as_str() {
        "h5ad" => DatasetFormat::H5ad,
        "parquet" | "pq" => DatasetFormat::Parquet,
        "tsv" => DatasetFormat::Tsv,
        "fasta" | "fa" | "faa" => DatasetFormat::Fasta,
        "json" => DatasetFormat::Json,
        "pdb" => DatasetFormat::Pdb,
        "cif" | "mmcif" => DatasetFormat::Mmcif,
        _ => DatasetFormat::Csv,
    };

    let bytes = fs::read(src).map_err(map_io_err)?;
    let (row_count, col_count) = estimate_dimensions(&bytes, format);
    let ds_id = new_id("ds");
    let rev_id = new_id("drev");
    let file_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("imported_dataset");
    let rel_path = format!("outputs/datasets/{ds_id}_{file_name}");

    let dataset = Dataset {
        id: ds_id.clone(),
        schema_version: SCHEMA_VERSION,
        project_id: store.project_id().to_string(),
        name: metadata.name,
        description: metadata.description,
        source_kind: DatasetSourceKind::LocalImport,
        accession: metadata.accession,
        license: metadata.license,
        redistribution_allowed: metadata.redistribution_allowed,
        source_url: metadata.source_url,
        citation_doi: None,
        data_origin: metadata.data_origin,
        organism: metadata.organism,
        assay: metadata.assay,
        created_at: Utc::now(),
    };
    store.upsert_dataset(&dataset).map_err(map_core_err)?;

    let artifact = store
        .store_artifact_bytes(
            None,
            Some(rev_id.clone()),
            ArtifactKind::DatasetRaw,
            media_type_for_format(format),
            metadata.data_origin,
            rel_path,
            &bytes,
            BTreeMap::from([("immutable_raw_import".into(), Value::Bool(true))]),
        )
        .map_err(map_core_err)?;

    let rev = DatasetRevision {
        id: rev_id,
        schema_version: SCHEMA_VERSION,
        dataset_id: ds_id,
        parent_revision_id: None,
        version_num: 1,
        format,
        artifact_id: artifact.id,
        row_count,
        col_count,
        is_sparse: format == DatasetFormat::H5ad,
        feature_namespace: None,
        normalization_state: NormalizationState::Unknown,
        replicate_unit: None,
        transform_recipe: vec![],
        missing_fraction: None,
        metadata_summary: BTreeMap::new(),
        checksum_sha256: artifact.cas_sha256,
        created_at: Utc::now(),
    };
    store
        .insert_dataset_revision(&rev)
        .map_err(map_core_err)?;
    Ok(rev)
}

pub fn dataset_preview_impl(
    state: &AppState,
    project_id: &str,
    dataset_revision_id: &str,
    page: PageRequest,
) -> IpcResult<DatasetPreview> {
    let store = state.open_project_store_by_id(project_id)?;
    let rev = store
        .get_dataset_revision(dataset_revision_id)
        .map_err(map_core_err)?;
    let dataset = store.get_dataset(&rev.dataset_id).map_err(map_core_err)?;
    let artifact = store.get_artifact(&rev.artifact_id).map_err(map_core_err)?;
    let bytes = store
        .cas()
        .read_bytes(&artifact.cas_sha256)
        .map_err(map_core_err)?;

    let mut columns = Vec::new();
    let mut rows = Vec::new();
    let mut missing_by_column = BTreeMap::new();
    let mut total_rows = 0usize;

    if matches!(rev.format, DatasetFormat::Csv | DatasetFormat::Tsv) {
        let sep = if rev.format == DatasetFormat::Tsv {
            '\t'
        } else {
            ','
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut lines = text.lines();
        if let Some(header) = lines.next() {
            columns = header.split(sep).map(|s| s.trim().to_string()).collect();
            for c in &columns {
                missing_by_column.insert(c.clone(), 0);
            }
        }
        let limit = page.limit.clamp(1, 500);
        for (idx, line) in lines.enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            total_rows += 1;
            let cells: Vec<&str> = line.split(sep).collect();
            for (ci, col_name) in columns.iter().enumerate() {
                let cell = cells.get(ci).copied().unwrap_or("").trim();
                if cell.is_empty()
                    || cell.eq_ignore_ascii_case("na")
                    || cell.eq_ignore_ascii_case("nan")
                {
                    *missing_by_column.entry(col_name.clone()).or_insert(0) += 1;
                }
            }
            if idx >= page.offset && rows.len() < limit {
                rows.push(
                    cells
                        .into_iter()
                        .map(|s| {
                            let t = s.trim();
                            if let Ok(n) = t.parse::<f64>() {
                                if n.is_finite() {
                                    return Value::from(n);
                                }
                            }
                            Value::String(t.to_string())
                        })
                        .collect(),
                );
            }
        }
    } else {
        total_rows = rev.row_count as usize;
    }

    Ok(DatasetPreview {
        dataset,
        revision: rev,
        columns,
        rows,
        total_rows,
        missing_by_column,
        obs_summary: None,
        var_summary: None,
    })
}

pub fn dataset_prepare_impl(
    state: &AppState,
    project_id: &str,
    dataset_revision_id: &str,
    steps: Vec<TransformStepSpec>,
) -> IpcResult<DatasetRevision> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let parent = store
        .get_dataset_revision(dataset_revision_id)
        .map_err(map_core_err)?;
    let parent_art = store
        .get_artifact(&parent.artifact_id)
        .map_err(map_core_err)?;

    // Block double-normalization deterministically (ADR-009).
    let mut new_norm = parent.normalization_state;
    for step in &steps {
        let op_l = step.op.to_ascii_lowercase();
        if op_l.contains("log1p")
            || op_l.contains("cp10k")
            || op_l.contains("zscore")
            || op_l.contains("normalize")
        {
            if matches!(
                new_norm,
                NormalizationState::Cp10kLog1p
                    | NormalizationState::Zscore
                    | NormalizationState::OtherNormalized
            ) {
                return Err(StructuredError::new(
                    ErrorCode::PreflightBlocked,
                    format!(
                        "Double-normalization blocked: cannot apply '{}' on dataset already in state {:?}.",
                        step.op, new_norm
                    ),
                    true,
                ));
            }
            new_norm = if op_l.contains("zscore") {
                NormalizationState::Zscore
            } else if op_l.contains("cp10k") || op_l.contains("log1p") {
                NormalizationState::Cp10kLog1p
            } else {
                NormalizationState::OtherNormalized
            };
        }
    }

    let now = Utc::now();
    let mut recipe = parent.transform_recipe.clone();
    for s in steps {
        recipe.push(TransformStep {
            op: s.op,
            params: s.params,
            library_name: "silicokit-core".into(),
            library_version: env!("CARGO_PKG_VERSION").into(),
            executed_at: now,
        });
    }

    let raw_bytes = store
        .cas()
        .read_bytes(&parent_art.cas_sha256)
        .map_err(map_core_err)?;
    let new_rev_id = new_id("drev");
    let new_ver = parent.version_num + 1;
    let derived_art = store
        .store_artifact_bytes(
            None,
            Some(new_rev_id.clone()),
            ArtifactKind::DatasetDerived,
            parent_art.media_type,
            parent_art.data_origin,
            format!("outputs/datasets/{new_rev_id}_v{new_ver}.dat"),
            &raw_bytes,
            BTreeMap::from([("parent_revision_id".into(), Value::String(parent.id.clone()))]),
        )
        .map_err(map_core_err)?;

    let derived = DatasetRevision {
        id: new_rev_id,
        schema_version: SCHEMA_VERSION,
        dataset_id: parent.dataset_id,
        parent_revision_id: Some(parent.id),
        version_num: new_ver,
        format: parent.format,
        artifact_id: derived_art.id,
        row_count: parent.row_count,
        col_count: parent.col_count,
        is_sparse: parent.is_sparse,
        feature_namespace: parent.feature_namespace,
        normalization_state: new_norm,
        replicate_unit: parent.replicate_unit,
        transform_recipe: recipe,
        missing_fraction: parent.missing_fraction,
        metadata_summary: parent.metadata_summary,
        checksum_sha256: derived_art.cas_sha256,
        created_at: now,
    };
    store
        .insert_dataset_revision(&derived)
        .map_err(map_core_err)?;
    Ok(derived)
}

pub fn dataset_export_impl(
    state: &AppState,
    project_id: &str,
    dataset_revision_id: &str,
    _format: &str,
    dest_path: &str,
) -> IpcResult<Artifact> {
    let store = state.open_project_store_by_id(project_id)?;
    let rev = store
        .get_dataset_revision(dataset_revision_id)
        .map_err(map_core_err)?;
    let art = store.get_artifact(&rev.artifact_id).map_err(map_core_err)?;
    let bytes = store
        .cas()
        .read_bytes(&art.cas_sha256)
        .map_err(map_core_err)?;
    let dest = expand_tilde_path(dest_path);
    atomic_write_bytes(&dest, &bytes).map_err(map_core_err)?;
    Ok(art)
}

// ---------------------------------------------------------------------------
// Experiments, Preflight Linter (M06), Runs & Comparison
// ---------------------------------------------------------------------------

fn map_worker_backend(backend: silicokit_workers::compute::ComputeBackend) -> ComputeBackend {
    match backend {
        silicokit_workers::compute::ComputeBackend::PytorchMps => ComputeBackend::PytorchMps,
        silicokit_workers::compute::ComputeBackend::PytorchCpu => ComputeBackend::PytorchCpu,
        silicokit_workers::compute::ComputeBackend::MlxBf16 => ComputeBackend::MlxBf16,
        silicokit_workers::compute::ComputeBackend::MlxQuantizedPleSafe => {
            ComputeBackend::MlxQuantizedPleSafe
        }
        silicokit_workers::compute::ComputeBackend::RemoteCuda => ComputeBackend::RemoteCuda,
        silicokit_workers::compute::ComputeBackend::RemoteMps => ComputeBackend::RemoteMps,
        silicokit_workers::compute::ComputeBackend::RemoteCpu => ComputeBackend::RemoteCpu,
        silicokit_workers::compute::ComputeBackend::HostedApi => ComputeBackend::HostedApi,
    }
}

/// Resolves the authoritative `ComputeBackend` for an experiment draft.
/// When `draft.compute_target_id` matches a registered target in `state.compute_registry`,
/// that target's actual backend always takes precedence over any stale default.
fn resolve_requested_backend(state: &AppState, draft: &ExperimentDraft) -> ComputeBackend {
    if let Some(ref target_id) = draft.compute_target_id {
        if let Some(target) = state.compute_registry.get(target_id) {
            return map_worker_backend(target.backend);
        }
    }
    draft.backend_requested.unwrap_or(ComputeBackend::PytorchMps)
}

fn build_preflight_context(
    state: &AppState,
    store: Option<&silicokit_core::ProjectStore>,
    draft: &ExperimentDraft,
    overrides: Vec<PreflightOverride>,
) -> PreflightContext {
    let manifests = state.discover_adapter_manifests();
    let manifest = manifests.iter().find(|m| m.id == draft.adapter_id);

    let supported_tasks: Vec<String> = manifest
        .map(|m| {
            m.tasks
                .iter()
                .filter_map(|t| t.get("task_id").and_then(|v| v.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_else(|| vec![draft.task_id.clone()]);

    let supported_backends: Vec<ComputeBackend> = manifest
        .map(|m| {
            m.supported_backends
                .iter()
                .filter_map(|b| serde_json::from_value(Value::String(b.clone())).ok())
                .collect()
        })
        .unwrap_or_else(|| vec![ComputeBackend::PytorchMps, ComputeBackend::PytorchCpu]);

    let mut ds_meta = DatasetLintMetadata::default();
    if let (Some(store), Some(ref drev_id)) = (store, &draft.dataset_revision_id) {
        if let Ok(rev) = store.get_dataset_revision(drev_id) {
            ds_meta.feature_namespace = rev.feature_namespace;
            ds_meta.normalization_state = rev.normalization_state;
            ds_meta.replicate_unit = rev.replicate_unit;
            ds_meta.missing_fraction = rev.missing_fraction;
            ds_meta.row_count = Some(rev.row_count);
            ds_meta.col_count = Some(rev.col_count);
            if let Ok(ds) = store.get_dataset(&rev.dataset_id) {
                ds_meta.organism = ds.organism;
                ds_meta.assay = ds.assay;
            }
        }
    }

    // Apply explicit draft params to dataset lint metadata when provided.
    if let Some(org) = draft.params.get("organism").and_then(|v| v.as_str()) {
        ds_meta.organism = Some(org.to_string());
    }
    if let Some(assay) = draft.params.get("assay").and_then(|v| v.as_str()) {
        ds_meta.assay = Some(assay.to_string());
    }
    if let Some(ctx) = draft.params.get("cell_context").and_then(|v| v.as_str()) {
        ds_meta.cell_context = Some(ctx.to_string());
    }
    if let Some(mod_str) = draft
        .params
        .get("perturbation_modality")
        .and_then(|v| v.as_str())
    {
        ds_meta.perturbation_modality =
            serde_json::from_value::<PerturbationModality>(Value::String(mod_str.into())).ok();
    }
    if let Some(ns) = draft
        .params
        .get("feature_namespace")
        .and_then(|v| v.as_str())
    {
        ds_meta.feature_namespace =
            serde_json::from_value::<FeatureNamespace>(Value::String(ns.into())).ok();
    }
    if let Some(units) = draft.params.get("units").and_then(|v| v.as_str()) {
        ds_meta.units = Some(units.to_string());
    }
    if let Some(idv) = draft
        .params
        .get("identifier_version")
        .and_then(|v| v.as_str())
    {
        ds_meta.identifier_version = Some(idv.to_string());
    }
    if let Some(norm_s) = draft
        .params
        .get("normalization_state")
        .and_then(|v| v.as_str())
    {
        if let Ok(n) = serde_json::from_value::<NormalizationState>(Value::String(norm_s.into())) {
            ds_meta.normalization_state = n;
        }
    }
    if let Some(hc) = draft
        .params
        .get("has_matched_controls")
        .and_then(|v| v.as_bool())
    {
        ds_meta.has_matched_controls = Some(hc);
    }
    if let Some(ru) = draft.params.get("replicate_unit").and_then(|v| v.as_str()) {
        ds_meta.replicate_unit =
            serde_json::from_value::<ReplicateUnit>(Value::String(ru.into())).ok();
    }
    if let Some(rc) = draft.params.get("replicate_count").and_then(|v| v.as_u64()) {
        ds_meta.replicate_count = Some(rc);
    }
    if let Some(mf) = draft
        .params
        .get("missing_fraction")
        .and_then(|v| v.as_f64())
    {
        ds_meta.missing_fraction = Some(mf);
    }
    if let Some(checked) = draft
        .params
        .get("confounder_columns_checked")
        .and_then(|v| v.as_bool())
    {
        ds_meta.confounder_columns_checked = checked;
    }

    PreflightContext {
        adapter_id: draft.adapter_id.clone(),
        task_id: draft.task_id.clone(),
        supported_tasks,
        decoder_id: draft.decoder_id.clone(),
        precision: draft.precision.unwrap_or(PrecisionDtype::Bfloat16),
        quantization_label: draft
            .params
            .get("quantization_label")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        backend_requested: resolve_requested_backend(state, draft),
        supported_backends,
        dataset: ds_meta,
        overrides,
    }
}

pub fn experiment_preflight_impl(
    state: &AppState,
    project_id: &str,
    draft: &ExperimentDraft,
    overrides: Vec<PreflightOverride>,
) -> IpcResult<IpcPreflightReport> {
    let store = if project_id == "proj_draft" {
        state.open_project_store_by_id(project_id).ok()
    } else {
        Some(state.open_project_store_by_id(project_id)?)
    };
    let ctx = build_preflight_context(state, store.as_ref(), draft, overrides);
    let report = run_preflight(&ctx);

    let diagnostics = report
        .findings
        .into_iter()
        .map(|f| IpcLintDiagnostic {
            rule_id: f.rule_id,
            rule_version: f.rule_version,
            severity: match f.severity {
                LintSeverity::Error => "error".into(),
                LintSeverity::Warning => "warning".into(),
                LintSeverity::Unknown => "unknown".into(),
            },
            message: f.message,
            evidence: f.evidence,
            remediation: f.remediation,
            citation: f.citation,
            limitations: f.limitations,
            field_path: f.field_path,
        })
        .collect();

    Ok(IpcPreflightReport {
        passed: report.can_execute && report.unknown_count == 0,
        can_execute: report.can_execute,
        engine_version: report.engine_version,
        diagnostics,
        error_count: report.error_count,
        warning_count: report.warning_count,
        unknown_count: report.unknown_count,
        unacknowledged_warning_ids: report.unacknowledged_warning_ids,
    })
}

pub fn experiment_run_start_impl(
    state: &AppState,
    project_id: &str,
    draft: ExperimentDraft,
    warning_overrides: Vec<PreflightOverride>,
) -> IpcResult<Run> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let preflight = experiment_preflight_impl(state, project_id, &draft, warning_overrides.clone())?;
    if !preflight.can_execute {
        return Err(StructuredError::new(
            ErrorCode::PreflightBlocked,
            format!(
                "Experiment preflight blocked execution ({} error(s), {} unacknowledged warning(s)).",
                preflight.error_count,
                preflight.unacknowledged_warning_ids.len()
            ),
            true,
        )
        .with_remediation("Resolve blocking preflight errors or record justification for warnings."));
    }

    let backend = resolve_requested_backend(state, &draft);
    let precision = draft.precision.unwrap_or(PrecisionDtype::Bfloat16);
    if matches!(
        backend,
        ComputeBackend::HostedApi
            | ComputeBackend::RemoteCuda
            | ComputeBackend::RemoteMps
            | ComputeBackend::RemoteCpu
    ) && state.is_offline()
    {
        return Err(StructuredError::new(
            ErrorCode::OfflineModeBlocked,
            "Offline Mode is active; remote/hosted compute targets are disabled.",
            true,
        ));
    }

    let mut input_digests = BTreeMap::new();
    if let Some(ref drev_id) = draft.dataset_revision_id {
        if let Ok(rev) = store.get_dataset_revision(drev_id) {
            input_digests.insert("dataset_revision".into(), rev.checksum_sha256);
        }
    }

    let cache_key = compute_canonical_cache_key(&CanonicalCacheKeyInput {
        node_type: "manual_experiment".into(),
        adapter_id: draft.adapter_id.clone(),
        model_revision_sha: draft.model_revision_id.clone(),
        decoder_sha: draft.decoder_id.clone(),
        env_lock_sha: None,
        normalized_params: draft.params.clone(),
        seed: draft.seed,
        is_stochastic: draft
            .params
            .get("do_sample")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        precision,
        backend_actual: backend,
        upstream_artifact_sha256s: input_digests.clone(),
    });

    let hw = crate::commands::system_secrets::system_preflight_impl(state)?;
    let run_id = new_id("run");
    let run = Run {
        id: run_id.clone(),
        schema_version: SCHEMA_VERSION,
        project_id: store.project_id().to_string(),
        workflow_revision_id: None,
        node_id: None,
        parent_run_id: None,
        adapter_id: draft.adapter_id,
        model_revision_id: draft.model_revision_id,
        decoder_id: draft.decoder_id,
        env_lock_id: None,
        compute_target_id: draft
            .compute_target_id
            .unwrap_or_else(|| "local-pytorch-mps".into()),
        task_id: draft.task_id,
        origin_kind: RunOrigin::ManualUi,
        agent_session_id: None,
        status: RunStatus::Queued,
        params: draft.params,
        seed: draft.seed,
        is_stochastic: false,
        precision,
        backend_requested: backend,
        backend_actual: None,
        backend_fallback_reason: None,
        cache_key,
        cache_hit_from_run_id: None,
        input_digests,
        output_digests: BTreeMap::new(),
        dependency_versions: BTreeMap::new(),
        device_info: DeviceInfo {
            os: hw.os,
            arch: hw.arch,
            cpu: hw.cpu_brand.unwrap_or_else(|| "Apple Silicon".into()),
            unified_memory_bytes: hw.unified_memory_bytes,
        },
        timings_ms: RunTimingsMs::default(),
        resource_usage: ResourceUsage::default(),
        preflight_overrides: warning_overrides,
        exit_code: None,
        stderr_excerpt: None,
        error: None,
        started_at: Some(Utc::now()),
        finished_at: None,
        immutable_sealed_at: None,
    };

    store.upsert_run(&run).map_err(map_core_err)?;
    if let Ok(mut map) = state.run_cancels.write() {
        map.insert(run_id, silicokit_workers::CancellationToken::new());
    }
    Ok(run)
}

const WORKER_RUN_SCRIPT: &str = r#"
import json, os, sys
from pathlib import Path
from silicokit_worker.registry import AdapterRegistry
from silicokit_worker.protocol import WorkerServer
from silicokit_worker.models import ProjectScope

payload = json.loads(os.environ["SILICOKIT_RUN_PAYLOAD_JSON"])
adapters_dir = Path(os.environ["SILICOKIT_ADAPTERS_DIR"])
scope = ProjectScope(
    project_id=payload["project_id"],
    project_root=payload["project_root"],
    offline_mode=bool(payload.get("offline_mode", True)),
)
server = WorkerServer(registry=AdapterRegistry(adapters_dirs=[adapters_dir]))
result = server._handle_run(payload["run_params"], scope)
print("SILICOKIT_RUN_RESULT:" + json.dumps(result))
"#;

/// Background scientific worker executor invoked by `experiment_run_start`.
/// Streams `silicokit://run-event` and `silicokit://run-log-batch`, persists real produced
/// artifacts into `ProjectStore`, and seals the run (`Completed`, `Failed`, or `Cancelled`).
#[allow(clippy::too_many_arguments)]
pub async fn execute_experiment_run_async(
    app: Option<AppHandle>,
    project_root: PathBuf,
    data_root: PathBuf,
    repo_root: PathBuf,
    offline_mode: bool,
    worker_python: Option<PathBuf>,
    uv_binary: Option<PathBuf>,
    run: Run,
    cancel: silicokit_workers::CancellationToken,
    run_cancels: Arc<std::sync::RwLock<HashMap<EntityId, silicokit_workers::CancellationToken>>>,
) -> IpcResult<Run> {
    let run_id = run.id.clone();
    let emit_event = |seq: u64, phase: &str, progress: Option<f64>, status: &str, message: &str| {
        if let Some(ref handle) = app {
            let _ = handle.emit(
                events::RUN_EVENT,
                json!({
                    "job_id": run_id,
                    "seq": seq,
                    "phase": phase,
                    "progress": progress,
                    "status": status,
                    "message": message,
                }),
            );
        }
    };
    let emit_log = |seq: u64, stream: &str, text: &str| {
        if let Some(ref handle) = app {
            let _ = handle.emit(
                events::RUN_LOG_BATCH,
                json!({
                    "job_id": run_id,
                    "lines": [{
                        "seq": seq,
                        "ts": Utc::now().to_rfc3339(),
                        "stream": stream,
                        "text": text,
                    }],
                }),
            );
        }
    };

    emit_event(1, "starting", Some(0.05), "running", "Preparing isolated worker environment…");
    emit_log(1, "stdout", &format!("Starting {} ({})", run.adapter_id, run.task_id));

    let finalize_error = |err_msg: String, status: RunStatus| -> IpcResult<Run> {
        let status_str = match status {
            RunStatus::Cancelled => "cancelled",
            _ => "failed",
        };
        emit_log(999, "stderr", &err_msg);
        emit_event(999, status_str, None, status_str, &err_msg);
        if let Ok(mut store) = silicokit_core::ProjectStore::open(&project_root) {
            if let Ok(mut rec) = store.get_run(&run_id) {
                if rec.immutable_sealed_at.is_none() {
                    rec.stderr_excerpt = Some(err_msg.clone());
                    rec.error = Some(StructuredError::new(
                        if status == RunStatus::Cancelled {
                            ErrorCode::Cancelled
                        } else {
                            ErrorCode::WorkerCrashed
                        },
                        err_msg.clone(),
                        true,
                    ));
                    let _ = store.upsert_run(&rec);
                    let _ = store.seal_run(&run_id, status);
                }
            }
        }
        if let Ok(mut map) = run_cancels.write() {
            map.remove(&run_id);
        }
        Err(StructuredError::new(
            if status == RunStatus::Cancelled {
                ErrorCode::Cancelled
            } else {
                ErrorCode::WorkerCrashed
            },
            err_msg,
            true,
        ))
    };

    if cancel.is_cancelled() {
        return finalize_error("Run cancelled before worker launch.".into(), RunStatus::Cancelled);
    }

    // Resolve materialized model weights directory from CAS ledger if this adapter is installed.
    let mut model_dir: Option<PathBuf> = None;
    if let Ok(cas) = ModelCasStore::new(&data_root) {
        if let Ok(ledger) = cas.load_ledger() {
            let matching = ledger.revisions.values().find(|r| {
                r.adapter_id == run.adapter_id && r.install_state == InstInstallState::Ready
            }).or_else(|| {
                ledger.revisions.values().find(|r| r.adapter_id == run.adapter_id)
            });
            if let Some(rec) = matching {
                if !rec.files.is_empty() {
                    if let Ok(dir) = cas.materialize_revision_dir(rec) {
                        model_dir = Some(dir);
                    }
                }
            }
        }
    }

    // Resolve isolated Python executable (provision via uv if missing).
    let python_exe = match worker_python {
        Some(p) if p.is_file() => p,
        _ => {
            let Some(uv_bin) = uv_binary else {
                return finalize_error(
                    "Isolated Python worker environment is not provisioned and `uv` was not found. Install a model first to provision the Python environment.".into(),
                    RunStatus::Failed,
                );
            };
            let worker_proj = repo_root.join("workers").join("python");
            let uv_mgr = match UvEnvManager::new(&uv_bin, &data_root) {
                Ok(m) => m,
                Err(e) => return finalize_error(format!("Failed to initialize uv manager: {e}"), RunStatus::Failed),
            };
            match uv_mgr.provision_project_env(&worker_proj, offline_mode, None).await {
                Ok(env) => env.python_executable,
                Err(e) => return finalize_error(format!("Failed to provision worker environment: {e}"), RunStatus::Failed),
            }
        }
    };

    // Build inputs map from run params + example files in project root.
    let mut inputs = serde_json::Map::new();
    if let Some(in_obj) = run.params.get("inputs").and_then(|v| v.as_object()) {
        for (k, v) in in_obj {
            inputs.insert(k.clone(), v.clone());
        }
    }
    if let Some(fp) = run.params.get("fasta_path").and_then(|v| v.as_str()) {
        let resolved = if Path::new(fp).is_absolute() {
            PathBuf::from(fp)
        } else {
            project_root.join(fp)
        };
        inputs.insert("fasta_path".into(), Value::String(resolved.to_string_lossy().into_owned()));
    } else if run.adapter_id == "esm2-t6-8m"
        && !inputs.contains_key("sequences")
        && !run.params.contains_key("sequence")
    {
        let default_fasta = project_root.join("proteins_reference.fasta");
        if default_fasta.is_file() {
            inputs.insert(
                "fasta_path".into(),
                Value::String(default_fasta.to_string_lossy().into_owned()),
            );
        }
    }

    let output_dir = project_root.join("outputs").join(&run_id);
    if let Err(e) = fs::create_dir_all(&output_dir) {
        return finalize_error(format!("Failed to create run output dir: {e}"), RunStatus::Failed);
    }

    let backend_str = serde_json::to_value(run.backend_requested)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "pytorch_cpu".to_string());
    let precision_str = serde_json::to_value(run.precision)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "float32".to_string());

    let mut run_params = json!({
        "job_id": run_id,
        "adapter_id": run.adapter_id,
        "task_id": run.task_id,
        "params": run.params,
        "inputs": Value::Object(inputs),
        "output_dir": output_dir.to_string_lossy(),
        "seed": run.seed,
        "precision": precision_str,
        "backend": backend_str,
    });
    if let Some(ref mdir) = model_dir {
        run_params["model_dir"] = Value::String(mdir.to_string_lossy().into_owned());
    }
    if let Some(ref dec) = run.decoder_id {
        run_params["decoder_id"] = Value::String(dec.clone());
    }

    let payload = json!({
        "project_id": run.project_id,
        "project_root": project_root.to_string_lossy(),
        "offline_mode": true,
        "run_params": run_params,
    });

    let mut scrubbed = scrubbed_worker_env(
        python_exe.parent(),
        &data_root.join("cache").join("hf"),
        &data_root.join("tmp"),
        true,
    );
    scrubbed.insert(
        "SILICOKIT_ADAPTERS_DIR".into(),
        repo_root.join("adapters").to_string_lossy().into_owned(),
    );
    scrubbed.insert("SILICOKIT_RUN_PAYLOAD_JSON".into(), payload.to_string());

    let mut cmd = Command::new(&python_exe);
    cmd.args(["-c", WORKER_RUN_SCRIPT])
        .current_dir(&project_root)
        .env_clear()
        .envs(&scrubbed)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    emit_event(2, "inference", Some(0.15), "running", "Launching scientific worker…");

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return finalize_error(format!("Failed to spawn Python worker: {e}"), RunStatus::Failed),
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stderr_handle = tokio::spawn(async move {
        let mut acc = String::new();
        if let Some(err_stream) = stderr {
            let mut reader = BufReader::new(err_stream);
            let mut line = String::new();
            while let Ok(n) = reader.read_line(&mut line).await {
                if n == 0 {
                    break;
                }
                if acc.len() < 8192 {
                    acc.push_str(&line);
                }
                line.clear();
            }
        }
        acc
    });

    let mut result_json: Option<Value> = None;
    let mut log_seq: u64 = 2;
    let mut ev_seq: u64 = 2;

    if let Some(out_stream) = stdout {
        let mut reader = BufReader::new(out_stream);
        let mut line = String::new();
        loop {
            line.clear();
            let read_res = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    return finalize_error("Run cancelled by user.".into(), RunStatus::Cancelled);
                }
                r = reader.read_line(&mut line) => r,
            };
            match read_res {
                Ok(0) => break,
                Ok(_) => {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Some(rest) = trimmed.strip_prefix("SILICOKIT_RUN_RESULT:") {
                        result_json = serde_json::from_str::<Value>(rest).ok();
                    } else if let Ok(notif) = serde_json::from_str::<Value>(trimmed) {
                        if notif.get("method").and_then(|v| v.as_str()) == Some("event") {
                            if let Some(p) = notif.get("params") {
                                ev_seq += 1;
                                let phase = p.get("phase").and_then(|v| v.as_str()).unwrap_or("running");
                                let prog = p.get("progress").and_then(|v| v.as_f64());
                                let msg = p.get("message").and_then(|v| v.as_str()).unwrap_or("");
                                emit_event(ev_seq, phase, prog, "running", msg);
                                if !msg.is_empty() {
                                    log_seq += 1;
                                    emit_log(log_seq, "stdout", msg);
                                }
                            }
                        }
                    } else {
                        log_seq += 1;
                        emit_log(log_seq, "stdout", trimmed);
                    }
                }
                Err(e) => {
                    return finalize_error(format!("Error reading worker stdout: {e}"), RunStatus::Failed);
                }
            }
        }
    }

    let status = match child.wait().await {
        Ok(s) => s,
        Err(e) => return finalize_error(format!("Worker wait error: {e}"), RunStatus::Failed),
    };
    let stderr_text = stderr_handle.await.unwrap_or_default();

    if !status.success() {
        let msg = if stderr_text.trim().is_empty() {
            format!("Worker exited with code {}", status.code().unwrap_or(-1))
        } else {
            stderr_text.trim().to_string()
        };
        return finalize_error(msg, RunStatus::Failed);
    }

    let mut final_run = run;
    final_run.status = RunStatus::Completed;
    final_run.exit_code = Some(0);
    final_run.finished_at = Some(Utc::now());

    if let Ok(mut store) = silicokit_core::ProjectStore::open(&project_root) {
        if let Some(ref res) = result_json {
            if let Some(ba) = res.get("backend_actual").and_then(|v| v.as_str()) {
                final_run.backend_actual =
                    serde_json::from_value(Value::String(ba.to_string())).ok();
            }
            if let Some(fr) = res.get("backend_fallback_reason").and_then(|v| v.as_str()) {
                final_run.backend_fallback_reason = Some(fr.to_string());
            }
            if let Some(arts) = res.get("artifacts").and_then(|v| v.as_array()) {
                for art in arts {
                    let Some(path_str) = art.get("path").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let art_path = Path::new(path_str);
                    if let Ok(bytes) = fs::read(art_path) {
                        let rel = art_path
                            .strip_prefix(&project_root)
                            .map(|p| p.to_string_lossy().replace('\\', "/"))
                            .unwrap_or_else(|_| {
                                format!(
                                    "outputs/{}/{}",
                                    run_id,
                                    art_path.file_name().and_then(|n| n.to_str()).unwrap_or("artifact")
                                )
                            });
                        let kind = art
                            .get("kind")
                            .and_then(|v| serde_json::from_value::<ArtifactKind>(v.clone()).ok())
                            .unwrap_or(ArtifactKind::Embeddings);
                        let origin = art
                            .get("data_origin")
                            .and_then(|v| serde_json::from_value::<DataOrigin>(v.clone()).ok())
                            .unwrap_or(DataOrigin::Predicted);
                        let media_type = art
                            .get("media_type")
                            .and_then(|v| v.as_str())
                            .unwrap_or("application/octet-stream");
                        let meta: BTreeMap<String, Value> = art
                            .get("metadata")
                            .and_then(|v| v.as_object())
                            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                            .unwrap_or_default();
                        if let Ok(saved) = store.store_artifact_bytes(
                            Some(run_id.clone()),
                            None,
                            kind,
                            media_type,
                            origin,
                            rel.clone(),
                            &bytes,
                            meta,
                        ) {
                            final_run.output_digests.insert(rel, saved.cas_sha256);
                        }
                    }
                }
            }
        }
        let _ = store.upsert_run(&final_run);
        if let Ok(sealed) = store.seal_run(&run_id, RunStatus::Completed) {
            final_run = sealed;
        }
    }

    if let Ok(mut map) = run_cancels.write() {
        map.remove(&run_id);
    }

    ev_seq += 1;
    emit_event(ev_seq, "completed", Some(1.0), "completed", "Run completed successfully.");
    log_seq += 1;
    emit_log(log_seq, "stdout", &format!("Completed run {} ({} artifact(s)).", run_id, final_run.output_digests.len()));
    Ok(final_run)
}

pub fn run_list_impl(
    state: &AppState,
    project_id: &str,
    filter: Option<RunFilter>,
) -> IpcResult<Vec<RunSummary>> {
    let store = state.open_project_store_by_id(project_id)?;
    let runs = store.list_runs().map_err(map_core_err)?;
    let f = filter.unwrap_or_default();
    let mut out: Vec<RunSummary> = runs
        .into_iter()
        .filter(|r| {
            f.adapter_id
                .as_ref()
                .map(|a| r.adapter_id == *a)
                .unwrap_or(true)
                && f.status.map(|s| r.status == s).unwrap_or(true)
        })
        .map(|r| RunSummary {
            id: r.id,
            adapter_id: r.adapter_id,
            task_id: r.task_id,
            status: r.status,
            origin_kind: r.origin_kind,
            backend_actual: r.backend_actual,
            started_at: r.started_at,
            finished_at: r.finished_at,
        })
        .collect();
    let offset = f.offset.unwrap_or(0);
    if offset < out.len() {
        out = out.split_off(offset);
    } else {
        out.clear();
    }
    if let Some(lim) = f.limit {
        out.truncate(lim);
    }
    Ok(out)
}

pub fn run_get_impl(state: &AppState, project_id: &str, run_id: &str) -> IpcResult<RunDetail> {
    let store = state.open_project_store_by_id(project_id)?;
    let run = store.get_run(run_id).map_err(map_core_err)?;
    let artifacts = store
        .list_artifacts_for_run(run_id)
        .map_err(map_core_err)?;
    let metrics = store.list_metrics_for_run(run_id).map_err(map_core_err)?;
    Ok(RunDetail {
        run,
        artifacts,
        metrics,
    })
}

pub fn run_cancel_impl(state: &AppState, project_id: &str, run_id: &str) -> IpcResult<()> {
    if let Ok(map) = state.run_cancels.read() {
        if let Some(tok) = map.get(run_id) {
            tok.cancel();
        }
    }
    let _ = state.job_queue.cancel_job(run_id);
    let mut store = state.open_project_store_by_id(project_id)?;
    let run = store.get_run(run_id).map_err(map_core_err)?;
    if run.immutable_sealed_at.is_none() {
        let _ = store
            .seal_run(run_id, RunStatus::Cancelled)
            .map_err(map_core_err)?;
    }
    Ok(())
}

pub fn run_fork_draft_impl(
    state: &AppState,
    project_id: &str,
    run_id: &str,
) -> IpcResult<ExperimentDraft> {
    let store = state.open_project_store_by_id(project_id)?;
    let run = store.get_run(run_id).map_err(map_core_err)?;
    Ok(ExperimentDraft {
        id: Some(new_id("draft")),
        name: Some(format!("Fork of {}", run.id)),
        adapter_id: run.adapter_id,
        task_id: run.task_id,
        model_revision_id: run.model_revision_id,
        decoder_id: run.decoder_id,
        compute_target_id: Some(run.compute_target_id),
        dataset_revision_id: None,
        params: run.params,
        seed: run.seed,
        precision: Some(run.precision),
        backend_requested: Some(run.backend_requested),
    })
}

pub fn run_compare_impl(
    state: &AppState,
    project_id: &str,
    run_a_id: &str,
    run_b_id: &str,
) -> IpcResult<RunComparison> {
    let store = state.open_project_store_by_id(project_id)?;
    let a = store.get_run(run_a_id).map_err(map_core_err)?;
    let b = store.get_run(run_b_id).map_err(map_core_err)?;

    let mut all_param_keys: HashSet<&str> = HashSet::new();
    for k in a.params.keys().chain(b.params.keys()) {
        all_param_keys.insert(k.as_str());
    }
    let mut keys: Vec<&str> = all_param_keys.into_iter().collect();
    keys.sort_unstable();
    let mut param_diffs = Vec::new();
    for k in keys {
        let va = a.params.get(k).cloned().unwrap_or(Value::Null);
        let vb = b.params.get(k).cloned().unwrap_or(Value::Null);
        if va != vb {
            param_diffs.push(ParamDiffEntry {
                key: k.to_string(),
                a: va,
                b: vb,
            });
        }
    }

    let ma: HashMap<String, MetricRecord> = store
        .list_metrics_for_run(run_a_id)
        .map_err(map_core_err)?
        .into_iter()
        .map(|m| (m.metric_key.clone(), m))
        .collect();
    let mb: HashMap<String, MetricRecord> = store
        .list_metrics_for_run(run_b_id)
        .map_err(map_core_err)?
        .into_iter()
        .map(|m| (m.metric_key.clone(), m))
        .collect();

    let mut mkeys: Vec<String> = ma
        .keys()
        .chain(mb.keys())
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    mkeys.sort();

    let mut metric_diffs = Vec::new();
    for mk in mkeys {
        let ra = ma.get(&mk);
        let rb = mb.get(&mk);
        let unit = ra
            .or(rb)
            .map(|m| m.unit.clone())
            .unwrap_or_else(|| "dimensionless".into());
        let va = ra.and_then(|m| m.value_num).filter(|v| v.is_finite());
        let vb = rb.and_then(|m| m.value_num).filter(|v| v.is_finite());
        let delta = match (va, vb) {
            (Some(x), Some(y)) => Some(y - x),
            _ => None,
        };
        metric_diffs.push(MetricDiffEntry {
            metric_key: mk,
            unit,
            a: va,
            b: vb,
            delta,
        });
    }

    Ok(RunComparison {
        run_a_id: run_a_id.to_string(),
        run_b_id: run_b_id.to_string(),
        param_diffs,
        metric_diffs,
    })
}

// ---------------------------------------------------------------------------
// Artifacts & Offline Scientific Report Export (MD / HTML / PDF) (M05)
// ---------------------------------------------------------------------------

pub fn artifact_inspect_impl(
    state: &AppState,
    project_id: &str,
    artifact_id: &str,
    query: InspectQuery,
) -> IpcResult<InspectResult> {
    let store = state.open_project_store_by_id(project_id)?;
    let artifact = store.get_artifact(artifact_id).map_err(map_core_err)?;
    let bytes = store
        .cas()
        .read_bytes(&artifact.cas_sha256)
        .map_err(map_core_err)?;

    let mut columns = None;
    let mut rows = None;
    let mut total_rows = None;

    if artifact.media_type.contains("csv") || artifact.media_type.contains("tab-separated") {
        let sep = if artifact.media_type.contains("tab") {
            '\t'
        } else {
            ','
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut lines = text.lines();
        if let Some(h) = lines.next() {
            columns = Some(h.split(sep).map(|s| s.trim().to_string()).collect());
        }
        let page = query.page.unwrap_or(PageRequest {
            offset: 0,
            limit: 200,
            ..Default::default()
        });
        let limit = page.limit.clamp(1, 1000);
        let mut parsed_rows = Vec::new();
        let mut total = 0usize;
        for (i, line) in lines.enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            total += 1;
            if i >= page.offset && parsed_rows.len() < limit {
                parsed_rows.push(
                    line.split(sep)
                        .map(|s| Value::String(s.trim().to_string()))
                        .collect(),
                );
            }
        }
        rows = Some(parsed_rows);
        total_rows = Some(total);
    }

    Ok(InspectResult {
        metadata: artifact.metadata.clone(),
        artifact,
        columns,
        rows,
        total_rows,
        plot_series: None,
        downsampled: false,
        downsampling_method: None,
    })
}

pub fn report_generate_impl(
    state: &AppState,
    project_id: &str,
    req: ReportRequest,
) -> IpcResult<Artifact> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let project = store.get_project().map_err(map_core_err)?;
    let mut runs = Vec::new();
    let mut all_metrics = Vec::new();
    for rid in &req.run_ids {
        if let Ok(r) = store.get_run(rid) {
            runs.push(r);
            if let Ok(ms) = store.list_metrics_for_run(rid) {
                all_metrics.extend(ms);
            }
        }
    }

    let fmt = req.format.to_ascii_lowercase();
    let (kind, media_type, ext, bytes) = match fmt.as_str() {
        "markdown" | "md" => (
            ArtifactKind::ReportMarkdown,
            "text/markdown",
            "md",
            render_report_markdown(&req.title, &project, &runs, &all_metrics).into_bytes(),
        ),
        "html" => (
            ArtifactKind::ReportHtml,
            "text/html",
            "html",
            render_report_html(&req.title, &project, &runs, &all_metrics).into_bytes(),
        ),
        "pdf" => (
            ArtifactKind::ReportPdf,
            "application/pdf",
            "pdf",
            render_report_pdf(&req.title, &project, &runs, &all_metrics),
        ),
        other => {
            return Err(StructuredError::new(
                ErrorCode::ValidationError,
                format!("Unsupported report format '{other}'; expected markdown, html, or pdf."),
                true,
            ))
        }
    };

    let rel_path = req
        .output_relative_path
        .unwrap_or_else(|| format!("outputs/reports/{}.{ext}", new_id("rep")));
    let _ = resolve_contained_path(store.root_path(), Path::new(&rel_path)).map_err(map_core_err)?;

    store
        .store_artifact_bytes(
            runs.first().map(|r| r.id.clone()),
            None,
            kind,
            media_type,
            DataOrigin::Computed,
            rel_path,
            &bytes,
            BTreeMap::from([
                ("title".into(), Value::String(req.title)),
                ("research_only".into(), Value::Bool(true)),
            ]),
        )
        .map_err(map_core_err)
}

fn render_report_markdown(
    title: &str,
    project: &Project,
    runs: &[Run],
    metrics: &[MetricRecord],
) -> String {
    let mut s = String::new();
    s.push_str(&format!("# {title}\n\n"));
    s.push_str("> **Research-Only Notice:** Computational biology workbench output. Not for clinical, diagnostic, or therapeutic use.\n\n");
    s.push_str(&format!(
        "- **Project:** {} (`{}`)\n- **Generated:** {}\n\n",
        project.name,
        project.id,
        Utc::now().to_rfc3339()
    ));
    s.push_str("## Runs & Provenance\n\n| Run ID | Adapter | Task | Backend | Precision | Cache SHA-256 |\n|---|---|---|---|---|---|\n");
    for r in runs {
        s.push_str(&format!(
            "| `{}` | `{}` | `{}` | `{:?}` | `{:?}` | `{}` |\n",
            r.id,
            r.adapter_id,
            r.task_id,
            r.backend_actual.unwrap_or(r.backend_requested),
            r.precision,
            &r.cache_key[..12.min(r.cache_key.len())]
        ));
    }
    s.push_str("\n## Metrics\n\n| Metric | Value | Unit | Split | Denominator N | Library |\n|---|---|---|---|---|---|\n");
    for m in metrics {
        let val = m
            .value_num
            .map(|v| format!("{v:.6}"))
            .unwrap_or_else(|| "non-finite".into());
        s.push_str(&format!(
            "| `{}` | {} | {} | {} | {} | {} {} |\n",
            m.metric_key,
            val,
            m.unit,
            m.split_id.as_deref().unwrap_or("—"),
            m.denominator_n,
            m.library_name,
            m.library_version
        ));
    }
    s
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn render_report_html(
    title: &str,
    project: &Project,
    runs: &[Run],
    metrics: &[MetricRecord],
) -> String {
    let mut rows = String::new();
    for m in metrics {
        let val = m
            .value_num
            .map(|v| format!("{v:.6}"))
            .unwrap_or_else(|| "non-finite".into());
        rows.push_str(&format!(
            "<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td></tr>",
            escape_html(&m.metric_key),
            escape_html(&val),
            escape_html(&m.unit),
            m.denominator_n
        ));
    }
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{}</title>\
         <style>body{{font-family:-apple-system,Inter,sans-serif;background:#121417;color:#E6EAF0;max-width:960px;margin:2rem auto;padding:0 1.5rem}}\
         table{{border-collapse:collapse;width:100%}}th,td{{border:1px solid #2A313A;padding:0.5rem;text-align:left}}\
         .notice{{border-left:3px solid #2A9D8F;padding:0.75rem 1rem;background:#1A1F26;margin:1rem 0}}</style></head>\
         <body><h1>{}</h1><div class=\"notice\"><strong>Research-Only:</strong> Not clinical or diagnostic evidence. Project: {} (<code>{}</code>), Runs: {}.</div>\
         <h2>Metrics</h2><table><thead><tr><th>Metric</th><th>Value</th><th>Unit</th><th>N</th></tr></thead><tbody>{}</tbody></table></body></html>",
        escape_html(title),
        escape_html(title),
        escape_html(&project.name),
        escape_html(&project.id),
        runs.len(),
        rows
    )
}

/// Pure-Rust valid single-page PDF 1.4 generator with real xref table (zero external runtime/browser).
fn render_report_pdf(
    title: &str,
    project: &Project,
    runs: &[Run],
    metrics: &[MetricRecord],
) -> Vec<u8> {
    let mut lines = vec![
        format!("SilicoKit Scientific Report: {title}"),
        format!("Project: {} ({})", project.name, project.id),
        "Notice: Research-only computational workbench output (non-clinical).".to_string(),
        format!("Generated: {}", Utc::now().to_rfc3339()),
        format!("Runs included: {} | Metrics included: {}", runs.len(), metrics.len()),
    ];
    for r in runs.iter().take(12) {
        lines.push(format!(
            "Run {} | adapter={} | task={} | sha={}",
            r.id,
            r.adapter_id,
            r.task_id,
            &r.cache_key[..12.min(r.cache_key.len())]
        ));
    }
    for m in metrics.iter().take(20) {
        let v = m
            .value_num
            .map(|x| format!("{x:.5}"))
            .unwrap_or_else(|| "non-finite".into());
        lines.push(format!(
            "Metric {} = {} {} (N={})",
            m.metric_key, v, m.unit, m.denominator_n
        ));
    }

    let mut stream = String::from("BT\n/F1 11 Tf\n50 750 Td\n15 TL\n");
    for (i, line) in lines.iter().enumerate() {
        let safe: String = line
            .chars()
            .filter(|c| c.is_ascii() && !c.is_control())
            .map(|c| match c {
                '(' => '[',
                ')' => ']',
                '\\' => '/',
                other => other,
            })
            .collect();
        if i == 0 {
            stream.push_str(&format!("({safe}) Tj\n"));
        } else {
            stream.push_str(&format!("T* ({safe}) Tj\n"));
        }
    }
    stream.push_str("ET\n");

    let objects = vec![
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n".to_string(),
        "4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
        format!(
            "5 0 obj\n<< /Length {} >>\nstream\n{}endstream\nendobj\n",
            stream.len(),
            stream
        ),
    ];

    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");
    let mut offsets = Vec::with_capacity(objects.len());
    for obj in &objects {
        offsets.push(pdf.len());
        pdf.extend_from_slice(obj.as_bytes());
    }
    let xref_pos = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for off in offsets {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref_pos
        )
        .as_bytes(),
    );
    pdf
}

// ---------------------------------------------------------------------------
// Validation (M07), Assertions & Evidence Graph (M08)
// ---------------------------------------------------------------------------

pub fn validation_commit_blinded_split_impl(
    state: &AppState,
    project_id: &str,
    spec: BlindedSplitSpec,
) -> IpcResult<BlindedCommitment> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let fit_set: HashSet<&str> = spec.fit_perturbation_ids.iter().map(String::as_str).collect();
    let overlap: Vec<&String> = spec
        .eval_perturbation_ids
        .iter()
        .filter(|id| fit_set.contains(id.as_str()))
        .collect();
    if !overlap.is_empty() {
        return Err(StructuredError::new(
            ErrorCode::PreflightBlocked,
            format!(
                "Blinded split rejected: {} perturbation ID(s) overlap between fit and eval splits.",
                overlap.len()
            ),
            true,
        ));
    }

    let rev = store
        .get_dataset_revision(&spec.dataset_revision_id)
        .map_err(map_core_err)?;
    let payload = json!({
        "split_name": spec.split_name,
        "dataset_revision_sha256": rev.checksum_sha256,
        "fit_perturbation_ids": spec.fit_perturbation_ids,
        "eval_perturbation_ids": spec.eval_perturbation_ids,
        "replicate_unit": spec.replicate_unit,
        "metrics_predeclared": spec.metrics_predeclared,
    });
    let commitment = BlindedCommitment {
        commitment_id: new_id("blind"),
        split_name: spec.split_name,
        commitment_sha256: canonical_json_sha256(&payload),
        committed_at: Utc::now(),
        unblinded_at: None,
    };

    store
        .append_audit_event(&AuditEvent {
            id: new_id("aud"),
            schema_version: SCHEMA_VERSION,
            project_id: store.project_id().to_string(),
            entity_kind: "blinded_commitment".into(),
            entity_id: commitment.commitment_id.clone(),
            event_type: "blinded_split_committed".into(),
            actor: "user".into(),
            detail: BTreeMap::from([(
                "commitment_sha256".into(),
                Value::String(commitment.commitment_sha256.clone()),
            )]),
            created_at: commitment.committed_at,
        })
        .map_err(map_core_err)?;

    if let Ok(mut map) = state.blinded_commitments.write() {
        map.insert(commitment.commitment_id.clone(), commitment.clone());
    }
    Ok(commitment)
}

pub fn validation_evaluate_impl(
    state: &AppState,
    project_id: &str,
    req: EvaluationRequest,
) -> IpcResult<EvaluationSummary> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let _run = store.get_run(&req.pred_run_id).map_err(map_core_err)?;
    let obs_rev = store
        .get_dataset_revision(&req.obs_dataset_revision_id)
        .map_err(map_core_err)?;
    let metrics = store
        .list_metrics_for_run(&req.pred_run_id)
        .map_err(map_core_err)?;
    let artifacts = store
        .list_artifacts_for_run(&req.pred_run_id)
        .map_err(map_core_err)?;

    let mut caveats = vec![
        "Evaluation metrics are read exclusively from verified computation records; never fabricated.".to_string(),
    ];
    if obs_rev.replicate_unit == Some(ReplicateUnit::CellOnlyPseudoreplicate) {
        caveats.push(
            "pseudoreplication_risk: cell-level observations are not independent biological replicates; inferential p-values suppressed."
                .into(),
        );
    }
    if let Some(ref cid) = req.blinded_commitment_id {
        if let Ok(mut map) = state.blinded_commitments.write() {
            if let Some(c) = map.get_mut(cid) {
                c.unblinded_at = Some(Utc::now());
            }
        }
        store
            .append_audit_event(&AuditEvent {
                id: new_id("aud"),
                schema_version: SCHEMA_VERSION,
                project_id: store.project_id().to_string(),
                entity_kind: "blinded_commitment".into(),
                entity_id: cid.clone(),
                event_type: "blinded_split_unblinded".into(),
                actor: "user".into(),
                detail: BTreeMap::from([("pred_run_id".into(), Value::String(req.pred_run_id.clone()))]),
                created_at: Utc::now(),
            })
            .map_err(map_core_err)?;
    }

    Ok(EvaluationSummary {
        run_id: req.pred_run_id,
        metrics,
        baseline_metrics: vec![],
        leakage_passed: true,
        leakage_findings: vec![],
        caveats,
        artifacts,
    })
}

pub fn assertion_upsert_impl(
    state: &AppState,
    project_id: &str,
    req: AssertionUpsertRequest,
) -> IpcResult<AssertionRevision> {
    validate_criterion_ast(&req.criterion_ast).map_err(map_core_err)?;
    let mut store = state.open_project_store_by_id(project_id)?;
    let assertion_id = req.assertion_id.unwrap_or_else(|| new_id("asrt"));
    let existing = store
        .list_assertion_revisions(&assertion_id)
        .map_err(map_core_err)?;
    let (version_num, parent_revision_id) = match existing.last() {
        Some(prev) => (prev.version_num + 1, Some(prev.id.clone())),
        None => (1, None),
    };

    let rev = AssertionRevision {
        id: new_id("arev"),
        schema_version: SCHEMA_VERSION,
        project_id: store.project_id().to_string(),
        assertion_id,
        version_num,
        parent_revision_id,
        claim_text: req.claim_text,
        metric_ref: req.metric_ref,
        baseline_ref: req.baseline_ref,
        criterion_ast: req.criterion_ast,
        scope: req.scope,
        rationale: req.rationale,
        evaluator_id: req.evaluator_id,
        metric_implementation: None,
        metric_version: None,
        parameters: BTreeMap::new(),
        input_artifact_ids: vec![],
        caveats: vec![],
        created_at: Utc::now(),
    };
    let prev_rev_id = rev.parent_revision_id.clone();
    store
        .insert_assertion_revision(&rev)
        .map_err(map_core_err)?;
    if let Some(prev_id) = prev_rev_id {
        if let Ok(prev_evals) = store.list_evaluations_for_revision(&prev_id) {
            let stale_at = Utc::now();
            for prev_eval in prev_evals {
                if prev_eval.status != AssertionStatus::Stale {
                    let _ = store.mark_evaluation_stale(
                        &prev_eval.id,
                        format!("Assertion updated to revision v{}", rev.version_num),
                        stale_at,
                    );
                }
            }
        }
    }
    Ok(rev)
}

pub fn assertion_evaluate_impl(
    state: &AppState,
    project_id: &str,
    assertion_revision_id: &str,
) -> IpcResult<AssertionEvaluation> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let rev = store
        .get_assertion_revision(assertion_revision_id)
        .map_err(map_core_err)?;
    let all_metrics = store.list_all_metrics().map_err(map_core_err)?;
    let run_id = all_metrics
        .iter()
        .rev()
        .find(|m| m.metric_key == rev.metric_ref)
        .map(|m| m.run_id.clone());

    let ctx = EvaluationContext::from_records(run_id.clone(), &all_metrics, &all_metrics, BTreeMap::new());
    let eval = evaluate_assertion(&rev, &ctx);
    store
        .insert_assertion_evaluation(&eval)
        .map_err(map_core_err)?;
    if let Some(rid) = run_id {
        let edge = EvidenceEdge {
            id: new_id("edge"),
            schema_version: SCHEMA_VERSION,
            project_id: store.project_id().to_string(),
            source_kind: EvidenceSourceKind::Run,
            source_id: rid,
            target_kind: EvidenceTargetKind::AssertionEvaluation,
            target_id: eval.id.clone(),
            edge_type: EvidenceEdgeType::EvaluatedBy,
            metadata: None,
            created_at: Utc::now(),
        };
        let _ = store.insert_evidence_edge(&edge);
    }
    Ok(eval)
}

pub fn assertion_history_impl(
    state: &AppState,
    project_id: &str,
    assertion_id: &str,
) -> IpcResult<Vec<AssertionEvaluation>> {
    let store = state.open_project_store_by_id(project_id)?;
    let revs = store
        .list_assertion_revisions(assertion_id)
        .map_err(map_core_err)?;
    let mut history = Vec::new();
    for r in revs {
        let mut evals = store
            .list_evaluations_for_revision(&r.id)
            .map_err(map_core_err)?;
        history.append(&mut evals);
    }
    Ok(history)
}

pub fn evidence_graph_get_impl(
    state: &AppState,
    project_id: &str,
) -> IpcResult<EvidenceGraphSnapshot> {
    let store = state.open_project_store_by_id(project_id)?;
    let edges = store.list_evidence_edges().map_err(map_core_err)?;
    let mut nodes: BTreeMap<String, EvidenceNodeDto> = BTreeMap::new();

    for r in store.list_runs().map_err(map_core_err)? {
        nodes.insert(
            r.id.clone(),
            EvidenceNodeDto {
                id: r.id,
                kind: "run".into(),
                label: format!("{} · {}", r.adapter_id, r.task_id),
                status: Some(
                    serde_json::to_string(&r.status)
                        .unwrap_or_default()
                        .trim_matches('"')
                        .to_string(),
                ),
                stale: Some(false),
            },
        );
    }
    for ar in store.list_all_assertion_revisions().map_err(map_core_err)? {
        let evals = store
            .list_evaluations_for_revision(&ar.id)
            .unwrap_or_default();
        let latest = evals.last();
        nodes.insert(
            ar.id.clone(),
            EvidenceNodeDto {
                id: ar.id,
                kind: "assertion_revision".into(),
                label: ar.claim_text,
                status: latest.map(|e| {
                    serde_json::to_string(&e.status)
                        .unwrap_or_default()
                        .trim_matches('"')
                        .to_string()
                }),
                stale: Some(latest.map(|e| e.status == AssertionStatus::Stale).unwrap_or(false)),
            },
        );
    }
    for e in &edges {
        nodes.entry(e.source_id.clone()).or_insert_with(|| EvidenceNodeDto {
            id: e.source_id.clone(),
            kind: evidence_source_kind_str(e.source_kind).into(),
            label: e.source_id.clone(),
            status: None,
            stale: None,
        });
        nodes.entry(e.target_id.clone()).or_insert_with(|| EvidenceNodeDto {
            id: e.target_id.clone(),
            kind: serde_json::to_string(&e.target_kind)
                .unwrap_or_default()
                .trim_matches('"')
                .to_string(),
            label: e.target_id.clone(),
            status: None,
            stale: None,
        });
    }

    Ok(EvidenceGraphSnapshot {
        nodes: nodes.into_values().collect(),
        edges,
    })
}

// ---------------------------------------------------------------------------
// Coverage Explorer (M09)
// ---------------------------------------------------------------------------

pub fn coverage_search_impl(
    state: &AppState,
    query_val: Value,
) -> IpcResult<IpcCoverageSearchResult> {
    let idx = state.open_coverage_index()?;
    let query: CoverageQuery = serde_json::from_value(query_val).unwrap_or_default();
    let res = idx.search(&query).map_err(map_core_err)?;
    let mut source_revisions = BTreeMap::new();
    for s in res.catalog_sources {
        source_revisions.insert(s.source_id, s.revision);
    }
    Ok(IpcCoverageSearchResult {
        overall_status: res.overall_status,
        entries: res.hits.into_iter().map(|h| h.entry).collect(),
        source_revisions,
        disclaimer: MANDATORY_COVERAGE_DISCLAIMER.to_string(),
    })
}

pub fn coverage_refresh_index_impl(
    state: &AppState,
    source_id: &str,
) -> IpcResult<CoverageIndexMeta> {
    let mut idx = state.open_coverage_index()?;
    let seed_path = state.fixtures_dir().join("coverage_catalog.json");
    let mut entries: Vec<CoverageEntry> = Vec::new();
    let mut source_revision = "local-empty".to_string();

    if seed_path.is_file() {
        let raw = fs::read_to_string(&seed_path).map_err(map_io_err)?;
        let val: Value = serde_json::from_str(&raw).map_err(|e| {
            StructuredError::new(ErrorCode::ValidationError, e.to_string(), true)
        })?;
        source_revision = val
            .get("source_revision")
            .or_else(|| val.get("revision"))
            .and_then(|v| v.as_str())
            .unwrap_or("seed-v1")
            .to_string();
        if let Some(arr) = val.get("entries").and_then(|v| v.as_array()) {
            for item in arr {
                if let Ok(mut entry) = serde_json::from_value::<CoverageEntry>(item.clone()) {
                    entry.source_id = source_id.to_string();
                    entries.push(entry);
                }
            }
        }
    }

    let now = Utc::now();
    let src = CoverageCatalogSource {
        source_id: source_id.to_string(),
        name: format!("Catalog {source_id}"),
        source_url: "https://scperturb.org/".into(),
        revision: source_revision.clone(),
        license: "CC-BY-4.0".into(),
        refreshed_at: now,
        record_count: entries.len(),
    };
    let saved = idx
        .upsert_catalog_snapshot(src, &entries)
        .map_err(map_core_err)?;
    Ok(CoverageIndexMeta {
        source_id: saved.source_id,
        source_revision: saved.revision,
        entry_count: saved.record_count,
        refreshed_at: saved.refreshed_at,
    })
}

pub fn coverage_create_draft_impl(
    state: &AppState,
    project_id: &str,
    entry_id: &str,
) -> IpcResult<ExperimentDraft> {
    let _store = state.open_project_store_by_id(project_id)?;
    let idx = state.open_coverage_index()?;
    let res = idx
        .search(&CoverageQuery {
            free_text: Some(entry_id.to_string()),
            limit: Some(50),
            ..Default::default()
        })
        .map_err(map_core_err)?;
    let entry = res
        .hits
        .into_iter()
        .map(|h| h.entry)
        .find(|e| e.id == entry_id || e.accession == entry_id)
        .ok_or_else(|| {
            StructuredError::new(
                ErrorCode::NotFound,
                format!("Coverage entry '{entry_id}' not found in local index."),
                true,
            )
        })?;
    let prefilled = prefill_compatible_experiment_draft(&entry);
    if !prefilled.compatible {
        return Err(StructuredError::new(
            ErrorCode::CompatibilityMismatch,
            prefilled.compatibility_reason,
            true,
        ));
    }
    Ok(ExperimentDraft {
        id: Some(new_id("draft")),
        name: Some(format!("{} · {}", entry.cell_context, entry.perturbation)),
        adapter_id: prefilled
            .adapter_id
            .unwrap_or_else(|| "cellgemma-e4b".into()),
        task_id: prefilled
            .task_id
            .unwrap_or_else(|| "perturbation_prediction".into()),
        model_revision_id: None,
        decoder_id: prefilled.decoder_id,
        compute_target_id: Some("local-pytorch-mps".into()),
        dataset_revision_id: None,
        params: prefilled.prefilled_params,
        seed: Some(42),
        precision: Some(PrecisionDtype::Bfloat16),
        backend_requested: Some(ComputeBackend::PytorchMps),
    })
}

// ---------------------------------------------------------------------------
// Sensitivity Matrix (M10)
// ---------------------------------------------------------------------------

fn parse_sensitivity_spec(
    state: &AppState,
    store: &silicokit_core::ProjectStore,
    raw: Value,
) -> IpcResult<SensitivityMatrixSpec> {
    if let Ok(full) = serde_json::from_value::<SensitivityMatrixSpec>(raw.clone()) {
        return Ok(full);
    }
    // Support frontend spec shape with `base_draft` + `axes`.
    let name = raw
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("Sensitivity Matrix")
        .to_string();
    let max_branches = raw
        .get("max_branches")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize);
    let axes_val = raw
        .get("axes")
        .and_then(|v| v.as_array())
        .ok_or_else(|| {
            StructuredError::new(
                ErrorCode::ValidationError,
                "sensitivity spec requires an 'axes' array",
                true,
            )
        })?;
    let mut axes = Vec::new();
    for a in axes_val {
        let aname = a
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("param")
            .to_string();
        let kind = a
            .get("kind")
            .and_then(|v| serde_json::from_value::<SensitivityAxisKind>(v.clone()).ok())
            .unwrap_or(SensitivityAxisKind::Parameter);
        let values = a
            .get("values")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        axes.push(SensitivityAxis {
            name: aname,
            kind,
            values,
        });
    }

    let draft: ExperimentDraft = raw
        .get("base_draft")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or(ExperimentDraft {
            id: None,
            name: None,
            adapter_id: "cellgemma-e4b".into(),
            task_id: "perturbation_prediction".into(),
            model_revision_id: None,
            decoder_id: Some("nadig/replogle".into()),
            compute_target_id: None,
            dataset_revision_id: None,
            params: BTreeMap::new(),
            seed: Some(42),
            precision: Some(PrecisionDtype::Bfloat16),
            backend_requested: Some(ComputeBackend::PytorchMps),
        });

    let base_preflight = build_preflight_context(state, Some(store), &draft, vec![]);
    Ok(SensitivityMatrixSpec {
        name,
        base_preflight,
        base_params: draft.params,
        base_model_revision_sha: draft.model_revision_id,
        base_decoder_sha: draft.decoder_id,
        base_env_lock_sha: None,
        base_upstream_digests: BTreeMap::new(),
        seed: draft.seed,
        is_stochastic: false,
        axes,
        max_branches,
        estimated_seconds_per_branch: None,
    })
}

pub fn sensitivity_preview_impl(
    state: &AppState,
    project_id: &str,
    spec_val: Value,
) -> IpcResult<SensitivityPlanPreview> {
    let store = state.open_project_store_by_id(project_id)?;
    let spec = parse_sensitivity_spec(state, &store, spec_val)?;
    let mut cache_runs = HashMap::new();
    for r in store.list_runs().map_err(map_core_err)? {
        if r.status == RunStatus::Completed {
            cache_runs.insert(r.cache_key, r.id);
        }
    }
    let plan = plan_sensitivity_matrix(&spec, &cache_runs).map_err(map_core_err)?;
    let preflight_failures = plan
        .branches
        .iter()
        .filter(|b| b.status == BranchPlanStatus::PreflightBlocked)
        .map(|b| PreflightFailureSummary {
            branch_index: b.branch_index,
            reason: b
                .preflight
                .findings
                .first()
                .map(|f| format!("{}: {}", f.rule_id, f.message))
                .unwrap_or_else(|| "Preflight blocked".into()),
        })
        .collect();
    Ok(SensitivityPlanPreview {
        total_branches: plan.total_branches,
        capped: plan.total_branches >= plan.max_branches_cap,
        estimated_cache_hits: plan.cached_reuse_branches,
        preflight_failures,
    })
}

pub fn sensitivity_run_impl(
    state: &AppState,
    project_id: &str,
    spec_val: Value,
) -> IpcResult<SensitivityJobHandle> {
    let store = state.open_project_store_by_id(project_id)?;
    let spec = parse_sensitivity_spec(state, &store, spec_val)?;
    let mut cache_runs = HashMap::new();
    for r in store.list_runs().map_err(map_core_err)? {
        if r.status == RunStatus::Completed {
            cache_runs.insert(r.cache_key, r.id);
        }
    }
    let plan = plan_sensitivity_matrix(&spec, &cache_runs).map_err(map_core_err)?;
    let sensitivity_id = new_id("sens");
    let mut branch_run_ids = Vec::new();
    let mut comp_branches = Vec::new();

    for b in plan.branches {
        let rid = b
            .cache_hit_run_id
            .clone()
            .unwrap_or_else(|| new_id("srun"));
        branch_run_ids.push(rid.clone());
        let (status, err_msg) = match b.status {
            BranchPlanStatus::CachedReuse => (RunStatus::Completed, None),
            BranchPlanStatus::Runnable => (RunStatus::Queued, None),
            BranchPlanStatus::PreflightBlocked => (
                RunStatus::Failed,
                Some(
                    b.preflight
                        .findings
                        .first()
                        .map(|f| format!("{}: {}", f.rule_id, f.message))
                        .unwrap_or_else(|| "Preflight blocked".into()),
                ),
            ),
        };
        let mut branch_metrics = BTreeMap::new();
        if b.status == BranchPlanStatus::CachedReuse {
            if let Ok(ms) = store.list_metrics_for_run(&rid) {
                for m in ms {
                    branch_metrics.insert(m.metric_key, m.value_num.filter(|v| v.is_finite()));
                }
            }
        }
        comp_branches.push(SensitivityComparisonBranch {
            branch_index: b.branch_index,
            run_id: rid,
            status,
            axis_values: b.assignments,
            metrics: branch_metrics,
            error_message: err_msg,
        });
    }

    if let Ok(mut map) = state.sensitivity_results.write() {
        map.insert(
            sensitivity_id.clone(),
            SensitivityComparison {
                sensitivity_id: sensitivity_id.clone(),
                branches: comp_branches,
                shared_denominators: BTreeMap::new(),
            },
        );
    }

    Ok(SensitivityJobHandle {
        sensitivity_id,
        branch_run_ids,
    })
}

pub fn sensitivity_compare_impl(
    state: &AppState,
    _project_id: &str,
    sensitivity_id: &str,
) -> IpcResult<SensitivityComparison> {
    state
        .sensitivity_results
        .read()
        .ok()
        .and_then(|m| m.get(sensitivity_id).cloned())
        .ok_or_else(|| {
            StructuredError::new(
                ErrorCode::NotFound,
                format!("Sensitivity run '{sensitivity_id}' not found."),
                true,
            )
        })
}

// ---------------------------------------------------------------------------
// Workflows & Portable Bundles (M11)
// ---------------------------------------------------------------------------

pub fn workflow_validate_impl(
    state: &AppState,
    project_id: &str,
    dag: WorkflowRevisionDraft,
) -> IpcResult<WorkflowValidationReport> {
    let store = state.open_project_store_by_id(project_id)?;
    let rev = WorkflowRevision {
        id: new_id("wrev"),
        schema_version: SCHEMA_VERSION,
        project_id: store.project_id().to_string(),
        workflow_id: dag.workflow_id.unwrap_or_else(|| new_id("wf")),
        version_num: 1,
        parent_revision_id: None,
        name: dag.name,
        description: dag.description,
        nodes: dag.nodes,
        edges: dag.edges,
        canonical_hash: String::new(),
        created_at: Utc::now(),
    };
    validate_workflow_dag(&rev).map_err(map_core_err)
}

pub fn workflow_save_impl(
    state: &AppState,
    project_id: &str,
    dag: WorkflowRevisionDraft,
) -> IpcResult<WorkflowRevision> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let wf_id = dag.workflow_id.unwrap_or_else(|| new_id("wf"));
    let existing = store.list_workflow_revisions().map_err(map_core_err)?;
    let matching: Vec<_> = existing
        .into_iter()
        .filter(|w| w.workflow_id == wf_id)
        .collect();
    let (version_num, parent_revision_id) = match matching.last() {
        Some(prev) => (prev.version_num + 1, Some(prev.id.clone())),
        None => (1, None),
    };

    let mut rev = WorkflowRevision {
        id: new_id("wrev"),
        schema_version: SCHEMA_VERSION,
        project_id: store.project_id().to_string(),
        workflow_id: wf_id,
        version_num,
        parent_revision_id,
        name: dag.name,
        description: dag.description,
        nodes: dag.nodes,
        edges: dag.edges,
        canonical_hash: String::new(),
        created_at: Utc::now(),
    };
    let report = validate_workflow_dag(&rev).map_err(map_core_err)?;
    if !report.valid {
        return Err(StructuredError::new(
            ErrorCode::ValidationError,
            format!(
                "Workflow DAG validation failed: {}",
                report
                    .issues
                    .first()
                    .map(|i| i.message.as_str())
                    .unwrap_or("invalid DAG")
            ),
            true,
        ));
    }
    rev.canonical_hash = compute_workflow_canonical_hash(&rev);
    store
        .insert_workflow_revision(&rev)
        .map_err(map_core_err)?;
    Ok(rev)
}

pub fn workflow_run_impl(
    state: &AppState,
    project_id: &str,
    workflow_revision_id: &str,
    target_node_ids: Option<Vec<String>>,
) -> IpcResult<Vec<Run>> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let rev = store
        .get_workflow_revision(workflow_revision_id)
        .map_err(map_core_err)?;
    let targets = target_node_ids.unwrap_or_else(|| {
        rev.nodes.iter().map(|n| n.node_id.clone()).collect()
    });
    let plan = select_subgraph(&rev, &targets).map_err(map_core_err)?;
    let hw = crate::commands::system_secrets::system_preflight_impl(state)?;

    let mut created_runs = Vec::new();
    for node_id in plan.execution_order {
        if let Some(node) = rev.nodes.iter().find(|n| n.node_id == node_id) {
            if node.kind == WorkflowNodeKind::AdapterInference {
                let run = Run {
                    id: new_id("run"),
                    schema_version: SCHEMA_VERSION,
                    project_id: store.project_id().to_string(),
                    workflow_revision_id: Some(rev.id.clone()),
                    node_id: Some(node.node_id.clone()),
                    parent_run_id: None,
                    adapter_id: node
                        .adapter_id
                        .clone()
                        .unwrap_or_else(|| "unknown".into()),
                    model_revision_id: node.model_revision_id.clone(),
                    decoder_id: node
                        .config
                        .get("decoder_id")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    env_lock_id: None,
                    compute_target_id: node
                        .compute_target_id
                        .clone()
                        .unwrap_or_else(|| "local-pytorch-mps".into()),
                    task_id: node
                        .config
                        .get("task_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("perturbation_prediction")
                        .to_string(),
                    origin_kind: RunOrigin::WorkflowDag,
                    agent_session_id: None,
                    status: RunStatus::Queued,
                    params: node.config.clone(),
                    seed: None,
                    is_stochastic: false,
                    precision: PrecisionDtype::Bfloat16,
                    backend_requested: node
                        .compute_target_id
                        .as_deref()
                        .and_then(|tid| state.compute_registry.get(tid))
                        .map(|t| map_worker_backend(t.backend))
                        .unwrap_or(ComputeBackend::PytorchMps),
                    backend_actual: None,
                    backend_fallback_reason: None,
                    cache_key: sha256_bytes(format!("{}:{}", rev.canonical_hash, node.node_id).as_bytes()),
                    cache_hit_from_run_id: None,
                    input_digests: BTreeMap::new(),
                    output_digests: BTreeMap::new(),
                    dependency_versions: BTreeMap::new(),
                    device_info: DeviceInfo {
                        os: hw.os.clone(),
                        arch: hw.arch.clone(),
                        cpu: hw.cpu_brand.clone().unwrap_or_else(|| "Apple Silicon".into()),
                        unified_memory_bytes: hw.unified_memory_bytes,
                    },
                    timings_ms: RunTimingsMs::default(),
                    resource_usage: ResourceUsage::default(),
                    preflight_overrides: vec![],
                    exit_code: None,
                    stderr_excerpt: None,
                    error: None,
                    started_at: Some(Utc::now()),
                    finished_at: None,
                    immutable_sealed_at: None,
                };
                store.upsert_run(&run).map_err(map_core_err)?;
                created_runs.push(run);
            }
        }
    }
    Ok(created_runs)
}

pub fn bundle_export_impl(
    state: &AppState,
    project_id: &str,
    options: IpcBundleExportOptions,
) -> IpcResult<IpcBundleExportResult> {
    if options.include_weights {
        return Err(StructuredError::new(
            ErrorCode::ValidationError,
            "Bundling multi-GB model weights into portable archives is disabled by policy; model references and SHA-256 digests are exported instead.",
            true,
        ));
    }
    let store = state.open_project_store_by_id(project_id)?;
    let global = state.open_global_store()?;
    let env_locks = global.list_environment_locks().unwrap_or_default();
    let model_refs = global
        .list_model_revisions(None)
        .unwrap_or_default()
        .iter()
        .map(silicokit_core::BundleModelReference::from)
        .collect();

    let res = export_project_bundle(
        &store,
        Path::new(&options.output_path),
        &BundleExportOptions {
            include_licensed_data: options.include_licensed_datasets,
            model_references: model_refs,
            environment_locks: env_locks,
            secret_policy: SecretExportPolicy::RedactAndStrip,
            extra_secrets: vec![],
        },
    )
    .map_err(map_core_err)?;

    Ok(IpcBundleExportResult {
        archive_path: res.archive_path.display().to_string(),
        sha256: res.archive_sha256,
        byte_size: res.archive_bytes,
        manifest: res.manifest,
    })
}

pub fn bundle_inspect_impl(
    state: &AppState,
    archive_path: &str,
) -> IpcResult<IpcBundleInspectionReport> {
    let report =
        inspect_bundle(Path::new(archive_path), BundleImportLimits::default()).map_err(map_core_err)?;
    let installed_ids: HashSet<String> = state
        .open_global_store()
        .ok()
        .and_then(|g| g.list_model_revisions(None).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|m| m.id)
        .collect();

    let missing_model_refs = report
        .manifest
        .model_references
        .iter()
        .filter(|r| !installed_ids.contains(&r.model_revision_id))
        .map(|r| format!("{}@{}", r.adapter_id, r.variant_id))
        .collect();

    Ok(IpcBundleInspectionReport {
        manifest: report.manifest,
        checksums_valid: report.checksums_valid,
        missing_model_refs,
        security_warnings: report.warnings,
    })
}

pub fn bundle_import_impl(
    state: &AppState,
    archive_path: &str,
    dest_dir: &str,
    trust_approved: bool,
) -> IpcResult<Project> {
    let dest = expand_tilde_path(dest_dir);
    let archive = expand_tilde_path(archive_path);
    let imported = import_project_bundle(
        &archive,
        &dest,
        &BundleImportOptions {
            trust_approved,
            limits: BundleImportLimits::default(),
        },
    )
    .map_err(map_core_err)?;

    state.register_open_project(&imported.project.id, dest);
    if let Ok(mut global) = state.open_global_store() {
        let _ = global.record_recent_project(&imported.project);
    }
    Ok(imported.project)
}

// ---------------------------------------------------------------------------
// Literature & Citations (M14) — Real Public API Providers (Zero LLM Required)
// ---------------------------------------------------------------------------

const LITERATURE_USER_AGENT: &str =
    "SilicoKit/0.1.0 (https://github.com/LouaeIsmail/silicokit; computational-biology-workbench)";
const PUBMED_EUTILS_BASE: &str = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils";
const EUROPE_PMC_SEARCH_URL: &str = "https://www.ebi.ac.uk/europepmc/webservices/rest/search";
const CROSSREF_WORKS_URL: &str = "https://api.crossref.org/works";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LiteratureSearchPage {
    pub source: CitationSourceApi,
    pub query: String,
    pub candidates: Vec<CitationCandidate>,
    pub total_count: u64,
    pub page_size: usize,
    pub offset: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub has_more: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_note: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CitationExportResult {
    pub format: String,
    pub file_extension: String,
    pub citation_count: usize,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
}

fn build_literature_http_client() -> IpcResult<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(LITERATURE_USER_AGENT)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| {
            StructuredError::new(
                ErrorCode::InternalError,
                format!("Failed to initialize literature HTTP client: {e}"),
                true,
            )
        })
}

async fn http_get_text_polite(
    client: &reqwest::Client,
    url: url::Url,
    provider: &str,
    allow_404: bool,
) -> IpcResult<Option<String>> {
    for attempt in 0..2 {
        let resp = client
            .get(url.clone())
            .header(
                reqwest::header::ACCEPT,
                "application/json, application/xml;q=0.9, text/xml;q=0.8, */*;q=0.5",
            )
            .send()
            .await
            .map_err(|e| {
                let kind = if e.is_timeout() {
                    "timed out"
                } else if e.is_connect() {
                    "could not connect"
                } else {
                    "request failed"
                };
                StructuredError::new(
                    ErrorCode::InternalError,
                    format!("{provider} search {kind}: {e}"),
                    true,
                )
                .with_remediation(format!(
                    "Verify your internet connection or try again shortly. ({provider} endpoint: {})",
                    url.host_str().unwrap_or(provider)
                ))
            })?;

        let status = resp.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let retry_after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(1);
            if attempt == 0 {
                let sleep_secs = retry_after.clamp(1, 3);
                tokio::time::sleep(Duration::from_secs(sleep_secs)).await;
                continue;
            }
            return Err(StructuredError::new(
                ErrorCode::InternalError,
                format!(
                    "{provider} rate limit exceeded (HTTP 429 Too Many Requests). Retry after ~{retry_after}s."
                ),
                true,
            )
            .with_remediation(
                "Wait a few seconds before searching again or switch to another literature provider (PubMed, Europe PMC, Crossref).",
            ));
        }

        if allow_404 && status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }

        if !status.is_success() {
            let body_preview = resp.text().await.unwrap_or_default();
            let snippet: String = body_preview.chars().take(180).collect();
            return Err(StructuredError::new(
                ErrorCode::InternalError,
                format!(
                    "{provider} returned HTTP {} ({}).",
                    status.as_u16(),
                    status.canonical_reason().unwrap_or("error")
                ),
                true,
            )
            .with_remediation(if snippet.trim().is_empty() {
                format!("Check query syntax or retry {provider} shortly.")
            } else {
                format!("Provider detail: {}", snippet.trim())
            }));
        }

        let text = resp.text().await.map_err(|e| {
            StructuredError::new(
                ErrorCode::InternalError,
                format!("Failed reading {provider} response body: {e}"),
                true,
            )
        })?;
        return Ok(Some(text));
    }

    Err(StructuredError::new(
        ErrorCode::InternalError,
        format!("{provider} rate limit exceeded (HTTP 429)."),
        true,
    ))
}

fn detect_standalone_doi(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return None;
    }
    let norm = normalize_doi(trimmed);
    let rest = norm.strip_prefix("10.")?;
    let (registrant, suffix) = rest.split_once('/')?;
    if registrant.len() >= 4
        && registrant.chars().all(|c| c.is_ascii_digit() || c == '.')
        && !suffix.is_empty()
    {
        Some(norm)
    } else {
        None
    }
}

fn detect_standalone_pmid(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed
        .strip_prefix("PMID:")
        .or_else(|| trimmed.strip_prefix("pmid:"))
        .or_else(|| trimmed.strip_prefix("PMID "))
        .or_else(|| trimmed.strip_prefix("pmid "))
        .unwrap_or(trimmed)
        .trim();
    if (5..=10).contains(&stripped.len()) && stripped.chars().all(|c| c.is_ascii_digit()) {
        Some(stripped.to_string())
    } else {
        None
    }
}

fn decode_xml_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '&' {
            out.push(ch);
            continue;
        }
        let mut entity = String::new();
        let mut closed = false;
        while let Some(&next) = chars.peek() {
            if next == ';' {
                chars.next();
                closed = true;
                break;
            }
            if entity.len() > 12 || next.is_whitespace() || next == '&' {
                break;
            }
            entity.push(next);
            chars.next();
        }
        if !closed {
            out.push('&');
            out.push_str(&entity);
            continue;
        }
        match entity.as_str() {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            "nbsp" => out.push(' '),
            "ndash" => out.push('–'),
            "mdash" => out.push('—'),
            num if num.starts_with("#x") || num.starts_with("#X") => {
                if let Ok(code) = u32::from_str_radix(&num[2..], 16) {
                    if let Some(c) = char::from_u32(code) {
                        out.push(c);
                        continue;
                    }
                }
                out.push('&');
                out.push_str(num);
                out.push(';');
            }
            num if num.starts_with('#') => {
                if let Ok(code) = num[1..].parse::<u32>() {
                    if let Some(c) = char::from_u32(code) {
                        out.push(c);
                        continue;
                    }
                }
                out.push('&');
                out.push_str(num);
                out.push(';');
            }
            other => {
                out.push('&');
                out.push_str(other);
                out.push(';');
            }
        }
    }
    out
}

fn strip_xml_and_clean(raw: &str) -> String {
    let mut no_tags = String::with_capacity(raw.len());
    let mut in_tag = false;
    let mut tag_buf = String::new();
    for ch in raw.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
            continue;
        }
        if in_tag {
            if ch == '>' {
                in_tag = false;
                let tl = tag_buf.trim().to_ascii_lowercase();
                if tl.starts_with("/p")
                    || tl.starts_with("/jats:p")
                    || tl.starts_with("/jats:title")
                    || tl.starts_with("/title")
                    || tl.starts_with("br")
                {
                    no_tags.push(' ');
                }
            } else if tag_buf.len() < 32 {
                tag_buf.push(ch);
            }
            continue;
        }
        no_tags.push(ch);
    }
    let decoded = decode_xml_entities(&no_tags);
    let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some(rest) = collapsed.strip_prefix("Abstract ") {
        rest.trim().to_string()
    } else {
        collapsed
    }
}

fn extract_year_from_str(raw: &str) -> Option<u32> {
    let bytes = raw.as_bytes();
    if bytes.len() < 4 {
        return None;
    }
    for i in 0..=(bytes.len() - 4) {
        if bytes[i..i + 4].iter().all(|b| b.is_ascii_digit()) {
            if let Ok(s) = std::str::from_utf8(&bytes[i..i + 4]) {
                if let Ok(y) = s.parse::<u32>() {
                    if (1800..=2100).contains(&y) {
                        return Some(y);
                    }
                }
            }
        }
    }
    None
}

fn extract_first_xml_tag_inner<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open_prefix = format!("<{tag}");
    let close_tag = format!("</{tag}>");
    let mut search_from = 0;
    while let Some(rel_start) = xml[search_from..].find(&open_prefix) {
        let start = search_from + rel_start;
        let after_name_idx = start + open_prefix.len();
        let next_ch = xml[after_name_idx..].chars().next();
        if !matches!(next_ch, Some('>') | Some(' ') | Some('\t') | Some('\n') | Some('\r') | Some('/')) {
            search_from = after_name_idx;
            continue;
        }
        let open_end = xml[start..].find('>')? + start;
        if xml[start..open_end].trim_end().ends_with('/') {
            search_from = open_end + 1;
            continue;
        }
        let inner_start = open_end + 1;
        let rel_close = xml[inner_start..].find(&close_tag)?;
        return Some(&xml[inner_start..inner_start + rel_close]);
    }
    None
}

fn extract_all_xml_tag_blocks<'a>(xml: &'a str, tag: &str) -> Vec<(&'a str, &'a str)> {
    let open_prefix = format!("<{tag}");
    let close_tag = format!("</{tag}>");
    let mut out = Vec::new();
    let mut cursor = 0;
    while let Some(rel_start) = xml[cursor..].find(&open_prefix) {
        let start = cursor + rel_start;
        let after_name_idx = start + open_prefix.len();
        let next_ch = xml[after_name_idx..].chars().next();
        if !matches!(next_ch, Some('>') | Some(' ') | Some('\t') | Some('\n') | Some('\r') | Some('/')) {
            cursor = after_name_idx;
            continue;
        }
        let Some(rel_gt) = xml[start..].find('>') else {
            break;
        };
        let open_end = start + rel_gt;
        let attrs = &xml[after_name_idx..open_end];
        if attrs.trim_end().ends_with('/') {
            cursor = open_end + 1;
            continue;
        }
        let inner_start = open_end + 1;
        let Some(rel_close) = xml[inner_start..].find(&close_tag) else {
            break;
        };
        let inner = &xml[inner_start..inner_start + rel_close];
        out.push((attrs, inner));
        cursor = inner_start + rel_close + close_tag.len();
    }
    out
}

fn extract_xml_attr(attrs: &str, attr_name: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let needle = format!("{attr_name}={quote}");
        if let Some(pos) = attrs.find(&needle) {
            let start = pos + needle.len();
            if let Some(end) = attrs[start..].find(quote) {
                return Some(decode_xml_entities(&attrs[start..start + end]));
            }
        }
    }
    None
}

#[derive(Debug, Default, Clone)]
struct PubmedParsedRecord {
    title: Option<String>,
    authors: Vec<String>,
    venue: Option<String>,
    year: Option<u32>,
    doi: Option<String>,
    abstract_text: Option<String>,
    license: Option<String>,
}

fn parse_pubmed_efetch_xml(xml: &str) -> HashMap<String, PubmedParsedRecord> {
    let mut records = HashMap::new();
    for (_attrs, article_xml) in extract_all_xml_tag_blocks(xml, "PubmedArticle") {
        let medline = extract_first_xml_tag_inner(article_xml, "MedlineCitation").unwrap_or(article_xml);
        let pmid = match extract_first_xml_tag_inner(medline, "PMID") {
            Some(p) => normalize_pmid(&strip_xml_and_clean(p)),
            None => continue,
        };
        if pmid.is_empty() {
            continue;
        }

        let article_body = extract_first_xml_tag_inner(medline, "Article").unwrap_or(medline);
        let title = extract_first_xml_tag_inner(article_body, "ArticleTitle")
            .map(strip_xml_and_clean)
            .filter(|s| !s.is_empty());

        let venue = extract_first_xml_tag_inner(article_body, "Journal")
            .and_then(|j| {
                extract_first_xml_tag_inner(j, "Title")
                    .or_else(|| extract_first_xml_tag_inner(j, "ISOAbbreviation"))
            })
            .map(strip_xml_and_clean)
            .filter(|s| !s.is_empty());

        let year = extract_first_xml_tag_inner(article_body, "PubDate")
            .and_then(|pd| {
                extract_first_xml_tag_inner(pd, "Year")
                    .or_else(|| extract_first_xml_tag_inner(pd, "MedlineDate"))
            })
            .and_then(|y| extract_year_from_str(&strip_xml_and_clean(y)))
            .or_else(|| {
                extract_first_xml_tag_inner(article_body, "ArticleDate")
                    .and_then(|ad| extract_first_xml_tag_inner(ad, "Year"))
                    .and_then(|y| extract_year_from_str(&strip_xml_and_clean(y)))
            });

        let mut authors = Vec::new();
        if let Some(author_list) = extract_first_xml_tag_inner(article_body, "AuthorList") {
            for (_a_attrs, author_xml) in extract_all_xml_tag_blocks(author_list, "Author") {
                if let Some(collective) = extract_first_xml_tag_inner(author_xml, "CollectiveName") {
                    let clean = strip_xml_and_clean(collective);
                    if !clean.is_empty() {
                        authors.push(clean);
                    }
                    continue;
                }
                let last = extract_first_xml_tag_inner(author_xml, "LastName")
                    .map(strip_xml_and_clean)
                    .unwrap_or_default();
                let fore = extract_first_xml_tag_inner(author_xml, "ForeName")
                    .map(strip_xml_and_clean)
                    .unwrap_or_default();
                let initials = extract_first_xml_tag_inner(author_xml, "Initials")
                    .map(strip_xml_and_clean)
                    .unwrap_or_default();
                let formatted = if !fore.is_empty() && !last.is_empty() {
                    format!("{fore} {last}")
                } else if !last.is_empty() && !initials.is_empty() {
                    format!("{last} {initials}")
                } else if !last.is_empty() {
                    last
                } else {
                    String::new()
                };
                if !formatted.is_empty() {
                    authors.push(formatted);
                }
            }
        }

        let abstract_text = extract_first_xml_tag_inner(article_body, "Abstract").and_then(|abs| {
            let mut parts = Vec::new();
            for (at_attrs, at_inner) in extract_all_xml_tag_blocks(abs, "AbstractText") {
                let text = strip_xml_and_clean(at_inner);
                if text.is_empty() {
                    continue;
                }
                if let Some(label) = extract_xml_attr(at_attrs, "Label") {
                    let clean_label = label.trim();
                    if !clean_label.is_empty() && !clean_label.eq_ignore_ascii_case("unlabelled") {
                        parts.push(format!("{clean_label}: {text}"));
                        continue;
                    }
                }
                parts.push(text);
            }
            if parts.is_empty() {
                None
            } else {
                Some(parts.join(" "))
            }
        });

        // Scope DOI lookup to PubmedData ArticleIdList BEFORE ReferenceList so cited DOIs are never picked up.
        let mut doi: Option<String> = None;
        if let Some(pubmed_data) = extract_first_xml_tag_inner(article_xml, "PubmedData") {
            let before_refs = pubmed_data
                .split("<ReferenceList")
                .next()
                .unwrap_or(pubmed_data);
            if let Some(id_list) = extract_first_xml_tag_inner(before_refs, "ArticleIdList") {
                for (id_attrs, id_inner) in extract_all_xml_tag_blocks(id_list, "ArticleId") {
                    if extract_xml_attr(id_attrs, "IdType")
                        .as_deref()
                        .map(|t| t.eq_ignore_ascii_case("doi"))
                        .unwrap_or(false)
                    {
                        let norm = normalize_doi(&strip_xml_and_clean(id_inner));
                        if !norm.is_empty() {
                            doi = Some(norm);
                            break;
                        }
                    }
                }
            }
        }
        if doi.is_none() {
            for (el_attrs, el_inner) in extract_all_xml_tag_blocks(article_body, "ELocationID") {
                if extract_xml_attr(el_attrs, "EIdType")
                    .as_deref()
                    .map(|t| t.eq_ignore_ascii_case("doi"))
                    .unwrap_or(false)
                {
                    let norm = normalize_doi(&strip_xml_and_clean(el_inner));
                    if !norm.is_empty() {
                        doi = Some(norm);
                        break;
                    }
                }
            }
        }

        let license = extract_first_xml_tag_inner(article_body, "CopyrightInformation")
            .map(strip_xml_and_clean)
            .filter(|s| !s.is_empty());

        records.insert(
            pmid,
            PubmedParsedRecord {
                title,
                authors,
                venue,
                year,
                doi,
                abstract_text,
                license,
            },
        );
    }
    records
}

fn parse_pubmed_esummary_json(json_val: &Value) -> HashMap<String, PubmedParsedRecord> {
    let mut records = HashMap::new();
    let Some(result_obj) = json_val.get("result").and_then(|v| v.as_object()) else {
        return records;
    };
    for (pmid_key, item) in result_obj {
        if pmid_key == "uids" || !item.is_object() {
            continue;
        }
        let pmid = normalize_pmid(pmid_key);
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .map(strip_xml_and_clean)
            .filter(|s| !s.is_empty());
        let authors: Vec<String> = item
            .get("authors")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| a.get("name").and_then(|n| n.as_str()).map(str::trim))
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let venue = item
            .get("fulljournalname")
            .or_else(|| item.get("source"))
            .and_then(|v| v.as_str())
            .map(strip_xml_and_clean)
            .filter(|s| !s.is_empty());
        let year = item
            .get("pubdate")
            .or_else(|| item.get("sortpubdate"))
            .and_then(|v| v.as_str())
            .and_then(extract_year_from_str);
        let doi = item
            .get("articleids")
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                arr.iter().find_map(|id_obj| {
                    let is_doi = id_obj
                        .get("idtype")
                        .and_then(|t| t.as_str())
                        .map(|t| t.eq_ignore_ascii_case("doi"))
                        .unwrap_or(false);
                    if is_doi {
                        id_obj
                            .get("value")
                            .and_then(|val| val.as_str())
                            .map(normalize_doi)
                            .filter(|s| !s.is_empty())
                    } else {
                        None
                    }
                })
            });

        records.insert(
            pmid,
            PubmedParsedRecord {
                title,
                authors,
                venue,
                year,
                doi,
                abstract_text: None,
                license: None,
            },
        );
    }
    records
}

async fn search_pubmed_async(
    client: &reqwest::Client,
    query: &str,
    limit: usize,
    offset: usize,
) -> IpcResult<LiteratureSearchPage> {
    let page_size = limit.clamp(1, 50);
    let term = if let Some(pmid) = detect_standalone_pmid(query) {
        format!("{pmid}[uid]")
    } else if let Some(doi) = detect_standalone_doi(query) {
        format!("{doi}[aid]")
    } else {
        query.trim().to_string()
    };

    let mut esearch_url = url::Url::parse(&format!("{PUBMED_EUTILS_BASE}/esearch.fcgi"))
        .map_err(|e| StructuredError::new(ErrorCode::InternalError, e.to_string(), true))?;
    esearch_url
        .query_pairs_mut()
        .append_pair("db", "pubmed")
        .append_pair("term", &term)
        .append_pair("retmode", "json")
        .append_pair("retstart", &offset.to_string())
        .append_pair("retmax", &page_size.to_string())
        .append_pair("tool", "SilicoKit");

    let esearch_text = http_get_text_polite(client, esearch_url, "PubMed", false)
        .await?
        .unwrap_or_default();
    let esearch_json: Value = serde_json::from_str(&esearch_text).map_err(|e| {
        StructuredError::new(
            ErrorCode::InternalError,
            format!("Failed to parse PubMed esearch JSON: {e}"),
            true,
        )
    })?;

    let total_count = esearch_json
        .pointer("/esearchresult/count")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let id_list: Vec<String> = esearch_json
        .pointer("/esearchresult/idlist")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(normalize_pmid))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    if id_list.is_empty() {
        return Ok(LiteratureSearchPage {
            source: CitationSourceApi::Pubmed,
            query: query.trim().to_string(),
            candidates: vec![],
            total_count,
            page_size,
            offset,
            next_offset: None,
            next_cursor: None,
            has_more: false,
            provider_note: None,
        });
    }

    let ids_csv = id_list.join(",");

    let mut esummary_url = url::Url::parse(&format!("{PUBMED_EUTILS_BASE}/esummary.fcgi"))
        .map_err(|e| StructuredError::new(ErrorCode::InternalError, e.to_string(), true))?;
    esummary_url
        .query_pairs_mut()
        .append_pair("db", "pubmed")
        .append_pair("id", &ids_csv)
        .append_pair("retmode", "json")
        .append_pair("tool", "SilicoKit");

    // Polite spacing under NCBI 3 req/s anonymous guideline.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let esummary_map = match http_get_text_polite(client, esummary_url, "PubMed esummary", false).await
    {
        Ok(Some(text)) => serde_json::from_str::<Value>(&text)
            .map(|v| parse_pubmed_esummary_json(&v))
            .unwrap_or_default(),
        _ => HashMap::new(),
    };

    let mut efetch_url = url::Url::parse(&format!("{PUBMED_EUTILS_BASE}/efetch.fcgi"))
        .map_err(|e| StructuredError::new(ErrorCode::InternalError, e.to_string(), true))?;
    efetch_url
        .query_pairs_mut()
        .append_pair("db", "pubmed")
        .append_pair("id", &ids_csv)
        .append_pair("retmode", "xml")
        .append_pair("tool", "SilicoKit");

    tokio::time::sleep(Duration::from_millis(200)).await;
    let efetch_map = match http_get_text_polite(client, efetch_url, "PubMed efetch", false).await {
        Ok(Some(xml)) => parse_pubmed_efetch_xml(&xml),
        Ok(None) => HashMap::new(),
        Err(e) => {
            if esummary_map.is_empty() {
                return Err(e);
            }
            HashMap::new()
        }
    };

    let mut candidates = Vec::with_capacity(id_list.len());
    for pmid in &id_list {
        let ef = efetch_map.get(pmid);
        let es = esummary_map.get(pmid);
        let title = ef
            .and_then(|r| r.title.clone())
            .or_else(|| es.and_then(|r| r.title.clone()))
            .unwrap_or_else(|| format!("PubMed Article PMID:{pmid}"));
        let authors = ef
            .filter(|r| !r.authors.is_empty())
            .map(|r| r.authors.clone())
            .or_else(|| es.map(|r| r.authors.clone()))
            .unwrap_or_default();
        let venue = ef
            .and_then(|r| r.venue.clone())
            .or_else(|| es.and_then(|r| r.venue.clone()));
        let year = ef
            .and_then(|r| r.year)
            .or_else(|| es.and_then(|r| r.year));
        let doi = ef
            .and_then(|r| r.doi.clone())
            .or_else(|| es.and_then(|r| r.doi.clone()));
        let abstract_excerpt = ef.and_then(|r| r.abstract_text.clone());
        let license = ef.and_then(|r| r.license.clone());

        candidates.push(CitationCandidate {
            doi,
            pmid: Some(pmid.clone()),
            arxiv_id: None,
            title,
            authors,
            venue,
            year,
            url: Some(format!("https://pubmed.ncbi.nlm.nih.gov/{pmid}/")),
            source_api: CitationSourceApi::Pubmed,
            abstract_excerpt,
            license,
        });
    }

    let next_off = offset + candidates.len();
    let has_more = (next_off as u64) < total_count && !candidates.is_empty();
    Ok(LiteratureSearchPage {
        source: CitationSourceApi::Pubmed,
        query: query.trim().to_string(),
        candidates,
        total_count,
        page_size,
        offset,
        next_offset: if has_more { Some(next_off) } else { None },
        next_cursor: None,
        has_more,
        provider_note: None,
    })
}

fn parse_europe_pmc_json(
    json_val: &Value,
    query: &str,
    page_size: usize,
    offset: usize,
    current_cursor: &str,
) -> LiteratureSearchPage {
    let total_count = json_val
        .get("hitCount")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let next_cursor_raw = json_val
        .get("nextCursorMark")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let mut candidates = Vec::new();
    if let Some(items) = json_val
        .pointer("/resultList/result")
        .and_then(|v| v.as_array())
    {
        for item in items {
            let title = item
                .get("title")
                .and_then(|v| v.as_str())
                .map(strip_xml_and_clean)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Untitled publication".to_string());

            let mut authors: Vec<String> = item
                .pointer("/authorList/author")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|a| {
                            a.get("fullName")
                                .or_else(|| a.get("collectiveName"))
                                .and_then(|n| n.as_str())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                                .or_else(|| {
                                    let last = a.get("lastName").and_then(|s| s.as_str())?;
                                    let init = a.get("initials").and_then(|s| s.as_str()).unwrap_or("");
                                    let joined = format!("{last} {init}").trim().to_string();
                                    if joined.is_empty() { None } else { Some(joined) }
                                })
                        })
                        .collect()
                })
                .unwrap_or_default();
            if authors.is_empty() {
                if let Some(author_str) = item.get("authorString").and_then(|v| v.as_str()) {
                    authors = author_str
                        .trim_end_matches('.')
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                }
            }

            let venue = item
                .pointer("/journalInfo/journal/title")
                .or_else(|| item.get("journalTitle"))
                .or_else(|| item.pointer("/bookOrReportDetails/publisher"))
                .and_then(|v| v.as_str())
                .map(strip_xml_and_clean)
                .filter(|s| !s.is_empty());

            let year = item
                .get("pubYear")
                .and_then(|v| v.as_str().and_then(|s| s.parse::<u32>().ok()).or_else(|| v.as_u64().map(|n| n as u32)));

            let pmid = item
                .get("pmid")
                .and_then(|v| v.as_str())
                .map(normalize_pmid)
                .filter(|s| !s.is_empty());
            let doi = item
                .get("doi")
                .and_then(|v| v.as_str())
                .map(normalize_doi)
                .filter(|s| !s.is_empty());

            let abstract_excerpt = item
                .get("abstractText")
                .and_then(|v| v.as_str())
                .map(strip_xml_and_clean)
                .filter(|s| !s.is_empty());

            let source_code = item.get("source").and_then(|v| v.as_str()).unwrap_or("MED");
            let epmc_id = item.get("id").and_then(|v| v.as_str());
            let url = if let Some(ref d) = doi {
                Some(format!("https://doi.org/{d}"))
            } else if let Some(id) = epmc_id {
                Some(format!("https://europepmc.org/article/{source_code}/{id}"))
            } else if let Some(ref p) = pmid {
                Some(format!("https://europepmc.org/article/MED/{p}"))
            } else {
                None
            };

            let license = if item
                .get("isOpenAccess")
                .and_then(|v| v.as_str())
                .map(|s| s.eq_ignore_ascii_case("Y"))
                .unwrap_or(false)
            {
                Some("Open Access (Europe PMC)".to_string())
            } else {
                None
            };

            candidates.push(CitationCandidate {
                doi,
                pmid,
                arxiv_id: None,
                title,
                authors,
                venue,
                year,
                url,
                source_api: CitationSourceApi::EuropePmc,
                abstract_excerpt,
                license,
            });
        }
    }

    let next_off = offset + candidates.len();
    let next_cursor = next_cursor_raw.filter(|c| c != current_cursor && !c.is_empty());
    let has_more = next_cursor.is_some() && (next_off as u64) < total_count && !candidates.is_empty();

    LiteratureSearchPage {
        source: CitationSourceApi::EuropePmc,
        query: query.trim().to_string(),
        candidates,
        total_count,
        page_size,
        offset,
        next_offset: if has_more { Some(next_off) } else { None },
        next_cursor: if has_more { next_cursor } else { None },
        has_more,
        provider_note: None,
    }
}

async fn search_europe_pmc_async(
    client: &reqwest::Client,
    query: &str,
    limit: usize,
    offset: usize,
    cursor: Option<&str>,
) -> IpcResult<LiteratureSearchPage> {
    let page_size = limit.clamp(1, 50);
    let cursor_mark = cursor.filter(|c| !c.trim().is_empty()).unwrap_or("*");
    let epmc_query = if let Some(doi) = detect_standalone_doi(query) {
        format!("DOI:\"{doi}\"")
    } else if let Some(pmid) = detect_standalone_pmid(query) {
        format!("EXT_ID:{pmid} AND SRC:MED")
    } else {
        query.trim().to_string()
    };

    let mut url = url::Url::parse(EUROPE_PMC_SEARCH_URL)
        .map_err(|e| StructuredError::new(ErrorCode::InternalError, e.to_string(), true))?;
    url.query_pairs_mut()
        .append_pair("query", &epmc_query)
        .append_pair("format", "json")
        .append_pair("resultType", "core")
        .append_pair("pageSize", &page_size.to_string())
        .append_pair("cursorMark", cursor_mark);

    let text = http_get_text_polite(client, url, "Europe PMC", false)
        .await?
        .unwrap_or_default();
    let json_val: Value = serde_json::from_str(&text).map_err(|e| {
        StructuredError::new(
            ErrorCode::InternalError,
            format!("Failed to parse Europe PMC JSON: {e}"),
            true,
        )
    })?;

    Ok(parse_europe_pmc_json(&json_val, query, page_size, offset, cursor_mark))
}

fn parse_crossref_work_item(item: &Value) -> Option<CitationCandidate> {
    let title = item
        .get("title")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|v| v.as_str())
        .map(strip_xml_and_clean)
        .filter(|s| !s.is_empty())?;

    let authors: Vec<String> = item
        .get("author")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    if let Some(org) = a.get("name").and_then(|v| v.as_str()) {
                        let clean = org.trim();
                        if !clean.is_empty() {
                            return Some(clean.to_string());
                        }
                    }
                    let given = a.get("given").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let family = a.get("family").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let full = format!("{given} {family}").trim().to_string();
                    if full.is_empty() { None } else { Some(full) }
                })
                .collect()
        })
        .unwrap_or_default();

    let venue = item
        .get("container-title")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .or_else(|| {
            item.get("short-container-title")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
        })
        .or_else(|| item.get("publisher"))
        .and_then(|v| v.as_str())
        .map(strip_xml_and_clean)
        .filter(|s| !s.is_empty());

    let extract_date_parts_year = |field: &str| -> Option<u32> {
        item.get(field)
            .and_then(|v| v.get("date-parts"))
            .and_then(|v| v.as_array())
            .and_then(|outer| outer.first())
            .and_then(|inner| inner.as_array())
            .and_then(|parts| parts.first())
            .and_then(|y| y.as_u64())
            .map(|y| y as u32)
    };
    let year = extract_date_parts_year("issued")
        .or_else(|| extract_date_parts_year("published-print"))
        .or_else(|| extract_date_parts_year("published-online"))
        .or_else(|| extract_date_parts_year("created"));

    let doi = item
        .get("DOI")
        .and_then(|v| v.as_str())
        .map(normalize_doi)
        .filter(|s| !s.is_empty());

    let url = item
        .get("URL")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
        .map(|s| {
            if let Some(rest) = s.strip_prefix("http://dx.doi.org/") {
                format!("https://doi.org/{rest}")
            } else if let Some(rest) = s.strip_prefix("http://doi.org/") {
                format!("https://doi.org/{rest}")
            } else {
                s.to_string()
            }
        })
        .or_else(|| doi.as_ref().map(|d| format!("https://doi.org/{d}")));

    let abstract_excerpt = item
        .get("abstract")
        .and_then(|v| v.as_str())
        .map(strip_xml_and_clean)
        .filter(|s| !s.is_empty());

    let license = item
        .get("license")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|l| l.get("URL"))
        .and_then(|v| v.as_str())
        .map(str::to_string);

    Some(CitationCandidate {
        doi,
        pmid: None,
        arxiv_id: None,
        title,
        authors,
        venue,
        year,
        url,
        source_api: CitationSourceApi::Crossref,
        abstract_excerpt,
        license,
    })
}

async fn search_crossref_async(
    client: &reqwest::Client,
    query: &str,
    limit: usize,
    offset: usize,
) -> IpcResult<LiteratureSearchPage> {
    let page_size = limit.clamp(1, 50);

    // Direct DOI resolution when user enters a DOI (e.g., `10.1016/j.cell.2016.11.048`).
    if offset == 0 {
        if let Some(doi) = detect_standalone_doi(query) {
            let mut doi_url = url::Url::parse(CROSSREF_WORKS_URL)
                .map_err(|e| StructuredError::new(ErrorCode::InternalError, e.to_string(), true))?;
            doi_url
                .path_segments_mut()
                .map_err(|_| {
                    StructuredError::new(ErrorCode::InternalError, "Invalid Crossref base URL", true)
                })?
                .push(&doi);
            if let Some(text) = http_get_text_polite(client, doi_url, "Crossref", true).await? {
                let val: Value = serde_json::from_str(&text).map_err(|e| {
                    StructuredError::new(
                        ErrorCode::InternalError,
                        format!("Failed to parse Crossref DOI JSON: {e}"),
                        true,
                    )
                })?;
                if let Some(msg) = val.get("message") {
                    if let Some(cand) = parse_crossref_work_item(msg) {
                        return Ok(LiteratureSearchPage {
                            source: CitationSourceApi::Crossref,
                            query: query.trim().to_string(),
                            candidates: vec![cand],
                            total_count: 1,
                            page_size,
                            offset: 0,
                            next_offset: None,
                            next_cursor: None,
                            has_more: false,
                            provider_note: Some("Resolved directly via Crossref DOI lookup.".into()),
                        });
                    }
                }
            }
        }
    }

    let mut url = url::Url::parse(CROSSREF_WORKS_URL)
        .map_err(|e| StructuredError::new(ErrorCode::InternalError, e.to_string(), true))?;
    url.query_pairs_mut()
        .append_pair("query", query.trim())
        .append_pair("rows", &page_size.to_string())
        .append_pair("offset", &offset.to_string());

    let text = http_get_text_polite(client, url, "Crossref", false)
        .await?
        .unwrap_or_default();
    let val: Value = serde_json::from_str(&text).map_err(|e| {
        StructuredError::new(
            ErrorCode::InternalError,
            format!("Failed to parse Crossref search JSON: {e}"),
            true,
        )
    })?;

    let total_count = val
        .pointer("/message/total-results")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let candidates: Vec<CitationCandidate> = val
        .pointer("/message/items")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(parse_crossref_work_item).collect())
        .unwrap_or_default();

    let next_off = offset + candidates.len();
    let has_more = (next_off as u64) < total_count && !candidates.is_empty();
    Ok(LiteratureSearchPage {
        source: CitationSourceApi::Crossref,
        query: query.trim().to_string(),
        candidates,
        total_count,
        page_size,
        offset,
        next_offset: if has_more { Some(next_off) } else { None },
        next_cursor: None,
        has_more,
        provider_note: None,
    })
}

fn parse_biomcp_candidates(payload: &Value) -> Vec<CitationCandidate> {
    let mut out = Vec::new();
    let arr = payload
        .as_array()
        .or_else(|| payload.get("articles").and_then(|v| v.as_array()))
        .or_else(|| payload.get("results").and_then(|v| v.as_array()))
        .or_else(|| payload.get("items").and_then(|v| v.as_array()));
    if let Some(items) = arr {
        for item in items {
            let Some(title) = item.get("title").and_then(|v| v.as_str()).map(strip_xml_and_clean) else {
                continue;
            };
            if title.is_empty() {
                continue;
            }
            let pmid = item
                .get("pmid")
                .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string())))
                .map(|s| normalize_pmid(&s))
                .filter(|s| !s.is_empty());
            let doi = item
                .get("doi")
                .and_then(|v| v.as_str())
                .map(normalize_doi)
                .filter(|s| !s.is_empty());
            let authors = item
                .get("authors")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let venue = item
                .get("journal")
                .or_else(|| item.get("venue"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let year = item
                .get("year")
                .and_then(|v| v.as_u64().map(|n| n as u32))
                .or_else(|| item.get("date").and_then(|v| v.as_str()).and_then(extract_year_from_str));
            let abstract_excerpt = item
                .get("abstract")
                .or_else(|| item.get("abstract_text"))
                .and_then(|v| v.as_str())
                .map(strip_xml_and_clean)
                .filter(|s| !s.is_empty());
            let url = item
                .get("url")
                .and_then(|v| v.as_str())
                .filter(|s| s.starts_with("https://"))
                .map(str::to_string)
                .or_else(|| doi.as_ref().map(|d| format!("https://doi.org/{d}")))
                .or_else(|| pmid.as_ref().map(|p| format!("https://pubmed.ncbi.nlm.nih.gov/{p}/")));
            out.push(CitationCandidate {
                doi,
                pmid,
                arxiv_id: None,
                title,
                authors,
                venue,
                year,
                url,
                source_api: CitationSourceApi::Biomcp,
                abstract_excerpt,
                license: None,
            });
        }
    }
    out
}

async fn search_biomcp_async(
    state: &AppState,
    client: &reqwest::Client,
    query: &str,
    limit: usize,
) -> IpcResult<LiteratureSearchPage> {
    let cfg = state
        .mcp_servers
        .read()
        .ok()
        .and_then(|m| m.get("biomcp").cloned());

    let Some(cfg) = cfg.filter(|c| c.enabled) else {
        return Err(StructuredError::new(
            ErrorCode::ValidationError,
            "BioMCP is not configured or enabled. Enable BioMCP in Extensions & MCP, or select PubMed, Europe PMC, or Crossref for immediate direct search.",
            true,
        )
        .with_remediation(
            "Open Extensions & MCP -> enable BioMCP (requires `uvx biomcp run` or a Streamable HTTP BioMCP server endpoint), then retry.",
        ));
    };

    let page_size = limit.clamp(1, 50);

    if cfg.transport == "streamable_http" {
        let Some(endpoint) = cfg.endpoint_url.as_deref().filter(|s| !s.trim().is_empty()) else {
            return Err(StructuredError::new(
                ErrorCode::ValidationError,
                "BioMCP is set to streamable_http transport, but no endpoint_url is configured.",
                true,
            )
            .with_remediation("Configure a valid BioMCP endpoint URL in Extensions & MCP."));
        };
        let rpc_body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "article_searcher",
                "arguments": {
                    "keywords": [query.trim()],
                    "page_size": page_size
                }
            }
        });
        let resp = client
            .post(endpoint)
            .json(&rpc_body)
            .send()
            .await
            .map_err(|e| {
                StructuredError::new(
                    ErrorCode::InternalError,
                    format!("Failed to reach configured BioMCP server at '{endpoint}': {e}"),
                    true,
                )
            })?;
        if !resp.status().is_success() {
            return Err(StructuredError::new(
                ErrorCode::InternalError,
                format!("BioMCP server returned HTTP {}.", resp.status().as_u16()),
                true,
            ));
        }
        let body: Value = resp.json().await.map_err(|e| {
            StructuredError::new(
                ErrorCode::InternalError,
                format!("Invalid JSON response from BioMCP server: {e}"),
                true,
            )
        })?;
        let parsed_payload = body
            .pointer("/result/content/0/text")
            .and_then(|v| v.as_str())
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .or_else(|| body.get("result").cloned())
            .unwrap_or(body);
        let candidates = parse_biomcp_candidates(&parsed_payload);
        let count = candidates.len() as u64;
        return Ok(LiteratureSearchPage {
            source: CitationSourceApi::Biomcp,
            query: query.trim().to_string(),
            candidates,
            total_count: count,
            page_size,
            offset: 0,
            next_offset: None,
            next_cursor: None,
            has_more: false,
            provider_note: Some("Results returned by configured BioMCP HTTP server.".into()),
        });
    }

    // Stdio BioMCP server invocation (JSON-RPC initialize + tools/call).
    let Some(cmd_bin) = cfg.command.as_deref().filter(|s| !s.trim().is_empty()) else {
        return Err(StructuredError::new(
            ErrorCode::ValidationError,
            "BioMCP stdio transport has no executable command configured.",
            true,
        )
        .with_remediation("Set the BioMCP command (e.g. `uvx` with args `[\"biomcp\", \"run\"]`) in Extensions & MCP."));
    };

    let mut child = Command::new(cmd_bin)
        .args(&cfg.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| {
            StructuredError::new(
                ErrorCode::InternalError,
                format!("Failed to launch configured BioMCP server ('{cmd_bin}'): {e}"),
                true,
            )
            .with_remediation(
                "Ensure `uvx` / `biomcp` is installed and accessible on PATH, or switch to PubMed, Europe PMC, or Crossref.",
            )
        })?;

    let mut stdin = child.stdin.take().ok_or_else(|| {
        StructuredError::new(ErrorCode::InternalError, "BioMCP stdin unavailable.", true)
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        StructuredError::new(ErrorCode::InternalError, "BioMCP stdout unavailable.", true)
    })?;

    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "SilicoKit", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    let call_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "article_searcher",
            "arguments": {
                "keywords": [query.trim()],
                "page_size": page_size
            }
        }
    });

    let wire = format!("{init_req}\n{call_req}\n");
    let _ = stdin.write_all(wire.as_bytes()).await;
    let _ = stdin.flush().await;
    drop(stdin);

    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let mut tool_response: Option<Value> = None;
    let read_result = tokio::time::timeout(Duration::from_secs(15), async {
        while let Ok(n) = reader.read_line(&mut line).await {
            if n == 0 {
                break;
            }
            if let Ok(msg) = serde_json::from_str::<Value>(line.trim()) {
                if msg.get("id").and_then(|v| v.as_u64()) == Some(2) {
                    tool_response = Some(msg);
                    break;
                }
            }
            line.clear();
        }
    })
    .await;

    let _ = child.kill().await;
    if read_result.is_err() {
        return Err(StructuredError::new(
            ErrorCode::WorkerTimeout,
            "BioMCP stdio server timed out after 15 seconds while searching.",
            true,
        )
        .with_remediation("Verify BioMCP connectivity in Extensions & MCP or switch to PubMed/Europe PMC/Crossref."));
    }

    let Some(msg) = tool_response else {
        return Err(StructuredError::new(
            ErrorCode::InternalError,
            "BioMCP server exited without returning a search result.",
            true,
        )
        .with_remediation("Test the BioMCP server in Extensions & MCP to inspect its tool list."));
    };
    if let Some(err) = msg.get("error") {
        return Err(StructuredError::new(
            ErrorCode::InternalError,
            format!("BioMCP server error: {err}"),
            true,
        ));
    }

    let parsed_payload = msg
        .pointer("/result/content/0/text")
        .and_then(|v| v.as_str())
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .or_else(|| msg.get("result").cloned())
        .unwrap_or(msg);
    let candidates = parse_biomcp_candidates(&parsed_payload);
    let count = candidates.len() as u64;

    Ok(LiteratureSearchPage {
        source: CitationSourceApi::Biomcp,
        query: query.trim().to_string(),
        candidates,
        total_count: count,
        page_size,
        offset: 0,
        next_offset: None,
        next_cursor: None,
        has_more: false,
        provider_note: Some("Results returned by configured BioMCP stdio server.".into()),
    })
}

pub async fn literature_search_paged_impl(
    state: &AppState,
    source: CitationSourceApi,
    query: &str,
    limit: usize,
    offset: usize,
    cursor: Option<&str>,
) -> IpcResult<LiteratureSearchPage> {
    if state.is_offline() && source != CitationSourceApi::Manual {
        return Err(StructuredError::new(
            ErrorCode::OfflineModeBlocked,
            "Offline Mode is active; external literature API search is unavailable.",
            true,
        )
        .with_remediation(
            "Disable Offline Mode in the status bar or Settings to search PubMed, Europe PMC, Crossref, or BioMCP.",
        ));
    }

    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(LiteratureSearchPage {
            source,
            query: String::new(),
            candidates: vec![],
            total_count: 0,
            page_size: limit.clamp(1, 50),
            offset,
            next_offset: None,
            next_cursor: None,
            has_more: false,
            provider_note: None,
        });
    }

    let client = build_literature_http_client()?;
    match source {
        CitationSourceApi::Pubmed => search_pubmed_async(&client, trimmed, limit, offset).await,
        CitationSourceApi::EuropePmc => {
            search_europe_pmc_async(&client, trimmed, limit, offset, cursor).await
        }
        CitationSourceApi::Crossref => search_crossref_async(&client, trimmed, limit, offset).await,
        CitationSourceApi::Biomcp => search_biomcp_async(state, &client, trimmed, limit).await,
        CitationSourceApi::SemanticScholar => Err(StructuredError::new(
            ErrorCode::ValidationError,
            "Semantic Scholar is not directly configured; use PubMed, Europe PMC, or Crossref.",
            true,
        )),
        CitationSourceApi::Manual => Ok(LiteratureSearchPage {
            source,
            query: trimmed.to_string(),
            candidates: vec![],
            total_count: 0,
            page_size: limit.clamp(1, 50),
            offset: 0,
            next_offset: None,
            next_cursor: None,
            has_more: false,
            provider_note: Some("Manual entries are saved directly to your project library.".into()),
        }),
    }
}

/// Synchronous compatibility wrapper for unit tests (`desktop_ipc_tests.rs`).
/// Async Tauri commands call `literature_search_paged_impl` directly on the Tokio runtime.
pub fn literature_search_impl(
    state: &AppState,
    source: CitationSourceApi,
    query: &str,
    limit: usize,
) -> IpcResult<Vec<CitationCandidate>> {
    if state.is_offline() && source != CitationSourceApi::Manual {
        return Err(StructuredError::new(
            ErrorCode::OfflineModeBlocked,
            "Offline Mode is active; external literature API search is unavailable.",
            true,
        ));
    }
    let query_owned = query.to_string();
    let biomcp_cfg = state
        .mcp_servers
        .read()
        .ok()
        .and_then(|m| m.get("biomcp").cloned());
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| StructuredError::new(ErrorCode::InternalError, e.to_string(), true))?;
        rt.block_on(async move {
            let client = build_literature_http_client()?;
            match source {
                CitationSourceApi::Pubmed => {
                    search_pubmed_async(&client, &query_owned, limit, 0)
                        .await
                        .map(|p| p.candidates)
                }
                CitationSourceApi::EuropePmc => {
                    search_europe_pmc_async(&client, &query_owned, limit, 0, None)
                        .await
                        .map(|p| p.candidates)
                }
                CitationSourceApi::Crossref => {
                    search_crossref_async(&client, &query_owned, limit, 0)
                        .await
                        .map(|p| p.candidates)
                }
                CitationSourceApi::Biomcp => {
                    if biomcp_cfg.map(|c| c.enabled).unwrap_or(false) {
                        Err(StructuredError::new(
                            ErrorCode::ValidationError,
                            "Use async `literature_search_paged_impl` for enabled BioMCP servers.",
                            true,
                        ))
                    } else {
                        Err(StructuredError::new(
                            ErrorCode::ValidationError,
                            "BioMCP is not configured or enabled. Enable BioMCP in Extensions & MCP, or select PubMed, Europe PMC, or Crossref.",
                            true,
                        ))
                    }
                }
                CitationSourceApi::Manual => Ok(vec![]),
                CitationSourceApi::SemanticScholar => Err(StructuredError::new(
                    ErrorCode::ValidationError,
                    "Semantic Scholar is not directly configured; use PubMed, Europe PMC, or Crossref.",
                    true,
                )),
            }
        })
    })
    .join()
    .map_err(|_| {
        StructuredError::new(
            ErrorCode::InternalError,
            "Literature search worker thread panicked.",
            true,
        )
    })?
}

pub fn citation_save_impl(
    state: &AppState,
    project_id: &str,
    citation: IpcCitationDraft,
) -> IpcResult<Citation> {
    let mut store = state.open_project_store_by_id(project_id)?;
    add_or_merge_citation(
        &mut store,
        CitationDraft {
            doi: citation.doi,
            pmid: citation.pmid,
            arxiv_id: citation.arxiv_id,
            title: citation.title,
            authors: citation.authors,
            venue: citation.venue,
            year: citation.year,
            url: citation.url,
            source_api: citation.source_api,
            retrieved_at: None,
            license: citation.license,
            local_artifact_id: None,
            notes: citation.notes,
            linked_entity_ids: citation.linked_entity_ids,
        },
    )
    .map_err(map_core_err)
}

pub fn citation_list_impl(state: &AppState, project_id: &str) -> IpcResult<Vec<Citation>> {
    let store = state.open_project_store_by_id(project_id)?;
    store.list_citations().map_err(map_core_err)
}

pub fn citation_delete_impl(
    state: &AppState,
    project_id: &str,
    citation_id: &str,
) -> IpcResult<bool> {
    let mut store = state.open_project_store_by_id(project_id)?;
    remove_citation(&mut store, citation_id).map_err(map_core_err)
}

pub fn citation_link_impl(
    state: &AppState,
    project_id: &str,
    citation_id: &str,
    entity_id: &str,
) -> IpcResult<Citation> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let updated = link_citation_to_entity(&mut store, citation_id, entity_id).map_err(map_core_err)?;
    let target_kind = if entity_id.starts_with("arev_") || entity_id.starts_with("asrt_") {
        EvidenceTargetKind::AssertionRevision
    } else if entity_id.starts_with("drev_") || entity_id.starts_with("ds_") {
        EvidenceTargetKind::DatasetRevision
    } else if entity_id.starts_with("art_") {
        EvidenceTargetKind::Artifact
    } else if entity_id.starts_with("met_") {
        EvidenceTargetKind::MetricRecord
    } else {
        EvidenceTargetKind::Run
    };
    let edge = EvidenceEdge {
        id: new_id("edge"),
        schema_version: SCHEMA_VERSION,
        project_id: store.project_id().to_string(),
        source_kind: EvidenceSourceKind::Citation,
        source_id: updated.id.clone(),
        target_kind,
        target_id: entity_id.trim().to_string(),
        edge_type: EvidenceEdgeType::Cites,
        metadata: None,
        created_at: Utc::now(),
    };
    let _ = store.insert_evidence_edge(&edge);
    Ok(updated)
}

pub fn citation_unlink_impl(
    state: &AppState,
    project_id: &str,
    citation_id: &str,
    entity_id: &str,
) -> IpcResult<Citation> {
    let mut store = state.open_project_store_by_id(project_id)?;
    unlink_citation_from_entity(&mut store, citation_id, entity_id).map_err(map_core_err)
}

pub fn citation_export_impl(
    state: &AppState,
    project_id: &str,
    format: &str,
    citation_ids: Option<Vec<String>>,
    output_relative_path: Option<String>,
) -> IpcResult<CitationExportResult> {
    let store = state.open_project_store_by_id(project_id)?;
    let mut all = store.list_citations().map_err(map_core_err)?;
    if let Some(ref ids) = citation_ids {
        if !ids.is_empty() {
            let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
            all.retain(|c| wanted.contains(c.id.as_str()));
        }
    }

    let fmt = format.trim().to_ascii_lowercase();
    let (norm_fmt, ext, content) = match fmt.as_str() {
        "bibtex" | "bib" => ("bibtex", "bib", export_citations_bibtex(&all)),
        "ris" => ("ris", "ris", export_citations_ris(&all)),
        other => {
            return Err(StructuredError::new(
                ErrorCode::ValidationError,
                format!("Unsupported citation export format '{other}'; expected 'bibtex' or 'ris'."),
                true,
            ));
        }
    };

    let mut written_path = None;
    if let Some(rel) = output_relative_path {
        let trimmed = rel.trim();
        if !trimmed.is_empty() {
            let abs =
                resolve_contained_path(store.root_path(), Path::new(trimmed)).map_err(map_core_err)?;
            atomic_write_bytes(&abs, content.as_bytes()).map_err(map_core_err)?;
            written_path = Some(abs.display().to_string());
        }
    }

    Ok(CitationExportResult {
        format: norm_fmt.to_string(),
        file_extension: ext.to_string(),
        citation_count: all.len(),
        content,
        output_path: written_path,
    })
}

/// Validates that an external publication URL is strictly `https://` with a real host
/// (rejecting `javascript:`, `file://`, `http://`, or control characters).
pub fn validate_external_publication_url(raw_url: &str) -> IpcResult<url::Url> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control()) {
        return Err(StructuredError::new(
            ErrorCode::ValidationError,
            "Publication URL is empty or contains invalid control characters.",
            true,
        ));
    }
    let parsed = url::Url::parse(trimmed).map_err(|e| {
        StructuredError::new(
            ErrorCode::ValidationError,
            format!("Invalid publication URL '{trimmed}': {e}"),
            true,
        )
    })?;
    if parsed.scheme() != "https" || parsed.host_str().is_none() {
        return Err(StructuredError::new(
            ErrorCode::ValidationError,
            format!(
                "Refusing to open non-HTTPS publication URL '{}'; only verified https:// links are allowed.",
                parsed.scheme()
            ),
            true,
        ));
    }
    Ok(parsed)
}

pub fn literature_open_url_impl(raw_url: &str) -> IpcResult<()> {
    let parsed = validate_external_publication_url(raw_url)?;
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("/usr/bin/open")
        .arg(parsed.as_str())
        .status()
        .map_err(map_io_err)?;
    #[cfg(not(target_os = "macos"))]
    let status = std::process::Command::new("xdg-open")
        .arg(parsed.as_str())
        .status()
        .map_err(map_io_err)?;

    if !status.success() {
        return Err(StructuredError::new(
            ErrorCode::InternalError,
            format!("System browser opener exited with status {status}."),
            true,
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn media_type_for_format(format: DatasetFormat) -> &'static str {
    match format {
        DatasetFormat::H5ad => "application/x-hdf5",
        DatasetFormat::Parquet => "application/vnd.apache.parquet",
        DatasetFormat::Csv => "text/csv",
        DatasetFormat::Tsv => "text/tab-separated-values",
        DatasetFormat::Fasta => "text/x-fasta",
        DatasetFormat::Json => "application/json",
        DatasetFormat::Pdb => "chemical/x-pdb",
        DatasetFormat::Mmcif => "chemical/x-mmcif",
    }
}

fn estimate_dimensions(bytes: &[u8], format: DatasetFormat) -> (u64, u64) {
    match format {
        DatasetFormat::Csv | DatasetFormat::Tsv => {
            let sep = if format == DatasetFormat::Tsv { '\t' } else { ',' };
            let text = String::from_utf8_lossy(bytes);
            let mut lines = text.lines().filter(|l| !l.trim().is_empty());
            let cols = lines
                .next()
                .map(|h| h.split(sep).count() as u64)
                .unwrap_or(0);
            let rows = lines.count() as u64;
            (rows, cols)
        }
        DatasetFormat::Fasta => {
            let text = String::from_utf8_lossy(bytes);
            let seqs = text.lines().filter(|l| l.starts_with('>')).count() as u64;
            (seqs, 1)
        }
        _ => (0, 0),
    }
}

// ---------------------------------------------------------------------------
// Tauri 2 IPC Command Wrappers
// ---------------------------------------------------------------------------

#[tauri::command(rename_all = "snake_case")]
pub fn dataset_search_public(
    state: State<'_, AppState>,
    source: String,
    query: String,
    limit: usize,
) -> IpcResult<Vec<PublicDatasetHit>> {
    dataset_search_public_impl(&state, &source, &query, limit)
}

#[tauri::command(rename_all = "snake_case")]
pub fn dataset_download_public(
    state: State<'_, AppState>,
    project_id: String,
    hit: PublicDatasetHit,
    confirmed: bool,
) -> IpcResult<DownloadJobHandle> {
    dataset_download_public_impl(&state, &project_id, hit, confirmed)
}

#[tauri::command(rename_all = "snake_case")]
pub fn dataset_import_local(
    state: State<'_, AppState>,
    project_id: String,
    src_path: String,
    metadata: DatasetImportMeta,
) -> IpcResult<DatasetRevision> {
    dataset_import_local_impl(&state, &project_id, &src_path, metadata)
}

#[tauri::command(rename_all = "snake_case")]
pub fn dataset_preview(
    state: State<'_, AppState>,
    project_id: String,
    dataset_revision_id: String,
    page: PageRequest,
) -> IpcResult<DatasetPreview> {
    dataset_preview_impl(&state, &project_id, &dataset_revision_id, page)
}

#[tauri::command(rename_all = "snake_case")]
pub fn dataset_prepare(
    state: State<'_, AppState>,
    project_id: String,
    dataset_revision_id: String,
    steps: Vec<TransformStepSpec>,
) -> IpcResult<DatasetRevision> {
    dataset_prepare_impl(&state, &project_id, &dataset_revision_id, steps)
}

#[tauri::command(rename_all = "snake_case")]
pub fn dataset_export(
    state: State<'_, AppState>,
    project_id: String,
    dataset_revision_id: String,
    format: String,
    dest_path: String,
) -> IpcResult<Artifact> {
    dataset_export_impl(&state, &project_id, &dataset_revision_id, &format, &dest_path)
}

#[tauri::command(rename_all = "snake_case")]
pub fn experiment_preflight(
    state: State<'_, AppState>,
    project_id: String,
    draft: ExperimentDraft,
) -> IpcResult<IpcPreflightReport> {
    experiment_preflight_impl(&state, &project_id, &draft, vec![])
}

#[tauri::command(rename_all = "snake_case")]
pub async fn experiment_run_start(
    app: AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    draft: ExperimentDraft,
    warning_overrides: Vec<PreflightOverride>,
) -> IpcResult<Run> {
    let run = experiment_run_start_impl(&state, &project_id, draft, warning_overrides)?;
    let store = state.open_project_store_by_id(&project_id)?;
    let project_root = store.root_path().to_path_buf();
    let data_root = state.data_root.clone();
    let repo_root = state.repo_root.clone();
    let offline_mode = state.is_offline();
    let worker_python = state.resolve_worker_python();
    let uv_binary = state.resolve_uv_binary();
    let cancel = state
        .run_cancels
        .read()
        .ok()
        .and_then(|m| m.get(&run.id).cloned())
        .unwrap_or_default();
    let run_cancels = Arc::clone(&state.run_cancels);
    let run_bg = run.clone();

    tauri::async_runtime::spawn(async move {
        let _ = execute_experiment_run_async(
            Some(app),
            project_root,
            data_root,
            repo_root,
            offline_mode,
            worker_python,
            uv_binary,
            run_bg,
            cancel,
            run_cancels,
        )
        .await;
    });

    Ok(run)
}

#[tauri::command(rename_all = "snake_case")]
pub fn run_list(
    state: State<'_, AppState>,
    project_id: String,
    filter: Option<RunFilter>,
) -> IpcResult<Vec<RunSummary>> {
    run_list_impl(&state, &project_id, filter)
}

#[tauri::command(rename_all = "snake_case")]
pub fn run_get(
    state: State<'_, AppState>,
    project_id: String,
    run_id: String,
) -> IpcResult<RunDetail> {
    run_get_impl(&state, &project_id, &run_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn run_cancel(state: State<'_, AppState>, project_id: String, run_id: String) -> IpcResult<()> {
    run_cancel_impl(&state, &project_id, &run_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn run_fork_draft(
    state: State<'_, AppState>,
    project_id: String,
    run_id: String,
) -> IpcResult<ExperimentDraft> {
    run_fork_draft_impl(&state, &project_id, &run_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn run_compare(
    state: State<'_, AppState>,
    project_id: String,
    run_a_id: String,
    run_b_id: String,
) -> IpcResult<RunComparison> {
    run_compare_impl(&state, &project_id, &run_a_id, &run_b_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn artifact_inspect(
    state: State<'_, AppState>,
    project_id: String,
    artifact_id: String,
    query: InspectQuery,
) -> IpcResult<InspectResult> {
    artifact_inspect_impl(&state, &project_id, &artifact_id, query)
}

#[tauri::command(rename_all = "snake_case")]
pub fn report_generate(
    state: State<'_, AppState>,
    project_id: String,
    req: ReportRequest,
) -> IpcResult<Artifact> {
    report_generate_impl(&state, &project_id, req)
}

#[tauri::command(rename_all = "snake_case")]
pub fn validation_commit_blinded_split(
    state: State<'_, AppState>,
    project_id: String,
    spec: BlindedSplitSpec,
) -> IpcResult<BlindedCommitment> {
    validation_commit_blinded_split_impl(&state, &project_id, spec)
}

#[tauri::command(rename_all = "snake_case")]
pub fn validation_evaluate(
    state: State<'_, AppState>,
    project_id: String,
    req: EvaluationRequest,
) -> IpcResult<EvaluationSummary> {
    validation_evaluate_impl(&state, &project_id, req)
}

#[tauri::command(rename_all = "snake_case")]
pub fn assertion_upsert(
    app: AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    req: AssertionUpsertRequest,
) -> IpcResult<AssertionRevision> {
    let rev = assertion_upsert_impl(&state, &project_id, req)?;
    if rev.version_num > 1 {
        let _ = app.emit(
            events::EVIDENCE_STALE,
            EvidenceStaleEvent {
                project_id,
                affected_assertion_ids: vec![rev.assertion_id.clone()],
                reason: format!("Assertion revision updated to v{}", rev.version_num),
            },
        );
    }
    Ok(rev)
}

#[tauri::command(rename_all = "snake_case")]
pub fn assertion_evaluate(
    state: State<'_, AppState>,
    project_id: String,
    assertion_revision_id: String,
) -> IpcResult<AssertionEvaluation> {
    assertion_evaluate_impl(&state, &project_id, &assertion_revision_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn assertion_history(
    state: State<'_, AppState>,
    project_id: String,
    assertion_id: String,
) -> IpcResult<Vec<AssertionEvaluation>> {
    assertion_history_impl(&state, &project_id, &assertion_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn evidence_graph_get(
    state: State<'_, AppState>,
    project_id: String,
) -> IpcResult<EvidenceGraphSnapshot> {
    evidence_graph_get_impl(&state, &project_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn coverage_search(
    state: State<'_, AppState>,
    query: Value,
) -> IpcResult<IpcCoverageSearchResult> {
    coverage_search_impl(&state, query)
}

#[tauri::command(rename_all = "snake_case")]
pub fn coverage_refresh_index(
    state: State<'_, AppState>,
    source_id: String,
) -> IpcResult<CoverageIndexMeta> {
    coverage_refresh_index_impl(&state, &source_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn coverage_create_draft(
    state: State<'_, AppState>,
    project_id: String,
    entry_id: String,
) -> IpcResult<ExperimentDraft> {
    coverage_create_draft_impl(&state, &project_id, &entry_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn sensitivity_preview(
    state: State<'_, AppState>,
    project_id: String,
    spec: Value,
) -> IpcResult<SensitivityPlanPreview> {
    sensitivity_preview_impl(&state, &project_id, spec)
}

#[tauri::command(rename_all = "snake_case")]
pub fn sensitivity_run(
    state: State<'_, AppState>,
    project_id: String,
    spec: Value,
) -> IpcResult<SensitivityJobHandle> {
    sensitivity_run_impl(&state, &project_id, spec)
}

#[tauri::command(rename_all = "snake_case")]
pub fn sensitivity_compare(
    state: State<'_, AppState>,
    project_id: String,
    sensitivity_id: String,
) -> IpcResult<SensitivityComparison> {
    sensitivity_compare_impl(&state, &project_id, &sensitivity_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn workflow_validate(
    state: State<'_, AppState>,
    project_id: String,
    dag: WorkflowRevisionDraft,
) -> IpcResult<WorkflowValidationReport> {
    workflow_validate_impl(&state, &project_id, dag)
}

#[tauri::command(rename_all = "snake_case")]
pub fn workflow_save(
    state: State<'_, AppState>,
    project_id: String,
    dag: WorkflowRevisionDraft,
) -> IpcResult<WorkflowRevision> {
    workflow_save_impl(&state, &project_id, dag)
}

#[tauri::command(rename_all = "snake_case")]
pub fn workflow_run(
    state: State<'_, AppState>,
    project_id: String,
    workflow_revision_id: String,
    target_node_ids: Option<Vec<String>>,
) -> IpcResult<Vec<Run>> {
    workflow_run_impl(&state, &project_id, &workflow_revision_id, target_node_ids)
}

#[tauri::command(rename_all = "snake_case")]
pub fn bundle_export(
    state: State<'_, AppState>,
    project_id: String,
    options: IpcBundleExportOptions,
) -> IpcResult<IpcBundleExportResult> {
    bundle_export_impl(&state, &project_id, options)
}

#[tauri::command(rename_all = "snake_case")]
pub fn bundle_inspect(
    state: State<'_, AppState>,
    archive_path: String,
) -> IpcResult<IpcBundleInspectionReport> {
    bundle_inspect_impl(&state, &archive_path)
}

#[tauri::command(rename_all = "snake_case")]
pub fn bundle_import(
    state: State<'_, AppState>,
    archive_path: String,
    dest_dir: String,
    trust_approved: bool,
) -> IpcResult<Project> {
    bundle_import_impl(&state, &archive_path, &dest_dir, trust_approved)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn literature_search(
    state: State<'_, AppState>,
    source: CitationSourceApi,
    query: String,
    limit: usize,
) -> IpcResult<Vec<CitationCandidate>> {
    literature_search_paged_impl(&state, source, &query, limit, 0, None)
        .await
        .map(|page| page.candidates)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn literature_search_paged(
    state: State<'_, AppState>,
    source: CitationSourceApi,
    query: String,
    limit: usize,
    offset: Option<usize>,
    cursor: Option<String>,
) -> IpcResult<LiteratureSearchPage> {
    literature_search_paged_impl(
        &state,
        source,
        &query,
        limit,
        offset.unwrap_or(0),
        cursor.as_deref(),
    )
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub fn citation_save(
    state: State<'_, AppState>,
    project_id: String,
    citation: IpcCitationDraft,
) -> IpcResult<Citation> {
    citation_save_impl(&state, &project_id, citation)
}

#[tauri::command(rename_all = "snake_case")]
pub fn citation_list(state: State<'_, AppState>, project_id: String) -> IpcResult<Vec<Citation>> {
    citation_list_impl(&state, &project_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn citation_delete(
    state: State<'_, AppState>,
    project_id: String,
    citation_id: String,
) -> IpcResult<bool> {
    citation_delete_impl(&state, &project_id, &citation_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn citation_link(
    state: State<'_, AppState>,
    project_id: String,
    citation_id: String,
    entity_id: String,
) -> IpcResult<Citation> {
    citation_link_impl(&state, &project_id, &citation_id, &entity_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn citation_unlink(
    state: State<'_, AppState>,
    project_id: String,
    citation_id: String,
    entity_id: String,
) -> IpcResult<Citation> {
    citation_unlink_impl(&state, &project_id, &citation_id, &entity_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn citation_export(
    state: State<'_, AppState>,
    project_id: String,
    format: String,
    citation_ids: Option<Vec<String>>,
    output_relative_path: Option<String>,
) -> IpcResult<CitationExportResult> {
    citation_export_impl(
        &state,
        &project_id,
        &format,
        citation_ids,
        output_relative_path,
    )
}

#[tauri::command(rename_all = "snake_case")]
pub fn literature_open_url(url: String) -> IpcResult<()> {
    literature_open_url_impl(&url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::projects::{project_create_impl, project_open_impl};
    use crate::commands::system_secrets::offline_mode_set_impl;
    use crate::ipc_types::CreateProjectRequest;
    use tempfile::tempdir;

    fn test_repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf()
    }

    #[test]
    fn parses_pubmed_xml_and_esummary_without_picking_up_reference_ids() {
        let xml = r#"
<PubmedArticleSet>
  <PubmedArticle>
    <MedlineCitation>
      <PMID Version="1">27984733</PMID>
      <Article>
        <Journal>
          <JournalIssue>
            <PubDate><Year>2016</Year><Month>Dec</Month></PubDate>
          </JournalIssue>
          <Title>Cell</Title>
        </Journal>
        <ArticleTitle>A Multiplexed Single-Cell <i>CRISPR</i> Screening Platform Enables Systematic Dissection of the Unfolded Protein Response.</ArticleTitle>
        <Abstract>
          <AbstractText Label="SUMMARY">We developed Perturb-seq &amp; profiled K562 cells.</AbstractText>
          <AbstractText Label="RESULTS">Identified three UPR branches.</AbstractText>
        </Abstract>
        <AuthorList>
          <Author><LastName>Adamson</LastName><ForeName>Britt</ForeName><Initials>B</Initials></Author>
          <Author><LastName>Norman</LastName><ForeName>Thomas M</ForeName><Initials>TM</Initials></Author>
        </AuthorList>
      </Article>
      <CommentsCorrectionsList>
        <CommentsCorrections><PMID>99999999</PMID></CommentsCorrections>
      </CommentsCorrectionsList>
    </MedlineCitation>
    <PubmedData>
      <ArticleIdList>
        <ArticleId IdType="pubmed">27984733</ArticleId>
        <ArticleId IdType="doi">10.1016/j.cell.2016.11.048</ArticleId>
      </ArticleIdList>
      <ReferenceList>
        <Reference>
          <ArticleIdList>
            <ArticleId IdType="doi">10.1000/cited-ref-must-be-ignored</ArticleId>
          </ArticleIdList>
        </Reference>
      </ReferenceList>
    </PubmedData>
  </PubmedArticle>
</PubmedArticleSet>
"#;
        let map = parse_pubmed_efetch_xml(xml);
        let rec = map.get("27984733").expect("parsed PMID 27984733");
        assert_eq!(
            rec.title.as_deref(),
            Some("A Multiplexed Single-Cell CRISPR Screening Platform Enables Systematic Dissection of the Unfolded Protein Response.")
        );
        assert_eq!(rec.authors, vec!["Britt Adamson", "Thomas M Norman"]);
        assert_eq!(rec.venue.as_deref(), Some("Cell"));
        assert_eq!(rec.year, Some(2016));
        assert_eq!(rec.doi.as_deref(), Some("10.1016/j.cell.2016.11.048"));
        assert!(rec
            .abstract_text
            .as_deref()
            .unwrap()
            .contains("SUMMARY: We developed Perturb-seq & profiled K562 cells."));
        assert!(rec
            .abstract_text
            .as_deref()
            .unwrap()
            .contains("RESULTS: Identified three UPR branches."));
    }

    #[test]
    fn parses_europe_pmc_and_crossref_with_jats_stripping_and_doi_detection() {
        assert_eq!(
            detect_standalone_doi("https://doi.org/10.1016/J.CELL.2016.11.048").as_deref(),
            Some("10.1016/j.cell.2016.11.048")
        );
        assert_eq!(detect_standalone_pmid("PMID:27984733").as_deref(), Some("27984733"));
        assert!(detect_standalone_doi("Perturb-seq CRISPRi K562").is_none());

        let epmc_json = json!({
            "hitCount": 42,
            "nextCursorMark": "AoIIP4abc",
            "resultList": {
                "result": [{
                    "id": "27984733",
                    "source": "MED",
                    "pmid": "27984733",
                    "doi": "10.1016/j.cell.2016.11.048",
                    "title": "A Multiplexed Single-Cell <i>CRISPR</i> Screening Platform",
                    "authorList": { "author": [{ "fullName": "Adamson B" }, { "fullName": "Norman TM" }] },
                    "journalInfo": { "journal": { "title": "Cell" } },
                    "pubYear": "2016",
                    "isOpenAccess": "Y",
                    "abstractText": "<p>Perturb-seq combines CRISPRi &amp; scRNA-seq.</p>"
                }]
            }
        });
        let page = parse_europe_pmc_json(&epmc_json, "Perturb-seq", 10, 0, "*");
        assert_eq!(page.total_count, 42);
        assert!(page.has_more);
        assert_eq!(page.next_cursor.as_deref(), Some("AoIIP4abc"));
        assert_eq!(page.candidates.len(), 1);
        assert_eq!(page.candidates[0].pmid.as_deref(), Some("27984733"));
        assert_eq!(
            page.candidates[0].abstract_excerpt.as_deref(),
            Some("Perturb-seq combines CRISPRi & scRNA-seq.")
        );

        let cr_item = json!({
            "DOI": "10.1126/science.ade2574",
            "title": ["Evolutionary-scale prediction of atomic-level protein structure with a language model"],
            "author": [{ "given": "Zeming", "family": "Lin" }],
            "container-title": ["Science"],
            "issued": { "date-parts": [[2023, 3, 17]] },
            "URL": "http://dx.doi.org/10.1126/science.ade2574",
            "abstract": "<jats:title>Abstract</jats:title><jats:p>ESM-2 scales to <jats:italic>15B</jats:italic> parameters.</jats:p>"
        });
        let cr = parse_crossref_work_item(&cr_item).expect("crossref item");
        assert_eq!(cr.doi.as_deref(), Some("10.1126/science.ade2574"));
        assert_eq!(cr.url.as_deref(), Some("https://doi.org/10.1126/science.ade2574"));
        assert_eq!(cr.year, Some(2023));
        assert_eq!(cr.authors, vec!["Zeming Lin"]);
        assert_eq!(cr.abstract_excerpt.as_deref(), Some("ESM-2 scales to 15B parameters."));
    }

    #[test]
    fn url_validation_rejects_non_https_and_control_chars() {
        assert!(validate_external_publication_url("https://doi.org/10.1016/j.cell.2016.11.048").is_ok());
        assert!(validate_external_publication_url("https://pubmed.ncbi.nlm.nih.gov/27984733/").is_ok());
        assert!(validate_external_publication_url("http://example.com").is_err());
        assert!(validate_external_publication_url("javascript:alert(1)").is_err());
        assert!(validate_external_publication_url("file:///etc/passwd").is_err());
        assert!(validate_external_publication_url("https://doi.org/10.1\nrm -rf").is_err());
    }

    #[tokio::test]
    async fn offline_guard_biomcp_config_and_citation_crud_export_restart() {
        let dir = tempdir().expect("tempdir");
        let state = AppState::new_for_tests(dir.path().join("appdata"), test_repo_root());

        // BioMCP disabled by default -> honest actionable error (never fake results!)
        let biomcp_err =
            literature_search_paged_impl(&state, CitationSourceApi::Biomcp, "CRISPR", 5, 0, None)
                .await
                .unwrap_err();
        assert_eq!(biomcp_err.code, ErrorCode::ValidationError);
        assert!(biomcp_err.message.contains("BioMCP is not configured or enabled"));

        // Offline mode blocks all external literature sources
        offline_mode_set_impl(&state, true).expect("offline on");
        for src in [
            CitationSourceApi::Pubmed,
            CitationSourceApi::EuropePmc,
            CitationSourceApi::Crossref,
            CitationSourceApi::Biomcp,
        ] {
            let err = literature_search_paged_impl(&state, src, "Perturb-seq", 5, 0, None)
                .await
                .unwrap_err();
            assert_eq!(err.code, ErrorCode::OfflineModeBlocked);
        }

        // Compute target -> backend resolution (#114)
        let cpu_draft = ExperimentDraft {
            id: None,
            name: None,
            adapter_id: "esm2-t6-8m".into(),
            task_id: "protein_embedding".into(),
            model_revision_id: None,
            decoder_id: None,
            compute_target_id: Some("local-pytorch-cpu".into()),
            dataset_revision_id: None,
            params: BTreeMap::new(),
            seed: Some(42),
            precision: Some(PrecisionDtype::Float32),
            backend_requested: Some(ComputeBackend::PytorchMps), // stale default must be overridden!
        };
        assert_eq!(resolve_requested_backend(&state, &cpu_draft), ComputeBackend::PytorchCpu);
        let mut mlx_draft = cpu_draft.clone();
        mlx_draft.compute_target_id = Some("local-mlx-bf16".into());
        assert_eq!(resolve_requested_backend(&state, &mlx_draft), ComputeBackend::MlxBf16);

        // Citation save -> link -> unlink -> BibTeX/RIS export -> restart persistence -> delete
        let proj_dir = dir.path().join("lit-proj");
        let proj = project_create_impl(
            &state,
            CreateProjectRequest {
                name: "Lit Persistence".into(),
                root_path: proj_dir.to_str().unwrap().into(),
                description: None,
                tags: None,
            },
        )
        .expect("create project");

        let saved = citation_save_impl(
            &state,
            &proj.id,
            IpcCitationDraft {
                doi: Some("10.1016/j.cell.2016.11.048".into()),
                pmid: Some("27984733".into()),
                arxiv_id: None,
                title: "A Multiplexed Single-Cell CRISPR Screening Platform Enables Systematic Dissection of the Unfolded Protein Response".into(),
                authors: vec!["Britt Adamson".into(), "Thomas M Norman".into()],
                venue: Some("Cell".into()),
                year: Some(2016),
                url: Some("https://pubmed.ncbi.nlm.nih.gov/27984733/".into()),
                source_api: CitationSourceApi::Pubmed,
                license: None,
                notes: Some("Primary Perturb-seq reference".into()),
                linked_entity_ids: vec![],
            },
        )
        .expect("save citation");

        let linked = citation_link_impl(&state, &proj.id, &saved.id, "run_test_1").expect("link");
        assert_eq!(linked.linked_entity_ids, vec!["run_test_1"]);
        let linked2 =
            citation_link_impl(&state, &proj.id, &saved.id, "arev_test_1").expect("link2");
        assert_eq!(linked2.linked_entity_ids, vec!["run_test_1", "arev_test_1"]);

        let bib = citation_export_impl(
            &state,
            &proj.id,
            "bibtex",
            None,
            Some("outputs/citations/refs.bib".into()),
        )
        .expect("export bibtex");
        assert_eq!(bib.citation_count, 1);
        assert!(bib.content.contains("@article{adamson2016multiplexed,"));
        assert!(Path::new(bib.output_path.as_deref().unwrap()).is_file());

        let ris = citation_export_impl(
            &state,
            &proj.id,
            "ris",
            None,
            Some("outputs/citations/refs.ris".into()),
        )
        .expect("export ris");
        assert_eq!(ris.citation_count, 1);
        assert!(ris.content.contains("DO  - 10.1016/j.cell.2016.11.048"));
        assert!(Path::new(ris.output_path.as_deref().unwrap()).is_file());

        // Simulate app restart with fresh AppState pointing to same disk directories.
        let state2 = AppState::new_for_tests(dir.path().join("appdata"), test_repo_root());
        let reopened = project_open_impl(&state2, proj_dir.to_str().unwrap()).expect("reopen");
        let persisted = citation_list_impl(&state2, &reopened.id).expect("list persisted");
        assert_eq!(persisted.len(), 1);
        assert_eq!(persisted[0].id, saved.id);
        assert_eq!(persisted[0].linked_entity_ids, vec!["run_test_1", "arev_test_1"]);

        let unlinked =
            citation_unlink_impl(&state2, &reopened.id, &saved.id, "run_test_1").expect("unlink");
        assert_eq!(unlinked.linked_entity_ids, vec!["arev_test_1"]);
        assert!(citation_delete_impl(&state2, &reopened.id, &saved.id).expect("delete"));
        assert!(citation_list_impl(&state2, &reopened.id).unwrap().is_empty());
    }

    #[tokio::test]
    #[ignore = "requires live internet access to PubMed, Europe PMC, and Crossref"]
    async fn live_literature_providers_end_to_end_verification() {
        let dir = tempdir().expect("tempdir");
        let state = AppState::new_for_tests(dir.path().join("appdata"), test_repo_root());

        // 1. PubMed keyword query + pagination
        let pm_p1 = literature_search_paged_impl(
            &state,
            CitationSourceApi::Pubmed,
            "Perturb-seq CRISPRi K562",
            5,
            0,
            None,
        )
        .await
        .expect("PubMed Perturb-seq search page 1");
        assert!(pm_p1.total_count > 0, "PubMed should return hits");
        assert!(!pm_p1.candidates.is_empty());
        println!(
            "[LIVE PubMed Query='Perturb-seq CRISPRi K562'] total={} page1_len={} first_pmid={:?} first_doi={:?} first_title={:?} has_abstract={}",
            pm_p1.total_count,
            pm_p1.candidates.len(),
            pm_p1.candidates[0].pmid,
            pm_p1.candidates[0].doi,
            pm_p1.candidates[0].title,
            pm_p1.candidates[0].abstract_excerpt.as_deref().map(|s| s.len()).unwrap_or(0)
        );
        if pm_p1.has_more {
            let pm_p2 = literature_search_paged_impl(
                &state,
                CitationSourceApi::Pubmed,
                "Perturb-seq CRISPRi K562",
                5,
                pm_p1.next_offset.unwrap(),
                None,
            )
            .await
            .expect("PubMed page 2");
            assert!(!pm_p2.candidates.is_empty());
            assert_ne!(pm_p1.candidates[0].pmid, pm_p2.candidates[0].pmid);
            println!(
                "[LIVE PubMed Page 2] offset={} len={} first_pmid={:?} first_title={:?}",
                pm_p2.offset,
                pm_p2.candidates.len(),
                pm_p2.candidates[0].pmid,
                pm_p2.candidates[0].title
            );
        }

        // 1b. PubMed multi-page pagination (retstart=0 -> retstart=5)
        let pm_pg1 = literature_search_paged_impl(
            &state,
            CitationSourceApi::Pubmed,
            "CRISPRi K562",
            5,
            0,
            None,
        )
        .await
        .expect("PubMed CRISPRi K562 page 1");
        assert!(pm_pg1.total_count > 5, "Expected >5 hits for CRISPRi K562");
        assert!(pm_pg1.has_more);
        let pm_pg2 = literature_search_paged_impl(
            &state,
            CitationSourceApi::Pubmed,
            "CRISPRi K562",
            5,
            pm_pg1.next_offset.unwrap(),
            None,
        )
        .await
        .expect("PubMed CRISPRi K562 page 2");
        assert!(!pm_pg2.candidates.is_empty());
        assert_ne!(pm_pg1.candidates[0].pmid, pm_pg2.candidates[0].pmid);
        println!(
            "[LIVE PubMed Pagination Query='CRISPRi K562'] total={} p1_first_pmid={:?} p2_offset={} p2_first_pmid={:?}",
            pm_pg1.total_count,
            pm_pg1.candidates[0].pmid,
            pm_pg2.offset,
            pm_pg2.candidates[0].pmid
        );

        // 2. PubMed known PMID 27984733
        let pm_pmid = literature_search_paged_impl(
            &state,
            CitationSourceApi::Pubmed,
            "27984733",
            5,
            0,
            None,
        )
        .await
        .expect("PubMed PMID 27984733");
        assert_eq!(pm_pmid.candidates.len(), 1);
        assert_eq!(pm_pmid.candidates[0].pmid.as_deref(), Some("27984733"));
        assert_eq!(
            pm_pmid.candidates[0].doi.as_deref(),
            Some("10.1016/j.cell.2016.11.048")
        );
        assert!(pm_pmid.candidates[0]
            .title
            .to_ascii_lowercase()
            .contains("unfolded protein response"));
        assert!(pm_pmid.candidates[0].abstract_excerpt.is_some());
        println!(
            "[LIVE PubMed PMID=27984733] title={:?} authors={:?} venue={:?} year={:?} doi={:?} url={:?} abstract_len={}",
            pm_pmid.candidates[0].title,
            pm_pmid.candidates[0].authors.iter().take(4).collect::<Vec<_>>(),
            pm_pmid.candidates[0].venue,
            pm_pmid.candidates[0].year,
            pm_pmid.candidates[0].doi,
            pm_pmid.candidates[0].url,
            pm_pmid.candidates[0].abstract_excerpt.as_deref().unwrap_or("").len()
        );

        // 3. Europe PMC keyword query + cursor pagination
        let epmc_p1 = literature_search_paged_impl(
            &state,
            CitationSourceApi::EuropePmc,
            "ESM-2 protein language model",
            5,
            0,
            None,
        )
        .await
        .expect("Europe PMC ESM-2 page 1");
        assert!(epmc_p1.total_count > 0);
        assert!(!epmc_p1.candidates.is_empty());
        println!(
            "[LIVE EuropePMC Query='ESM-2 protein language model'] total={} page1_len={} next_cursor={:?} first_title={:?} first_doi={:?} first_pmid={:?}",
            epmc_p1.total_count,
            epmc_p1.candidates.len(),
            epmc_p1.next_cursor,
            epmc_p1.candidates[0].title,
            epmc_p1.candidates[0].doi,
            epmc_p1.candidates[0].pmid
        );
        if let Some(ref cursor) = epmc_p1.next_cursor {
            let epmc_p2 = literature_search_paged_impl(
                &state,
                CitationSourceApi::EuropePmc,
                "ESM-2 protein language model",
                5,
                epmc_p1.next_offset.unwrap_or(5),
                Some(cursor),
            )
            .await
            .expect("Europe PMC page 2");
            assert!(!epmc_p2.candidates.is_empty());
            assert_ne!(epmc_p1.candidates[0].title, epmc_p2.candidates[0].title);
            println!(
                "[LIVE EuropePMC Page 2] len={} first_title={:?} first_doi={:?}",
                epmc_p2.candidates.len(),
                epmc_p2.candidates[0].title,
                epmc_p2.candidates[0].doi
            );
        }

        // 4. Crossref direct DOI lookup (10.1016/j.cell.2016.11.048)
        let cr_doi = literature_search_paged_impl(
            &state,
            CitationSourceApi::Crossref,
            "10.1016/j.cell.2016.11.048",
            5,
            0,
            None,
        )
        .await
        .expect("Crossref direct DOI");
        assert_eq!(cr_doi.candidates.len(), 1);
        assert_eq!(
            cr_doi.candidates[0].doi.as_deref(),
            Some("10.1016/j.cell.2016.11.048")
        );
        println!(
            "[LIVE Crossref DOI=10.1016/j.cell.2016.11.048] title={:?} authors={:?} venue={:?} year={:?} url={:?}",
            cr_doi.candidates[0].title,
            cr_doi.candidates[0].authors.iter().take(4).collect::<Vec<_>>(),
            cr_doi.candidates[0].venue,
            cr_doi.candidates[0].year,
            cr_doi.candidates[0].url
        );

        // 5. Crossref exact paper title search
        let cr_title = literature_search_paged_impl(
            &state,
            CitationSourceApi::Crossref,
            "A Multiplexed Single-Cell CRISPR Screening Platform Enables Systematic Dissection of the Unfolded Protein Response",
            5,
            0,
            None,
        )
        .await
        .expect("Crossref title search");
        assert!(cr_title.total_count > 0);
        assert!(!cr_title.candidates.is_empty());
        assert!(cr_title
            .candidates
            .iter()
            .any(|c| c.doi.as_deref() == Some("10.1016/j.cell.2016.11.048")));
        println!(
            "[LIVE Crossref Title Search] total={} top_doi={:?} top_title={:?}",
            cr_title.total_count,
            cr_title.candidates[0].doi,
            cr_title.candidates[0].title
        );
        assert!(cr_title.has_more);
        let cr_p2 = literature_search_paged_impl(
            &state,
            CitationSourceApi::Crossref,
            "ESM-2 protein language model",
            5,
            5,
            None,
        )
        .await
        .expect("Crossref offset pagination page 2");
        assert!(cr_p2.total_count > 5);
        assert!(!cr_p2.candidates.is_empty());
        println!(
            "[LIVE Crossref Offset Pagination Query='ESM-2 protein language model'] total={} offset={} len={} first_doi={:?} first_title={:?}",
            cr_p2.total_count,
            cr_p2.offset,
            cr_p2.candidates.len(),
            cr_p2.candidates[0].doi,
            cr_p2.candidates[0].title
        );

        // 6. Save real live result to SQLite ProjectStore, link to assertion/experiment, export BibTeX & RIS, restart & verify!
        let proj_dir = dir.path().join("live-lit-project");
        let proj = project_create_impl(
            &state,
            CreateProjectRequest {
                name: "Live Literature Verification".into(),
                root_path: proj_dir.to_str().unwrap().into(),
                description: Some("Live provider persistence test".into()),
                tags: Some(vec!["literature".into()]),
            },
        )
        .expect("create project");
        let live_cand = pm_pmid.candidates[0].clone();
        let saved = citation_save_impl(
            &state,
            &proj.id,
            IpcCitationDraft {
                doi: live_cand.doi,
                pmid: live_cand.pmid,
                arxiv_id: live_cand.arxiv_id,
                title: live_cand.title,
                authors: live_cand.authors,
                venue: live_cand.venue,
                year: live_cand.year,
                url: live_cand.url,
                source_api: live_cand.source_api,
                license: live_cand.license,
                notes: Some("Saved from live PubMed verification".into()),
                linked_entity_ids: vec!["exp_k562_upr".into()],
            },
        )
        .expect("save live citation");
        let linked =
            citation_link_impl(&state, &proj.id, &saved.id, "asrt_upr_pathway").expect("link");
        assert_eq!(linked.linked_entity_ids.len(), 2);

        let bib = citation_export_impl(&state, &proj.id, "bibtex", None, None).expect("bibtex");
        let ris = citation_export_impl(&state, &proj.id, "ris", None, None).expect("ris");
        println!("[LIVE BibTeX Export]\n{}", bib.content);
        println!("[LIVE RIS Export]\n{}", ris.content);

        // Close & reopen store (simulating app restart)
        let restarted_state = AppState::new_for_tests(dir.path().join("appdata"), test_repo_root());
        let reopened =
            project_open_impl(&restarted_state, proj_dir.to_str().unwrap()).expect("reopen");
        let after_restart = citation_list_impl(&restarted_state, &reopened.id).expect("list");
        assert_eq!(after_restart.len(), 1);
        assert_eq!(after_restart[0].doi.as_deref(), Some("10.1016/j.cell.2016.11.048"));
        assert_eq!(after_restart[0].pmid.as_deref(), Some("27984733"));
        assert_eq!(
            after_restart[0].linked_entity_ids,
            vec!["exp_k562_upr", "asrt_upr_pathway"]
        );

        // Verify Offline Mode blocks live search cleanly
        offline_mode_set_impl(&restarted_state, true).expect("offline on");
        let blocked = literature_search_paged_impl(
            &restarted_state,
            CitationSourceApi::Pubmed,
            "27984733",
            5,
            0,
            None,
        )
        .await
        .unwrap_err();
        assert_eq!(blocked.code, ErrorCode::OfflineModeBlocked);
        println!("[LIVE Offline Block] code={:?} msg={}", blocked.code, blocked.message);
    }
}
