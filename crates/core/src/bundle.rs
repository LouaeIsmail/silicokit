use crate::domain::{
    ArtifactKind, ByteCount, EntityId, EnvironmentLock, ModelRevision, Project, Sha256Hex,
    SCHEMA_VERSION,
};
use crate::error::{CoreError, Result};
use crate::storage::{atomic_write_bytes, is_valid_sha256, sha256_bytes, sha256_file};
use crate::store::{ProjectStore, ReindexReport};
use chrono::{DateTime, Utc};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use tar::{Archive, Builder, EntryType, Header};
use tracing::info;
use uuid::Uuid;

pub const BUNDLE_FORMAT_ID: &str = "silicokit-bundle.tar.gz";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretExportPolicy {
    /// Fail export immediately with `CoreError::SecretLeakDetected` if any secret pattern appears.
    RejectOnMatch,
    /// Strip/redact all detected secret patterns before sealing the archive.
    RedactAndStrip,
}

impl Default for SecretExportPolicy {
    fn default() -> Self {
        SecretExportPolicy::RedactAndStrip
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleModelReference {
    pub model_revision_id: EntityId,
    pub adapter_id: String,
    pub variant_id: String,
    pub upstream_repo_id: String,
    pub upstream_commit_sha: String,
    pub precision: String,
    pub quantization_label: Option<String>,
    pub file_digests: BTreeMap<String, Option<Sha256Hex>>,
}

impl From<&ModelRevision> for BundleModelReference {
    fn from(m: &ModelRevision) -> Self {
        let mut digests = BTreeMap::new();
        for f in &m.files {
            digests.insert(f.relative_path.clone(), f.sha256.clone());
        }
        Self {
            model_revision_id: m.id.clone(),
            adapter_id: m.adapter_id.clone(),
            variant_id: m.variant_id.clone(),
            upstream_repo_id: m.upstream_repo_id.clone(),
            upstream_commit_sha: m.upstream_commit_sha.clone(),
            precision: serde_json::to_string(&m.precision)
                .unwrap_or_default()
                .trim_matches('"')
                .to_string(),
            quantization_label: m.quantization_label.clone(),
            file_digests: digests,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleManifest {
    pub schema_version: u32,
    pub bundle_format: String,
    pub silicokit_version: String,
    pub project_id: EntityId,
    pub project_name: String,
    pub created_at: DateTime<Utc>,
    pub includes_licensed_data: bool,
    pub includes_model_weights: bool,
    pub model_references: Vec<BundleModelReference>,
    pub environment_locks: Vec<EnvironmentLock>,
    pub included_files: Vec<String>,
    pub total_uncompressed_bytes: ByteCount,
    pub secrets_stripped_count: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BundleExportOptions {
    /// Include dataset blobs ONLY for datasets whose `redistribution_allowed == true`.
    pub include_licensed_data: bool,
    /// Model weights are NEVER bundled by default (ADR-010); references + digests are recorded.
    pub model_references: Vec<BundleModelReference>,
    /// Environment lock records to embed (local `venv_path` is stripped automatically).
    pub environment_locks: Vec<EnvironmentLock>,
    /// Policy when secret patterns are detected in project files/records.
    pub secret_policy: SecretExportPolicy,
    /// Additional exact secret strings to strip/reject during export.
    pub extra_secrets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleExportResult {
    pub archive_path: PathBuf,
    pub archive_sha256: Sha256Hex,
    pub archive_bytes: ByteCount,
    pub manifest: BundleManifest,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BundleImportLimits {
    pub max_uncompressed_bytes: u64,
    pub max_compression_ratio: f64,
    pub ratio_check_min_bytes: u64,
    pub max_entry_count: usize,
    pub max_path_depth: usize,
}

impl Default for BundleImportLimits {
    fn default() -> Self {
        Self {
            max_uncompressed_bytes: 10 * 1024 * 1024 * 1024, // 10 GiB
            max_compression_ratio: 100.0,
            ratio_check_min_bytes: 256 * 1024, // 256 KiB floor to avoid false positives on tiny text archives
            max_entry_count: 50_000,
            max_path_depth: 32,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleInspectionReport {
    pub archive_sha256: Sha256Hex,
    pub archive_bytes: ByteCount,
    pub manifest: BundleManifest,
    pub verified_file_count: usize,
    pub checksums_valid: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BundleImportOptions {
    pub trust_approved: bool,
    pub limits: BundleImportLimits,
}

impl Default for BundleImportOptions {
    fn default() -> Self {
        Self {
            trust_approved: false,
            limits: BundleImportLimits::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BundleImportResult {
    pub project: Project,
    pub manifest: BundleManifest,
    pub reindex_report: ReindexReport,
    pub verified_files: usize,
}

/// Exports a SilicoKit project to a portable `.silicokit-bundle.tar.gz` archive (M11 / ADR-010):
/// - Strips absolute host paths (`root_path` -> `"."`, `venv_path` -> `None`).
/// - Excludes model weights by default; embeds pinned `model_references` + `environment_locks`.
/// - Includes licensed datasets only when `include_licensed_data && dataset.redistribution_allowed`.
/// - Scans/strips secrets across all text/JSON/YAML/Markdown manifests and records.
/// - Writes `bundle_manifest.json` and `checksums.sha256`.
pub fn export_project_bundle(
    store: &ProjectStore,
    dest_archive_path: &Path,
    options: &BundleExportOptions,
) -> Result<BundleExportResult> {
    if let Some(parent) = dest_archive_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut staged_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut secrets_stripped_count = 0usize;

    // 1. Project manifest with absolute root_path stripped to relative "."
    let mut project = store.get_project()?;
    project.root_path = ".".to_string();
    let project_bytes = sanitize_or_reject_bytes(
        "project.silicokit.json",
        serde_json::to_vec_pretty(&project)?,
        options.secret_policy,
        &options.extra_secrets,
        &mut secrets_stripped_count,
    )?;
    staged_files.insert("project.silicokit.json".into(), project_bytes.clone());

    // 2. Dual-source records under `.silicokit/records/**`
    collect_directory_files(
        store.records_dir(),
        ".silicokit/records",
        &mut staged_files,
        options.secret_policy,
        &options.extra_secrets,
        &mut secrets_stripped_count,
    )?;
    // Ensure mirrored project record also has root_path stripped to ".".
    staged_files.insert(
        format!(".silicokit/records/projects/{}.json", project.id),
        project_bytes,
    );

    // 3. Human-readable workflows, assertions, notes.
    for sub in ["workflows", "assertions", "notes"] {
        let dir = store.root_path().join(sub);
        if dir.exists() {
            collect_directory_files(
                &dir,
                sub,
                &mut staged_files,
                options.secret_policy,
                &options.extra_secrets,
                &mut secrets_stripped_count,
            )?;
        }
    }

    // 4. Artifacts & CAS blobs (results/methods always included; raw datasets ONLY if opted-in AND licensed).
    let datasets = store.list_datasets()?;
    let redistributable_dataset_ids: HashSet<&str> = datasets
        .iter()
        .filter(|d| d.redistribution_allowed)
        .map(|d| d.id.as_str())
        .collect();

    let mut redistributable_rev_ids: HashSet<String> = HashSet::new();
    for ds in &datasets {
        if redistributable_dataset_ids.contains(ds.id.as_str()) {
            for rev in store.list_dataset_revisions(&ds.id)? {
                redistributable_rev_ids.insert(rev.id);
            }
        }
    }

    for artifact in store.list_artifacts()? {
        let is_dataset_blob = matches!(
            artifact.kind,
            ArtifactKind::DatasetRaw | ArtifactKind::DatasetDerived
        );
        let include_blob = if is_dataset_blob {
            options.include_licensed_data
                && artifact
                    .dataset_revision_id
                    .as_deref()
                    .map(|rid| redistributable_rev_ids.contains(rid))
                    .unwrap_or(false)
        } else {
            // Results, reports, plots, evaluation tables, residual tokens, embeddings, etc.
            artifact.kind != ArtifactKind::BundleArchive
        };

        if include_blob && store.cas().contains(&artifact.cas_sha256) {
            let raw = store.cas().read_bytes(&artifact.cas_sha256)?;
            let blob_bytes = if is_text_media(&artifact.media_type) {
                sanitize_or_reject_bytes(
                    &artifact.relative_path,
                    raw,
                    options.secret_policy,
                    &options.extra_secrets,
                    &mut secrets_stripped_count,
                )?
            } else {
                raw
            };
            let cas_rel = format!(
                ".silicokit/cas/sha256/{}/{}/{}",
                &artifact.cas_sha256[0..2],
                &artifact.cas_sha256[2..4],
                artifact.cas_sha256
            );
            staged_files.insert(cas_rel, blob_bytes);
        }
    }

    // 5. Strip local venv paths from environment locks.
    let clean_env_locks: Vec<EnvironmentLock> = options
        .environment_locks
        .iter()
        .cloned()
        .map(|mut lock| {
            lock.venv_path = None;
            lock
        })
        .collect();

    // 6. Build bundle_manifest.json
    let mut included_files: Vec<String> = staged_files.keys().cloned().collect();
    included_files.push("bundle_manifest.json".into());
    included_files.sort();
    let total_uncompressed_bytes: u64 = staged_files.values().map(|b| b.len() as u64).sum();

    let manifest = BundleManifest {
        schema_version: SCHEMA_VERSION,
        bundle_format: BUNDLE_FORMAT_ID.to_string(),
        silicokit_version: env!("CARGO_PKG_VERSION").to_string(),
        project_id: project.id.clone(),
        project_name: project.name.clone(),
        created_at: Utc::now(),
        includes_licensed_data: options.include_licensed_data,
        includes_model_weights: false,
        model_references: options.model_references.clone(),
        environment_locks: clean_env_locks,
        included_files,
        total_uncompressed_bytes,
        secrets_stripped_count,
    };

    let manifest_bytes = sanitize_or_reject_bytes(
        "bundle_manifest.json",
        serde_json::to_vec_pretty(&manifest)?,
        options.secret_policy,
        &options.extra_secrets,
        &mut secrets_stripped_count,
    )?;
    staged_files.insert("bundle_manifest.json".into(), manifest_bytes);

    // 7. Compute checksums.sha256 covering every staged entry deterministically.
    let mut checksum_lines = String::new();
    for (rel_path, bytes) in &staged_files {
        let digest = sha256_bytes(bytes);
        checksum_lines.push_str(&format!("{digest}  {rel_path}\n"));
    }
    staged_files.insert("checksums.sha256".into(), checksum_lines.into_bytes());

    // 8. Stream deterministically into temp `.tar.gz` and atomically rename.
    let tmp_archive = dest_archive_path.with_extension(format!("{}.tmp", Uuid::new_v4().simple()));
    {
        let out_file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp_archive)?;
        let gz = GzEncoder::new(out_file, Compression::default());
        let mut tar_builder = Builder::new(gz);

        for (rel_path, bytes) in &staged_files {
            validate_bundle_rel_path(Path::new(rel_path), 32)?;
            let mut header = Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_mtime(0);
            header.set_entry_type(EntryType::Regular);
            header.set_cksum();
            tar_builder.append_data(&mut header, rel_path, bytes.as_slice())?;
        }

        let gz = tar_builder.into_inner()?;
        let out_file = gz.finish()?;
        out_file.sync_all()?;
    }
    fs::rename(&tmp_archive, dest_archive_path)?;

    let archive_sha256 = sha256_file(dest_archive_path)?;
    let archive_bytes = fs::metadata(dest_archive_path)?.len();

    info!(
        archive = %dest_archive_path.display(),
        bytes = archive_bytes,
        files = staged_files.len(),
        "exported portable SilicoKit project bundle"
    );

    Ok(BundleExportResult {
        archive_path: dest_archive_path.to_path_buf(),
        archive_sha256,
        archive_bytes,
        manifest,
    })
}

/// Inspects a `.silicokit-bundle.tar.gz` archive inside an isolated temporary quarantine
/// directory, validating path safety, archive bomb limits, permissions, manifest schema,
/// and every SHA-256 checksum without modifying any workspace.
pub fn inspect_bundle(
    archive_path: &Path,
    limits: BundleImportLimits,
) -> Result<BundleInspectionReport> {
    let quarantine = std::env::temp_dir().join(format!("silicokit-inspect-{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&quarantine)?;
    let result = (|| -> Result<BundleInspectionReport> {
        let extracted = extract_hardened_tar_gz(archive_path, &quarantine, limits)?;
        let manifest = verify_quarantined_bundle(&quarantine, &extracted)?;
        let archive_sha256 = sha256_file(archive_path)?;
        let archive_bytes = fs::metadata(archive_path)?.len();
        let mut warnings = Vec::new();
        if !manifest.includes_model_weights && !manifest.model_references.is_empty() {
            warnings.push(format!(
                "Bundle references {} model revision(s) without embedded weights; install or verify them locally before rerunning.",
                manifest.model_references.len()
            ));
        }
        Ok(BundleInspectionReport {
            archive_sha256,
            archive_bytes,
            manifest,
            verified_file_count: extracted.len(),
            checksums_valid: true,
            warnings,
        })
    })();
    let _ = fs::remove_dir_all(&quarantine);
    result
}

/// Imports a `.silicokit-bundle.tar.gz` into a fresh workspace directory (`dest_dir`).
/// Enforces:
/// 1. Explicit `options.trust_approved == true` gate.
/// 2. Hardened streaming extraction into quarantine (blocks traversal, symlinks, exec bits, bombs).
/// 3. Full SHA-256 verification against `checksums.sha256`.
/// 4. Clean mount into `dest_dir` and deterministic SQLite rebuild via `reindex_from_records()`.
pub fn import_project_bundle(
    archive_path: &Path,
    dest_dir: &Path,
    options: &BundleImportOptions,
) -> Result<BundleImportResult> {
    if !options.trust_approved {
        return Err(CoreError::Validation(
            "bundle import blocked: explicit user trust approval is required before mounting untrusted bundles".into(),
        ));
    }

    if dest_dir.exists() && fs::read_dir(dest_dir)?.next().is_some() {
        return Err(CoreError::Conflict(format!(
            "destination directory '{}' is not empty; import into a fresh workspace",
            dest_dir.display()
        )));
    }

    let parent = dest_dir.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let quarantine = parent.join(format!(".silicokit-import-{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&quarantine)?;

    let outcome = (|| -> Result<BundleImportResult> {
        let extracted = extract_hardened_tar_gz(archive_path, &quarantine, options.limits)?;
        let manifest = verify_quarantined_bundle(&quarantine, &extracted)?;

        // Move verified quarantine directory cleanly into dest_dir.
        if dest_dir.exists() {
            fs::remove_dir_all(dest_dir)?;
        }
        fs::rename(&quarantine, dest_dir)?;
        let canonical_dest = dest_dir.canonicalize()?;

        // Update project.silicokit.json root_path to the fresh local workspace path.
        let manifest_file = canonical_dest.join("project.silicokit.json");
        let mut project: Project = serde_json::from_slice(&fs::read(&manifest_file)?)?;
        project.root_path = canonical_dest.display().to_string();
        atomic_write_bytes(&manifest_file, &serde_json::to_vec_pretty(&project)?)?;
        let mirrored_project = canonical_dest
            .join(".silicokit/records/projects")
            .join(format!("{}.json", project.id));
        if mirrored_project.exists() {
            atomic_write_bytes(&mirrored_project, &serde_json::to_vec_pretty(&project)?)?;
        }

        let mut store = ProjectStore::open(&canonical_dest)?;
        let reindex_report = store.reindex_from_records()?;
        let loaded_project = store.get_project()?;

        Ok(BundleImportResult {
            project: loaded_project,
            manifest,
            reindex_report,
            verified_files: extracted.len(),
        })
    })();

    if outcome.is_err() && quarantine.exists() {
        let _ = fs::remove_dir_all(&quarantine);
    }

    outcome
}

// ---------------------------------------------------------------------------
// Hardened Streaming Extractor & Secret Scanner
// ---------------------------------------------------------------------------

fn extract_hardened_tar_gz(
    archive_path: &Path,
    staging_root: &Path,
    limits: BundleImportLimits,
) -> Result<Vec<String>> {
    let compressed_bytes = fs::metadata(archive_path)?.len().max(1);
    let file = File::open(archive_path)?;
    let gz = GzDecoder::new(file);
    let mut archive = Archive::new(gz);
    archive.set_preserve_permissions(false);
    archive.set_preserve_mtime(false);
    archive.set_unpack_xattrs(false);

    let canonical_stage = staging_root.canonicalize()?;
    let mut extracted_files = Vec::new();
    let mut entry_count = 0usize;
    let mut total_uncompressed = 0u64;

    for entry_res in archive.entries()? {
        let mut entry = entry_res.map_err(|e| CoreError::ArchiveUnsafe(e.to_string()))?;
        entry_count += 1;
        if entry_count > limits.max_entry_count {
            return Err(CoreError::ArchiveUnsafe(format!(
                "archive exceeds max entry count ({})",
                limits.max_entry_count
            )));
        }

        let entry_type = entry.header().entry_type();
        if entry_type.is_symlink() || entry_type.is_hard_link() {
            return Err(CoreError::ArchiveUnsafe(
                "symlinks and hardlinks are forbidden in portable bundles".into(),
            ));
        }
        if !(entry_type.is_file() || entry_type.is_dir()) {
            return Err(CoreError::ArchiveUnsafe(format!(
                "unsupported special entry type '{entry_type:?}' rejected"
            )));
        }

        let raw_path = entry
            .path()
            .map_err(|e| CoreError::ArchiveUnsafe(e.to_string()))?
            .into_owned();
        let rel_str = validate_bundle_rel_path(&raw_path, limits.max_path_depth)?;
        let target_path = canonical_stage.join(&rel_str);

        if entry_type.is_dir() {
            fs::create_dir_all(&target_path)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&target_path, fs::Permissions::from_mode(0o755))?;
            }
            continue;
        }

        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let mut out = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&target_path)?;
        let mut buf = [0u8; 32 * 1024];
        loop {
            let n = entry
                .read(&mut buf)
                .map_err(|e| CoreError::ArchiveUnsafe(e.to_string()))?;
            if n == 0 {
                break;
            }
            total_uncompressed = total_uncompressed.saturating_add(n as u64);
            if total_uncompressed > limits.max_uncompressed_bytes {
                return Err(CoreError::ArchiveUnsafe(format!(
                    "archive exceeds max uncompressed size limit ({} bytes)",
                    limits.max_uncompressed_bytes
                )));
            }
            if total_uncompressed >= limits.ratio_check_min_bytes {
                let ratio = (total_uncompressed as f64) / (compressed_bytes as f64);
                if ratio > limits.max_compression_ratio {
                    return Err(CoreError::ArchiveUnsafe(format!(
                        "suspected archive bomb: compression ratio {ratio:.1}:1 exceeds {:.1}:1",
                        limits.max_compression_ratio
                    )));
                }
            }
            out.write_all(&buf[..n])?;
        }
        out.sync_all()?;

        // Strip all executable / special permission bits (0o644 only).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target_path, fs::Permissions::from_mode(0o644))?;
        }

        extracted_files.push(rel_str);
    }

    Ok(extracted_files)
}

fn verify_quarantined_bundle(
    quarantine_root: &Path,
    extracted_files: &[String],
) -> Result<BundleManifest> {
    let checksum_path = quarantine_root.join("checksums.sha256");
    if !checksum_path.exists() {
        return Err(CoreError::ArchiveUnsafe(
            "bundle is missing mandatory checksums.sha256".into(),
        ));
    }
    let manifest_path = quarantine_root.join("bundle_manifest.json");
    if !manifest_path.exists() {
        return Err(CoreError::ArchiveUnsafe(
            "bundle is missing mandatory bundle_manifest.json".into(),
        ));
    }

    let manifest: BundleManifest = serde_json::from_slice(&fs::read(&manifest_path)?)?;
    if manifest.schema_version != SCHEMA_VERSION {
        return Err(CoreError::Validation(format!(
            "unsupported bundle schema_version {}",
            manifest.schema_version
        )));
    }

    let checksum_text = fs::read_to_string(&checksum_path)?;
    let mut expected_map: BTreeMap<String, String> = BTreeMap::new();
    for line in checksum_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((digest, rel)) = trimmed.split_once("  ") else {
            return Err(CoreError::ArchiveUnsafe(format!(
                "malformed checksum line: '{trimmed}'"
            )));
        };
        if !is_valid_sha256(digest) {
            return Err(CoreError::ArchiveUnsafe(format!(
                "invalid sha256 in checksums.sha256: '{digest}'"
            )));
        }
        let clean_rel = validate_bundle_rel_path(Path::new(rel), 32)?;
        expected_map.insert(clean_rel, digest.to_string());
    }

    // Verify every file listed in checksums.sha256 exists and matches SHA-256.
    for (rel, expected_sha) in &expected_map {
        let full = quarantine_root.join(rel);
        if !full.exists() {
            return Err(CoreError::ChecksumMismatch {
                target: rel.clone(),
                expected: expected_sha.clone(),
                actual: "MISSING_FILE".into(),
            });
        }
        let actual_sha = sha256_file(&full)?;
        if actual_sha != *expected_sha {
            return Err(CoreError::ChecksumMismatch {
                target: rel.clone(),
                expected: expected_sha.clone(),
                actual: actual_sha,
            });
        }
    }

    // Reject any extracted regular file not accounted for in checksums.sha256 (except checksums.sha256 itself).
    for rel in extracted_files {
        if rel == "checksums.sha256" {
            continue;
        }
        if !expected_map.contains_key(rel) {
            return Err(CoreError::ArchiveUnsafe(format!(
                "unverified file '{rel}' present in bundle without checksum entry"
            )));
        }
    }

    Ok(manifest)
}

fn validate_bundle_rel_path(path: &Path, max_depth: usize) -> Result<String> {
    let raw_str = path.to_string_lossy();
    if raw_str.is_empty() || raw_str.contains('\0') || path.is_absolute() {
        return Err(CoreError::ArchiveUnsafe(format!(
            "unsafe archive path rejected: '{raw_str}'"
        )));
    }
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(p) => {
                let s = p.to_string_lossy();
                if s.contains(':') {
                    return Err(CoreError::ArchiveUnsafe(format!(
                        "colon/drive prefix rejected in archive path: '{raw_str}'"
                    )));
                }
                parts.push(s.to_string());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CoreError::ArchiveUnsafe(format!(
                    "path traversal rejected in archive path: '{raw_str}'"
                )));
            }
        }
    }
    if parts.is_empty() {
        return Err(CoreError::ArchiveUnsafe("empty archive entry path".into()));
    }
    if parts.len() > max_depth {
        return Err(CoreError::ArchiveUnsafe(format!(
            "archive path '{raw_str}' exceeds max depth {max_depth}"
        )));
    }
    Ok(parts.join("/"))
}

fn collect_directory_files(
    dir: &Path,
    rel_prefix: &str,
    out: &mut BTreeMap<String, Vec<u8>>,
    policy: SecretExportPolicy,
    extra_secrets: &[String],
    stripped_count: &mut usize,
) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .collect();
    entries.sort();

    for path in entries {
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let rel = format!("{rel_prefix}/{name}");
        if meta.is_dir() {
            collect_directory_files(&path, &rel, out, policy, extra_secrets, stripped_count)?;
        } else if meta.is_file() {
            let raw = fs::read(&path)?;
            let clean =
                sanitize_or_reject_bytes(&rel, raw, policy, extra_secrets, stripped_count)?;
            out.insert(rel, clean);
        }
    }
    Ok(())
}

fn is_text_media(media_type: &str) -> bool {
    let m = media_type.to_ascii_lowercase();
    m.starts_with("text/")
        || m.contains("json")
        || m.contains("yaml")
        || m.contains("xml")
        || m.contains("svg")
        || m.contains("csv")
}

/// Scans UTF-8 text payloads for known credential/token prefixes and PEM blocks.
/// Never allows raw secrets into an exported portable bundle.
pub fn scan_and_strip_secrets(
    text: &str,
    extra_secrets: &[String],
) -> (String, Vec<String>) {
    let mut out = text.to_string();
    let mut findings = Vec::new();

    // 1. Exact caller-provided secrets.
    let mut exact: Vec<&String> = extra_secrets.iter().filter(|s| s.len() >= 4).collect();
    exact.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for secret in exact {
        if out.contains(secret.as_str()) {
            findings.push("explicit_session_secret".to_string());
            out = out.replace(secret.as_str(), "[REDACTED_SECRET]");
        }
    }

    // 2. PEM private key blocks.
    for marker in [
        "-----BEGIN PRIVATE KEY-----",
        "-----BEGIN RSA PRIVATE KEY-----",
        "-----BEGIN EC PRIVATE KEY-----",
        "-----BEGIN OPENSSH PRIVATE KEY-----",
    ] {
        while let Some(start) = out.find(marker) {
            findings.push("pem_private_key".to_string());
            let end_marker = "-----END ";
            if let Some(rel_end) = out[start..].find(end_marker) {
                let end_line = out[start + rel_end..]
                    .find("-----")
                    .map(|p| start + rel_end + p + 5)
                    .unwrap_or(out.len());
                let after = out[end_line..]
                    .find("-----")
                    .map(|p| end_line + p + 5)
                    .unwrap_or(end_line);
                out.replace_range(start..after, "[REDACTED_PRIVATE_KEY]");
            } else {
                out.replace_range(start..start + marker.len(), "[REDACTED_PRIVATE_KEY]");
            }
        }
    }

    // 3. Token prefixes: hf_, sk-ant-, sk-, AIza, ghp_, github_pat_, Bearer <token>
    let prefixes: &[(&str, usize, &str)] = &[
        ("sk-ant-", 16, "anthropic_api_key"),
        ("sk-", 16, "openai_or_sk_token"),
        ("hf_", 12, "huggingface_token"),
        ("AIza", 20, "google_api_key"),
        ("ghp_", 16, "github_token"),
        ("github_pat_", 16, "github_pat_token"),
    ];

    for &(prefix, min_len, label) in prefixes {
        let mut cursor = 0;
        while let Some(rel_pos) = out[cursor..].find(prefix) {
            let start = cursor + rel_pos;
            let rest = &out[start..];
            let token_len = rest
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                .count();
            if token_len >= min_len {
                findings.push(label.to_string());
                out.replace_range(start..start + token_len, "[REDACTED_SECRET]");
                cursor = start + "[REDACTED_SECRET]".len();
            } else {
                cursor = start + prefix.len();
            }
        }
    }

    // 4. Bearer <token>
    let mut cursor = 0;
    while let Some(rel_pos) = out[cursor..].find("Bearer ") {
        let start = cursor + rel_pos;
        let tok_start = start + "Bearer ".len();
        let tok_len = out[tok_start..]
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            .count();
        if tok_len >= 12 {
            findings.push("bearer_token".to_string());
            out.replace_range(tok_start..tok_start + tok_len, "[REDACTED_SECRET]");
            cursor = tok_start + "[REDACTED_SECRET]".len();
        } else {
            cursor = tok_start;
        }
    }

    (out, findings)
}

fn sanitize_or_reject_bytes(
    location: &str,
    bytes: Vec<u8>,
    policy: SecretExportPolicy,
    extra_secrets: &[String],
    stripped_count: &mut usize,
) -> Result<Vec<u8>> {
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Ok(bytes);
    };
    let (cleaned, findings) = scan_and_strip_secrets(text, extra_secrets);
    if findings.is_empty() {
        return Ok(bytes);
    }
    match policy {
        SecretExportPolicy::RejectOnMatch => Err(CoreError::SecretLeakDetected {
            location: location.to_string(),
            pattern: findings[0].clone(),
        }),
        SecretExportPolicy::RedactAndStrip => {
            *stripped_count += findings.len();
            Ok(cleaned.into_bytes())
        }
    }
}
