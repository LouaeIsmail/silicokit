use crate::domain::{ByteCount, Sha256Hex};
use crate::error::{CoreError, Result};
use chrono::Utc;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use tracing::{info, warn};
use uuid::Uuid;

/// Default user-level application data directory (e.g., `~/Library/Application Support/SilicoKit`).
pub fn default_global_data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("SilicoKit")
}

/// Opens a SQLite database with SilicoKit's mandatory durability and concurrency pragmas:
/// WAL mode, `foreign_keys = ON`, `synchronous = NORMAL`, `busy_timeout = 5000ms`, `temp_store = MEMORY`.
pub fn open_project_db(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(conn)
}

/// Alias for opening the global registry/cache SQLite database with identical safety pragmas.
pub fn open_global_db(path: &Path) -> Result<Connection> {
    open_project_db(path)
}

/// Computes lowercase hex SHA-256 of an in-memory byte slice.
pub fn sha256_bytes(data: &[u8]) -> Sha256Hex {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

/// Computes lowercase hex SHA-256 of a file using streaming reads.
pub fn sha256_file(path: &Path) -> Result<Sha256Hex> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Validates that a string is a lowercase 64-character SHA-256 hex digest.
pub fn is_valid_sha256(hex_str: &str) -> bool {
    hex_str.len() == 64
        && hex_str
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Atomically writes bytes to `target` via a same-directory temp file + `sync_all` + rename.
pub fn atomic_write_bytes(target: &Path, bytes: &[u8]) -> Result<()> {
    let parent = target.parent().ok_or_else(|| {
        CoreError::Validation(format!("path '{}' has no parent directory", target.display()))
    })?;
    fs::create_dir_all(parent)?;
    let tmp_name = format!(
        ".{}.{}.tmp",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("record"),
        Uuid::new_v4().simple()
    );
    let tmp_path = parent.join(tmp_name);
    {
        let mut f = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp_path, target)?;
    Ok(())
}

/// Resolves a relative path safely inside `root`, rejecting absolute paths,
/// parent traversal (`..`), and symlink escapes outside `root`.
pub fn resolve_contained_path(root: &Path, relative: &Path) -> Result<PathBuf> {
    let canonical_root = root.canonicalize()?;

    if relative.is_absolute() {
        return Err(CoreError::PathEscape {
            root: canonical_root,
            candidate: relative.to_path_buf(),
        });
    }

    let mut normalized = canonical_root.clone();
    for component in relative.components() {
        match component {
            Component::Normal(part) => normalized.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CoreError::PathEscape {
                    root: canonical_root,
                    candidate: relative.to_path_buf(),
                });
            }
        }
    }

    if normalized.exists() {
        let canonical_target = normalized.canonicalize()?;
        if !canonical_target.starts_with(&canonical_root) {
            return Err(CoreError::PathEscape {
                root: canonical_root,
                candidate: canonical_target,
            });
        }
        return Ok(canonical_target);
    }

    // Also check symlink metadata directly if normalized is a dangling symlink.
    if let Ok(meta) = fs::symlink_metadata(&normalized) {
        if meta.file_type().is_symlink() {
            return Err(CoreError::PathEscape {
                root: canonical_root,
                candidate: normalized,
            });
        }
    }

    // For not-yet-created paths, verify the deepest existing ancestor stays within root.
    let mut ancestor = normalized.as_path();
    while let Some(parent) = ancestor.parent() {
        if parent.exists() {
            let canonical_parent = parent.canonicalize()?;
            if !canonical_parent.starts_with(&canonical_root) {
                return Err(CoreError::PathEscape {
                    root: canonical_root,
                    candidate: normalized,
                });
            }
            break;
        }
        ancestor = parent;
    }

    Ok(normalized)
}

// ---------------------------------------------------------------------------
// OS Advisory File Lock (`flock`) for Safe Concurrent App/CLI Access (M02)
// ---------------------------------------------------------------------------

/// RAII exclusive advisory file lock (`flock`) protecting single-writer SQLite
/// and JSON mirror mutations across concurrent desktop app and CLI processes.
#[derive(Debug)]
pub struct ProjectLock {
    path: PathBuf,
    file: File,
}

impl ProjectLock {
    /// Acquires an exclusive OS advisory lock, blocking until available.
    pub fn acquire_exclusive(lock_path: &Path) -> Result<Self> {
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(lock_path)?;
        file.lock().map_err(|e| CoreError::LockContention {
            path: lock_path.to_path_buf(),
            message: e.to_string(),
        })?;
        Ok(Self {
            path: lock_path.to_path_buf(),
            file,
        })
    }

    /// Attempts to acquire an exclusive OS advisory lock without blocking.
    /// Returns `Err(CoreError::LockContention)` immediately if held by another writer.
    pub fn try_acquire_exclusive(lock_path: &Path) -> Result<Self> {
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(lock_path)?;
        file.try_lock().map_err(|e| CoreError::LockContention {
            path: lock_path.to_path_buf(),
            message: e.to_string(),
        })?;
        Ok(Self {
            path: lock_path.to_path_buf(),
            file,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ProjectLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

// ---------------------------------------------------------------------------
// Versioned SQLite Migrations with Automatic Pre-Migration Backup (ADR-002)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReport {
    pub previous_version: u32,
    pub current_version: u32,
    pub applied_versions: Vec<u32>,
    pub backup_path: Option<PathBuf>,
}

const MAX_RETAINED_BACKUPS: usize = 5;

/// Applies pending SQLite schema migrations atomically with:
/// 1. Checksum verification of previously applied migrations.
/// 2. Automatic pre-migration backup of existing databases to `<backup_dir>` (retaining last 5).
/// 3. `PRAGMA integrity_check` verification after migration.
pub fn run_migrations(
    conn: &mut Connection,
    db_path: &Path,
    backup_dir: &Path,
    migrations: &[Migration],
) -> Result<MigrationReport> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            checksum TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );",
    )?;

    let mut applied: Vec<(u32, String)> = Vec::new();
    {
        let mut stmt =
            conn.prepare("SELECT version, checksum FROM schema_migrations ORDER BY version ASC")?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, u32>(0)?, row.get::<_, String>(1)?)))?;
        for r in rows {
            applied.push(r?);
        }
    }

    let previous_version = applied.last().map(|(v, _)| *v).unwrap_or(0);

    // Verify checksums of already-applied migrations so schema drift is never silent.
    for (ver, stored_checksum) in &applied {
        if let Some(m) = migrations.iter().find(|m| m.version == *ver) {
            let expected = sha256_bytes(m.sql.as_bytes());
            if expected != *stored_checksum {
                return Err(CoreError::MigrationIntegrity(format!(
                    "migration v{ver} ({}) checksum mismatch: db has {stored_checksum}, code has {expected}",
                    m.name
                )));
            }
        }
    }

    let pending: Vec<&Migration> = migrations
        .iter()
        .filter(|m| !applied.iter().any(|(v, _)| *v == m.version))
        .collect();

    if pending.is_empty() {
        return Ok(MigrationReport {
            previous_version,
            current_version: previous_version,
            applied_versions: Vec::new(),
            backup_path: None,
        });
    }

    // Automatic pre-migration backup when upgrading an existing initialized database.
    let backup_path = if previous_version > 0 && db_path.exists() {
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        fs::create_dir_all(backup_dir)?;
        let stem = db_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("db");
        let ts = Utc::now().format("%Y%m%dT%H%M%S%.3fZ");
        let target = backup_dir.join(format!("{stem}-v{previous_version}-{ts}.sqlite"));
        fs::copy(db_path, &target)?;
        prune_old_backups(backup_dir, stem, MAX_RETAINED_BACKUPS)?;
        info!(
            db = %db_path.display(),
            backup = %target.display(),
            from_version = previous_version,
            "created pre-migration SQLite backup"
        );
        Some(target)
    } else {
        None
    };

    let mut applied_versions = Vec::with_capacity(pending.len());
    for migration in pending {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute_batch(migration.sql)?;
        let checksum = sha256_bytes(migration.sql.as_bytes());
        let now = Utc::now().to_rfc3339();
        tx.execute(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at) VALUES (?1, ?2, ?3, ?4)",
            params![migration.version, migration.name, checksum, now],
        )?;
        tx.commit()?;
        applied_versions.push(migration.version);
    }

    // Verify SQLite integrity after applying migrations.
    let integrity: String = conn.pragma_query_value(None, "integrity_check", |r| r.get(0))?;
    if integrity.to_lowercase() != "ok" {
        return Err(CoreError::MigrationIntegrity(format!(
            "PRAGMA integrity_check failed after migration: {integrity}"
        )));
    }

    let current_version = applied_versions
        .last()
        .copied()
        .unwrap_or(previous_version);

    Ok(MigrationReport {
        previous_version,
        current_version,
        applied_versions,
        backup_path,
    })
}

fn prune_old_backups(backup_dir: &Path, stem: &str, keep: usize) -> Result<()> {
    let prefix = format!("{stem}-v");
    let mut backups: Vec<PathBuf> = fs::read_dir(backup_dir)?
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|name| name.starts_with(&prefix) && name.ends_with(".sqlite"))
                .unwrap_or(false)
        })
        .collect();
    backups.sort();
    if backups.len() > keep {
        let remove_count = backups.len() - keep;
        for old in backups.into_iter().take(remove_count) {
            if let Err(err) = fs::remove_file(&old) {
                warn!(path = %old.display(), error = %err, "failed to prune old sqlite backup");
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Content-Addressed SHA-256 Artifact Store (CAS) with Atomic Commit & GC
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CasStoredBlob {
    pub sha256: Sha256Hex,
    pub byte_size: ByteCount,
    pub deduplicated: bool,
    pub blob_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcCandidate {
    pub sha256: Sha256Hex,
    pub byte_size: ByteCount,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcPreview {
    pub total_blobs: usize,
    pub referenced_blobs: usize,
    pub unreferenced_blobs: Vec<GcCandidate>,
    pub reclaimable_bytes: ByteCount,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcReport {
    pub deleted_blobs: usize,
    pub reclaimed_bytes: ByteCount,
    pub deleted_hashes: Vec<Sha256Hex>,
}

/// Content-addressed SHA-256 blob store (`<cas_root>/sha256/<ab>/<cd>/<64-hex>`).
/// Commits blobs atomically from `<staging_dir>/<uuid>.part` after verifying digest and `sync_all`.
#[derive(Debug, Clone)]
pub struct CasStore {
    cas_root: PathBuf,
    staging_dir: PathBuf,
}

impl CasStore {
    pub fn new(cas_root: PathBuf, staging_dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(cas_root.join("sha256"))?;
        fs::create_dir_all(&staging_dir)?;
        Ok(Self {
            cas_root,
            staging_dir,
        })
    }

    pub fn cas_root(&self) -> &Path {
        &self.cas_root
    }

    pub fn blob_path(&self, sha256: &str) -> Result<PathBuf> {
        if !is_valid_sha256(sha256) {
            return Err(CoreError::Validation(format!(
                "invalid sha256 digest: '{sha256}'"
            )));
        }
        Ok(self
            .cas_root
            .join("sha256")
            .join(&sha256[0..2])
            .join(&sha256[2..4])
            .join(sha256))
    }

    pub fn contains(&self, sha256: &str) -> bool {
        self.blob_path(sha256).map(|p| p.exists()).unwrap_or(false)
    }

    /// Stores bytes atomically into CAS. If `expected_sha256` is provided, rejects mismatches
    /// before committing and cleans up the temp staging file.
    pub fn put_bytes(&self, data: &[u8], expected_sha256: Option<&str>) -> Result<CasStoredBlob> {
        self.put_reader(std::io::Cursor::new(data), expected_sha256)
    }

    /// Streams an existing file into CAS atomically without loading it all into memory.
    pub fn put_file(&self, src_path: &Path, expected_sha256: Option<&str>) -> Result<CasStoredBlob> {
        let file = File::open(src_path)?;
        self.put_reader(file, expected_sha256)
    }

    /// Streams any `Read` into a same-filesystem temp `.part` file, computes SHA-256,
    /// validates expected digest, fsyncs, sets read-only permissions, and atomically commits.
    pub fn put_reader<R: Read>(
        &self,
        mut reader: R,
        expected_sha256: Option<&str>,
    ) -> Result<CasStoredBlob> {
        fs::create_dir_all(&self.staging_dir)?;
        let tmp_path = self
            .staging_dir
            .join(format!("{}.part", Uuid::new_v4().simple()));

        let write_result = (|| -> Result<(Sha256Hex, ByteCount)> {
            let mut out = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&tmp_path)?;
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            let mut total: u64 = 0;
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                hasher.update(&buf[..n]);
                total += n as u64;
            }
            out.sync_all()?;
            Ok((hex::encode(hasher.finalize()), total))
        })();

        let (actual_sha, byte_size) = match write_result {
            Ok(v) => v,
            Err(err) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(err);
            }
        };

        if let Some(expected) = expected_sha256 {
            if expected != actual_sha {
                let _ = fs::remove_file(&tmp_path);
                return Err(CoreError::ChecksumMismatch {
                    target: "cas_blob".to_string(),
                    expected: expected.to_string(),
                    actual: actual_sha,
                });
            }
        }

        let target_path = self.blob_path(&actual_sha)?;
        if target_path.exists() {
            let _ = fs::remove_file(&tmp_path);
            return Ok(CasStoredBlob {
                sha256: actual_sha,
                byte_size,
                deduplicated: true,
                blob_path: target_path,
            });
        }

        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent)?;
        }

        // Make immutable CAS blob read-only (0o444 on Unix) before atomic rename.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&tmp_path)?.permissions();
            perms.set_mode(0o444);
            fs::set_permissions(&tmp_path, perms)?;
        }

        fs::rename(&tmp_path, &target_path)?;

        Ok(CasStoredBlob {
            sha256: actual_sha,
            byte_size,
            deduplicated: false,
            blob_path: target_path,
        })
    }

    pub fn read_bytes(&self, sha256: &str) -> Result<Vec<u8>> {
        let path = self.blob_path(sha256)?;
        if !path.exists() {
            return Err(CoreError::NotFound {
                kind: "cas_blob".to_string(),
                id: sha256.to_string(),
            });
        }
        Ok(fs::read(path)?)
    }

    /// Recomputes SHA-256 of a stored CAS blob and returns `ChecksumMismatch` if corrupted.
    pub fn verify_blob(&self, sha256: &str) -> Result<ByteCount> {
        let path = self.blob_path(sha256)?;
        if !path.exists() {
            return Err(CoreError::NotFound {
                kind: "cas_blob".to_string(),
                id: sha256.to_string(),
            });
        }
        let actual = sha256_file(&path)?;
        if actual != sha256 {
            return Err(CoreError::ChecksumMismatch {
                target: path.display().to_string(),
                expected: sha256.to_string(),
                actual,
            });
        }
        Ok(fs::metadata(path)?.len())
    }

    /// Materializes a CAS blob at `relative_dest` inside `project_root` via hardlink
    /// (falling back to atomic copy if hardlinking across filesystems fails).
    pub fn materialize_inside_root(
        &self,
        sha256: &str,
        project_root: &Path,
        relative_dest: &Path,
    ) -> Result<PathBuf> {
        let blob = self.blob_path(sha256)?;
        if !blob.exists() {
            return Err(CoreError::NotFound {
                kind: "cas_blob".to_string(),
                id: sha256.to_string(),
            });
        }
        let dest = resolve_contained_path(project_root, relative_dest)?;
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        if dest.exists() {
            fs::remove_file(&dest)?;
        }
        if fs::hard_link(&blob, &dest).is_err() {
            let bytes = fs::read(&blob)?;
            atomic_write_bytes(&dest, &bytes)?;
        }
        Ok(dest)
    }

    /// Enumerates all blobs currently present in the CAS store.
    pub fn list_all_blobs(&self) -> Result<Vec<GcCandidate>> {
        let mut blobs = Vec::new();
        let root = self.cas_root.join("sha256");
        if !root.exists() {
            return Ok(blobs);
        }
        for l1 in fs::read_dir(&root)? {
            let l1 = l1?;
            if !l1.file_type()?.is_dir() {
                continue;
            }
            for l2 in fs::read_dir(l1.path())? {
                let l2 = l2?;
                if !l2.file_type()?.is_dir() {
                    continue;
                }
                for entry in fs::read_dir(l2.path())? {
                    let entry = entry?;
                    if !entry.file_type()?.is_file() {
                        continue;
                    }
                    let name = entry.file_name().to_string_lossy().to_string();
                    if is_valid_sha256(&name) {
                        let byte_size = entry.metadata()?.len();
                        blobs.push(GcCandidate {
                            sha256: name,
                            byte_size,
                        });
                    }
                }
            }
        }
        blobs.sort_by(|a, b| a.sha256.cmp(&b.sha256));
        Ok(blobs)
    }

    /// Previews which CAS blobs are unreferenced and can be safely reclaimed.
    pub fn gc_preview(&self, referenced_hashes: &HashSet<String>) -> Result<GcPreview> {
        let all = self.list_all_blobs()?;
        let total_blobs = all.len();
        let mut unreferenced = Vec::new();
        let mut reclaimable_bytes = 0u64;
        let mut referenced_blobs = 0usize;

        for blob in all {
            if referenced_hashes.contains(&blob.sha256) {
                referenced_blobs += 1;
            } else {
                reclaimable_bytes += blob.byte_size;
                unreferenced.push(blob);
            }
        }

        Ok(GcPreview {
            total_blobs,
            referenced_blobs,
            unreferenced_blobs: unreferenced,
            reclaimable_bytes,
        })
    }

    /// Deletes all unreferenced CAS blobs identified against `referenced_hashes`.
    pub fn gc_execute(&self, referenced_hashes: &HashSet<String>) -> Result<GcReport> {
        let preview = self.gc_preview(referenced_hashes)?;
        let mut deleted_hashes = Vec::with_capacity(preview.unreferenced_blobs.len());
        let mut reclaimed_bytes = 0u64;

        for candidate in preview.unreferenced_blobs {
            let path = self.blob_path(&candidate.sha256)?;
            if path.exists() {
                fs::remove_file(&path)?;
                reclaimed_bytes += candidate.byte_size;
                deleted_hashes.push(candidate.sha256);
            }
        }

        Ok(GcReport {
            deleted_blobs: deleted_hashes.len(),
            reclaimed_bytes,
            deleted_hashes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn sqlite_wal_and_foreign_keys_enabled() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("project.sqlite");
        let conn = open_project_db(&db_path).expect("open db");

        let mode: String = conn
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .expect("journal_mode");
        let fk: i64 = conn
            .pragma_query_value(None, "foreign_keys", |r| r.get(0))
            .expect("foreign_keys");

        assert_eq!(mode.to_lowercase(), "wal");
        assert_eq!(fk, 1);
    }

    #[test]
    fn sha256_matches_known_vector() {
        // NIST FIPS 180-4 test vector for "abc"
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn rejects_parent_traversal() {
        let dir = tempdir().expect("tempdir");
        let err = resolve_contained_path(dir.path(), Path::new("../outside.txt"));
        assert!(matches!(err, Err(CoreError::PathEscape { .. })));
    }

    #[test]
    fn flock_blocks_second_nonblocking_writer_until_released() {
        let dir = tempdir().expect("tempdir");
        let lock_path = dir.path().join("write.lock");
        let guard = ProjectLock::try_acquire_exclusive(&lock_path).expect("first lock");
        let second = ProjectLock::try_acquire_exclusive(&lock_path);
        assert!(matches!(second, Err(CoreError::LockContention { .. })));
        drop(guard);
        let third = ProjectLock::try_acquire_exclusive(&lock_path).expect("re-acquire after drop");
        drop(third);
    }

    #[test]
    fn cas_atomic_put_dedup_verify_and_gc() {
        let dir = tempdir().expect("tempdir");
        let cas = CasStore::new(dir.path().join("cas"), dir.path().join("tmp")).expect("cas");

        let b1 = cas.put_bytes(b"scientific-payload-1", None).expect("put 1");
        assert!(!b1.deduplicated);
        let b1_dup = cas
            .put_bytes(b"scientific-payload-1", Some(&b1.sha256))
            .expect("put dup");
        assert!(b1_dup.deduplicated);

        let b2 = cas.put_bytes(b"unused-payload-2", None).expect("put 2");
        assert_eq!(cas.verify_blob(&b1.sha256).expect("verify"), 20);

        // Wrong expected checksum fails cleanly without committing.
        let bad = cas.put_bytes(b"bad", Some(&b1.sha256));
        assert!(matches!(bad, Err(CoreError::ChecksumMismatch { .. })));

        let mut refs = HashSet::new();
        refs.insert(b1.sha256.clone());

        let preview = cas.gc_preview(&refs).expect("gc preview");
        assert_eq!(preview.total_blobs, 2);
        assert_eq!(preview.referenced_blobs, 1);
        assert_eq!(preview.unreferenced_blobs.len(), 1);
        assert_eq!(preview.unreferenced_blobs[0].sha256, b2.sha256);

        let report = cas.gc_execute(&refs).expect("gc exec");
        assert_eq!(report.deleted_blobs, 1);
        assert!(cas.contains(&b1.sha256));
        assert!(!cas.contains(&b2.sha256));
    }

    #[test]
    fn migrations_create_backup_before_upgrading() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("test.sqlite");
        let backup_dir = dir.path().join("backups");
        let mut conn = open_project_db(&db_path).expect("open");

        let m1 = [Migration {
            version: 1,
            name: "init",
            sql: "CREATE TABLE t1 (id TEXT PRIMARY KEY);",
        }];
        let r1 = run_migrations(&mut conn, &db_path, &backup_dir, &m1).expect("m1");
        assert_eq!(r1.current_version, 1);
        assert!(r1.backup_path.is_none());

        let m2 = [
            m1[0],
            Migration {
                version: 2,
                name: "add_t2",
                sql: "CREATE TABLE t2 (id TEXT PRIMARY KEY, t1_id TEXT REFERENCES t1(id));",
            },
        ];
        let r2 = run_migrations(&mut conn, &db_path, &backup_dir, &m2).expect("m2");
        assert_eq!(r2.previous_version, 1);
        assert_eq!(r2.current_version, 2);
        assert!(r2.backup_path.as_ref().is_some_and(|p| p.exists()));
    }
}
