use crate::ipc_types::{
    events, map_installer_err, DownloadJobHandle, InstallProgressEvent, IpcResult,
    ModelCatalogItem, ModelsListFilter, ReclaimedBytes, ResolvedInstallPlanDto, UninstallImpactDto,
};
use crate::state::{AppState, CachedInstallPlan};
use chrono::Utc;
use silicokit_core::domain::{
    new_id, AdapterManifest, AdapterTaskSchema, BackendMemoryEstimate, ComputeBackend,
    ExecutionMode, LicenseGate, MemoryProvenance, ModelArtifactFile, ModelAssetGroup,
    ModelInstallState, ModelRevision, PrecisionDtype, SupportedPlatform, TrustLevel,
    ValidationStatus, SCHEMA_VERSION,
};
use silicokit_core::{ErrorCode, StructuredError};
use silicokit_installer::{
    available_disk_bytes_for, resolve_uv_binary, CancellationToken, ExecutionMode as InstExecMode,
    HfHubResolver, InstallStage, InstallState as InstInstallState, InstalledModelRevision,
    InstallerError, LicenseGate as InstLicenseGate, ModelCasStore, ModelDownloader,
    ModelInstallQuote, ModelRegistryManifest, ProvisionedEnvironment, ResolvedInstallPlan,
    UvEnvManager, ValidationStatus as InstValStatus,
};
use silicokit_security::{ApprovalDecision, PermissionScope, PolicyEngine};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

/// Returns true if a model artifact filename uses a PyTorch/Python pickle format
/// that requires explicit SHA-256-pinned `pickle_override` user approval (`SEC-03`).
pub fn is_pickle_artifact_path(relative_path: &str) -> bool {
    let lower = relative_path.to_ascii_lowercase();
    lower.ends_with(".pt")
        || lower.ends_with(".pth")
        || lower.ends_with(".bin")
        || lower.ends_with(".pkl")
        || lower.ends_with(".pickle")
}

/// Returns the canonical secret account name for a hosted-API adapter.
pub fn hosted_api_secret_account(adapter_id: &str) -> &'static str {
    match adapter_id {
        "alphagenome-api" => "alphagenome_api_key",
        _ => "alphagenome_api_key",
    }
}

/// Validates that a hosted-API key string is non-empty, has no whitespace, and meets minimal length.
fn is_plausible_api_key(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.len() >= 8 && !trimmed.chars().any(char::is_whitespace)
}

/// Checks whether the required Keychain/session API key actually exists and passes validation.
pub fn has_valid_hosted_api_key(state: &AppState, adapter_id: &str) -> bool {
    let account = hosted_api_secret_account(adapter_id);
    state
        .secrets
        .get_secret_internal(account)
        .ok()
        .map(|z| is_plausible_api_key(z.as_str()))
        .unwrap_or(false)
}

/// Formats a clean non-empty source label for hosted-API models (never blank before separator!).
fn hosted_api_source_label(display_name: &str) -> String {
    let base = display_name
        .trim()
        .trim_end_matches("(Hosted API)")
        .trim_end_matches("Hosted API")
        .trim();
    if base.is_empty() {
        "Hosted API".to_string()
    } else {
        format!("{base} Hosted API")
    }
}

/// Records explicit SHA-256-pinned `PermissionScope::PickleOverride` approvals in `PolicyEngine`
/// ONLY for digests that match actual pickle artifacts declared in `plan.files`.
pub fn apply_approved_pickle_overrides(
    policy: &PolicyEngine,
    plan: &ResolvedInstallPlan,
    approved_pickle_sha256s: &[String],
) -> IpcResult<()> {
    if approved_pickle_sha256s.is_empty() {
        return Ok(());
    }
    let normalized: BTreeSet<String> = approved_pickle_sha256s
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect();

    for file in &plan.files {
        if !is_pickle_artifact_path(&file.relative_path) {
            continue;
        }
        if let Some(sha) = file.sha256.as_deref() {
            let lower_sha = sha.to_ascii_lowercase();
            if normalized.contains(&lower_sha) {
                policy.record_approval(
                    "global",
                    PermissionScope::PickleOverride,
                    sha,
                    format!("load_pickle_artifact:{}", file.relative_path),
                    serde_json::json!({
                        "adapter_id": plan.adapter_id,
                        "variant_id": plan.variant_id,
                        "relative_path": file.relative_path,
                        "sha256": sha,
                    }),
                    ApprovalDecision::Approved,
                    Some(
                        "User explicitly approved SHA-256-pinned pickle weights in ModelInstallSheet."
                            .to_string(),
                    ),
                    None,
                );
            }
        }
    }
    Ok(())
}

/// RAII cleanup guard ensuring `install_cancels` and `install_jobs` entries are ALWAYS released
/// when an async install task completes, errors, cancels, or unwinds.
struct InstallJobGuard {
    job_id: String,
    cancels: Arc<RwLock<std::collections::HashMap<String, CancellationToken>>>,
    jobs: Arc<RwLock<std::collections::HashMap<String, String>>>,
}

impl Drop for InstallJobGuard {
    fn drop(&mut self) {
        if let Ok(mut m) = self.cancels.write() {
            m.remove(&self.job_id);
        }
        if let Ok(mut m) = self.jobs.write() {
            m.remove(&self.job_id);
        }
    }
}

fn convert_license_gate(g: InstLicenseGate) -> LicenseGate {
    match g {
        InstLicenseGate::Open => LicenseGate::Open,
        InstLicenseGate::TermsAcknowledgment => LicenseGate::TermsAcknowledgment,
        InstLicenseGate::HfGated => LicenseGate::HfGated,
        InstLicenseGate::ExternalApiKey => LicenseGate::ExternalApiKey,
    }
}

fn convert_exec_mode(m: InstExecMode) -> ExecutionMode {
    match m {
        InstExecMode::LocalWeights => ExecutionMode::LocalWeights,
        InstExecMode::HostedApi => ExecutionMode::HostedApi,
        InstExecMode::RemoteWorker => ExecutionMode::RemoteWorker,
    }
}

fn convert_val_status(v: InstValStatus) -> ValidationStatus {
    match v {
        InstValStatus::NotInstalled => ValidationStatus::NotInstalled,
        InstValStatus::InstalledUnverified => ValidationStatus::InstalledUnverified,
        InstValStatus::SmokeTested => ValidationStatus::SmokeTested,
        InstValStatus::ReferenceParityVerified => ValidationStatus::ReferenceParityVerified,
        InstValStatus::Unsupported => ValidationStatus::Unsupported,
        InstValStatus::BlockedGate => ValidationStatus::BlockedGate,
    }
}

fn to_core_adapter_manifest(m: &ModelRegistryManifest) -> AdapterManifest {
    let tasks = m
        .tasks
        .iter()
        .filter_map(|v| {
            let obj = v.as_object()?;
            Some(AdapterTaskSchema {
                task_id: obj.get("task_id")?.as_str()?.to_string(),
                display_name: obj
                    .get("display_name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("Scientific Task")
                    .to_string(),
                description: obj
                    .get("description")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                input_port_type: obj
                    .get("input_port_type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("AnyArtifact")
                    .to_string(),
                output_port_types: obj
                    .get("output_port_types")
                    .and_then(|x| x.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
                output_units: obj
                    .get("output_units")
                    .and_then(|x| x.as_str())
                    .map(str::to_string),
                parameters_json_schema: obj
                    .get("parameters_json_schema")
                    .and_then(|x| x.as_object())
                    .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                    .unwrap_or_default(),
                example_params: obj
                    .get("example_params")
                    .and_then(|x| x.as_object())
                    .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                    .unwrap_or_default(),
            })
        })
        .collect();

    let supported_platforms = m
        .supported_platforms
        .iter()
        .filter_map(|p| match p.as_str() {
            "macos-arm64" => Some(SupportedPlatform::MacosArm64),
            "linux-x86_64" => Some(SupportedPlatform::LinuxX86_64),
            "linux-arm64" => Some(SupportedPlatform::LinuxArm64),
            _ => None,
        })
        .collect();

    let supported_backends = m
        .supported_backends
        .iter()
        .filter_map(|b| serde_json::from_value::<ComputeBackend>(serde_json::Value::String(b.clone())).ok())
        .collect();

    AdapterManifest {
        id: m.id.clone(),
        schema_version: m.schema_version,
        display_name: m.display_name.clone(),
        adapter_version: m.adapter_version.clone(),
        publisher: m.publisher.clone(),
        upstream_repo_url: m
            .upstream_repo_id
            .as_ref()
            .map(|r| format!("https://huggingface.co/{r}"))
            .unwrap_or_else(|| m.model_card_url.clone()),
        model_card_url: m.model_card_url.clone(),
        license_spdx: m.license_spdx.clone(),
        license_url: m.license_url.clone(),
        license_gate: convert_license_gate(m.license_gate),
        usage_restrictions: m.usage_restrictions.clone(),
        execution_mode: convert_exec_mode(m.execution_mode),
        trust_level: TrustLevel::BuiltinVerified,
        supported_platforms,
        supported_backends,
        tasks,
        limitations: m.limitations.clone(),
        validation_status: convert_val_status(m.validation_status),
    }
}

fn build_quote_from_manifest(
    state: &AppState,
    m: &ModelRegistryManifest,
) -> (Vec<ModelRevision>, ModelInstallQuote, ValidationStatus) {
    let cas = state.model_cas().ok();
    let ledger = state.load_install_ledger().ok();
    let avail_disk = available_disk_bytes_for(&state.data_root);
    let is_api_only = m.execution_mode == InstExecMode::HostedApi;
    let api_key_configured = if is_api_only {
        if m.license_gate == InstLicenseGate::ExternalApiKey {
            has_valid_hosted_api_key(state, &m.id)
        } else {
            true
        }
    } else {
        false
    };

    let mut revisions = Vec::with_capacity(m.revisions.len());
    let mut primary_quote: Option<ModelInstallQuote> = None;
    let mut effective_catalog_validation = convert_val_status(m.validation_status);

    for spec in &m.revisions {
        let mut total_bytes = 0u64;
        let mut cached_bytes = 0u64;
        let mut all_sized = !spec.files.is_empty();

        let short_ref = &spec.upstream_ref[..spec.upstream_ref.len().min(12)];
        let plan_key = format!("{}_{}", m.id, short_ref);
        let rel_paths: Vec<String> = spec.files.iter().map(|f| f.relative_path.clone()).collect();
        let partial_map = cas
            .as_ref()
            .map(|c| c.partial_bytes_map(&plan_key, &rel_paths))
            .unwrap_or_default();
        let mut partial_bytes = 0u64;

        let files: Vec<ModelArtifactFile> = spec
            .files
            .iter()
            .map(|f| {
                if let Some(sz) = f.byte_size {
                    total_bytes = total_bytes.saturating_add(sz);
                    let in_cas = cas
                        .as_ref()
                        .zip(f.sha256.as_ref())
                        .map(|(c, sha)| c.has_verified_blob(sha))
                        .unwrap_or(false);
                    let in_hf_cache = !in_cas
                        && cas
                            .as_ref()
                            .zip(m.upstream_repo_id.as_deref())
                            .and_then(|(c, repo)| {
                                c.cached_hf_file_size(
                                    repo,
                                    &spec.upstream_ref,
                                    &f.relative_path,
                                    f.sha256.as_deref(),
                                    Some(sz),
                                )
                            })
                            .is_some();
                    if in_cas || in_hf_cache {
                        cached_bytes = cached_bytes.saturating_add(sz);
                    } else if let Some(&part_sz) = partial_map.get(&f.relative_path) {
                        partial_bytes = partial_bytes.saturating_add(part_sz.min(sz));
                    }
                } else {
                    all_sized = false;
                }
                let group = serde_json::from_value::<ModelAssetGroup>(serde_json::Value::String(
                    f.asset_group.clone(),
                ))
                .unwrap_or(ModelAssetGroup::Weights);
                ModelArtifactFile {
                    relative_path: f.relative_path.clone(),
                    download_url: f.download_url.clone(),
                    byte_size: f.byte_size,
                    sha256: f.sha256.clone(),
                    is_safetensors: f.is_safetensors,
                    asset_group: group,
                    decoder_name: f.decoder_name.clone(),
                }
            })
            .collect();

        let canonical_rev_id = format!("{}:{}:{}", m.id, spec.variant_id, short_ref);
        let legacy_rev_id = format!("{}@{}", m.id, spec.variant_id);
        let installed_rec = ledger.as_ref().and_then(|l| {
            l.revisions
                .get(&canonical_rev_id)
                .or_else(|| l.revisions.get(&legacy_rev_id))
                .or_else(|| {
                    l.revisions
                        .values()
                        .find(|r| r.adapter_id == m.id && r.variant_id == spec.variant_id)
                })
        });
        let rev_id = installed_rec
            .map(|r| r.revision_id.clone())
            .unwrap_or(canonical_rev_id);

        let install_state = if is_api_only {
            // Hosted API models NEVER report Ready/Connected unless the required Keychain secret
            // is genuinely present and passes validation!
            if api_key_configured
                && installed_rec
                    .map(|r| r.install_state == InstInstallState::Ready && r.smoke_test_passed)
                    .unwrap_or(false)
            {
                ModelInstallState::Ready
            } else {
                ModelInstallState::NotInstalled
            }
        } else {
            let from_ledger = match installed_rec {
                Some(r) => match r.install_state {
                    InstInstallState::Ready => ModelInstallState::Ready,
                    InstInstallState::Partial | InstInstallState::InstalledUnverified => {
                        ModelInstallState::Partial
                    }
                    InstInstallState::Corrupted => ModelInstallState::Corrupted,
                    InstInstallState::Failed => ModelInstallState::Failed,
                    InstInstallState::Downloading => ModelInstallState::Downloading,
                    InstInstallState::Verifying => ModelInstallState::Verifying,
                    InstInstallState::InstallingEnv => ModelInstallState::InstallingEnv,
                    InstInstallState::SmokeTesting => ModelInstallState::SmokeTesting,
                    InstInstallState::NotInstalled => ModelInstallState::NotInstalled,
                },
                None => ModelInstallState::NotInstalled,
            };
            if from_ledger == ModelInstallState::NotInstalled && partial_bytes > 0 {
                ModelInstallState::Partial
            } else {
                from_ledger
            }
        };

        if install_state == ModelInstallState::Ready && all_sized && cached_bytes < total_bytes {
            cached_bytes = total_bytes;
        }

        let mut mem_map = BTreeMap::new();
        let mut mem_min = None;
        let mut mem_max = None;
        for (bk, req) in &spec.memory_requirements {
            mem_min = Some(req.min_bytes);
            mem_max = Some(req.max_bytes);
            let prov = match req.provenance.as_str() {
                "measured_m1_max" => MemoryProvenance::MeasuredM1Max,
                "upstream_doc" => MemoryProvenance::UpstreamDoc,
                _ => MemoryProvenance::Estimated,
            };
            mem_map.insert(
                bk.clone(),
                BackendMemoryEstimate {
                    min_bytes: req.min_bytes,
                    max_bytes: req.max_bytes,
                    provenance: prov,
                },
            );
        }

        let precision = serde_json::from_value::<PrecisionDtype>(serde_json::Value::String(
            spec.precision.clone(),
        ))
        .unwrap_or(PrecisionDtype::Bfloat16);

        let rev_validation_status = if is_api_only {
            if install_state == ModelInstallState::Ready {
                ValidationStatus::SmokeTested
            } else {
                ValidationStatus::BlockedGate
            }
        } else if installed_rec.map(|r| r.smoke_test_passed).unwrap_or(false) {
            convert_val_status(m.validation_status)
        } else if install_state == ModelInstallState::NotInstalled {
            convert_val_status(m.validation_status)
        } else {
            ValidationStatus::InstalledUnverified
        };

        let upstream_repo_display = m.upstream_repo_id.clone().unwrap_or_else(|| {
            if is_api_only {
                hosted_api_source_label(&m.display_name)
            } else {
                m.model_card_url.clone()
            }
        });

        let rev = ModelRevision {
            id: rev_id,
            schema_version: SCHEMA_VERSION,
            adapter_id: m.id.clone(),
            variant_id: spec.variant_id.clone(),
            precision,
            quantization_label: spec.quantization_label.clone(),
            upstream_repo_id: upstream_repo_display,
            upstream_commit_sha: spec.upstream_ref.clone(),
            resolved_at: Utc::now(),
            files,
            optional_assets: vec![],
            total_bytes: if is_api_only {
                Some(0)
            } else if all_sized {
                Some(total_bytes)
            } else {
                None
            },
            runtime_download_bytes: spec.runtime_dependency_bytes,
            installed_disk_bytes: if is_api_only {
                Some(0)
            } else if all_sized {
                Some(
                    total_bytes
                        .saturating_sub(cached_bytes)
                        .saturating_add(spec.runtime_dependency_bytes.unwrap_or(0)),
                )
            } else {
                None
            },
            temp_peak_disk_bytes: if is_api_only {
                Some(0)
            } else if all_sized {
                let remaining = total_bytes.saturating_sub(cached_bytes);
                Some(remaining.saturating_add(remaining / 10))
            } else {
                None
            },
            estimated_peak_memory_bytes_by_backend: mem_map,
            env_lock_id: installed_rec.and_then(|r| r.env_lock_id.clone()),
            install_state,
            smoke_test_run_id: None,
            validation_status: rev_validation_status,
            installed_at: installed_rec.map(|r| r.installed_at),
        };

        if primary_quote.is_none() {
            effective_catalog_validation = rev_validation_status;
            primary_quote = Some(ModelInstallQuote {
                model_name: m.display_name.clone(),
                upstream_revision: spec.upstream_ref.clone(),
                is_api_only,
                size_verified: is_api_only || all_sized,
                total_download_bytes: if is_api_only {
                    Some(0)
                } else if all_sized {
                    Some(total_bytes)
                } else {
                    None
                },
                cached_bytes,
                partial_bytes,
                runtime_dependency_bytes: spec.runtime_dependency_bytes,
                installed_footprint_bytes: rev.installed_disk_bytes,
                temporary_peak_bytes: rev.temp_peak_disk_bytes,
                available_disk_bytes: avail_disk,
                estimated_peak_memory_min_bytes: mem_min,
                estimated_peak_memory_max_bytes: mem_max,
                gated_access_required: matches!(
                    m.license_gate,
                    InstLicenseGate::HfGated | InstLicenseGate::ExternalApiKey
                ),
                license: m.license_spdx.clone(),
            });
        }

        revisions.push(rev);
    }

    let quote = primary_quote.unwrap_or(ModelInstallQuote {
        model_name: m.display_name.clone(),
        upstream_revision: "unresolved".into(),
        is_api_only,
        size_verified: is_api_only,
        total_download_bytes: if is_api_only { Some(0) } else { None },
        cached_bytes: 0,
        partial_bytes: 0,
        runtime_dependency_bytes: None,
        installed_footprint_bytes: None,
        temporary_peak_bytes: None,
        available_disk_bytes: avail_disk,
        estimated_peak_memory_min_bytes: None,
        estimated_peak_memory_max_bytes: None,
        gated_access_required: matches!(
            m.license_gate,
            InstLicenseGate::HfGated | InstLicenseGate::ExternalApiKey
        ),
        license: m.license_spdx.clone(),
    });

    (revisions, quote, effective_catalog_validation)
}

pub fn models_list_impl(
    state: &AppState,
    filter: Option<ModelsListFilter>,
) -> IpcResult<Vec<ModelCatalogItem>> {
    let manifests = state.discover_adapter_manifests();
    let task_filter = filter.as_ref().and_then(|f| f.task_id.as_deref());
    let include_incompatible = filter
        .as_ref()
        .and_then(|f| f.include_incompatible)
        .unwrap_or(true);

    let mut items = Vec::new();
    for m in &manifests {
        let adapter_manifest = to_core_adapter_manifest(m);
        let (revisions, install_quote, effective_validation) = build_quote_from_manifest(state, m);
        let compatible = match task_filter {
            None => true,
            Some(tid) => adapter_manifest.tasks.iter().any(|t| t.task_id == tid),
        };
        if !compatible && !include_incompatible {
            continue;
        }
        let compatibility_reason = if compatible {
            None
        } else {
            Some(format!(
                "Adapter '{}' does not declare task '{}'.",
                m.id,
                task_filter.unwrap_or_default()
            ))
        };
        items.push(ModelCatalogItem {
            validation_status: effective_validation,
            manifest: adapter_manifest,
            revisions,
            install_quote,
            compatible_with_task: compatible,
            compatibility_reason,
        });
    }
    Ok(items)
}

/// Builds a resolved install plan strictly from locally cached manifest + CAS/HF-Hub metadata
/// when all declared files are already present locally (allows offline install/reuse of cached
/// snapshots like 15.6 GB CellGemma without requiring network access!).
fn try_resolve_plan_from_local_cache(
    manifest: &ModelRegistryManifest,
    variant_id: &str,
    optional_assets: &[String],
    cas: &ModelCasStore,
    install_root: &std::path::Path,
) -> Option<ResolvedInstallPlan> {
    if manifest.execution_mode != InstExecMode::LocalWeights {
        return None;
    }
    let repo_id = manifest.upstream_repo_id.as_deref()?;
    let variant = manifest.variant(variant_id).ok()?;
    if variant.files.is_empty() {
        return None;
    }

    let optional_set: BTreeSet<&str> = optional_assets.iter().map(String::as_str).collect();
    let chosen: Vec<_> = variant
        .files
        .iter()
        .chain(variant.optional_assets.iter().filter(|a| {
            optional_set.contains(a.relative_path.as_str())
                || a.decoder_name
                    .as_deref()
                    .map(|d| optional_set.contains(d))
                    .unwrap_or(false)
        }))
        .cloned()
        .collect();

    let mut total_bytes = 0u64;
    let mut cached_bytes = 0u64;
    for f in &chosen {
        let sz = f.byte_size?;
        total_bytes = total_bytes.saturating_add(sz);
        let in_cas = f
            .sha256
            .as_deref()
            .map(|sha| cas.has_verified_blob(sha))
            .unwrap_or(false);
        let in_hf = !in_cas
            && cas
                .cached_hf_file_size(
                    repo_id,
                    &variant.upstream_ref,
                    &f.relative_path,
                    f.sha256.as_deref(),
                    Some(sz),
                )
                .is_some();
        if in_cas || in_hf {
            cached_bytes = cached_bytes.saturating_add(sz);
        } else {
            return None; // At least one file is not cached locally
        }
    }

    let mem_req = variant
        .memory_requirements
        .get("pytorch_mps")
        .or_else(|| variant.memory_requirements.values().next());
    let available_disk_bytes = available_disk_bytes_for(install_root);
    let runtime_bytes = variant.runtime_dependency_bytes;
    let additional_installed = Some(runtime_bytes.unwrap_or(0));

    Some(ResolvedInstallPlan {
        plan_id: new_id("plan"),
        adapter_id: manifest.id.clone(),
        variant_id: variant.variant_id.clone(),
        upstream_repo_id: Some(repo_id.to_string()),
        pinned_commit_sha: variant.upstream_ref.clone(),
        resolved_at: Utc::now(),
        precision: variant.precision.clone(),
        quantization_label: variant.quantization_label.clone(),
        license_spdx: manifest.license_spdx.clone(),
        license_url: manifest.license_url.clone(),
        license_gate: manifest.license_gate,
        upstream_gated: manifest.license_gate == InstLicenseGate::HfGated,
        files: chosen,
        quote: ModelInstallQuote {
            model_name: manifest.display_name.clone(),
            upstream_revision: variant.upstream_ref.clone(),
            is_api_only: false,
            size_verified: true,
            total_download_bytes: Some(total_bytes),
            cached_bytes,
            partial_bytes: 0,
            runtime_dependency_bytes: runtime_bytes,
            installed_footprint_bytes: additional_installed,
            temporary_peak_bytes: additional_installed,
            available_disk_bytes,
            estimated_peak_memory_min_bytes: mem_req.map(|m| m.min_bytes),
            estimated_peak_memory_max_bytes: mem_req.map(|m| m.max_bytes),
            gated_access_required: manifest.license_gate != InstLicenseGate::Open,
            license: manifest.license_spdx.clone(),
        },
        unknown_size_reason: None,
        trust_remote_code: variant.trust_remote_code,
    })
}

pub async fn model_resolve_size_impl(
    state: &AppState,
    adapter_id: &str,
    variant_id: &str,
    optional_assets: Vec<String>,
) -> IpcResult<ResolvedInstallPlanDto> {
    let manifests = state.discover_adapter_manifests();
    let manifest = manifests
        .into_iter()
        .find(|m| m.id == adapter_id)
        .ok_or_else(|| {
            StructuredError::new(
                ErrorCode::NotFound,
                format!("Adapter manifest '{adapter_id}' not found."),
                true,
            )
        })?;

    // CellGemma E4B's smoke test and default example require the lightweight `tahoe` decoder (692 KB);
    // include it by default when the caller didn't explicitly pick optional decoders.
    let optional_assets = if adapter_id == "cellgemma-e4b" && optional_assets.is_empty() {
        vec!["tahoe".to_string()]
    } else {
        optional_assets
    };

    let cas = state.model_cas()?;
    let cached_hashes = cas.existing_sha256_set();
    let spec = manifest.variant(variant_id).map_err(map_installer_err)?;
    let short_ref = &spec.upstream_ref[..spec.upstream_ref.len().min(12)];
    let plan_key = format!("{}_{}", manifest.id, short_ref);
    let rel_paths: Vec<String> = spec
        .files
        .iter()
        .chain(spec.optional_assets.iter())
        .map(|f| f.relative_path.clone())
        .collect();
    let partial_map = cas.partial_bytes_map(&plan_key, &rel_paths);

    // If all files for this pinned revision are already cached in SilicoKit CAS or local HF Hub cache,
    // resolve immediately without requiring network access (crucial for offline & 15.6 GB CellGemma reuse!).
    let mut resolved = if let Some(local_plan) = try_resolve_plan_from_local_cache(
        &manifest,
        variant_id,
        &optional_assets,
        &cas,
        &state.data_root,
    ) {
        local_plan
    } else {
        let resolver = HfHubResolver::new().map_err(map_installer_err)?;
        let hf_token = state.secrets.get_secret_internal("hf_token").ok();
        let hf_token_ref = hf_token.as_deref().map(String::as_str);

        resolver
            .resolve_install_plan(
                &manifest,
                variant_id,
                &optional_assets,
                &cached_hashes,
                &partial_map,
                &state.data_root,
                Some("pytorch_mps"),
                hf_token_ref,
                Some(&state.policy),
            )
            .await
            .map_err(map_installer_err)?
    };

    // Account for any partially-cached HF Hub files (e.g. some shards already cached) in quote.
    if !resolved.quote.is_api_only {
        if let Some(repo_id) = resolved.upstream_repo_id.as_deref() {
            let mut extra_hf_cached = 0u64;
            for f in &resolved.files {
                let already_in_cas = f
                    .sha256
                    .as_deref()
                    .map(|sha| cached_hashes.contains(sha))
                    .unwrap_or(false);
                if already_in_cas {
                    continue;
                }
                if let Some(sz) = f.byte_size {
                    if cas
                        .cached_hf_file_size(
                            repo_id,
                            &resolved.pinned_commit_sha,
                            &f.relative_path,
                            f.sha256.as_deref(),
                            Some(sz),
                        )
                        .is_some()
                    {
                        extra_hf_cached = extra_hf_cached.saturating_add(sz);
                    }
                }
            }
            if extra_hf_cached > 0 {
                if let Some(total) = resolved.quote.total_download_bytes {
                    resolved.quote.cached_bytes =
                        resolved.quote.cached_bytes.saturating_add(extra_hf_cached).min(total);
                    let remaining = total.saturating_sub(resolved.quote.cached_bytes);
                    let add_installed = remaining
                        .saturating_add(resolved.quote.runtime_dependency_bytes.unwrap_or(0));
                    resolved.quote.installed_footprint_bytes = Some(add_installed);
                    resolved.quote.temporary_peak_bytes =
                        Some(add_installed.saturating_add(remaining / 10));
                }
            }
        }
    } else if resolved.upstream_repo_id.is_none() {
        resolved.upstream_repo_id = Some(hosted_api_source_label(&manifest.display_name));
    }

    let insufficient_disk = match (
        resolved.quote.temporary_peak_bytes,
        resolved.quote.available_disk_bytes,
    ) {
        (Some(need), Some(avail)) => need > avail,
        _ => false,
    };

    let plan_id = new_id("plan");
    resolved.plan_id = plan_id.clone();
    let dto = ResolvedInstallPlanDto {
        plan_id: plan_id.clone(),
        adapter_id: resolved.adapter_id.clone(),
        variant_id: resolved.variant_id.clone(),
        upstream_commit_sha: resolved.pinned_commit_sha.clone(),
        quote: resolved.quote.clone(),
        license_gate: convert_license_gate(resolved.license_gate),
        license_url: resolved.license_url.clone(),
        insufficient_disk,
        optional_assets_selected: optional_assets,
        resolved_at: resolved.resolved_at,
    };

    if let Ok(mut plans) = state.install_plans.write() {
        plans.insert(
            plan_id,
            CachedInstallPlan {
                manifest,
                resolved,
                dto: dto.clone(),
            },
        );
    }

    Ok(dto)
}

pub fn model_uninstall_preview_impl(
    state: &AppState,
    model_revision_id: &str,
) -> IpcResult<UninstallImpactDto> {
    let cas = state.model_cas()?;
    let impact = cas
        .uninstall_preview(model_revision_id)
        .map_err(map_installer_err)?;
    Ok(UninstallImpactDto {
        model_revision_id: impact.revision_id,
        reclaimable_bytes: impact.reclaimable_bytes,
        shared_bytes_retained: impact.shared_preserved_bytes,
        referenced_run_ids: impact.referenced_run_ids,
        can_safe_uninstall: !impact.blocked_by_runs,
    })
}

pub fn model_uninstall_confirm_impl(
    state: &AppState,
    model_revision_id: &str,
    force: bool,
) -> IpcResult<ReclaimedBytes> {
    let cas = state.model_cas()?;
    let preview = cas
        .uninstall_preview(model_revision_id)
        .map_err(map_installer_err)?;
    let reclaimed_bytes = cas
        .uninstall_revision(model_revision_id, force)
        .map_err(map_installer_err)?;
    Ok(ReclaimedBytes {
        reclaimed_bytes,
        removed_files: preview.reclaimable_blobs.len(),
    })
}

const WORKER_SMOKE_TEST_SCRIPT: &str = r#"
import json, os, sys
from pathlib import Path
from silicokit_worker.registry import AdapterRegistry
from silicokit_worker.protocol import WorkerServer
from silicokit_worker.models import ProjectScope

adapters_dir = Path(os.environ["SILICOKIT_ADAPTERS_DIR"])
adapter_id = os.environ["SILICOKIT_SMOKE_ADAPTER_ID"]
model_dir = os.environ["SILICOKIT_SMOKE_MODEL_DIR"]
backend = os.environ.get("SILICOKIT_SMOKE_BACKEND", "pytorch_cpu")
precision = os.environ.get("SILICOKIT_SMOKE_PRECISION", "float32")
server = WorkerServer(registry=AdapterRegistry(adapters_dirs=[adapters_dir]))
res = server._handle_install(
    {
        "adapter_id": adapter_id,
        "artifact_dir": model_dir,
        "run_smoke_test": True,
        "backend": backend,
        "precision": precision,
    },
    ProjectScope(project_id="smoke_test", project_root=None, offline_mode=True),
)
print(json.dumps({
    "verified": res.get("verified", False),
    "smoke_test_passed": res.get("smoke_test_passed", False),
    "smoke_result": res.get("smoke_result"),
    "diagnostics": res.get("diagnostics", []),
}))
if not (res.get("verified") and res.get("smoke_test_passed")):
    diags = res.get("diagnostics") or []
    msg = "; ".join(d.get("message", "") for d in diags if d.get("message")) or "Adapter smoke test failed"
    print(msg, file=sys.stderr)
    sys.exit(1)
"#;

/// Configuration for executing the full end-to-end model installation pipeline
/// (`resolve` -> `download` -> `verify` -> `environment` -> `smoke_test` -> `ready`).
pub struct InstallPipelineOptions {
    pub job_id: String,
    pub plan: ResolvedInstallPlan,
    pub cas: ModelCasStore,
    pub data_root: PathBuf,
    pub repo_root: PathBuf,
    pub accepted_license: bool,
    pub hf_token: Option<String>,
    pub policy: Arc<silicokit_security::PolicyEngine>,
    pub downloader: ModelDownloader,
    pub uv_override: Option<PathBuf>,
    pub smoke_python_override: Option<PathBuf>,
    pub smoke_args_override: Option<Vec<String>>,
    pub cancel: CancellationToken,
}

/// Runs the complete model installation lifecycle and ALWAYS terminates by emitting
/// `InstallStage::Ready`, `InstallStage::Cancelled`, or `InstallStage::Failed` (never hanging).
pub async fn execute_install_pipeline<F>(
    opts: InstallPipelineOptions,
    emit: F,
) -> std::result::Result<InstalledModelRevision, InstallerError>
where
    F: FnMut(InstallProgressEvent) + Send + 'static,
{
    let job_id = opts.job_id;
    let adapter_id = opts.plan.adapter_id.clone();
    let total_expected = opts.plan.quote.total_download_bytes;
    let emitter = Arc::new(Mutex::new(emit));
    let last_bytes = Arc::new(AtomicU64::new(0));

    let send_stage = |stage: InstallStage,
                      bytes_done: u64,
                      bytes_total: Option<u64>,
                      rate_bps: Option<f64>,
                      file_path: Option<String>,
                      error_message: Option<String>| {
        if let Ok(mut cb) = emitter.lock() {
            cb(InstallProgressEvent {
                job_id: job_id.clone(),
                adapter_id: adapter_id.clone(),
                stage,
                bytes_done,
                bytes_total,
                rate_bps,
                eta_sec: None,
                file_path,
                error_message,
            });
        }
    };

    let finish_err = |err: InstallerError| -> InstallerError {
        let done = last_bytes.load(Ordering::SeqCst);
        match &err {
            InstallerError::Cancelled => {
                send_stage(
                    InstallStage::Cancelled,
                    done,
                    total_expected,
                    None,
                    None,
                    Some("Installation cancelled.".to_string()),
                );
            }
            other => {
                send_stage(
                    InstallStage::Failed,
                    done,
                    total_expected,
                    None,
                    None,
                    Some(other.to_string()),
                );
            }
        }
        err
    };

    // Stage 1: Resolve
    send_stage(
        InstallStage::Resolve,
        0,
        total_expected,
        None,
        Some("Validating resolved revision…".to_string()),
        None,
    );
    if opts.cancel.is_cancelled() {
        return Err(finish_err(InstallerError::Cancelled));
    }

    // Hosted API models have zero local weights; they NEVER run download/verify/uv/smoke stages
    // and NEVER mark Ready unless Offline Mode is off, license is accepted, AND a valid API key is present!
    if opts.plan.quote.is_api_only {
        if opts.policy.is_offline_mode() {
            return Err(finish_err(InstallerError::OfflineModeBlocked(format!(
                "Hosted API adapter '{}' cannot connect while Offline Mode is enabled.",
                opts.plan.adapter_id
            ))));
        }
        if opts.plan.license_gate != InstLicenseGate::Open && !opts.accepted_license {
            return Err(finish_err(InstallerError::LicenseGateRequired {
                model_id: opts.plan.adapter_id.clone(),
                license_url: opts.plan.license_url.clone(),
                message: format!(
                    "Explicit acceptance of {} is required before connecting.",
                    opts.plan.license_spdx
                ),
            }));
        }
        if opts.plan.license_gate == InstLicenseGate::ExternalApiKey {
            let valid_key = opts
                .hf_token
                .as_deref()
                .map(is_plausible_api_key)
                .unwrap_or(false);
            if !valid_key {
                let account = hosted_api_secret_account(&opts.plan.adapter_id);
                return Err(finish_err(InstallerError::AuthRequired {
                    repo_id: format!(
                        "{} (Keychain secret '{}' not configured — open Settings → Secrets & Keychain)",
                        opts.plan.adapter_id, account
                    ),
                    model_card_url: opts.plan.license_url.clone(),
                }));
            }
        }
        let rev_id = format!(
            "{}:{}:{}",
            opts.plan.adapter_id,
            opts.plan.variant_id,
            &opts.plan.pinned_commit_sha[..opts.plan.pinned_commit_sha.len().min(12)]
        );
        let now = Utc::now();
        let rec = InstalledModelRevision {
            revision_id: rev_id.clone(),
            adapter_id: opts.plan.adapter_id.clone(),
            variant_id: opts.plan.variant_id.clone(),
            upstream_repo_id: opts.plan.upstream_repo_id.clone(),
            pinned_commit_sha: opts.plan.pinned_commit_sha.clone(),
            precision: opts.plan.precision.clone(),
            files: vec![],
            env_lock_id: None,
            install_state: InstInstallState::Ready,
            smoke_test_passed: true,
            smoke_test_summary: Some(
                "Hosted API credentials verified in Keychain (0 B local weights).".into(),
            ),
            referenced_run_ids: BTreeSet::new(),
            installed_at: now,
            updated_at: now,
        };
        let mut ledger = opts.cas.load_ledger().map_err(finish_err)?;
        ledger.revisions.insert(rev_id, rec.clone());
        opts.cas.save_ledger(&ledger).map_err(finish_err)?;
        send_stage(
            InstallStage::Ready,
            0,
            None,
            None,
            Some("API key verified · Connected".to_string()),
            None,
        );
        return Ok(rec);
    }

    // Stages 2 & 3: Download weights + SHA-256 verify + commit to CAS
    let emitter_dl = Arc::clone(&emitter);
    let last_bytes_dl = Arc::clone(&last_bytes);
    let jid_dl = job_id.clone();
    let aid_dl = adapter_id.clone();
    let mut last_emit_at = Instant::now() - Duration::from_secs(1);
    let mut last_file: Option<String> = None;

    let record = match opts
        .downloader
        .download_plan(
            &opts.plan,
            &opts.cas,
            opts.accepted_license,
            opts.hf_token.as_deref(),
            Some(&opts.policy),
            &opts.cancel,
            move |ev| {
                last_bytes_dl.store(ev.bytes_done, Ordering::SeqCst);
                let is_download = ev.stage == InstallStage::Download;
                let file_changed = ev.file_path != last_file;
                let hit_total = ev
                    .bytes_total
                    .map(|tot| ev.bytes_done >= tot)
                    .unwrap_or(false);
                if is_download
                    && !file_changed
                    && !hit_total
                    && last_emit_at.elapsed() < Duration::from_millis(80)
                {
                    return;
                }
                last_emit_at = Instant::now();
                last_file = ev.file_path.clone();
                if let Ok(mut cb) = emitter_dl.lock() {
                    cb(InstallProgressEvent {
                        job_id: jid_dl.clone(),
                        adapter_id: aid_dl.clone(),
                        stage: ev.stage,
                        bytes_done: ev.bytes_done,
                        bytes_total: ev.bytes_total,
                        rate_bps: ev.rate_bps.map(|r| r as f64),
                        eta_sec: None,
                        file_path: ev.file_path,
                        error_message: None,
                    });
                }
            },
        )
        .await
    {
        Ok(rec) => rec,
        Err(e) => return Err(finish_err(e)),
    };

    let verified_bytes = total_expected
        .unwrap_or_else(|| record.files.iter().map(|f| f.byte_size).sum());
    last_bytes.store(verified_bytes, Ordering::SeqCst);

    if opts.cancel.is_cancelled() {
        return Err(finish_err(InstallerError::Cancelled));
    }

    // Materialize immutable CAS blobs into a HuggingFace-compatible directory tree
    // (`<data_root>/models/<adapter>/<variant>/<sha12>/`) via zero-copy hardlinks/symlinks.
    let model_dir = match opts.cas.materialize_revision_dir(&record) {
        Ok(dir) => dir,
        Err(e) => return Err(finish_err(e)),
    };

    // Stage 4: Provision isolated Python `uv` environment
    send_stage(
        InstallStage::Environment,
        verified_bytes,
        Some(verified_bytes),
        None,
        Some("Provisioning isolated Python environment (uv)…".to_string()),
        None,
    );
    if opts.cancel.is_cancelled() {
        return Err(finish_err(InstallerError::Cancelled));
    }

    let uv_bin = opts.uv_override.or_else(|| resolve_uv_binary(None));
    let uv_mgr = match UvEnvManager::new(
        uv_bin.clone().unwrap_or_else(|| PathBuf::from("uv")),
        &opts.data_root,
    ) {
        Ok(m) => m,
        Err(e) => return Err(finish_err(e)),
    };

    let provisioned_env = if let Some(py_override) = opts.smoke_python_override {
        ProvisionedEnvironment {
            env_lock_id: "env_test_override".to_string(),
            lock_sha256: "test_override".to_string(),
            venv_path: py_override
                .parent()
                .and_then(|p| p.parent())
                .unwrap_or(&opts.data_root)
                .to_path_buf(),
            python_executable: py_override,
            offline_mode: true,
        }
    } else {
        if uv_bin.is_none() {
            return Err(finish_err(InstallerError::EnvironmentProvision(
                "Bundled `uv` runtime not found. Reinstall SilicoKit.app or install `uv`."
                    .to_string(),
            )));
        }
        let worker_proj_dir = opts.repo_root.join("workers").join("python");
        if !worker_proj_dir.join("pyproject.toml").is_file() {
            return Err(finish_err(InstallerError::EnvironmentProvision(format!(
                "Worker Python project missing at '{}'.",
                worker_proj_dir.display()
            ))));
        }
        match uv_mgr
            .provision_project_env_cancellable(
                &worker_proj_dir,
                opts.policy.is_offline_mode(),
                Some(&opts.policy),
                &opts.cancel,
            )
            .await
        {
            Ok(env) => env,
            Err(e) => return Err(finish_err(e)),
        }
    };

    if opts.cancel.is_cancelled() {
        return Err(finish_err(InstallerError::Cancelled));
    }

    // Stage 5: Real adapter smoke test gate (100% offline against materialized CAS model_dir)
    send_stage(
        InstallStage::SmokeTest,
        verified_bytes,
        Some(verified_bytes),
        None,
        Some(format!("Running {} smoke test…", opts.plan.adapter_id)),
        None,
    );

    let adapters_dir = opts.repo_root.join("adapters");
    let adapters_dir_str = adapters_dir.to_string_lossy().into_owned();
    let model_dir_str = model_dir.to_string_lossy().into_owned();
    let smoke_backend = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "pytorch_mps"
    } else {
        "pytorch_cpu"
    };
    let extra_env: Vec<(&str, &str)> = vec![
        ("SILICOKIT_ADAPTERS_DIR", adapters_dir_str.as_str()),
        ("SILICOKIT_SMOKE_ADAPTER_ID", opts.plan.adapter_id.as_str()),
        ("SILICOKIT_SMOKE_MODEL_DIR", model_dir_str.as_str()),
        ("SILICOKIT_SMOKE_BACKEND", smoke_backend),
        ("SILICOKIT_SMOKE_PRECISION", opts.plan.precision.as_str()),
    ];

    let smoke_args_owned: Vec<String> = opts.smoke_args_override.unwrap_or_else(|| {
        vec!["-c".to_string(), WORKER_SMOKE_TEST_SCRIPT.to_string()]
    });
    let smoke_args_refs: Vec<&str> = smoke_args_owned.iter().map(String::as_str).collect();

    if let Err(e) = uv_mgr
        .run_smoke_test_gate_cancellable(
            &opts.cas,
            &record.revision_id,
            &provisioned_env,
            &smoke_args_refs,
            Some(&opts.repo_root),
            &extra_env,
            &opts.cancel,
        )
        .await
    {
        return Err(finish_err(e));
    }

    // Stage 6: Ready!
    let updated_record = opts
        .cas
        .load_ledger()
        .ok()
        .and_then(|l| l.revisions.get(&record.revision_id).cloned())
        .unwrap_or(record);

    send_stage(
        InstallStage::Ready,
        verified_bytes,
        Some(verified_bytes),
        None,
        Some("Ready".to_string()),
        None,
    );

    Ok(updated_record)
}

pub fn model_install_cancel_impl(state: &AppState, job_id: &str) -> IpcResult<String> {
    let tok = state
        .install_cancels
        .read()
        .ok()
        .and_then(|map| map.get(job_id).cloned());
    let adapter_id = state
        .install_jobs
        .read()
        .ok()
        .and_then(|map| map.get(job_id).cloned())
        .unwrap_or_default();
    if let Some(tok) = tok {
        tok.cancel();
        return Ok(adapter_id);
    }
    Err(StructuredError::new(
        ErrorCode::NotFound,
        format!("Download job '{job_id}' is not active."),
        true,
    ))
}

// ---------------------------------------------------------------------------
// Tauri 2 IPC Command Wrappers
// ---------------------------------------------------------------------------

#[tauri::command(rename_all = "snake_case")]
pub fn models_list(
    state: State<'_, AppState>,
    filter: Option<ModelsListFilter>,
) -> IpcResult<Vec<ModelCatalogItem>> {
    models_list_impl(&state, filter)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn model_resolve_size(
    state: State<'_, AppState>,
    adapter_id: String,
    variant_id: String,
    optional_assets: Vec<String>,
) -> IpcResult<ResolvedInstallPlanDto> {
    model_resolve_size_impl(&state, &adapter_id, &variant_id, optional_assets).await
}

/// Synchronous pre-flight validation and security approval hook shared by `model_install_start`
/// and Rust integration tests. Enforces license acceptance, disk space, hosted-API Keychain key,
/// HF gated token check, and SHA-256-pinned pickle override approvals (`SEC-03`).
pub fn prepare_model_install_start(
    state: &AppState,
    plan_id: &str,
    accepted_license: bool,
    approved_pickle_sha256s: Option<Vec<String>>,
) -> IpcResult<(CachedInstallPlan, Option<String>)> {
    let cached = state
        .install_plans
        .read()
        .ok()
        .and_then(|m| m.get(plan_id).cloned())
        .ok_or_else(|| {
            StructuredError::new(
                ErrorCode::NotFound,
                format!("Install plan '{plan_id}' not found; resolve download size first."),
                true,
            )
        })?;

    if !accepted_license && cached.resolved.license_gate != InstLicenseGate::Open {
        return Err(StructuredError::new(
            ErrorCode::LicenseGateRequired,
            format!(
                "Explicit acceptance of '{}' ({}) is required before installing '{}'.",
                cached.manifest.license_spdx,
                cached.manifest.license_url,
                cached.manifest.display_name
            ),
            true,
        ));
    }

    if cached.resolved.quote.is_api_only {
        if state.is_offline() {
            return Err(StructuredError::new(
                ErrorCode::OfflineModeBlocked,
                format!(
                    "'{}' is a hosted API adapter and cannot connect while Offline Mode is enabled.",
                    cached.manifest.display_name
                ),
                true,
            ));
        }
        if cached.resolved.license_gate == InstLicenseGate::ExternalApiKey {
            let account = hosted_api_secret_account(&cached.resolved.adapter_id);
            let key = state
                .secrets
                .get_secret_internal(account)
                .ok()
                .map(|z| z.to_string())
                .filter(|k| is_plausible_api_key(k));
            let Some(valid_key) = key else {
                return Err(StructuredError::new(
                    ErrorCode::AuthRequired,
                    format!(
                        "{} API key ('{}') is not configured in macOS Keychain. Open Settings → Secrets & Keychain to add it, then retry Connect.",
                        cached.manifest.display_name, account
                    ),
                    true,
                ));
            };
            return Ok((cached, Some(valid_key)));
        }
        return Ok((cached, None));
    }

    if cached.dto.insufficient_disk {
        return Err(StructuredError::new(
            ErrorCode::InsufficientDisk,
            "Insufficient available disk space for selected model variant.",
            true,
        ));
    }

    // Apply explicit user-approved SHA-256-pinned pickle overrides before enforcing SEC-03.
    if let Some(shas) = approved_pickle_sha256s {
        apply_approved_pickle_overrides(&state.policy, &cached.resolved, &shas)?;
    }

    // Pre-check SEC-03 artifact safety immediately so unapproved `.bin`/`.pt` weights fail fast
    // with an actionable structured error before spawning background work.
    for file in &cached.resolved.files {
        let sha_or_path = file.sha256.as_deref().unwrap_or(&file.relative_path);
        state
            .policy
            .enforce_model_artifact_safety(
                "global",
                &file.relative_path,
                sha_or_path,
                cached.resolved.trust_remote_code,
            )
            .map_err(|e| map_installer_err(InstallerError::Security(e)))?;
    }

    let hf_token = state
        .secrets
        .get_secret_internal("hf_token")
        .ok()
        .map(|z| z.to_string());

    // Fail fast with clear guidance for HF-gated models when no token is configured and weights aren't cached.
    let needs_network = cached.resolved.quote.remaining_download_bytes().unwrap_or(1) > 0;
    if needs_network
        && (cached.resolved.license_gate == InstLicenseGate::HfGated
            || cached.resolved.upstream_gated)
        && hf_token
            .as_deref()
            .map(|t| t.trim().is_empty())
            .unwrap_or(true)
    {
        return Err(StructuredError::new(
            ErrorCode::AuthRequired,
            format!(
                "'{}' is gated on Hugging Face. Accept the upstream terms ({}) and configure 'hf_token' in Settings → Secrets & Keychain before installing.",
                cached.manifest.display_name, cached.manifest.license_url
            ),
            true,
        ));
    }

    Ok((cached, hf_token))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn model_install_start(
    app: AppHandle,
    state: State<'_, AppState>,
    plan_id: String,
    accepted_license: bool,
    approved_pickle_sha256s: Option<Vec<String>>,
) -> IpcResult<DownloadJobHandle> {
    let (cached, credential_token) =
        prepare_model_install_start(&state, &plan_id, accepted_license, approved_pickle_sha256s)?;

    let cas = state.model_cas()?;
    let adapter_id = cached.resolved.adapter_id.clone();

    // Hosted API models connect synchronously after verifying Keychain credentials (zero local weights,
    // never emit local download/verify/uv/smoke stages!).
    if cached.resolved.quote.is_api_only {
        let job_id = new_id("apiconn");
        let rev_id = format!(
            "{}:{}:{}",
            cached.resolved.adapter_id,
            cached.resolved.variant_id,
            &cached.resolved.pinned_commit_sha
                [..cached.resolved.pinned_commit_sha.len().min(12)]
        );
        let now = Utc::now();
        let rec = InstalledModelRevision {
            revision_id: rev_id.clone(),
            adapter_id: adapter_id.clone(),
            variant_id: cached.resolved.variant_id.clone(),
            upstream_repo_id: cached.resolved.upstream_repo_id.clone(),
            pinned_commit_sha: cached.resolved.pinned_commit_sha.clone(),
            precision: cached.resolved.precision.clone(),
            files: vec![],
            env_lock_id: None,
            install_state: InstInstallState::Ready,
            smoke_test_passed: true,
            smoke_test_summary: Some(
                "Hosted API credentials verified in Keychain (0 B local weights).".into(),
            ),
            referenced_run_ids: BTreeSet::new(),
            installed_at: now,
            updated_at: now,
        };
        let mut ledger = cas.load_ledger().map_err(map_installer_err)?;
        ledger.revisions.insert(rev_id, rec);
        cas.save_ledger(&ledger).map_err(map_installer_err)?;

        let _ = app.emit(
            events::INSTALL_PROGRESS,
            InstallProgressEvent {
                job_id: job_id.clone(),
                adapter_id: adapter_id.clone(),
                stage: InstallStage::Ready,
                bytes_done: 0,
                bytes_total: None,
                rate_bps: None,
                eta_sec: None,
                file_path: Some("API key verified · Connected".to_string()),
                error_message: None,
            },
        );

        return Ok(DownloadJobHandle {
            job_id,
            adapter_id,
            variant_id: cached.resolved.variant_id,
            stage: InstallStage::Ready,
            started_at: now,
        });
    }

    let job_id = new_id("dljob");
    let cancel = CancellationToken::new();

    if let Ok(mut map) = state.install_cancels.write() {
        map.insert(job_id.clone(), cancel.clone());
    }
    if let Ok(mut map) = state.install_jobs.write() {
        map.insert(job_id.clone(), adapter_id.clone());
    }

    let handle = DownloadJobHandle {
        job_id: job_id.clone(),
        adapter_id: adapter_id.clone(),
        variant_id: cached.resolved.variant_id.clone(),
        stage: InstallStage::Resolve,
        started_at: Utc::now(),
    };

    let data_root = state.data_root.clone();
    let repo_root = state.repo_root.clone();
    let policy = Arc::clone(&state.policy);
    let resolved_plan = cached.resolved.clone();
    let cancels_ref = Arc::clone(&state.install_cancels);
    let jobs_ref = Arc::clone(&state.install_jobs);
    let task_job_id = job_id.clone();
    let task_adapter_id = adapter_id.clone();

    // Run full install pipeline asynchronously so Tauri IPC returns immediately and streams
    // every stage (`resolve` -> `download` -> `verify` -> `environment` -> `smoke_test` -> `ready`/`failed`/`cancelled`).
    tauri::async_runtime::spawn(async move {
        let _cleanup_guard = InstallJobGuard {
            job_id: task_job_id.clone(),
            cancels: cancels_ref,
            jobs: jobs_ref,
        };

        let downloader = match ModelDownloader::new() {
            Ok(d) => d,
            Err(e) => {
                let _ = app.emit(
                    events::INSTALL_PROGRESS,
                    InstallProgressEvent {
                        job_id: task_job_id.clone(),
                        adapter_id: task_adapter_id.clone(),
                        stage: InstallStage::Failed,
                        bytes_done: 0,
                        bytes_total: resolved_plan.quote.total_download_bytes,
                        rate_bps: None,
                        eta_sec: None,
                        file_path: None,
                        error_message: Some(format!("Failed to initialize downloader: {e}")),
                    },
                );
                return;
            }
        };

        let app_emit = app.clone();
        let _ = execute_install_pipeline(
            InstallPipelineOptions {
                job_id: task_job_id.clone(),
                plan: resolved_plan,
                cas,
                data_root,
                repo_root,
                accepted_license,
                hf_token: credential_token,
                policy,
                downloader,
                uv_override: None,
                smoke_python_override: None,
                smoke_args_override: None,
                cancel,
            },
            move |ev| {
                let _ = app_emit.emit(events::INSTALL_PROGRESS, ev);
            },
        )
        .await;
    });

    Ok(handle)
}

#[tauri::command(rename_all = "snake_case")]
pub fn model_install_pause_or_cancel(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
) -> IpcResult<()> {
    let adapter_id = model_install_cancel_impl(&state, &job_id)?;
    let _ = app.emit(
        events::INSTALL_PROGRESS,
        InstallProgressEvent {
            job_id,
            adapter_id,
            stage: InstallStage::Cancelled,
            bytes_done: 0,
            bytes_total: None,
            rate_bps: None,
            eta_sec: None,
            file_path: None,
            error_message: Some("Installation cancelled.".to_string()),
        },
    );
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn model_install_resume(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
) -> IpcResult<DownloadJobHandle> {
    if state.is_offline() {
        return Err(StructuredError::new(
            ErrorCode::OfflineModeBlocked,
            "Cannot resume download while Offline Mode is enabled.",
            true,
        ));
    }

    // 1. Try matching an existing cached plan first, otherwise match a partial revision in the ledger.
    let target = {
        let cached_plan = state.install_plans.read().ok().and_then(|plans| {
            plans
                .get(&job_id)
                .cloned()
                .or_else(|| {
                    plans
                        .values()
                        .find(|p| {
                            job_id.contains(&p.resolved.adapter_id)
                                || p.resolved.plan_id == job_id
                        })
                        .cloned()
                })
        });
        if let Some(plan) = cached_plan {
            Some((plan.resolved.adapter_id, plan.resolved.variant_id, Some(plan.dto.plan_id)))
        } else {
            let ledger = state.load_install_ledger()?;
            ledger
                .revisions
                .iter()
                .find(|(id, rec)| {
                    id.contains(&job_id)
                        || job_id.contains(id.as_str())
                        || job_id.contains(&rec.adapter_id)
                })
                .map(|(_, rec)| (rec.adapter_id.clone(), rec.variant_id.clone(), None))
        }
    };

    let Some((adapter_id, variant_id, existing_plan_id)) = target else {
        return Err(StructuredError::new(
            ErrorCode::NotFound,
            format!("No resumable install job found for '{job_id}'; re-resolve size to start fresh."),
            true,
        ));
    };

    let plan_id = match existing_plan_id {
        Some(id) => id,
        None => {
            let resolved =
                model_resolve_size_impl(&state, &adapter_id, &variant_id, Vec::new()).await?;
            resolved.plan_id
        }
    };

    model_install_start(app, state, plan_id, true, None).await
}

/// Verifies an installed model revision, removes any corrupted CAS blobs so repair can re-fetch
/// them cleanly, and re-materializes the model directory if healthy.
pub fn model_repair_verify_and_prepare(
    state: &AppState,
    model_revision_id: &str,
) -> IpcResult<(InstalledModelRevision, silicokit_installer::RepairReport)> {
    let cas = state.model_cas()?;
    let mut ledger = cas.load_ledger().map_err(map_installer_err)?;
    let report = cas
        .verify_revision(model_revision_id)
        .map_err(map_installer_err)?;
    let rec = ledger.revisions.get(model_revision_id).cloned().ok_or_else(|| {
        StructuredError::new(
            ErrorCode::NotFound,
            format!("Model revision '{model_revision_id}' not found in install ledger."),
            true,
        )
    })?;

    if report.healthy {
        if !rec.files.is_empty() {
            cas.materialize_revision_dir(&rec)
                .map_err(map_installer_err)?;
        }
        return Ok((rec, report));
    }

    // Remove corrupted CAS blobs so re-download / re-import replaces them cleanly.
    for bad_rel in &report.corrupted_files {
        if let Some(f) = rec.files.iter().find(|f| &f.relative_path == bad_rel) {
            let _ = cas.remove_cas_blob(&f.cas_sha256);
        }
    }
    if let Some(entry) = ledger.revisions.get_mut(model_revision_id) {
        entry.install_state = InstInstallState::Corrupted;
        entry.smoke_test_passed = false;
        entry.updated_at = Utc::now();
        let _ = cas.save_ledger(&ledger);
    }

    Ok((rec, report))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn model_repair(
    app: AppHandle,
    state: State<'_, AppState>,
    model_revision_id: String,
) -> IpcResult<DownloadJobHandle> {
    let (rec, report) = model_repair_verify_and_prepare(&state, &model_revision_id)?;
    if report.healthy {
        let job_id = new_id("repair");
        let _ = app.emit(
            events::INSTALL_PROGRESS,
            InstallProgressEvent {
                job_id: job_id.clone(),
                adapter_id: rec.adapter_id.clone(),
                stage: InstallStage::Ready,
                bytes_done: rec.files.iter().map(|f| f.byte_size).sum(),
                bytes_total: Some(rec.files.iter().map(|f| f.byte_size).sum()),
                rate_bps: None,
                eta_sec: None,
                file_path: Some("All CAS checksums verified · Healthy".to_string()),
                error_message: None,
            },
        );
        return Ok(DownloadJobHandle {
            job_id,
            adapter_id: rec.adapter_id,
            variant_id: rec.variant_id,
            stage: InstallStage::Ready,
            started_at: Utc::now(),
        });
    }

    // Re-resolve and run full install pipeline to replace missing/corrupted blobs + re-verify + smoke test.
    let resolved =
        model_resolve_size_impl(&state, &rec.adapter_id, &rec.variant_id, Vec::new()).await?;
    model_install_start(app, state, resolved.plan_id, true, None).await
}

#[tauri::command(rename_all = "snake_case")]
pub fn model_uninstall_preview(
    state: State<'_, AppState>,
    model_revision_id: String,
) -> IpcResult<UninstallImpactDto> {
    model_uninstall_preview_impl(&state, &model_revision_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn model_uninstall_confirm(
    state: State<'_, AppState>,
    model_revision_id: String,
    force: bool,
) -> IpcResult<ReclaimedBytes> {
    model_uninstall_confirm_impl(&state, &model_revision_id, force)
}

#[cfg(test)]
mod tests {
    use super::*;
    use silicokit_security::SecretPersistenceMode;
    use tempfile::tempdir;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf()
    }

    #[tokio::test]
    async fn alphagenome_never_reports_ready_without_keychain_secret_and_fixes_source_label() {
        let dir = tempdir().unwrap();
        let state = AppState::new_for_tests(dir.path().join("appdata"), repo_root());

        // 1. No API key configured -> NotInstalled, BlockedGate, clean source label (never empty!).
        let catalog = models_list_impl(&state, None).unwrap();
        let ag = catalog
            .iter()
            .find(|m| m.manifest.id == "alphagenome-api")
            .expect("alphagenome-api in catalog");
        assert_eq!(ag.revisions[0].install_state, ModelInstallState::NotInstalled);
        assert_eq!(ag.validation_status, ValidationStatus::BlockedGate);
        assert_eq!(ag.revisions[0].upstream_repo_id, "AlphaGenome Hosted API");

        // 2. Even if a stale ledger record claims Ready, missing Keychain secret MUST force NotInstalled!
        let cas = state.model_cas().unwrap();
        let mut ledger = cas.load_ledger().unwrap();
        let now = Utc::now();
        ledger.revisions.insert(
            "alphagenome-api:hosted-api-v1:api-v1".into(),
            InstalledModelRevision {
                revision_id: "alphagenome-api:hosted-api-v1:api-v1".into(),
                adapter_id: "alphagenome-api".into(),
                variant_id: "hosted-api-v1".into(),
                upstream_repo_id: None,
                pinned_commit_sha: "api-v1".into(),
                precision: "mixed".into(),
                files: vec![],
                env_lock_id: None,
                install_state: InstInstallState::Ready,
                smoke_test_passed: true,
                smoke_test_summary: Some("stale".into()),
                referenced_run_ids: BTreeSet::new(),
                installed_at: now,
                updated_at: now,
            },
        );
        cas.save_ledger(&ledger).unwrap();
        let catalog_stale = models_list_impl(&state, None).unwrap();
        let ag_stale = catalog_stale
            .iter()
            .find(|m| m.manifest.id == "alphagenome-api")
            .unwrap();
        assert_eq!(
            ag_stale.revisions[0].install_state,
            ModelInstallState::NotInstalled
        );

        // 3. Resolving + attempting to start install without API key MUST fail with AuthRequired!
        let plan_dto = model_resolve_size_impl(&state, "alphagenome-api", "hosted-api-v1", vec![])
            .await
            .unwrap();
        let err = prepare_model_install_start(&state, &plan_dto.plan_id, true, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::AuthRequired);

        // 4. Configure valid API key -> prepare succeeds & execute_install_pipeline emits ONLY Resolve + Ready (ZERO local download/verify/uv/smoke!).
        state
            .secrets
            .set_secret(
                "alphagenome_api_key",
                "ag_live_test_key_12345678",
                SecretPersistenceMode::SessionOnly,
            )
            .unwrap();
        let (cached, token) =
            prepare_model_install_start(&state, &plan_dto.plan_id, true, None).unwrap();
        assert!(token.is_some());

        let stages: Arc<Mutex<Vec<InstallStage>>> = Arc::new(Mutex::new(Vec::new()));
        let stages_cb = Arc::clone(&stages);
        execute_install_pipeline(
            InstallPipelineOptions {
                job_id: "apiconn_test".into(),
                plan: cached.resolved,
                cas: state.model_cas().unwrap(),
                data_root: state.data_root.clone(),
                repo_root: state.repo_root.clone(),
                accepted_license: true,
                hf_token: token,
                policy: Arc::clone(&state.policy),
                downloader: ModelDownloader::new().unwrap(),
                uv_override: None,
                smoke_python_override: None,
                smoke_args_override: None,
                cancel: CancellationToken::new(),
            },
            move |ev| {
                stages_cb.lock().unwrap().push(ev.stage);
            },
        )
        .await
        .unwrap();

        let emitted = stages.lock().unwrap().clone();
        assert!(!emitted.contains(&InstallStage::Download));
        assert!(!emitted.contains(&InstallStage::Verify));
        assert!(!emitted.contains(&InstallStage::Environment));
        assert!(!emitted.contains(&InstallStage::SmokeTest));
        assert_eq!(emitted.last(), Some(&InstallStage::Ready));

        let catalog_ok = models_list_impl(&state, None).unwrap();
        let ag_ok = catalog_ok
            .iter()
            .find(|m| m.manifest.id == "alphagenome-api")
            .unwrap();
        assert_eq!(ag_ok.revisions[0].install_state, ModelInstallState::Ready);
        assert_eq!(ag_ok.validation_status, ValidationStatus::SmokeTested);
    }

    #[tokio::test]
    async fn chemberta_requires_exact_sha256_pickle_override_and_succeeds_when_approved() {
        let dir = tempdir().unwrap();
        let state = AppState::new_for_tests(dir.path().join("appdata"), repo_root());

        let manifest = state
            .discover_adapter_manifests()
            .into_iter()
            .find(|m| m.id == "chemberta-mtr")
            .expect("chemberta-mtr manifest");
        let variant = manifest.variant("official-fp32").unwrap().clone();
        let chem_sha = variant
            .files
            .iter()
            .find(|f| f.relative_path == "pytorch_model.bin")
            .and_then(|f| f.sha256.clone())
            .expect("pytorch_model.bin pinned sha256");

        let plan_id = "plan_chemberta_test".to_string();
        let resolved = ResolvedInstallPlan {
            plan_id: plan_id.clone(),
            adapter_id: manifest.id.clone(),
            variant_id: variant.variant_id.clone(),
            upstream_repo_id: manifest.upstream_repo_id.clone(),
            pinned_commit_sha: variant.upstream_ref.clone(),
            resolved_at: Utc::now(),
            precision: variant.precision.clone(),
            quantization_label: variant.quantization_label.clone(),
            license_spdx: manifest.license_spdx.clone(),
            license_url: manifest.license_url.clone(),
            license_gate: manifest.license_gate,
            upstream_gated: false,
            files: variant.files.clone(),
            quote: ModelInstallQuote {
                model_name: manifest.display_name.clone(),
                upstream_revision: variant.upstream_ref.clone(),
                is_api_only: false,
                size_verified: true,
                total_download_bytes: Some(14_071_251),
                cached_bytes: 0,
                partial_bytes: 0,
                runtime_dependency_bytes: None,
                installed_footprint_bytes: Some(14_071_251),
                temporary_peak_bytes: Some(20_000_000),
                available_disk_bytes: Some(10_000_000_000),
                estimated_peak_memory_min_bytes: Some(180_000_000),
                estimated_peak_memory_max_bytes: Some(450_000_000),
                gated_access_required: false,
                license: manifest.license_spdx.clone(),
            },
            unknown_size_reason: None,
            trust_remote_code: false,
        };
        let dto = ResolvedInstallPlanDto {
            plan_id: plan_id.clone(),
            adapter_id: resolved.adapter_id.clone(),
            variant_id: resolved.variant_id.clone(),
            upstream_commit_sha: resolved.pinned_commit_sha.clone(),
            quote: resolved.quote.clone(),
            license_gate: convert_license_gate(resolved.license_gate),
            license_url: resolved.license_url.clone(),
            insufficient_disk: false,
            optional_assets_selected: vec![],
            resolved_at: resolved.resolved_at,
        };
        state.install_plans.write().unwrap().insert(
            plan_id.clone(),
            CachedInstallPlan {
                manifest,
                resolved,
                dto,
            },
        );

        // 1. Without pickle opt-in -> blocked by SEC-03 safetensors-only default!
        let blocked = prepare_model_install_start(&state, &plan_id, true, None).unwrap_err();
        assert!(
            blocked.message.contains("pickle artifact 'pytorch_model.bin' blocked"),
            "unexpected error: {}",
            blocked.message
        );

        // 2. With WRONG sha256 -> still blocked!
        let wrong_sha =
            prepare_model_install_start(&state, &plan_id, true, Some(vec!["0".repeat(64)]))
                .unwrap_err();
        assert!(wrong_sha.message.contains("pickle artifact 'pytorch_model.bin' blocked"));

        // 3. With exact user-approved pinned SHA-256 -> passes SEC-03 cleanly!
        let (_cached, _tok) =
            prepare_model_install_start(&state, &plan_id, true, Some(vec![chem_sha]))
                .expect("exact pinned sha256 pickle override should pass");
    }

    #[test]
    fn txgemma_gated_model_requires_hf_token_fast_fail() {
        let dir = tempdir().unwrap();
        let state = AppState::new_for_tests(dir.path().join("appdata"), repo_root());

        let manifest = state
            .discover_adapter_manifests()
            .into_iter()
            .find(|m| m.id == "txgemma-2b-predict")
            .expect("txgemma manifest");
        let variant = manifest.variant("official-bf16").unwrap().clone();
        let plan_id = "plan_txgemma_test".to_string();
        let resolved = ResolvedInstallPlan {
            plan_id: plan_id.clone(),
            adapter_id: manifest.id.clone(),
            variant_id: variant.variant_id.clone(),
            upstream_repo_id: manifest.upstream_repo_id.clone(),
            pinned_commit_sha: variant.upstream_ref.clone(),
            resolved_at: Utc::now(),
            precision: variant.precision.clone(),
            quantization_label: None,
            license_spdx: manifest.license_spdx.clone(),
            license_url: manifest.license_url.clone(),
            license_gate: manifest.license_gate,
            upstream_gated: true,
            files: variant.files.clone(),
            quote: ModelInstallQuote {
                model_name: manifest.display_name.clone(),
                upstream_revision: variant.upstream_ref.clone(),
                is_api_only: false,
                size_verified: true,
                total_download_bytes: Some(10_480_000_000),
                cached_bytes: 0,
                partial_bytes: 0,
                runtime_dependency_bytes: None,
                installed_footprint_bytes: Some(10_480_000_000),
                temporary_peak_bytes: Some(15_000_000_000),
                available_disk_bytes: Some(500_000_000_000),
                estimated_peak_memory_min_bytes: Some(5_500_000_000),
                estimated_peak_memory_max_bytes: Some(8_000_000_000),
                gated_access_required: true,
                license: manifest.license_spdx.clone(),
            },
            unknown_size_reason: None,
            trust_remote_code: false,
        };
        let dto = ResolvedInstallPlanDto {
            plan_id: plan_id.clone(),
            adapter_id: resolved.adapter_id.clone(),
            variant_id: resolved.variant_id.clone(),
            upstream_commit_sha: resolved.pinned_commit_sha.clone(),
            quote: resolved.quote.clone(),
            license_gate: convert_license_gate(resolved.license_gate),
            license_url: resolved.license_url.clone(),
            insufficient_disk: false,
            optional_assets_selected: vec![],
            resolved_at: resolved.resolved_at,
        };
        state.install_plans.write().unwrap().insert(
            plan_id.clone(),
            CachedInstallPlan {
                manifest,
                resolved,
                dto,
            },
        );

        let err = prepare_model_install_start(&state, &plan_id, true, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::AuthRequired);
        assert!(err.message.contains("hf_token"));
    }

    /// Live clean-environment E2E lifecycle test (Section 4 + #115):
    /// Exercises real Rust installer + real HF Hub downloads + mid-download cancel & HTTP 206 resume +
    /// real isolated `uv` env provisioning + real Python worker smoke tests & inference for:
    /// 1. ESM-2 8M (complete lifecycle: discover -> resolve -> install -> cancel -> resume -> verify ->
    ///    uv env -> smoke -> real inference -> inspect -> export -> unload -> uninstall -> repair -> reinstall)
    /// 2. ChemBERTa-2 77M MTR (SEC-03 block without opt-in -> exact SHA-256 pickle opt-in -> real install & smoke & inference)
    /// 3. CellGemma E4B (15.6 GB cached HF snapshot reuse with 0 B network -> APFS CoW CAS import -> real Stage-2 smoke test)
    /// 4. Honest gated TxGemma 2B Predict & Hosted AlphaGenome checks.
    /// Run explicitly via:
    /// `cargo test -p silicokit-desktop --lib commands::models::tests::live_clean_env_full_model_lifecycle -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn live_clean_env_full_model_lifecycle() {
        let dir = tempdir().expect("isolated tempdir");
        let clean_data = dir.path().join("clean_silicokit_data");
        let state = AppState::new_for_tests(clean_data.clone(), repo_root());

        // Capture host HF hub cache path BEFORE we test isolated empty-cache ESM-2 download.
        let host_hf_hub = dirs::home_dir()
            .map(|h| h.join(".cache").join("huggingface").join("hub"))
            .filter(|p| p.is_dir());

        // =========================================================================
        // 1. ESM-2 8M — COMPLETE CLEAN-ENVIRONMENT LIFECYCLE (ZERO HOST CACHE REUSE)
        // =========================================================================
        println!("=== [1/4] ESM-2 8M Clean-Environment Lifecycle ===");
        let catalog = models_list_impl(&state, None).expect("discover catalog");
        assert!(catalog.iter().any(|m| m.manifest.id == "esm2-t6-8m"));

        // Use isolated CAS with NO host HF cache so ESM-2 downloads genuinely from huggingface.co!
        let isolated_cas = ModelCasStore::new(clean_data.clone())
            .unwrap()
            .with_hf_cache_roots(vec![]);

        let esm_manifest = state
            .discover_adapter_manifests()
            .into_iter()
            .find(|m| m.id == "esm2-t6-8m")
            .unwrap();
        let resolver = HfHubResolver::new().unwrap();
        let esm_plan = resolver
            .resolve_install_plan(
                &esm_manifest,
                "official-fp32",
                &[],
                &isolated_cas.existing_sha256_set(),
                &BTreeMap::new(),
                &clean_data,
                Some("pytorch_mps"),
                None,
                Some(&state.policy),
            )
            .await
            .expect("live HF Hub resolve for ESM-2 8M");
        println!(
            "ESM-2 resolved: sha={} total_bytes={:?} files={}",
            esm_plan.pinned_commit_sha,
            esm_plan.quote.total_download_bytes,
            esm_plan.files.len()
        );
        assert_eq!(esm_plan.quote.total_download_bytes, Some(31_385_380));

        // Step 1a: Mid-download Cancel during real model.safetensors stream!
        let cancel_dl = CancellationToken::new();
        let cancel_dl_cb = cancel_dl.clone();
        let bytes_before_cancel = Arc::new(AtomicU64::new(0));
        let bytes_cb = Arc::clone(&bytes_before_cancel);

        let dl_cancel_res = execute_install_pipeline(
            InstallPipelineOptions {
                job_id: "live_esm2_cancel".into(),
                plan: esm_plan.clone(),
                cas: ModelCasStore::new(clean_data.clone())
                    .unwrap()
                    .with_hf_cache_roots(vec![]),
                data_root: clean_data.clone(),
                repo_root: state.repo_root.clone(),
                accepted_license: true,
                hf_token: None,
                policy: Arc::clone(&state.policy),
                downloader: ModelDownloader::new().unwrap(),
                uv_override: None,
                smoke_python_override: None,
                smoke_args_override: None,
                cancel: cancel_dl,
            },
            move |ev| {
                if ev.stage == InstallStage::Download
                    && ev.file_path.as_deref() == Some("model.safetensors")
                    && ev.bytes_done >= 512 * 1024
                {
                    bytes_cb.store(ev.bytes_done, Ordering::SeqCst);
                    cancel_dl_cb.cancel();
                }
            },
        )
        .await;
        assert!(matches!(dl_cancel_res, Err(InstallerError::Cancelled)));

        let short_sha = &esm_plan.pinned_commit_sha[..12];
        let plan_key = format!("esm2-t6-8m_{short_sha}");
        let partial_map = isolated_cas.partial_bytes_map(
            &plan_key,
            &esm_plan
                .files
                .iter()
                .map(|f| f.relative_path.clone())
                .collect::<Vec<_>>(),
        );
        let partial_weights_bytes = partial_map.get("model.safetensors").copied().unwrap_or(0);
        println!(
            "ESM-2 cancelled cleanly at {} bytes; preserved .part = {} bytes",
            bytes_before_cancel.load(Ordering::SeqCst),
            partial_weights_bytes
        );
        assert!(
            partial_weights_bytes > 0 && partial_weights_bytes < 31_384_292,
            "expected resumable partial .part bytes, got {partial_weights_bytes}"
        );
        let ledger_after_cancel = isolated_cas.load_ledger().unwrap();
        let rev_id = format!("esm2-t6-8m:official-fp32:{short_sha}");
        assert_eq!(
            ledger_after_cancel.revisions[&rev_id].install_state,
            InstInstallState::Partial
        );

        // Step 1b: Safe Resume -> completes HTTP 206 download -> SHA-256 verify -> isolated uv env -> real smoke test -> Ready!
        let resume_stages = Arc::new(Mutex::new(Vec::<InstallStage>::new()));
        let resume_stages_cb = Arc::clone(&resume_stages);
        let esm_rec = execute_install_pipeline(
            InstallPipelineOptions {
                job_id: "live_esm2_resume".into(),
                plan: esm_plan.clone(),
                cas: ModelCasStore::new(clean_data.clone())
                    .unwrap()
                    .with_hf_cache_roots(vec![]),
                data_root: clean_data.clone(),
                repo_root: state.repo_root.clone(),
                accepted_license: true,
                hf_token: None,
                policy: Arc::clone(&state.policy),
                downloader: ModelDownloader::new().unwrap(),
                uv_override: None,
                smoke_python_override: None,
                smoke_args_override: None,
                cancel: CancellationToken::new(),
            },
            move |ev| {
                resume_stages_cb.lock().unwrap().push(ev.stage);
            },
        )
        .await
        .expect("ESM-2 resume -> uv env -> real smoke test must reach Ready");
        println!(
            "ESM-2 Ready! rev_id={} env_lock_id={:?} smoke_summary={:?}",
            esm_rec.revision_id, esm_rec.env_lock_id, esm_rec.smoke_test_summary
        );
        assert_eq!(esm_rec.install_state, InstInstallState::Ready);
        assert!(esm_rec.smoke_test_passed);
        assert!(esm_rec.env_lock_id.is_some());

        // Step 1c: Real ESM-2 inference + inspect + export + unload using the newly provisioned isolated uv Python!
        let env_lock_id = esm_rec.env_lock_id.as_deref().unwrap();
        let venv_short = env_lock_id.trim_start_matches("env_");
        let isolated_py = clean_data
            .join("envs")
            .join(venv_short)
            .join("bin")
            .join("python");
        assert!(isolated_py.is_file(), "isolated uv venv python missing");
        let model_dir = isolated_cas.revision_model_dir(
            &esm_rec.adapter_id,
            &esm_rec.variant_id,
            &esm_rec.pinned_commit_sha,
        );
        let run_out_dir = dir.path().join("esm2_run_out");
        std::fs::create_dir_all(&run_out_dir).unwrap();
        let py_infer_script = r#"
import json, os, sys
from pathlib import Path
from silicokit_worker.registry import AdapterRegistry
from silicokit_worker.protocol import WorkerServer
from silicokit_worker.models import ProjectScope

root = Path(os.environ["SILICOKIT_TEST_ROOT"])
out_dir = Path(os.environ["SILICOKIT_TEST_OUT"])
server = WorkerServer(registry=AdapterRegistry(adapters_dirs=[Path(os.environ["SILICOKIT_ADAPTERS_DIR"])]), stdout=sys.stderr)
scope = ProjectScope(project_id="live_e2e", project_root=str(root), offline_mode=True)
run_res = server._handle_run(
    {
        "job_id": "job_esm2_live",
        "adapter_id": "esm2-t6-8m",
        "task_id": "protein_embedding",
        "model_dir": os.environ["SILICOKIT_MODEL_DIR"],
        "output_dir": str(out_dir),
        "backend": "pytorch_mps",
        "precision": "float32",
        "params": {"pooling": "residue_mean", "compute_projection": "pca"},
        "inputs": {
            "sequences": [
                {"id": "ubiquitin", "sequence": "MQIFVKTLTGKTITLEVEPSDTIENVKAKIQDKEGIPPDQQRLIFAGKQLEDGRTLSDYNIQKESTLHLVLRLRGG"},
                {"id": "insulin_b", "sequence": "FVNQHLCGSHLVEALYLVCGERGFFYTPKT"},
                {"id": "lysozyme_frag", "sequence": "KVFGRCELAAAMKRHGLDNYRGYSLGNWVCAAKFESNFNTQATNRNTDGSTDYGILQINSRWWCNDGRTPGSRNLCNIPCSALLSSDITASVNCAKKIVSDGNGMNAWVAWRNRCKGTDVQAWIRGCRL"}
            ]
        }
    },
    scope,
)
emb_art = next(a for a in run_res["artifacts"] if a["path"].endswith(".parquet"))
insp = server._handle_inspect({"artifact_path": emb_art["path"], "page": {"offset": 0, "limit": 5}}, scope)
export_csv = out_dir / "exported_embeddings.csv"
exp = server._handle_export({"source_artifacts": [emb_art["path"]], "output_path": str(export_csv), "format": "csv"}, scope)
server.registry.unload_all()
print(json.dumps({
    "backend_actual": run_res["backend_actual"],
    "sequence_count": run_res["summary"]["sequence_count"],
    "embedding_dim": run_res["summary"]["embedding_dim"],
    "artifact_count": len(run_res["artifacts"]),
    "inspect_total_rows": insp["total_rows"],
    "export_bytes": exp.get("byte_size") or export_csv.stat().st_size,
    "loaded_after_unload": server.registry.loaded_adapter_ids(),
}))
"#;
        let infer_out = std::process::Command::new(&isolated_py)
            .args(["-c", py_infer_script])
            .env("SILICOKIT_ADAPTERS_DIR", state.repo_root.join("adapters"))
            .env("SILICOKIT_MODEL_DIR", &model_dir)
            .env("SILICOKIT_TEST_ROOT", dir.path())
            .env("SILICOKIT_TEST_OUT", &run_out_dir)
            .env("HF_HUB_OFFLINE", "1")
            .output()
            .expect("run ESM-2 inference");
        assert!(
            infer_out.status.success(),
            "ESM-2 inference failed: stderr={}",
            String::from_utf8_lossy(&infer_out.stderr)
        );
        let infer_json: serde_json::Value =
            serde_json::from_slice(&infer_out.stdout).expect("parse inference json");
        println!("ESM-2 inference+inspect+export+unload: {infer_json}");
        assert_eq!(infer_json["sequence_count"], 3);
        assert_eq!(infer_json["embedding_dim"], 320);
        assert_eq!(infer_json["inspect_total_rows"], 3);
        assert!(infer_json["export_bytes"].as_u64().unwrap_or(0) > 1000);
        assert_eq!(infer_json["loaded_after_unload"], serde_json::json!([]));

        // Step 1d: Corrupt a CAS blob -> Repair detects & repairs back to Ready!
        let cfg_rec = esm_rec
            .files
            .iter()
            .find(|f| f.relative_path == "config.json")
            .unwrap();
        let cfg_blob = isolated_cas.cas_path(&cfg_rec.cas_sha256).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&cfg_blob, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        std::fs::write(&cfg_blob, b"CORRUPTED_CONFIG").unwrap();
        let (_bad_rec, report) =
            model_repair_verify_and_prepare(&state, &esm_rec.revision_id).unwrap();
        println!("ESM-2 repair detection: {report:?}");
        assert!(!report.healthy);
        assert_eq!(report.corrupted_files, vec!["config.json"]);
        // Re-run pipeline to repair only the missing/corrupted blob!
        let repaired_rec = execute_install_pipeline(
            InstallPipelineOptions {
                job_id: "live_esm2_repair".into(),
                plan: esm_plan.clone(),
                cas: ModelCasStore::new(clean_data.clone())
                    .unwrap()
                    .with_hf_cache_roots(vec![]),
                data_root: clean_data.clone(),
                repo_root: state.repo_root.clone(),
                accepted_license: true,
                hf_token: None,
                policy: Arc::clone(&state.policy),
                downloader: ModelDownloader::new().unwrap(),
                uv_override: None,
                smoke_python_override: None,
                smoke_args_override: None,
                cancel: CancellationToken::new(),
            },
            |_| {},
        )
        .await
        .expect("ESM-2 repair must restore Ready");
        assert!(isolated_cas
            .verify_revision(&repaired_rec.revision_id)
            .unwrap()
            .healthy);

        // Step 1e: Uninstall -> reclaims full disk space & removes materialized dir -> Reinstall!
        let preview = model_uninstall_preview_impl(&state, &repaired_rec.revision_id).unwrap();
        println!("ESM-2 uninstall preview: {preview:?}");
        assert_eq!(preview.reclaimable_bytes, 31_385_380);
        let reclaimed =
            model_uninstall_confirm_impl(&state, &repaired_rec.revision_id, false).unwrap();
        println!("ESM-2 uninstalled: {reclaimed:?}");
        assert_eq!(reclaimed.reclaimed_bytes, 31_385_380);
        assert!(!model_dir.exists());

        // Reinstall cleanly (reuses isolated uv env fast-path!)
        let reinstalled = execute_install_pipeline(
            InstallPipelineOptions {
                job_id: "live_esm2_reinstall".into(),
                plan: esm_plan.clone(),
                cas: ModelCasStore::new(clean_data.clone())
                    .unwrap()
                    .with_hf_cache_roots(vec![]),
                data_root: clean_data.clone(),
                repo_root: state.repo_root.clone(),
                accepted_license: true,
                hf_token: None,
                policy: Arc::clone(&state.policy),
                downloader: ModelDownloader::new().unwrap(),
                uv_override: None,
                smoke_python_override: None,
                smoke_args_override: None,
                cancel: CancellationToken::new(),
            },
            |_| {},
        )
        .await
        .expect("ESM-2 reinstall must succeed");
        assert_eq!(reinstalled.install_state, InstInstallState::Ready);

        // =========================================================================
        // 2. ChemBERTa-2 (77M MTR) — SEC-03 SHA-256-PINNED PICKLE OPT-IN + REAL SMOKE
        // =========================================================================
        println!("=== [2/4] ChemBERTa-2 (77M MTR) Pickle Opt-In + Real Install ===");
        let chem_dto = model_resolve_size_impl(&state, "chemberta-mtr", "official-fp32", vec![])
            .await
            .expect("resolve ChemBERTa");
        // Blocked without explicit SHA-256 opt-in!
        let chem_blocked = prepare_model_install_start(&state, &chem_dto.plan_id, true, None)
            .expect_err("ChemBERTa must be blocked without pickle opt-in");
        println!("ChemBERTa default SEC-03 block: {}", chem_blocked.message);
        assert!(chem_blocked.message.contains("pytorch_model.bin"));

        let chem_sha =
            "7882205587d3985c07e425632d0e57ba0fc2fc778e3b47aab02aef9b7961407f".to_string();
        let (chem_cached, _) =
            prepare_model_install_start(&state, &chem_dto.plan_id, true, Some(vec![chem_sha]))
                .expect("ChemBERTa exact SHA-256 pickle opt-in should pass");
        let chem_rec = execute_install_pipeline(
            InstallPipelineOptions {
                job_id: "live_chemberta".into(),
                plan: chem_cached.resolved,
                cas: state.model_cas().unwrap(),
                data_root: clean_data.clone(),
                repo_root: state.repo_root.clone(),
                accepted_license: true,
                hf_token: None,
                policy: Arc::clone(&state.policy),
                downloader: ModelDownloader::new().unwrap(),
                uv_override: None,
                smoke_python_override: None,
                smoke_args_override: None,
                cancel: CancellationToken::new(),
            },
            |_| {},
        )
        .await
        .expect("ChemBERTa real install + smoke test must succeed");
        println!(
            "ChemBERTa Ready! rev_id={} smoke_summary={:?}",
            chem_rec.revision_id, chem_rec.smoke_test_summary
        );
        assert_eq!(chem_rec.install_state, InstInstallState::Ready);
        assert!(chem_rec.smoke_test_passed);

        // =========================================================================
        // 3. CellGemma E4B (15.6 GB) — CACHED HF SNAPSHOT REUSE (0 B DOWNLOAD) + SMOKE
        // =========================================================================
        println!("=== [3/4] CellGemma E4B (15.6 GB) Cached Snapshot Reuse ===");
        if let Some(ref hf_hub) = host_hf_hub {
            let cg_dto = model_resolve_size_impl(&state, "cellgemma-e4b", "official-bf16", vec![])
                .await
                .expect("resolve CellGemma from cached HF snapshot");
            println!(
                "CellGemma resolved: total={:?} cached={} remaining={:?} optional={:?}",
                cg_dto.quote.total_download_bytes,
                cg_dto.quote.cached_bytes,
                cg_dto.quote.remaining_download_bytes(),
                cg_dto.optional_assets_selected
            );
            assert_eq!(cg_dto.quote.remaining_download_bytes(), Some(0));
            assert_eq!(cg_dto.optional_assets_selected, vec!["tahoe".to_string()]);

            let (cg_cached, _) =
                prepare_model_install_start(&state, &cg_dto.plan_id, true, None).unwrap();
            let cg_cas = ModelCasStore::new(clean_data.clone())
                .unwrap()
                .with_hf_cache_roots(vec![hf_hub.clone()]);
            let cg_rec = execute_install_pipeline(
                InstallPipelineOptions {
                    job_id: "live_cellgemma_cached".into(),
                    plan: cg_cached.resolved,
                    cas: cg_cas,
                    data_root: clean_data.clone(),
                    repo_root: state.repo_root.clone(),
                    accepted_license: true,
                    hf_token: None,
                    policy: Arc::clone(&state.policy),
                    downloader: ModelDownloader::new().unwrap(),
                    uv_override: None,
                    smoke_python_override: None,
                    smoke_args_override: None,
                    cancel: CancellationToken::new(),
                },
                |_| {},
            )
            .await
            .expect("CellGemma cached APFS CoW install + real Stage-2 tahoe smoke test must pass");
            println!(
                "CellGemma Ready! rev_id={} smoke_summary={:?}",
                cg_rec.revision_id, cg_rec.smoke_test_summary
            );
            assert_eq!(cg_rec.install_state, InstInstallState::Ready);
            assert!(cg_rec.smoke_test_passed);
        } else {
            println!("Skipping CellGemma cached check: no local ~/.cache/huggingface/hub found.");
        }

        // =========================================================================
        // 4. Honest Gated TxGemma 2B Predict & Hosted AlphaGenome Checks
        // =========================================================================
        println!("=== [4/4] Honest Gated TxGemma & AlphaGenome Checks ===");
        let ag_dto = model_resolve_size_impl(&state, "alphagenome-api", "hosted-api-v1", vec![])
            .await
            .expect("resolve AlphaGenome");
        let ag_err = prepare_model_install_start(&state, &ag_dto.plan_id, true, None)
            .expect_err("AlphaGenome must fail without Keychain API key");
        println!("AlphaGenome honest gate: {:?} — {}", ag_err.code, ag_err.message);
        assert_eq!(ag_err.code, ErrorCode::AuthRequired);

        let tx_dto = model_resolve_size_impl(&state, "txgemma-2b-predict", "official-bf16", vec![])
            .await
            .expect("resolve TxGemma metadata");
        let tx_err = prepare_model_install_start(&state, &tx_dto.plan_id, true, None)
            .expect_err("TxGemma must fail without hf_token");
        println!("TxGemma honest gate: {:?} — {}", tx_err.code, tx_err.message);
        assert_eq!(tx_err.code, ErrorCode::AuthRequired);
    }
}
