use crate::error::{Result, SecurityError};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Validates a relative POSIX path string (no leading `/`, no `..`, no NUL bytes).
pub fn validate_relative_path(rel: &str) -> Result<PathBuf> {
    if rel.is_empty() || rel.contains('\0') || rel.starts_with('/') || rel.starts_with('\\') {
        return Err(SecurityError::PathOutsideRoot(rel.to_string()));
    }
    let path = Path::new(rel);
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(SecurityError::PathOutsideRoot(rel.to_string()));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(SecurityError::PathOutsideRoot(rel.to_string()));
    }
    Ok(clean)
}

/// Resolves `candidate` (relative to `root` or absolute inside `root`) and guarantees
/// that:
/// 1. No `..` traversal or NUL byte escapes `root`.
/// 2. Every existing symlink along the path resolves inside `root` (including dangling
///    symlinks whose link target points outside `root`).
/// 3. Existing targets are regular files or directories (never FIFOs, sockets, or device nodes).
pub fn canonicalize_within_root(root: &Path, candidate: &Path) -> Result<PathBuf> {
    let canonical_root = fs::canonicalize(root).map_err(|_| {
        SecurityError::PathOutsideRoot(format!("root does not exist: {}", root.display()))
    })?;

    if candidate.to_string_lossy().contains('\0') {
        return Err(SecurityError::PathOutsideRoot(
            "path contains NUL byte".to_string(),
        ));
    }

    // Build component sequence relative to canonical_root if candidate is relative,
    // or strip canonical_root prefix if candidate is absolute.
    let relative_part: PathBuf = if candidate.is_absolute() {
        if let Ok(stripped) = candidate.strip_prefix(&canonical_root) {
            stripped.to_path_buf()
        } else if let Ok(stripped) = candidate.strip_prefix(root) {
            stripped.to_path_buf()
        } else {
            return Err(SecurityError::PathOutsideRoot(
                candidate.display().to_string(),
            ));
        }
    } else {
        candidate.to_path_buf()
    };

    let mut current = canonical_root.clone();
    for component in relative_part.components() {
        match component {
            Component::CurDir => continue,
            Component::Normal(part) => {
                current.push(part);
                if let Ok(meta) = fs::symlink_metadata(&current) {
                    if meta.file_type().is_symlink() {
                        // Even a dangling symlink must not point outside root.
                        let link_target = fs::read_link(&current)?;
                        let resolved = if link_target.is_absolute() {
                            fs::canonicalize(&current).map_err(|_| {
                                SecurityError::PathOutsideRoot(format!(
                                    "dangling or unsafe absolute symlink: {}",
                                    current.display()
                                ))
                            })?
                        } else {
                            match fs::canonicalize(&current) {
                                Ok(real) => real,
                                Err(_) => {
                                    return Err(SecurityError::PathOutsideRoot(format!(
                                        "dangling symlink rejected: {}",
                                        current.display()
                                    )));
                                }
                            }
                        };
                        if !resolved.starts_with(&canonical_root) {
                            return Err(SecurityError::PathOutsideRoot(format!(
                                "symlink escapes project root: {} -> {}",
                                current.display(),
                                resolved.display()
                            )));
                        }
                        reject_special_file(&resolved)?;
                        current = resolved;
                    } else {
                        reject_special_file(&current)?;
                    }
                }
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(SecurityError::PathOutsideRoot(
                    candidate.display().to_string(),
                ));
            }
        }
    }

    if !current.starts_with(&canonical_root) {
        return Err(SecurityError::PathOutsideRoot(
            current.display().to_string(),
        ));
    }

    Ok(current)
}

#[cfg(unix)]
fn reject_special_file(path: &Path) -> Result<()> {
    use std::os::unix::fs::FileTypeExt;
    let meta = fs::metadata(path)?;
    let ft = meta.file_type();
    if ft.is_fifo() || ft.is_socket() || ft.is_char_device() || ft.is_block_device() {
        return Err(SecurityError::PathOutsideRoot(format!(
            "special filesystem node rejected: {}",
            path.display()
        )));
    }
    Ok(())
}

#[cfg(not(unix))]
fn reject_special_file(_path: &Path) -> Result<()> {
    Ok(())
}

/// Verifies `candidate` is contained inside at least one approved root directory.
pub fn canonicalize_within_any_root(allowed_roots: &[&Path], candidate: &Path) -> Result<PathBuf> {
    for root in allowed_roots {
        if let Ok(resolved) = canonicalize_within_root(root, candidate) {
            return Ok(resolved);
        }
    }
    Err(SecurityError::PathOutsideRoot(
        candidate.display().to_string(),
    ))
}
