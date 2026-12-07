use crate::downloader::CancellationToken;
use crate::error::{InstallerError, Result};
use crate::preflight::available_disk_bytes_for;
use crate::transport::{HttpRequest, HttpTransport, ReqwestTransport};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use silicokit_security::{validate_relative_path, PermissionScope, PolicyEngine, PolicyRequest};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;

pub const DECIMAL_GB: f64 = 1_000_000_000.0;
pub const DEFAULT_HF_BASE_URL: &str = "https://huggingface.co";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LicenseGate {
    Open,
    TermsAcknowledgment,
    HfGated,
    ExternalApiKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    LocalWeights,
    HostedApi,
    RemoteWorker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationStatus {
    NotInstalled,
    InstalledUnverified,
    SmokeTested,
    ReferenceParityVerified,
    Unsupported,
    BlockedGate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallStage {
    Resolve,
    Download,
    Verify,
    Environment,
    SmokeTest,
    Ready,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallState {
    NotInstalled,
    Downloading,
    Verifying,
    InstallingEnv,
    SmokeTesting,
    InstalledUnverified,
    Ready,
    Partial,
    Corrupted,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryRequirement {
    pub min_bytes: u64,
    pub max_bytes: u64,
    pub provenance: String, // "measured_m1_max" | "upstream_doc" | "estimated"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelArtifactFile {
    pub relative_path: String,
    pub download_url: String,
    #[serde(default)]
    pub byte_size: Option<u64>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default = "default_true")]
    pub is_safetensors: bool,
    #[serde(default = "default_asset_group")]
    pub asset_group: String, // "weights" | "tokenizer" | "config" | "decoder" | "reference_asset"
    #[serde(default)]
    pub decoder_name: Option<String>,
}

fn default_true() -> bool {
    true
}

fn default_asset_group() -> String {
    "weights".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelVariantSpec {
    pub variant_id: String,
    pub precision: String,
    #[serde(default)]
    pub quantization_label: Option<String>,
    pub upstream_ref: String,
    pub env_lock_file: String,
    #[serde(default)]
    pub files: Vec<ModelArtifactFile>,
    #[serde(default)]
    pub optional_assets: Vec<ModelArtifactFile>,
    #[serde(default)]
    pub runtime_dependency_bytes: Option<u64>,
    #[serde(default)]
    pub memory_requirements: BTreeMap<String, MemoryRequirement>,
    #[serde(default)]
    pub trust_remote_code: bool,
}

/// Canonical manifest schema matching `docs/contracts-spec.md` Section 4.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelRegistryManifest {
    pub schema_version: u32,
    pub id: String,
    pub display_name: String,
    pub adapter_version: String,
    pub publisher: String,
    #[serde(default)]
    pub upstream_repo_id: Option<String>,
    pub model_card_url: String,
    pub license_spdx: String,
    pub license_url: String,
    pub license_gate: LicenseGate,
    #[serde(default)]
    pub usage_restrictions: Vec<String>,
    pub execution_mode: ExecutionMode,
    pub supported_platforms: Vec<String>,
    pub supported_backends: Vec<String>,
    pub revisions: Vec<ModelVariantSpec>,
    pub tasks: Vec<Value>,
    pub limitations: Vec<String>,
    pub validation_status: ValidationStatus,
}

impl ModelRegistryManifest {
    pub fn load_from_file(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)?;
        let manifest: Self = serde_json::from_str(&raw)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<()> {
        if self.schema_version != 1 {
            return Err(InstallerError::Validation(format!(
                "unsupported manifest schema_version {}",
                self.schema_version
            )));
        }
        if self.id.is_empty() || self.display_name.is_empty() {
            return Err(InstallerError::Validation(
                "manifest id and display_name must be non-empty".to_string(),
            ));
        }
        if self.tasks.is_empty() {
            return Err(InstallerError::Validation(format!(
                "manifest '{}' must declare at least one task",
                self.id
            )));
        }
        if self.limitations.is_empty() {
            return Err(InstallerError::Validation(format!(
                "manifest '{}' must declare at least one limitation",
                self.id
            )));
        }
        for rev in &self.revisions {
            for file in rev.files.iter().chain(rev.optional_assets.iter()) {
                validate_relative_path(&file.relative_path)?;
            }
        }
        Ok(())
    }

    pub fn variant(&self, variant_id: &str) -> Result<&ModelVariantSpec> {
        self.revisions
            .iter()
            .find(|v| v.variant_id == variant_id)
            .ok_or_else(|| {
                InstallerError::NotFound(format!(
                    "variant '{variant_id}' in manifest '{}'",
                    self.id
                ))
            })
    }
}

/// Truthful resolved resource quote for a scientific model installation.
/// Never hardcodes marketing sizes; all byte totals come from resolved upstream metadata
/// minus verified local CAS blobs and resumable `.part` bytes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInstallQuote {
    pub model_name: String,
    pub upstream_revision: String,
    pub is_api_only: bool,
    pub size_verified: bool,
    pub total_download_bytes: Option<u64>,
    pub cached_bytes: u64,
    #[serde(default)]
    pub partial_bytes: u64,
    pub runtime_dependency_bytes: Option<u64>,
    pub installed_footprint_bytes: Option<u64>,
    pub temporary_peak_bytes: Option<u64>,
    pub available_disk_bytes: Option<u64>,
    pub estimated_peak_memory_min_bytes: Option<u64>,
    pub estimated_peak_memory_max_bytes: Option<u64>,
    pub gated_access_required: bool,
    pub license: String,
}

impl ModelInstallQuote {
    pub fn remaining_download_bytes(&self) -> Option<u64> {
        self.total_download_bytes.map(|total| {
            total
                .saturating_sub(self.cached_bytes)
                .saturating_sub(self.partial_bytes)
        })
    }

    /// Formats the primary install CTA following `ARCHITECTURE.md` & `ADR-006`:
    /// - API-only (`execution_mode: hosted_api`): `Connect` (zero local weights)
    /// - Unverified/unknown size: `Calculate download size`
    /// - Partial cached or resumed install: `Resume · X.Y GB remaining`
    /// - Fresh resolved download: `Install <name> · X.Y GB`
    pub fn action_label(&self) -> String {
        if self.is_api_only {
            return "Connect".to_string();
        }
        if !self.size_verified {
            return "Calculate download size".to_string();
        }
        let Some(remaining) = self.remaining_download_bytes() else {
            return "Calculate download size".to_string();
        };

        let formatted = format_decimal_gb(remaining);
        let already_have = self.cached_bytes.saturating_add(self.partial_bytes);
        if already_have > 0 && remaining > 0 {
            format!("Resume · {formatted} remaining")
        } else {
            format!("Install {} · {formatted}", self.model_name)
        }
    }
}

/// Complete resolved install plan returned by `HfHubResolver::resolve_install_plan`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedInstallPlan {
    pub plan_id: String,
    pub adapter_id: String,
    pub variant_id: String,
    pub upstream_repo_id: Option<String>,
    pub pinned_commit_sha: String,
    pub resolved_at: DateTime<Utc>,
    pub precision: String,
    pub quantization_label: Option<String>,
    pub license_spdx: String,
    pub license_url: String,
    pub license_gate: LicenseGate,
    pub upstream_gated: bool,
    pub files: Vec<ModelArtifactFile>,
    pub quote: ModelInstallQuote,
    pub unknown_size_reason: Option<String>,
    pub trust_remote_code: bool,
}

pub fn format_decimal_gb(bytes: u64) -> String {
    if bytes < 100_000_000 {
        let mb = (bytes as f64) / 1_000_000.0;
        format!("{mb:.1} MB")
    } else {
        let gb = (bytes as f64) / DECIMAL_GB;
        format!("{gb:.1} GB")
    }
}

#[derive(Debug, Deserialize)]
struct HfApiModelResponse {
    sha: Option<String>,
    gated: Option<Value>,
    #[serde(default)]
    siblings: Vec<HfApiSibling>,
}

#[derive(Debug, Deserialize)]
struct HfApiSibling {
    rfilename: String,
    size: Option<u64>,
    lfs: Option<HfApiLfs>,
}

#[derive(Debug, Deserialize)]
struct HfApiLfs {
    size: Option<u64>,
    sha256: Option<String>,
}

/// Live Hugging Face Hub manifest resolver supporting custom base URLs or pluggable
/// `HttpTransport` for deterministic mock-HTTP T02 tests, offline kill-switch enforcement,
/// gated 401/403 reporting, and exact cached/partial byte subtraction.
pub struct HfHubResolver {
    transport: Arc<dyn HttpTransport>,
    base_url: String,
}

impl HfHubResolver {
    pub fn new() -> Result<Self> {
        Self::with_base_url(DEFAULT_HF_BASE_URL)
    }

    pub fn with_base_url(base_url: impl Into<String>) -> Result<Self> {
        let transport = Arc::new(ReqwestTransport::new(Some(30))?);
        Ok(Self::with_transport(base_url, transport))
    }

    pub fn with_transport(
        base_url: impl Into<String>,
        transport: Arc<dyn HttpTransport>,
    ) -> Self {
        Self {
            transport,
            base_url: base_url.into().trim_end_matches('/').to_string(),
        }
    }

    /// Resolves a manifest variant into an immutable commit SHA and truthful byte breakdown.
    #[allow(clippy::too_many_arguments)]
    pub async fn resolve_install_plan(
        &self,
        manifest: &ModelRegistryManifest,
        variant_id: &str,
        selected_optional_assets: &[String],
        cas_existing_sha256s: &HashSet<String>,
        partial_bytes_by_relpath: &BTreeMap<String, u64>,
        install_root: &Path,
        backend_hint: Option<&str>,
        hf_token: Option<&str>,
        policy: Option<&PolicyEngine>,
    ) -> Result<ResolvedInstallPlan> {
        let cancel = CancellationToken::new();
        self.resolve_install_plan_cancellable(
            manifest,
            variant_id,
            selected_optional_assets,
            cas_existing_sha256s,
            partial_bytes_by_relpath,
            install_root,
            backend_hint,
            hf_token,
            policy,
            &cancel,
        )
        .await
    }

    /// Cancellable variant of `resolve_install_plan` that aborts immediately if `cancel` fires
    /// during upstream HTTP metadata resolution.
    #[allow(clippy::too_many_arguments)]
    pub async fn resolve_install_plan_cancellable(
        &self,
        manifest: &ModelRegistryManifest,
        variant_id: &str,
        selected_optional_assets: &[String],
        cas_existing_sha256s: &HashSet<String>,
        partial_bytes_by_relpath: &BTreeMap<String, u64>,
        install_root: &Path,
        backend_hint: Option<&str>,
        hf_token: Option<&str>,
        policy: Option<&PolicyEngine>,
        cancel: &CancellationToken,
    ) -> Result<ResolvedInstallPlan> {
        if cancel.is_cancelled() {
            return Err(InstallerError::Cancelled);
        }
        manifest.validate()?;
        let variant = manifest.variant(variant_id)?;
        let available_disk_bytes = available_disk_bytes_for(install_root);

        let mem_req = backend_hint
            .and_then(|b| variant.memory_requirements.get(b))
            .or_else(|| variant.memory_requirements.values().next());

        // API-only models always resolve to `Connect` with 0 local weight bytes and zero weight downloads.
        if manifest.execution_mode == ExecutionMode::HostedApi {
            let quote = ModelInstallQuote {
                model_name: manifest.display_name.clone(),
                upstream_revision: variant.upstream_ref.clone(),
                is_api_only: true,
                size_verified: true,
                total_download_bytes: Some(0),
                cached_bytes: 0,
                partial_bytes: 0,
                runtime_dependency_bytes: variant.runtime_dependency_bytes,
                installed_footprint_bytes: Some(0),
                temporary_peak_bytes: Some(0),
                available_disk_bytes,
                estimated_peak_memory_min_bytes: mem_req.map(|m| m.min_bytes),
                estimated_peak_memory_max_bytes: mem_req.map(|m| m.max_bytes),
                gated_access_required: manifest.license_gate != LicenseGate::Open,
                license: manifest.license_spdx.clone(),
            };
            return Ok(ResolvedInstallPlan {
                plan_id: format!("plan_{}", uuid::Uuid::new_v4().simple()),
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
                upstream_gated: manifest.license_gate != LicenseGate::Open,
                files: Vec::new(),
                quote,
                unknown_size_reason: None,
                trust_remote_code: variant.trust_remote_code,
            });
        }

        let Some(repo_id) = manifest.upstream_repo_id.as_deref() else {
            return Err(InstallerError::Validation(format!(
                "local-weights manifest '{}' missing upstream_repo_id",
                manifest.id
            )));
        };

        // Respect offline kill-switch before touching the network.
        if let Some(engine) = policy {
            if engine.is_offline_mode() {
                let req = PolicyRequest {
                    project_id: "global".into(),
                    actor: "installer".into(),
                    agent_mode: None,
                    scope: PermissionScope::NetworkDownload,
                    subject_id: repo_id.to_string(),
                    action_kind: format!("hf_resolve:{repo_id}"),
                    payload_preview: serde_json::json!({ "repo_id": repo_id }),
                    from_untrusted_content: false,
                };
                engine.enforce(&req)?;
            }
        }

        let api_url = format!(
            "{}/api/models/{}/revision/{}?blobs=true",
            self.base_url, repo_id, variant.upstream_ref
        );
        let resp = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(InstallerError::Cancelled),
            res = self.transport.get(HttpRequest {
                url: api_url,
                bearer_token: hf_token
                    .filter(|t| !t.trim().is_empty())
                    .map(String::from),
                range_start: None,
            }) => res?,
        };

        let status = resp.status;
        if status == 401 {
            return Err(InstallerError::AuthRequired {
                repo_id: repo_id.to_string(),
                model_card_url: manifest.model_card_url.clone(),
            });
        }
        if status == 403 {
            let body = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(InstallerError::Cancelled),
                res = resp.collect_text() => res.unwrap_or_default(),
            };
            return Err(InstallerError::LicenseGateRequired {
                model_id: manifest.id.clone(),
                license_url: manifest.license_url.clone(),
                message: if body.is_empty() {
                    format!("Upstream repository '{repo_id}' returned 403 Forbidden (gated license acceptance required).")
                } else {
                    body
                },
            });
        }
        if !(200..300).contains(&status) {
            return Err(InstallerError::Validation(format!(
                "HF Hub resolve for '{repo_id}' failed with HTTP {status}"
            )));
        }

        let raw_json = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(InstallerError::Cancelled),
            res = resp.collect_bytes() => res?,
        };
        let api_model: HfApiModelResponse = serde_json::from_slice(&raw_json)?;
        let pinned_sha = api_model
            .sha
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| variant.upstream_ref.clone());

        let upstream_gated = match &api_model.gated {
            Some(Value::Bool(b)) => *b,
            Some(Value::String(s)) => !s.is_empty() && s != "false",
            _ => manifest.license_gate == LicenseGate::HfGated,
        };

        // Build map of upstream siblings for exact byte/sha lookup.
        let mut sibling_map: BTreeMap<String, &HfApiSibling> = BTreeMap::new();
        for sib in &api_model.siblings {
            sibling_map.insert(sib.rfilename.clone(), sib);
        }

        // Determine selected files: if manifest lists explicit files, resolve each against upstream siblings;
        // otherwise select all non-ignored upstream files.
        let mut target_files: Vec<ModelArtifactFile> = Vec::new();
        if !variant.files.is_empty() {
            let optional_set: HashSet<&str> =
                selected_optional_assets.iter().map(String::as_str).collect();
            let chosen = variant.files.iter().chain(
                variant
                    .optional_assets
                    .iter()
                    .filter(|a| {
                        optional_set.contains(a.relative_path.as_str())
                            || a.decoder_name
                                .as_deref()
                                .map(|d| optional_set.contains(d))
                                .unwrap_or(false)
                    }),
            );
            for declared in chosen {
                validate_relative_path(&declared.relative_path)?;
                let sib = sibling_map.get(&declared.relative_path);
                let byte_size = sib
                    .and_then(|s| s.lfs.as_ref().and_then(|l| l.size).or(s.size))
                    .or(declared.byte_size);
                let sha256 = sib
                    .and_then(|s| s.lfs.as_ref().and_then(|l| l.sha256.clone()))
                    .or_else(|| declared.sha256.clone());
                let download_url = if declared.download_url.starts_with("http://")
                    || declared.download_url.starts_with("https://")
                {
                    declared.download_url.clone()
                } else {
                    format!(
                        "{}/{}/resolve/{}/{}",
                        self.base_url, repo_id, pinned_sha, declared.relative_path
                    )
                };
                target_files.push(ModelArtifactFile {
                    relative_path: declared.relative_path.clone(),
                    download_url,
                    byte_size,
                    sha256,
                    is_safetensors: declared.is_safetensors,
                    asset_group: declared.asset_group.clone(),
                    decoder_name: declared.decoder_name.clone(),
                });
            }
        } else {
            for sib in &api_model.siblings {
                if validate_relative_path(&sib.rfilename).is_err() {
                    continue;
                }
                let byte_size = sib.lfs.as_ref().and_then(|l| l.size).or(sib.size);
                let sha256 = sib.lfs.as_ref().and_then(|l| l.sha256.clone());
                let is_safetensors = sib.rfilename.ends_with(".safetensors");
                target_files.push(ModelArtifactFile {
                    relative_path: sib.rfilename.clone(),
                    download_url: format!(
                        "{}/{}/resolve/{}/{}",
                        self.base_url, repo_id, pinned_sha, sib.rfilename
                    ),
                    byte_size,
                    sha256,
                    is_safetensors,
                    asset_group: if is_safetensors {
                        "weights".to_string()
                    } else {
                        "config".to_string()
                    },
                    decoder_name: None,
                });
            }
        }

        let mut all_sizes_known = !target_files.is_empty();
        let mut total_bytes = 0u64;
        let mut cached_bytes = 0u64;
        let mut partial_bytes = 0u64;
        let mut largest_uncached_file = 0u64;

        for file in &target_files {
            match file.byte_size {
                Some(sz) => {
                    total_bytes = total_bytes.saturating_add(sz);
                    let is_cached = file
                        .sha256
                        .as_deref()
                        .map(|h| cas_existing_sha256s.contains(h))
                        .unwrap_or(false);
                    if is_cached {
                        cached_bytes = cached_bytes.saturating_add(sz);
                    } else {
                        let part = partial_bytes_by_relpath
                            .get(&file.relative_path)
                            .copied()
                            .unwrap_or(0)
                            .min(sz);
                        partial_bytes = partial_bytes.saturating_add(part);
                        largest_uncached_file = largest_uncached_file.max(sz);
                    }
                }
                None => {
                    all_sizes_known = false;
                }
            }
        }

        let unknown_size_reason = if !all_sizes_known {
            Some("Upstream revision metadata omitted exact byte size for one or more files.".to_string())
        } else {
            None
        };

        let additional_installed = if all_sizes_known {
            Some(
                total_bytes
                    .saturating_sub(cached_bytes)
                    .saturating_add(variant.runtime_dependency_bytes.unwrap_or(0)),
            )
        } else {
            None
        };

        // Temporary peak disk accounts for additional installed footprint + largest in-flight `.part` staging file.
        let temp_peak = additional_installed.map(|add| add.saturating_add(largest_uncached_file));

        let quote = ModelInstallQuote {
            model_name: manifest.display_name.clone(),
            upstream_revision: pinned_sha.clone(),
            is_api_only: false,
            size_verified: all_sizes_known,
            total_download_bytes: if all_sizes_known { Some(total_bytes) } else { None },
            cached_bytes,
            partial_bytes,
            runtime_dependency_bytes: variant.runtime_dependency_bytes,
            installed_footprint_bytes: additional_installed,
            temporary_peak_bytes: temp_peak,
            available_disk_bytes,
            estimated_peak_memory_min_bytes: mem_req.map(|m| m.min_bytes),
            estimated_peak_memory_max_bytes: mem_req.map(|m| m.max_bytes),
            gated_access_required: upstream_gated || manifest.license_gate != LicenseGate::Open,
            license: manifest.license_spdx.clone(),
        };

        Ok(ResolvedInstallPlan {
            plan_id: format!("plan_{}", uuid::Uuid::new_v4().simple()),
            adapter_id: manifest.id.clone(),
            variant_id: variant.variant_id.clone(),
            upstream_repo_id: Some(repo_id.to_string()),
            pinned_commit_sha: pinned_sha,
            resolved_at: Utc::now(),
            precision: variant.precision.clone(),
            quantization_label: variant.quantization_label.clone(),
            license_spdx: manifest.license_spdx.clone(),
            license_url: manifest.license_url.clone(),
            license_gate: manifest.license_gate,
            upstream_gated,
            files: target_files,
            quote,
            unknown_size_reason,
            trust_remote_code: variant.trust_remote_code,
        })
    }
}
