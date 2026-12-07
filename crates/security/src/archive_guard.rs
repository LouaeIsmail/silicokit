use crate::error::{Result, SecurityError};
use crate::path_guard::canonicalize_within_root;
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

/// Hard security ceilings for untrusted archive extraction (`docs/threat-model.md`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchivePolicy {
    pub max_uncompressed_bytes: u64,
    pub max_compression_ratio: f64,
    pub max_entries: usize,
    pub max_path_depth: usize,
    pub strip_executable_bits: bool,
}

impl Default for ArchivePolicy {
    fn default() -> Self {
        Self {
            max_uncompressed_bytes: 10 * 1024 * 1024 * 1024, // 10 GiB
            max_compression_ratio: 100.0,
            max_entries: 50_000,
            max_path_depth: 32,
            strip_executable_bits: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveExtractReport {
    pub files_extracted: usize,
    pub directories_created: usize,
    pub total_uncompressed_bytes: u64,
    pub compressed_bytes: u64,
    pub extracted_paths: Vec<PathBuf>,
}

/// Validates an entry path inside an untrusted archive (ZIP/tar), blocking
/// absolute paths, parent traversal (`..`), NUL bytes, drive prefixes, and excessive depth.
pub fn validate_archive_entry_path(path: &Path) -> Result<()> {
    validate_archive_entry_path_with_depth(path, ArchivePolicy::default().max_path_depth)?;
    Ok(())
}

pub fn validate_archive_entry_path_with_depth(path: &Path, max_depth: usize) -> Result<PathBuf> {
    let raw = path.to_string_lossy();
    if path.as_os_str().is_empty() || path.is_absolute() || raw.contains('\0') {
        return Err(SecurityError::ArchiveUnsafe(format!(
            "unsafe archive entry path: '{}'",
            path.display()
        )));
    }
    let mut clean = PathBuf::new();
    let mut depth = 0usize;
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                depth += 1;
                if depth > max_depth {
                    return Err(SecurityError::ArchiveUnsafe(format!(
                        "archive entry exceeds max path depth ({max_depth}): '{}'",
                        path.display()
                    )));
                }
                clean.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(SecurityError::ArchiveUnsafe(format!(
                    "path traversal rejected in archive entry: '{}'",
                    path.display()
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(SecurityError::ArchiveUnsafe(
            "empty normalized archive entry path".to_string(),
        ));
    }
    Ok(clean)
}

fn check_bomb_limits(
    total_written: u64,
    compressed_size: u64,
    policy: &ArchivePolicy,
) -> Result<()> {
    if total_written > policy.max_uncompressed_bytes {
        return Err(SecurityError::ArchiveUnsafe(format!(
            "archive exceeds uncompressed byte limit ({} > {})",
            total_written, policy.max_uncompressed_bytes
        )));
    }
    // Check compression ratio once extracted size is nontrivial (> 64 KiB) to avoid false positives on tiny headers.
    if total_written > 65_536 {
        let denom = compressed_size.max(1) as f64;
        let ratio = (total_written as f64) / denom;
        if ratio > policy.max_compression_ratio {
            return Err(SecurityError::ArchiveUnsafe(format!(
                "archive compression ratio {ratio:.1}:1 exceeds ceiling {:.1}:1 (possible archive bomb)",
                policy.max_compression_ratio
            )));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn apply_safe_file_permissions(path: &Path, policy: &ArchivePolicy) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if policy.strip_executable_bits {
        fs::set_permissions(path, fs::Permissions::from_mode(0o644))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn apply_safe_file_permissions(_path: &Path, _policy: &ArchivePolicy) -> Result<()> {
    Ok(())
}

fn copy_bounded<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    total_written: &mut u64,
    compressed_size: u64,
    policy: &ArchivePolicy,
) -> Result<u64> {
    let mut buf = [0u8; 32 * 1024];
    let mut entry_bytes = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        *total_written = total_written.saturating_add(n as u64);
        entry_bytes = entry_bytes.saturating_add(n as u64);
        check_bomb_limits(*total_written, compressed_size, policy)?;
        writer.write_all(&buf[..n])?;
    }
    Ok(entry_bytes)
}

/// Safely extracts a `.zip` archive into `dest_dir`, blocking zip-slip traversal,
/// symlinks, special files, executable bits, and zip bombs.
pub fn extract_zip_safe(
    archive_path: &Path,
    dest_dir: &Path,
    policy: &ArchivePolicy,
) -> Result<ArchiveExtractReport> {
    fs::create_dir_all(dest_dir)?;
    let compressed_bytes = fs::metadata(archive_path)?.len();
    let file = File::open(archive_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| SecurityError::ArchiveUnsafe(format!("invalid zip archive: {e}")))?;

    if archive.len() > policy.max_entries {
        return Err(SecurityError::ArchiveUnsafe(format!(
            "zip entry count {} exceeds limit {}",
            archive.len(),
            policy.max_entries
        )));
    }

    let mut report = ArchiveExtractReport {
        files_extracted: 0,
        directories_created: 0,
        total_uncompressed_bytes: 0,
        compressed_bytes,
        extracted_paths: Vec::new(),
    };

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| SecurityError::ArchiveUnsafe(format!("corrupt zip entry {idx}: {e}")))?;

        // Reject Unix symlinks and special device/FIFO/socket file modes stored in zip external attributes.
        if entry.is_symlink() {
            tracing::warn!(entry = entry.name(), "blocked symlink entry in zip archive");
            return Err(SecurityError::ArchiveUnsafe(format!(
                "symlink entry rejected in zip: '{}'",
                entry.name()
            )));
        }
        if let Some(mode) = entry.unix_mode() {
            let file_type = mode & 0o170000;
            if file_type == 0o120000 {
                tracing::warn!(entry = entry.name(), "blocked unix symlink mode in zip archive");
                return Err(SecurityError::ArchiveUnsafe(format!(
                    "symlink entry rejected in zip: '{}'",
                    entry.name()
                )));
            }
            if matches!(file_type, 0o010000 | 0o020000 | 0o060000 | 0o140000) {
                tracing::warn!(entry = entry.name(), "blocked special file mode in zip archive");
                return Err(SecurityError::ArchiveUnsafe(format!(
                    "special file mode rejected in zip: '{}'",
                    entry.name()
                )));
            }
        }

        let raw_name = entry.name().to_string();
        let clean_rel = validate_archive_entry_path_with_depth(Path::new(&raw_name), policy.max_path_depth)?;
        let out_path = canonicalize_within_root(dest_dir, &clean_rel)?;

        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
            report.directories_created += 1;
            continue;
        }

        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
            let _ = canonicalize_within_root(dest_dir, parent)?;
        }

        let mut out_file = File::create(&out_path)?;
        let res = copy_bounded(
            &mut entry,
            &mut out_file,
            &mut report.total_uncompressed_bytes,
            compressed_bytes,
            policy,
        );
        if let Err(err) = res {
            drop(out_file);
            let _ = fs::remove_file(&out_path);
            return Err(err);
        }
        out_file.flush()?;
        apply_safe_file_permissions(&out_path, policy)?;

        report.files_extracted += 1;
        report.extracted_paths.push(clean_rel);
    }

    Ok(report)
}

/// Safely extracts a `.tar.gz` archive into `dest_dir`, blocking traversal,
/// symlinks, hardlinks, FIFOs/devices, executable bits, and decompression bombs.
pub fn extract_tar_gz_safe(
    archive_path: &Path,
    dest_dir: &Path,
    policy: &ArchivePolicy,
) -> Result<ArchiveExtractReport> {
    fs::create_dir_all(dest_dir)?;
    let compressed_bytes = fs::metadata(archive_path)?.len();
    let file = File::open(archive_path)?;
    let decoder = GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);

    let mut report = ArchiveExtractReport {
        files_extracted: 0,
        directories_created: 0,
        total_uncompressed_bytes: 0,
        compressed_bytes,
        extracted_paths: Vec::new(),
    };

    let entries = archive
        .entries()
        .map_err(|e| SecurityError::ArchiveUnsafe(format!("invalid tar.gz archive: {e}")))?;

    for (idx, entry_res) in entries.enumerate() {
        if idx >= policy.max_entries {
            return Err(SecurityError::ArchiveUnsafe(format!(
                "tar.gz entry count exceeds limit {}",
                policy.max_entries
            )));
        }

        let mut entry = entry_res
            .map_err(|e| SecurityError::ArchiveUnsafe(format!("corrupt tar entry: {e}")))?;
        let entry_type = entry.header().entry_type();
        let raw_path = entry
            .path()
            .map_err(|e| SecurityError::ArchiveUnsafe(format!("invalid tar entry path: {e}")))?
            .into_owned();

        // Reject symlinks, hardlinks, FIFOs, char/block devices.
        match entry_type {
            tar::EntryType::Regular | tar::EntryType::Continuous | tar::EntryType::Directory => {}
            tar::EntryType::Symlink | tar::EntryType::Link => {
                return Err(SecurityError::ArchiveUnsafe(format!(
                    "symlink/hardlink rejected in tar archive: '{}'",
                    raw_path.display()
                )));
            }
            other => {
                return Err(SecurityError::ArchiveUnsafe(format!(
                    "unsupported tar entry type ({other:?}) rejected: '{}'",
                    raw_path.display()
                )));
            }
        }

        let clean_rel = validate_archive_entry_path_with_depth(&raw_path, policy.max_path_depth)?;
        let out_path = canonicalize_within_root(dest_dir, &clean_rel)?;

        if entry_type.is_dir() {
            fs::create_dir_all(&out_path)?;
            report.directories_created += 1;
            continue;
        }

        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
            let _ = canonicalize_within_root(dest_dir, parent)?;
        }

        let mut out_file = File::create(&out_path)?;
        let res = copy_bounded(
            &mut entry,
            &mut out_file,
            &mut report.total_uncompressed_bytes,
            compressed_bytes,
            policy,
        );
        if let Err(err) = res {
            drop(out_file);
            let _ = fs::remove_file(&out_path);
            return Err(err);
        }
        out_file.flush()?;
        apply_safe_file_permissions(&out_path, policy)?;

        report.files_extracted += 1;
        report.extracted_paths.push(clean_rel);
    }

    Ok(report)
}

/// Helper for tests and bundle tools: validates that a file has no executable permission bits set.
#[cfg(unix)]
pub fn has_executable_bits(path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)?.permissions().mode();
    Ok((mode & 0o111) != 0)
}
