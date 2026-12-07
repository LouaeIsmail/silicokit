use crate::error::{InstallerError, Result};
use crate::preflight::available_disk_bytes_for;
use crate::registry::{InstallStage, InstallState, LicenseGate, ResolvedInstallPlan};
use crate::transport::{HttpRequest, HttpTransport, ReqwestTransport};
use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use silicokit_security::{validate_relative_path, PermissionScope, PolicyEngine, PolicyRequest};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Notify;

/// Cooperative cancellation handle shared between UI/CLI cancel requests and active downloads.
#[derive(Clone, Default)]
pub struct CancellationToken {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Asynchronously resolves as soon as `cancel()` is invoked (race-free Notify pattern).
    pub async fn cancelled(&self) {
        loop {
            if self.is_cancelled() {
                return;
            }
            let notified = self.notify.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

/// Real progress event emitted during download, verification, environment setup, and smoke test.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgressEvent {
    pub job_id: String,
    pub stage: InstallStage,
    pub file_path: Option<String>,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub rate_bps: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledFileRecord {
    pub relative_path: String,
    pub cas_sha256: String,
    pub byte_size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledModelRevision {
    pub revision_id: String,
    pub adapter_id: String,
    pub variant_id: String,
    pub upstream_repo_id: Option<String>,
    pub pinned_commit_sha: String,
    pub precision: String,
    pub files: Vec<InstalledFileRecord>,
    pub env_lock_id: Option<String>,
    pub install_state: InstallState,
    pub smoke_test_passed: bool,
    pub smoke_test_summary: Option<String>,
    pub referenced_run_ids: BTreeSet<String>,
    pub installed_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UninstallImpact {
    pub revision_id: String,
    pub referenced_run_ids: Vec<String>,
    pub blocked_by_runs: bool,
    pub reclaimable_bytes: u64,
    pub shared_preserved_bytes: u64,
    pub reclaimable_blobs: Vec<String>,
    pub shared_blobs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairReport {
    pub revision_id: String,
    pub healthy: bool,
    pub verified_files: usize,
    pub missing_files: Vec<String>,
    pub corrupted_files: Vec<String>,
}

/// Returns standard local Hugging Face Hub cache directories (`$HUGGINGFACE_HUB_CACHE`,
/// `$HF_HOME/hub`, `$HOME/.cache/huggingface/hub`) without touching any unrelated paths.
/// Respects explicit `HOME` overrides so clean-environment tests remain strictly isolated.
pub fn detect_hf_hub_cache_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(hub_cache) = std::env::var_os("HUGGINGFACE_HUB_CACHE") {
        let p = PathBuf::from(hub_cache);
        if !p.as_os_str().is_empty() && p.is_dir() && !roots.contains(&p) {
            roots.push(p);
        }
    }
    if let Some(hf_home) = std::env::var_os("HF_HOME") {
        let p = PathBuf::from(hf_home).join("hub");
        if p.is_dir() && !roots.contains(&p) {
            roots.push(p);
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let p = PathBuf::from(home)
            .join(".cache")
            .join("huggingface")
            .join("hub");
        if p.is_dir() && !roots.contains(&p) {
            roots.push(p);
        }
    }
    roots
}

/// Content-addressed blob store (`<root>/cas/sha256/<ab>/<cd>/<64-hex>`) + staging dir + install ledger.
pub struct ModelCasStore {
    root: PathBuf,
    hf_cache_roots: Vec<PathBuf>,
}

impl ModelCasStore {
    pub fn new(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        fs::create_dir_all(root.join("cas").join("sha256"))?;
        fs::create_dir_all(root.join("tmp"))?;
        Ok(Self {
            root,
            hf_cache_roots: detect_hf_hub_cache_roots(),
        })
    }

    /// Overrides discovered Hugging Face Hub cache directories (useful for deterministic
    /// isolated tests that either disable host HF cache reuse or point to a dedicated cache).
    pub fn with_hf_cache_roots(mut self, roots: Vec<PathBuf>) -> Self {
        self.hf_cache_roots = roots;
        self
    }

    pub fn hf_cache_roots(&self) -> &[PathBuf] {
        &self.hf_cache_roots
    }

    /// Locates an already-cached Hugging Face Hub snapshot or LFS blob for a pinned repo/commit/file.
    /// Read-only: NEVER mutates the Hugging Face Hub cache.
    pub fn find_hf_cached_file(
        &self,
        repo_id: &str,
        commit_sha: &str,
        relative_path: &str,
        expected_sha256: Option<&str>,
    ) -> Option<PathBuf> {
        let clean_rel = validate_relative_path(relative_path).ok()?;
        let repo_dir = format!("models--{}", repo_id.replace('/', "--"));
        for hub_root in &self.hf_cache_roots {
            let repo_root = hub_root.join(&repo_dir);
            if !repo_root.is_dir() {
                continue;
            }
            let snap_file = repo_root
                .join("snapshots")
                .join(commit_sha)
                .join(&clean_rel);
            if let Ok(resolved) = fs::canonicalize(&snap_file) {
                if resolved.is_file() {
                    return Some(resolved);
                }
            }
            if let Some(sha) = expected_sha256 {
                if sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                    let blob = repo_root.join("blobs").join(sha.to_ascii_lowercase());
                    if blob.is_file() {
                        return Some(blob);
                    }
                }
            }
        }
        None
    }

    /// Returns the verified byte size of a matching cached HF Hub file without re-hashing multi-GB shards
    /// during quote estimation (full SHA-256 verification still runs during `import_hf_cached_file_to_cas`).
    pub fn cached_hf_file_size(
        &self,
        repo_id: &str,
        commit_sha: &str,
        relative_path: &str,
        expected_sha256: Option<&str>,
        expected_size: Option<u64>,
    ) -> Option<u64> {
        let path = self.find_hf_cached_file(repo_id, commit_sha, relative_path, expected_sha256)?;
        let len = fs::metadata(&path).ok()?.len();
        if let Some(exp) = expected_size {
            if len != exp {
                return None;
            }
        }
        Some(len)
    }

    /// Verifies a local HF Hub cached file via cancellable SHA-256 and imports it into SilicoKit CAS
    /// using an atomic copy-on-write clone (APFS `cp -c` on macOS, falling back to cancellable copy)
    /// so zero redundant network bytes are downloaded and the upstream HF cache is never mutated.
    pub fn import_hf_cached_file_to_cas(
        &self,
        src_path: &Path,
        expected_sha256: Option<&str>,
        expected_size: Option<u64>,
        cancel: &CancellationToken,
    ) -> Result<Option<(String, u64)>> {
        if cancel.is_cancelled() {
            return Err(InstallerError::Cancelled);
        }
        let meta = match fs::metadata(src_path) {
            Ok(m) if m.is_file() => m,
            _ => return Ok(None),
        };
        let actual_size = meta.len();
        if let Some(exp_sz) = expected_size {
            if actual_size != exp_sz {
                return Ok(None);
            }
        }

        let actual_sha = sha256_file_cancellable(src_path, cancel)?;
        if let Some(exp_sha) = expected_sha256 {
            if !actual_sha.eq_ignore_ascii_case(exp_sha) {
                return Ok(None);
            }
        }

        if self.has_verified_blob(&actual_sha) {
            return Ok(Some((actual_sha, actual_size)));
        }

        let tmp_dir = self.root.join("tmp");
        fs::create_dir_all(&tmp_dir)?;
        let tmp_path = tmp_dir.join(format!("hf_import_{}.tmp", uuid::Uuid::new_v4().simple()));

        // Prefer APFS copy-on-write clone on macOS (instantaneous & zero extra disk blocks for 15.6 GB CellGemma).
        let mut cloned = false;
        #[cfg(target_os = "macos")]
        {
            if let Ok(status) = std::process::Command::new("/bin/cp")
                .args(["-c", "--"])
                .arg(src_path)
                .arg(&tmp_path)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
            {
                if status.success() && tmp_path.is_file() {
                    cloned = true;
                } else {
                    let _ = fs::remove_file(&tmp_path);
                }
            }
        }

        if !cloned {
            if let Err(err) = copy_file_cancellable(src_path, &tmp_path, cancel) {
                let _ = fs::remove_file(&tmp_path);
                return Err(err);
            }
        }

        if cancel.is_cancelled() {
            let _ = fs::remove_file(&tmp_path);
            return Err(InstallerError::Cancelled);
        }

        self.commit_part_to_cas(&tmp_path, &actual_sha)?;
        Ok(Some((actual_sha, actual_size)))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn cas_path(&self, sha256: &str) -> Result<PathBuf> {
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(InstallerError::Validation(format!(
                "invalid sha256 digest '{sha256}'"
            )));
        }
        let lower = sha256.to_ascii_lowercase();
        Ok(self
            .root
            .join("cas")
            .join("sha256")
            .join(&lower[0..2])
            .join(&lower[2..4])
            .join(lower))
    }

    pub fn has_verified_blob(&self, sha256: &str) -> bool {
        self.cas_path(sha256).map(|p| p.is_file()).unwrap_or(false)
    }

    pub fn existing_sha256_set(&self) -> HashSet<String> {
        let mut set = HashSet::new();
        let base = self.root.join("cas").join("sha256");
        if let Ok(level1) = fs::read_dir(base) {
            for e1 in level1.flatten() {
                if let Ok(level2) = fs::read_dir(e1.path()) {
                    for e2 in level2.flatten() {
                        if let Ok(files) = fs::read_dir(e2.path()) {
                            for f in files.flatten() {
                                if f.path().is_file() {
                                    if let Some(name) = f.file_name().to_str() {
                                        if name.len() == 64 {
                                            set.insert(name.to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        set
    }

    pub fn part_path(&self, plan_key: &str, relative_path: &str) -> Result<PathBuf> {
        let clean = validate_relative_path(relative_path)?;
        let safe_name = clean.to_string_lossy().replace('/', "__");
        let dir = self.root.join("tmp").join(plan_key);
        fs::create_dir_all(&dir)?;
        Ok(dir.join(format!("{safe_name}.part")))
    }

    pub fn partial_bytes_map(&self, plan_key: &str, rel_paths: &[String]) -> BTreeMap<String, u64> {
        let mut map = BTreeMap::new();
        for rel in rel_paths {
            if let Ok(path) = self.part_path(plan_key, rel) {
                if let Ok(meta) = fs::metadata(&path) {
                    if meta.len() > 0 {
                        map.insert(rel.clone(), meta.len());
                    }
                }
            }
        }
        map
    }

    /// Atomically commits a verified temporary `.part` file into the immutable CAS store.
    pub fn commit_part_to_cas(&self, part_path: &Path, sha256: &str) -> Result<PathBuf> {
        let dest = self.cas_path(sha256)?;
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        if dest.exists() {
            let _ = fs::remove_file(part_path);
            return Ok(dest);
        }
        fs::rename(part_path, &dest)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(0o444));
        }
        Ok(dest)
    }

    pub fn remove_cas_blob(&self, sha256: &str) -> Result<u64> {
        let path = self.cas_path(sha256)?;
        if !path.exists() {
            return Ok(0);
        }
        let len = fs::metadata(&path)?.len();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o644));
        }
        fs::remove_file(&path)?;
        Ok(len)
    }

    fn ledger_path(&self) -> PathBuf {
        self.root.join("install_ledger.json")
    }

    pub fn load_ledger(&self) -> Result<InstallLedger> {
        let path = self.ledger_path();
        if !path.exists() {
            return Ok(InstallLedger::default());
        }
        let raw = fs::read_to_string(&path)?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn save_ledger(&self, ledger: &InstallLedger) -> Result<()> {
        let path = self.ledger_path();
        let tmp_dir = self.root.join("tmp");
        fs::create_dir_all(&tmp_dir)?;
        let tmp = tmp_dir.join(format!(
            "install_ledger_{}.json.tmp",
            uuid::Uuid::new_v4().simple()
        ));
        let bytes = serde_json::to_vec_pretty(ledger)?;
        let write_res = (|| -> std::io::Result<()> {
            let mut file = File::create(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(e) = write_res {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        if let Err(e) = fs::rename(&tmp, &path) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    }

    /// Removes a plan's staging directory under `<root>/tmp/<plan_key>` if present.
    pub fn remove_plan_staging_dir(&self, plan_key: &str) {
        let dir = self.root.join("tmp").join(plan_key);
        if dir.is_dir() {
            let _ = fs::remove_dir_all(&dir);
        }
    }

    /// Returns the materialized directory path for a specific installed model revision.
    pub fn revision_model_dir(
        &self,
        adapter_id: &str,
        variant_id: &str,
        pinned_commit_sha: &str,
    ) -> PathBuf {
        let short_sha = &pinned_commit_sha[..pinned_commit_sha.len().min(12)];
        self.root
            .join("models")
            .join(adapter_id)
            .join(variant_id)
            .join(short_sha)
    }

    /// Materializes a verified installed model revision into a HuggingFace-compatible directory
    /// tree using zero-copy hardlinks (falling back to symlinks or copies) pointing to immutable CAS blobs.
    pub fn materialize_revision_dir(&self, revision: &InstalledModelRevision) -> Result<PathBuf> {
        let model_dir = self.revision_model_dir(
            &revision.adapter_id,
            &revision.variant_id,
            &revision.pinned_commit_sha,
        );
        fs::create_dir_all(&model_dir)?;

        for file in &revision.files {
            let clean_rel = validate_relative_path(&file.relative_path)?;
            let src = self.cas_path(&file.cas_sha256)?;
            if !src.is_file() {
                return Err(InstallerError::NotFound(format!(
                    "CAS blob '{}' missing for '{}'",
                    file.cas_sha256, file.relative_path
                )));
            }
            let dest = model_dir.join(&clean_rel);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            if dest.exists() || dest.symlink_metadata().is_ok() {
                let _ = fs::remove_file(&dest);
            }
            if fs::hard_link(&src, &dest).is_err() {
                #[cfg(unix)]
                let linked = std::os::unix::fs::symlink(&src, &dest).is_ok();
                #[cfg(not(unix))]
                let linked = false;
                if !linked {
                    fs::copy(&src, &dest)?;
                }
            }
        }
        Ok(model_dir)
    }

    /// Re-verifies every CAS blob for a recorded model revision and detects missing or corrupted files.
    pub fn verify_revision(&self, revision_id: &str) -> Result<RepairReport> {
        let ledger = self.load_ledger()?;
        let rec = ledger
            .revisions
            .get(revision_id)
            .ok_or_else(|| InstallerError::NotFound(format!("model revision '{revision_id}'")))?;

        let mut verified_files = 0usize;
        let mut missing_files = Vec::new();
        let mut corrupted_files = Vec::new();

        for file in &rec.files {
            let cas_path = self.cas_path(&file.cas_sha256)?;
            if !cas_path.exists() {
                missing_files.push(file.relative_path.clone());
                continue;
            }
            let actual = sha256_file(&cas_path)?;
            if actual != file.cas_sha256 {
                corrupted_files.push(file.relative_path.clone());
            } else {
                verified_files += 1;
            }
        }

        let healthy = missing_files.is_empty() && corrupted_files.is_empty();
        Ok(RepairReport {
            revision_id: revision_id.to_string(),
            healthy,
            verified_files,
            missing_files,
            corrupted_files,
        })
    }

    /// Computes exact shared vs reclaimable bytes and run-reference guards before uninstall.
    pub fn uninstall_preview(&self, revision_id: &str) -> Result<UninstallImpact> {
        let ledger = self.load_ledger()?;
        let target = ledger
            .revisions
            .get(revision_id)
            .ok_or_else(|| InstallerError::NotFound(format!("model revision '{revision_id}'")))?;

        let mut other_blobs: HashSet<&str> = HashSet::new();
        for (id, rev) in &ledger.revisions {
            if id != revision_id {
                for f in &rev.files {
                    other_blobs.insert(f.cas_sha256.as_str());
                }
            }
        }

        let mut reclaimable_bytes = 0u64;
        let mut shared_preserved_bytes = 0u64;
        let mut reclaimable_blobs = Vec::new();
        let mut shared_blobs = Vec::new();
        let mut seen = HashSet::new();

        for file in &target.files {
            if !seen.insert(file.cas_sha256.as_str()) {
                continue;
            }
            if other_blobs.contains(file.cas_sha256.as_str()) {
                shared_preserved_bytes = shared_preserved_bytes.saturating_add(file.byte_size);
                shared_blobs.push(file.cas_sha256.clone());
            } else {
                reclaimable_bytes = reclaimable_bytes.saturating_add(file.byte_size);
                reclaimable_blobs.push(file.cas_sha256.clone());
            }
        }

        let referenced_run_ids: Vec<String> = target.referenced_run_ids.iter().cloned().collect();
        let blocked_by_runs = !referenced_run_ids.is_empty();

        Ok(UninstallImpact {
            revision_id: revision_id.to_string(),
            referenced_run_ids,
            blocked_by_runs,
            reclaimable_bytes,
            shared_preserved_bytes,
            reclaimable_blobs,
            shared_blobs,
        })
    }

    /// Uninstalls a model revision, removing its materialized model directory & staging dir
    /// (so hardlinked CAS blobs actually drop to nlink=0 and reclaim disk space immediately),
    /// preserving shared CAS blobs referenced by other revisions, and refusing to delete revisions
    /// referenced by existing runs unless `force == true`.
    pub fn uninstall_revision(&self, revision_id: &str, force: bool) -> Result<u64> {
        let impact = self.uninstall_preview(revision_id)?;
        if impact.blocked_by_runs && !force {
            return Err(InstallerError::RevisionInUse(
                revision_id.to_string(),
                impact.referenced_run_ids,
            ));
        }

        let mut ledger = self.load_ledger()?;
        let removed_rec = ledger.revisions.remove(revision_id);
        self.save_ledger(&ledger)?;

        // Remove materialized revision directory FIRST so hardlinks don't keep CAS inodes pinned on disk.
        if let Some(ref rec) = removed_rec {
            let model_dir = self.revision_model_dir(
                &rec.adapter_id,
                &rec.variant_id,
                &rec.pinned_commit_sha,
            );
            if model_dir.exists() {
                let _ = remove_dir_all_writable(&model_dir);
                // Prune empty variant / adapter parent directories cleanly.
                if let Some(variant_dir) = model_dir.parent() {
                    let _ = fs::remove_dir(variant_dir);
                    if let Some(adapter_dir) = variant_dir.parent() {
                        let _ = fs::remove_dir(adapter_dir);
                    }
                }
            }
            let short_sha = &rec.pinned_commit_sha[..rec.pinned_commit_sha.len().min(12)];
            self.remove_plan_staging_dir(&format!("{}_{}", rec.adapter_id, short_sha));
        }

        let mut reclaimed = 0u64;
        for blob in &impact.reclaimable_blobs {
            reclaimed = reclaimed.saturating_add(self.remove_cas_blob(blob)?);
        }
        Ok(reclaimed)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InstallLedger {
    pub revisions: BTreeMap<String, InstalledModelRevision>,
}

impl InstallLedger {
    pub fn attach_run_reference(&mut self, revision_id: &str, run_id: impl Into<String>) -> Result<()> {
        let rec = self
            .revisions
            .get_mut(revision_id)
            .ok_or_else(|| InstallerError::NotFound(format!("model revision '{revision_id}'")))?;
        rec.referenced_run_ids.insert(run_id.into());
        rec.updated_at = Utc::now();
        Ok(())
    }

    /// Transitions an installed revision to `Ready` ONLY after a real worker smoke test passes.
    pub fn record_smoke_test_result(
        &mut self,
        revision_id: &str,
        passed: bool,
        summary: String,
    ) -> Result<()> {
        let rec = self
            .revisions
            .get_mut(revision_id)
            .ok_or_else(|| InstallerError::NotFound(format!("model revision '{revision_id}'")))?;
        rec.smoke_test_passed = passed;
        rec.smoke_test_summary = Some(summary);
        rec.install_state = if passed {
            InstallState::Ready
        } else {
            InstallState::Failed
        };
        rec.updated_at = Utc::now();
        Ok(())
    }
}

pub fn sha256_file(path: &Path) -> Result<String> {
    sha256_file_cancellable(path, &CancellationToken::new())
}

/// Computes SHA-256 of `path` while cooperatively checking `cancel` so multi-GB verification
/// can abort within milliseconds on user cancellation. On macOS, large files (>= 32 MiB) use
/// Apple's hardware-accelerated `/usr/bin/openssl dgst -sha256` (~1.7 GB/s on Apple Silicon)
/// in an isolated process group with 20ms cancel polling, falling back to pure-Rust `sha2`.
pub fn sha256_file_cancellable(path: &Path, cancel: &CancellationToken) -> Result<String> {
    if cancel.is_cancelled() {
        return Err(InstallerError::Cancelled);
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(meta) = fs::metadata(path) {
            if meta.len() >= 32 * 1024 * 1024 && Path::new("/usr/bin/openssl").is_file() {
                if let Some(digest) = sha256_file_macos_openssl(path, cancel)? {
                    return Ok(digest);
                }
            }
        }
    }

    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut chunks = 0usize;
    loop {
        if chunks % 16 == 0 && cancel.is_cancelled() {
            return Err(InstallerError::Cancelled);
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        chunks += 1;
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(target_os = "macos")]
fn sha256_file_macos_openssl(path: &Path, cancel: &CancellationToken) -> Result<Option<String>> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let mut cmd = Command::new("/usr/bin/openssl");
    cmd.args(["dgst", "-sha256", "-r"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);

    let Ok(mut child) = cmd.spawn() else {
        return Ok(None);
    };
    let pid = child.id();

    loop {
        if cancel.is_cancelled() {
            crate::env_manager::signal_process_group(pid, "KILL");
            let _ = child.kill();
            let _ = child.wait();
            return Err(InstallerError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return Ok(None);
                }
                let mut out = String::new();
                if let Some(mut stdout) = child.stdout.take() {
                    let _ = stdout.read_to_string(&mut out);
                }
                let token = out.split_whitespace().next().unwrap_or("");
                if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Ok(Some(token.to_ascii_lowercase()));
                }
                return Ok(None);
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
            Err(_) => return Ok(None),
        }
    }
}

fn copy_file_cancellable(src: &Path, dst: &Path, cancel: &CancellationToken) -> Result<u64> {
    let mut reader = File::open(src)?;
    let mut writer = File::create(dst)?;
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    let mut chunks = 0usize;
    loop {
        if chunks % 16 == 0 && cancel.is_cancelled() {
            return Err(InstallerError::Cancelled);
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        total = total.saturating_add(n as u64);
        chunks += 1;
    }
    writer.flush()?;
    writer.sync_all()?;
    Ok(total)
}

fn remove_dir_all_writable(dir: &Path) -> std::io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() && !p.is_symlink() {
                    let _ = remove_dir_all_writable(&p);
                } else if !p.is_symlink() {
                    let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o644));
                }
            }
        }
    }
    fs::remove_dir_all(dir)
}

/// Resumable, verified streaming downloader with disk preflight, HTTP Range resume,
/// cancellation preservation, SHA-256 verification, and CAS commit.
pub struct ModelDownloader {
    transport: Arc<dyn HttpTransport>,
    available_disk_override: Option<u64>,
}

impl ModelDownloader {
    pub fn new() -> Result<Self> {
        let transport = Arc::new(ReqwestTransport::new(None)?);
        Ok(Self::with_transport(transport))
    }

    pub fn with_transport(transport: Arc<dyn HttpTransport>) -> Self {
        Self {
            transport,
            available_disk_override: None,
        }
    }

    /// Test hook to simulate low-disk conditions cleanly without filling real storage.
    pub fn with_available_disk_override(mut self, bytes: u64) -> Self {
        self.available_disk_override = Some(bytes);
        self
    }

    /// Downloads and verifies every file in `plan`, committing verified blobs into `cas`.
    /// Completion of this method leaves the revision in `InstallState::InstalledUnverified`
    /// (NEVER `Ready`) until environment provisioning AND the real worker smoke test pass!
    #[allow(clippy::too_many_arguments)]
    pub async fn download_plan<F>(
        &self,
        plan: &ResolvedInstallPlan,
        cas: &ModelCasStore,
        accepted_license: bool,
        hf_token: Option<&str>,
        policy: Option<&PolicyEngine>,
        cancel: &CancellationToken,
        mut on_progress: F,
    ) -> Result<InstalledModelRevision>
    where
        F: FnMut(DownloadProgressEvent),
    {
        // 1. Enforce license acceptance gate when required.
        if (plan.upstream_gated || plan.license_gate != LicenseGate::Open) && !accepted_license {
            return Err(InstallerError::LicenseGateRequired {
                model_id: plan.adapter_id.clone(),
                license_url: plan.license_url.clone(),
                message: format!(
                    "Explicit user acceptance of {} is required before downloading.",
                    plan.license_spdx
                ),
            });
        }

        // 2. Enforce safetensors-only / trust_remote_code rules before ANY cache reuse or download.
        if let Some(engine) = policy {
            for file in &plan.files {
                let sha_or_path = file.sha256.as_deref().unwrap_or(&file.relative_path);
                engine.enforce_model_artifact_safety(
                    "global",
                    &file.relative_path,
                    sha_or_path,
                    plan.trust_remote_code,
                )?;
            }
        }

        // 3. Disk-space pre-check before transferring bytes.
        let required_disk = plan
            .quote
            .temporary_peak_bytes
            .or_else(|| plan.quote.remaining_download_bytes())
            .unwrap_or(0);
        let available_disk = self
            .available_disk_override
            .or_else(|| available_disk_bytes_for(cas.root()));
        if let Some(avail) = available_disk {
            if required_disk > avail {
                return Err(InstallerError::InsufficientDisk {
                    required_bytes: required_disk,
                    available_bytes: avail,
                });
            }
        }

        let short_sha = &plan.pinned_commit_sha[..plan.pinned_commit_sha.len().min(12)];
        let plan_key = format!("{}_{}", plan.adapter_id, short_sha);
        let revision_id = format!("{}:{}:{}", plan.adapter_id, plan.variant_id, short_sha);
        let total_expected = plan.quote.total_download_bytes;
        let mut cumulative_done = 0u64;
        let mut installed_files = Vec::with_capacity(plan.files.len());
        let start_time = Instant::now();

        let record_partial_state = |cas: &ModelCasStore, files_done: &[InstalledFileRecord]| {
            if let Ok(mut ledger) = cas.load_ledger() {
                // Never downgrade an already-Ready revision on a cancelled repair/reinstall.
                if ledger
                    .revisions
                    .get(&revision_id)
                    .map(|r| r.install_state == InstallState::Ready)
                    .unwrap_or(false)
                {
                    return;
                }
                let now = Utc::now();
                let entry = ledger
                    .revisions
                    .entry(revision_id.clone())
                    .or_insert_with(|| InstalledModelRevision {
                        revision_id: revision_id.clone(),
                        adapter_id: plan.adapter_id.clone(),
                        variant_id: plan.variant_id.clone(),
                        upstream_repo_id: plan.upstream_repo_id.clone(),
                        pinned_commit_sha: plan.pinned_commit_sha.clone(),
                        precision: plan.precision.clone(),
                        files: Vec::new(),
                        env_lock_id: None,
                        install_state: InstallState::Partial,
                        smoke_test_passed: false,
                        smoke_test_summary: None,
                        referenced_run_ids: BTreeSet::new(),
                        installed_at: now,
                        updated_at: now,
                    });
                entry.files = files_done.to_vec();
                entry.install_state = InstallState::Partial;
                entry.smoke_test_passed = false;
                entry.updated_at = now;
                let _ = cas.save_ledger(&ledger);
            }
        };

        for file in &plan.files {
            if cancel.is_cancelled() {
                if !installed_files.is_empty() {
                    record_partial_state(cas, &installed_files);
                }
                return Err(InstallerError::Cancelled);
            }

            // Skip network download if verified blob already exists in CAS.
            if let Some(expected_sha) = file.sha256.as_deref() {
                if cas.has_verified_blob(expected_sha) {
                    let existing_path = cas.cas_path(expected_sha)?;
                    let actual_len = fs::metadata(&existing_path)?.len();
                    cumulative_done = cumulative_done.saturating_add(actual_len);
                    on_progress(DownloadProgressEvent {
                        job_id: plan.plan_id.clone(),
                        stage: InstallStage::Download,
                        file_path: Some(file.relative_path.clone()),
                        bytes_done: cumulative_done,
                        bytes_total: total_expected,
                        rate_bps: None,
                    });
                    installed_files.push(InstalledFileRecord {
                        relative_path: file.relative_path.clone(),
                        cas_sha256: expected_sha.to_string(),
                        byte_size: actual_len,
                    });
                    continue;
                }
            }

            // Reuse verified file from local Hugging Face Hub cache when available (zero redundant network download!).
            if let Some(repo_id) = plan.upstream_repo_id.as_deref() {
                if let Some(hf_src) = cas.find_hf_cached_file(
                    repo_id,
                    &plan.pinned_commit_sha,
                    &file.relative_path,
                    file.sha256.as_deref(),
                ) {
                    on_progress(DownloadProgressEvent {
                        job_id: plan.plan_id.clone(),
                        stage: InstallStage::Verify,
                        file_path: Some(format!("Reusing cached {}", file.relative_path)),
                        bytes_done: cumulative_done,
                        bytes_total: total_expected,
                        rate_bps: None,
                    });
                    let cas_root = cas.root().to_path_buf();
                    let hf_roots = cas.hf_cache_roots().to_vec();
                    let exp_sha = file.sha256.clone();
                    let exp_size = file.byte_size;
                    let cancel_bg = cancel.clone();
                    let import_res = tokio::task::spawn_blocking(move || {
                        let cas_bg = ModelCasStore::new(cas_root)?.with_hf_cache_roots(hf_roots);
                        cas_bg.import_hf_cached_file_to_cas(
                            &hf_src,
                            exp_sha.as_deref(),
                            exp_size,
                            &cancel_bg,
                        )
                    })
                    .await
                    .map_err(|e| InstallerError::Validation(format!("cache import join error: {e}")))?;

                    match import_res {
                        Ok(Some((actual_sha, actual_len))) => {
                            cumulative_done = cumulative_done.saturating_add(actual_len);
                            on_progress(DownloadProgressEvent {
                                job_id: plan.plan_id.clone(),
                                stage: InstallStage::Verify,
                                file_path: Some(file.relative_path.clone()),
                                bytes_done: cumulative_done,
                                bytes_total: total_expected,
                                rate_bps: None,
                            });
                            installed_files.push(InstalledFileRecord {
                                relative_path: file.relative_path.clone(),
                                cas_sha256: actual_sha,
                                byte_size: actual_len,
                            });
                            continue;
                        }
                        Ok(None) => {
                            // Local HF cache entry size or checksum did not match; fall through to network download.
                        }
                        Err(InstallerError::Cancelled) => {
                            if !installed_files.is_empty() {
                                record_partial_state(cas, &installed_files);
                            }
                            return Err(InstallerError::Cancelled);
                        }
                        Err(e) => return Err(e),
                    }
                }
            }

            let part_path = cas.part_path(&plan_key, &file.relative_path)?;
            let mut existing_part_len = fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);

            // Guard against corrupted/oversized `.part` files before resuming.
            if let Some(expected_sz) = file.byte_size {
                if existing_part_len > expected_sz {
                    let _ = fs::remove_file(&part_path);
                    existing_part_len = 0;
                } else if existing_part_len == expected_sz && expected_sz > 0 {
                    // Already have all bytes in `.part`; verify SHA-256 directly without network!
                    on_progress(DownloadProgressEvent {
                        job_id: plan.plan_id.clone(),
                        stage: InstallStage::Verify,
                        file_path: Some(file.relative_path.clone()),
                        bytes_done: cumulative_done.saturating_add(existing_part_len),
                        bytes_total: total_expected,
                        rate_bps: None,
                    });
                    let verify_part = part_path.clone();
                    let cancel_bg = cancel.clone();
                    let actual_sha = tokio::task::spawn_blocking(move || {
                        sha256_file_cancellable(&verify_part, &cancel_bg)
                    })
                    .await
                    .map_err(|e| InstallerError::Validation(format!("verify join error: {e}")))?;

                    match actual_sha {
                        Ok(sha) => {
                            let ok_sha = file
                                .sha256
                                .as_deref()
                                .map(|exp| sha.eq_ignore_ascii_case(exp))
                                .unwrap_or(true);
                            if ok_sha {
                                cas.commit_part_to_cas(&part_path, &sha)?;
                                cumulative_done = cumulative_done.saturating_add(existing_part_len);
                                installed_files.push(InstalledFileRecord {
                                    relative_path: file.relative_path.clone(),
                                    cas_sha256: sha,
                                    byte_size: existing_part_len,
                                });
                                continue;
                            } else {
                                let _ = fs::remove_file(&part_path);
                                existing_part_len = 0;
                            }
                        }
                        Err(InstallerError::Cancelled) => {
                            record_partial_state(cas, &installed_files);
                            return Err(InstallerError::Cancelled);
                        }
                        Err(_) => {
                            let _ = fs::remove_file(&part_path);
                            existing_part_len = 0;
                        }
                    }
                }
            }

            // Enforce offline kill-switch right before making a network download request.
            if let Some(engine) = policy {
                if engine.is_offline_mode() {
                    let req = PolicyRequest {
                        project_id: "global".into(),
                        actor: "installer".into(),
                        agent_mode: None,
                        scope: PermissionScope::NetworkDownload,
                        subject_id: plan.adapter_id.clone(),
                        action_kind: format!("download_model:{}", plan.adapter_id),
                        payload_preview: serde_json::json!({
                            "plan_id": plan.plan_id,
                            "file": file.relative_path,
                        }),
                        from_untrusted_content: false,
                    };
                    engine.enforce(&req)?;
                }
            }

            let resp = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    if !installed_files.is_empty() || existing_part_len > 0 {
                        record_partial_state(cas, &installed_files);
                    }
                    return Err(InstallerError::Cancelled);
                }
                res = self.transport.get(HttpRequest {
                    url: file.download_url.clone(),
                    bearer_token: hf_token
                        .filter(|t| !t.trim().is_empty())
                        .map(String::from),
                    range_start: if existing_part_len > 0 {
                        Some(existing_part_len)
                    } else {
                        None
                    },
                }) => res?,
            };
            let status = resp.status;

            if status == 401 {
                return Err(InstallerError::AuthRequired {
                    repo_id: plan
                        .upstream_repo_id
                        .clone()
                        .unwrap_or_else(|| plan.adapter_id.clone()),
                    model_card_url: plan.license_url.clone(),
                });
            }
            if status == 403 {
                return Err(InstallerError::LicenseGateRequired {
                    model_id: plan.adapter_id.clone(),
                    license_url: plan.license_url.clone(),
                    message: format!("Download forbidden (403) for '{}'", file.relative_path),
                });
            }

            let mut out_file = if status == 206 && existing_part_len > 0 {
                let mut f = OpenOptions::new().write(true).open(&part_path)?;
                f.seek(SeekFrom::End(0))?;
                cumulative_done = cumulative_done.saturating_add(existing_part_len);
                f
            } else if status == 416 && file.byte_size == Some(existing_part_len) {
                // Already downloaded all bytes in `.part`; proceed straight to SHA-256 verification.
                cumulative_done = cumulative_done.saturating_add(existing_part_len);
                let verify_part = part_path.clone();
                let cancel_bg = cancel.clone();
                let actual_sha = tokio::task::spawn_blocking(move || {
                    sha256_file_cancellable(&verify_part, &cancel_bg)
                })
                .await
                .map_err(|e| InstallerError::Validation(format!("verify join error: {e}")))??;
                if let Some(expected_sha) = file.sha256.as_deref() {
                    if !actual_sha.eq_ignore_ascii_case(expected_sha) {
                        let _ = fs::remove_file(&part_path);
                        return Err(InstallerError::ChecksumMismatch {
                            artifact: file.relative_path.clone(),
                            expected: expected_sha.to_string(),
                            actual: actual_sha,
                        });
                    }
                }
                cas.commit_part_to_cas(&part_path, &actual_sha)?;
                installed_files.push(InstalledFileRecord {
                    relative_path: file.relative_path.clone(),
                    cas_sha256: actual_sha,
                    byte_size: existing_part_len,
                });
                continue;
            } else if status == 416 {
                // Range invalid / stale `.part`; clean up corrupt partial file so retry starts cleanly.
                let _ = fs::remove_file(&part_path);
                return Err(InstallerError::Validation(format!(
                    "partial download range mismatch (HTTP 416) for '{}'; cleared stale partial file — please retry",
                    file.relative_path
                )));
            } else if (200..300).contains(&status) {
                File::create(&part_path)?
            } else {
                return Err(InstallerError::Validation(format!(
                    "download of '{}' failed with HTTP {status}",
                    file.relative_path
                )));
            };

            let mut stream = resp.stream;
            let mut file_bytes_written = if status == 206 { existing_part_len } else { 0 };
            loop {
                if cancel.is_cancelled() {
                    let _ = out_file.flush();
                    let _ = out_file.sync_all();
                    drop(out_file);
                    if file_bytes_written == 0 {
                        let _ = fs::remove_file(&part_path);
                    }
                    if !installed_files.is_empty() || file_bytes_written > 0 {
                        record_partial_state(cas, &installed_files);
                    }
                    return Err(InstallerError::Cancelled);
                }
                let next_item = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        let _ = out_file.flush();
                        let _ = out_file.sync_all();
                        drop(out_file);
                        if file_bytes_written == 0 {
                            let _ = fs::remove_file(&part_path);
                        }
                        if !installed_files.is_empty() || file_bytes_written > 0 {
                            record_partial_state(cas, &installed_files);
                        }
                        return Err(InstallerError::Cancelled);
                    }
                    item = stream.next() => item,
                };
                let Some(chunk_res) = next_item else {
                    break;
                };
                let chunk = match chunk_res {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = out_file.flush();
                        let _ = out_file.sync_all();
                        drop(out_file);
                        if file_bytes_written == 0 {
                            let _ = fs::remove_file(&part_path);
                        } else {
                            record_partial_state(cas, &installed_files);
                        }
                        return Err(e);
                    }
                };
                out_file.write_all(&chunk)?;
                file_bytes_written = file_bytes_written.saturating_add(chunk.len() as u64);
                cumulative_done = cumulative_done.saturating_add(chunk.len() as u64);
                let elapsed = start_time.elapsed().as_secs_f64().max(0.001);
                let rate_bps = Some((cumulative_done as f64 / elapsed) as u64);
                on_progress(DownloadProgressEvent {
                    job_id: plan.plan_id.clone(),
                    stage: InstallStage::Download,
                    file_path: Some(file.relative_path.clone()),
                    bytes_done: cumulative_done,
                    bytes_total: total_expected,
                    rate_bps,
                });
            }
            out_file.flush()?;
            out_file.sync_all()?;
            drop(out_file);

            if cancel.is_cancelled() {
                if !installed_files.is_empty() || file_bytes_written > 0 {
                    record_partial_state(cas, &installed_files);
                }
                return Err(InstallerError::Cancelled);
            }

            // Verify SHA-256 on blocking pool with cooperative cancellation before committing to CAS.
            on_progress(DownloadProgressEvent {
                job_id: plan.plan_id.clone(),
                stage: InstallStage::Verify,
                file_path: Some(file.relative_path.clone()),
                bytes_done: cumulative_done,
                bytes_total: total_expected,
                rate_bps: None,
            });

            let verify_part = part_path.clone();
            let cancel_bg = cancel.clone();
            let actual_sha = match tokio::task::spawn_blocking(move || {
                sha256_file_cancellable(&verify_part, &cancel_bg)
            })
            .await
            .map_err(|e| InstallerError::Validation(format!("verify join error: {e}")))?
            {
                Ok(sha) => sha,
                Err(InstallerError::Cancelled) => {
                    record_partial_state(cas, &installed_files);
                    return Err(InstallerError::Cancelled);
                }
                Err(e) => return Err(e),
            };
            if let Some(expected_sha) = file.sha256.as_deref() {
                if !actual_sha.eq_ignore_ascii_case(expected_sha) {
                    let _ = fs::remove_file(&part_path);
                    return Err(InstallerError::ChecksumMismatch {
                        artifact: file.relative_path.clone(),
                        expected: expected_sha.to_string(),
                        actual: actual_sha,
                    });
                }
            }
            let final_size = fs::metadata(&part_path)?.len();
            cas.commit_part_to_cas(&part_path, &actual_sha)?;

            installed_files.push(InstalledFileRecord {
                relative_path: file.relative_path.clone(),
                cas_sha256: actual_sha,
                byte_size: final_size,
            });
        }

        // Remove now-empty staging dir for this plan cleanly.
        cas.remove_plan_staging_dir(&plan_key);

        let now = Utc::now();
        let record = InstalledModelRevision {
            revision_id: revision_id.clone(),
            adapter_id: plan.adapter_id.clone(),
            variant_id: plan.variant_id.clone(),
            upstream_repo_id: plan.upstream_repo_id.clone(),
            pinned_commit_sha: plan.pinned_commit_sha.clone(),
            precision: plan.precision.clone(),
            files: installed_files,
            env_lock_id: None,
            // Download completion alone is NEVER `Ready` — requires env + smoke test!
            install_state: InstallState::InstalledUnverified,
            smoke_test_passed: false,
            smoke_test_summary: None,
            referenced_run_ids: BTreeSet::new(),
            installed_at: now,
            updated_at: now,
        };

        let mut ledger = cas.load_ledger()?;
        ledger.revisions.insert(revision_id, record.clone());
        cas.save_ledger(&ledger)?;

        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{ExecutionMode, MemoryRequirement, ModelArtifactFile, ModelInstallQuote, ModelRegistryManifest, ModelVariantSpec, ValidationStatus};
    use crate::transport::{HttpRequest, HttpResponse, HttpTransport};
    use futures_util::stream;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::AtomicUsize;
    use tempfile::tempdir;

    struct CountingTransport {
        calls: Arc<AtomicUsize>,
        payloads: BTreeMap<String, Vec<u8>>,
    }

    impl HttpTransport for CountingTransport {
        fn get<'a>(
            &'a self,
            req: HttpRequest,
        ) -> Pin<Box<dyn Future<Output = Result<HttpResponse>> + Send + 'a>> {
            Box::pin(async move {
                self.calls.fetch_add(1, Ordering::SeqCst);
                if let Some(bytes) = self.payloads.get(&req.url) {
                    let start = req.range_start.unwrap_or(0) as usize;
                    let (status, slice) = if req.range_start.is_some() && start < bytes.len() {
                        (206, bytes[start..].to_vec())
                    } else {
                        (200, bytes.clone())
                    };
                    return Ok(HttpResponse {
                        status,
                        stream: Box::pin(stream::iter(vec![Ok(slice)])),
                    });
                }
                Ok(HttpResponse {
                    status: 404,
                    stream: Box::pin(stream::iter(Vec::new())),
                })
            })
        }
    }

    #[tokio::test]
    async fn reuses_hf_hub_cached_snapshot_with_zero_network_and_reclaims_disk_on_uninstall() {
        let dir = tempdir().unwrap();
        let hf_hub = dir.path().join("hf_hub");
        let commit = "6212145e0131d3744171739ea5232afc6aaa7c76";
        let snap_dir = hf_hub
            .join("models--google--cellgemma-e4b")
            .join("snapshots")
            .join(commit);
        fs::create_dir_all(&snap_dir).unwrap();

        let weights_bytes = b"CELLGEMMA_MOCK_SAFETENSORS_SHARD_PAYLOAD".to_vec();
        let weights_sha = hex::encode(Sha256::digest(&weights_bytes));
        let hf_weight_path = snap_dir.join("model.safetensors");
        fs::write(&hf_weight_path, &weights_bytes).unwrap();

        let cas = ModelCasStore::new(dir.path().join("cas_root"))
            .unwrap()
            .with_hf_cache_roots(vec![hf_hub.clone()]);

        // Quote helper finds exact cached size.
        assert_eq!(
            cas.cached_hf_file_size(
                "google/cellgemma-e4b",
                commit,
                "model.safetensors",
                Some(&weights_sha),
                Some(weights_bytes.len() as u64)
            ),
            Some(weights_bytes.len() as u64)
        );

        let calls = Arc::new(AtomicUsize::new(0));
        let transport = Arc::new(CountingTransport {
            calls: Arc::clone(&calls),
            payloads: BTreeMap::new(),
        });
        let dl = ModelDownloader::with_transport(transport);
        let plan = ResolvedInstallPlan {
            plan_id: "plan_hf_reuse".into(),
            adapter_id: "cellgemma-e4b".into(),
            variant_id: "official-bf16".into(),
            upstream_repo_id: Some("google/cellgemma-e4b".into()),
            pinned_commit_sha: commit.into(),
            resolved_at: Utc::now(),
            precision: "bfloat16".into(),
            quantization_label: None,
            license_spdx: "Apache-2.0".into(),
            license_url: "https://ai.google.dev/gemma/apache_2".into(),
            license_gate: LicenseGate::Open,
            upstream_gated: false,
            files: vec![ModelArtifactFile {
                relative_path: "model.safetensors".into(),
                download_url: "https://example.invalid/should_not_be_fetched".into(),
                byte_size: Some(weights_bytes.len() as u64),
                sha256: Some(weights_sha.clone()),
                is_safetensors: true,
                asset_group: "weights".into(),
                decoder_name: None,
            }],
            quote: ModelInstallQuote {
                model_name: "CellGemma E4B".into(),
                upstream_revision: commit.into(),
                is_api_only: false,
                size_verified: true,
                total_download_bytes: Some(weights_bytes.len() as u64),
                cached_bytes: weights_bytes.len() as u64,
                partial_bytes: 0,
                runtime_dependency_bytes: None,
                installed_footprint_bytes: Some(0),
                temporary_peak_bytes: Some(0),
                available_disk_bytes: Some(1_000_000_000),
                estimated_peak_memory_min_bytes: None,
                estimated_peak_memory_max_bytes: None,
                gated_access_required: false,
                license: "Apache-2.0".into(),
            },
            unknown_size_reason: None,
            trust_remote_code: false,
        };

        let rec = dl
            .download_plan(
                &plan,
                &cas,
                true,
                None,
                None,
                &CancellationToken::new(),
                |_| {},
            )
            .await
            .unwrap();

        // ZERO network requests made!
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(cas.has_verified_blob(&weights_sha));
        // Original HF cache file untouched!
        assert_eq!(fs::read(&hf_weight_path).unwrap(), weights_bytes);

        // Materialize revision directory (hardlinks to CAS) then uninstall -> MUST remove both
        // materialized dir AND CAS blob so disk space is actually reclaimed!
        let mat_dir = cas.materialize_revision_dir(&rec).unwrap();
        assert!(mat_dir.join("model.safetensors").is_file());

        let reclaimed = cas.uninstall_revision(&rec.revision_id, false).unwrap();
        assert_eq!(reclaimed, weights_bytes.len() as u64);
        assert!(!mat_dir.exists(), "materialized dir must be deleted on uninstall");
        assert!(!cas.has_verified_blob(&weights_sha), "unshared CAS blob must be removed");
        // Original HF cache still untouched!
        assert!(hf_weight_path.is_file());
    }

    #[test]
    fn sha256_file_cancellable_aborts_immediately_when_cancelled() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("big.bin");
        fs::write(&file, vec![0xABu8; 256 * 1024]).unwrap();
        let tok = CancellationToken::new();
        tok.cancel();
        let err = sha256_file_cancellable(&file, &tok).unwrap_err();
        assert!(matches!(err, InstallerError::Cancelled));
    }

    #[tokio::test]
    async fn resolve_install_plan_cancellable_aborts_hanging_http_immediately() {
        struct HangingTransport;
        impl HttpTransport for HangingTransport {
            fn get<'a>(
                &'a self,
                _req: HttpRequest,
            ) -> Pin<Box<dyn Future<Output = Result<HttpResponse>> + Send + 'a>> {
                Box::pin(async {
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                    unreachable!()
                })
            }
        }

        let dir = tempdir().unwrap();
        let resolver =
            crate::registry::HfHubResolver::with_transport("https://mock.local", Arc::new(HangingTransport));
        let manifest = ModelRegistryManifest {
            schema_version: 1,
            id: "hang-test".into(),
            display_name: "Hang Test".into(),
            adapter_version: "0.1.0".into(),
            publisher: "Test".into(),
            upstream_repo_id: Some("org/hang".into()),
            model_card_url: "https://example.invalid".into(),
            license_spdx: "MIT".into(),
            license_url: "https://opensource.org/licenses/MIT".into(),
            license_gate: LicenseGate::Open,
            usage_restrictions: vec![],
            execution_mode: ExecutionMode::LocalWeights,
            supported_platforms: vec!["macos-arm64".into()],
            supported_backends: vec!["pytorch_cpu".into()],
            revisions: vec![ModelVariantSpec {
                variant_id: "default".into(),
                precision: "float32".into(),
                quantization_label: None,
                upstream_ref: "main".into(),
                env_lock_file: "uv.lock".into(),
                files: vec![],
                optional_assets: vec![],
                runtime_dependency_bytes: None,
                memory_requirements: BTreeMap::from([(
                    "pytorch_cpu".into(),
                    MemoryRequirement {
                        min_bytes: 100,
                        max_bytes: 200,
                        provenance: "estimated".into(),
                    },
                )]),
                trust_remote_code: false,
            }],
            tasks: vec![serde_json::json!({"task_id": "t"})],
            limitations: vec!["test".into()],
            validation_status: ValidationStatus::NotInstalled,
        };

        let cancel = CancellationToken::new();
        let cancel_bg = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            cancel_bg.cancel();
        });
        let started = Instant::now();
        let err = resolver
            .resolve_install_plan_cancellable(
                &manifest,
                "default",
                &[],
                &HashSet::new(),
                &BTreeMap::new(),
                dir.path(),
                None,
                None,
                None,
                &cancel,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, InstallerError::Cancelled));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}
