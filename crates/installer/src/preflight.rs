use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Measured local hardware & toolchain preflight report.
/// All numeric fields are probed live from the host OS; unmeasurable fields remain `None`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwarePreflight {
    pub os: String,
    pub os_version: Option<String>,
    pub os_build: Option<String>,
    pub arch: String,
    pub cpu_brand: Option<String>,
    pub logical_cores: Option<u32>,
    pub is_apple_silicon: bool,
    pub available_disk_bytes: Option<u64>,
    pub total_disk_bytes: Option<u64>,
    pub disk_probe_path: Option<String>,
    pub unified_memory_bytes: Option<u64>,
    pub metal_supported: bool,
    pub mps_capable: bool,
    pub recommended_backends: Vec<String>,
    pub uv_available: bool,
    pub uv_path: Option<String>,
    pub uv_version: Option<String>,
    pub offline_mode: bool,
}

impl HardwarePreflight {
    /// Detects real host hardware and disk space for the user's application data directory
    /// (or current working directory as fallback).
    pub fn detect_basic() -> Self {
        let probe_dir = dirs::data_local_dir()
            .or_else(dirs::home_dir)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("/"));
        Self::detect_for_path(&probe_dir, None, false)
    }

    /// Probes real OS version, Apple Silicon CPU, unified memory, disk space on `target_path`,
    /// Metal/MPS readiness, and `uv` runtime availability without any `unsafe` FFI.
    pub fn detect_for_path(
        target_path: &Path,
        uv_override: Option<&Path>,
        offline_mode: bool,
    ) -> Self {
        let os = std::env::consts::OS.to_string();
        let arch = std::env::consts::ARCH.to_string();
        let is_apple_silicon = os == "macos" && arch == "aarch64";

        let os_version = probe_os_version();
        let os_build = probe_os_build();
        let cpu_brand = probe_cpu_brand();
        let logical_cores = probe_logical_cores();
        let unified_memory_bytes = probe_total_memory_bytes();

        let existing_probe = nearest_existing_ancestor(target_path);
        let (total_disk_bytes, available_disk_bytes) = probe_disk_bytes(&existing_probe);

        let metal_supported =
            is_apple_silicon && Path::new("/System/Library/Frameworks/Metal.framework").exists();
        let mps_capable = metal_supported && macos_supports_mps(os_version.as_deref());

        let mut recommended_backends = Vec::new();
        if mps_capable {
            recommended_backends.push("pytorch_mps".to_string());
        }
        if is_apple_silicon && metal_supported {
            recommended_backends.push("mlx_bf16".to_string());
        }
        recommended_backends.push("pytorch_cpu".to_string());

        let (uv_available, uv_path, uv_version) = probe_uv(uv_override);

        Self {
            os,
            os_version,
            os_build,
            arch,
            cpu_brand,
            logical_cores,
            is_apple_silicon,
            available_disk_bytes,
            total_disk_bytes,
            disk_probe_path: Some(existing_probe.display().to_string()),
            unified_memory_bytes,
            metal_supported,
            mps_capable,
            recommended_backends,
            uv_available,
            uv_path,
            uv_version,
            offline_mode,
        }
    }
}

/// Returns live available disk space in bytes for the filesystem containing `path`.
pub fn available_disk_bytes_for(path: &Path) -> Option<u64> {
    let existing = nearest_existing_ancestor(path);
    let (_, avail) = probe_disk_bytes(&existing);
    avail
}

fn nearest_existing_ancestor(path: &Path) -> PathBuf {
    let mut cur = path.to_path_buf();
    while !cur.exists() {
        if !cur.pop() {
            return PathBuf::from("/");
        }
    }
    cur
}

fn run_trimmed(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn probe_os_version() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        run_trimmed("/usr/bin/sw_vers", &["-productVersion"])
    }
    #[cfg(not(target_os = "macos"))]
    {
        run_trimmed("uname", &["-r"])
    }
}

fn probe_os_build() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        run_trimmed("/usr/bin/sw_vers", &["-buildVersion"])
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

fn probe_cpu_brand() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        run_trimmed("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"])
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

fn probe_logical_cores() -> Option<u32> {
    #[cfg(target_os = "macos")]
    {
        run_trimmed("/usr/sbin/sysctl", &["-n", "hw.ncpu"])
            .and_then(|s| s.parse::<u32>().ok())
            .or_else(|| std::thread::available_parallelism().ok().map(|n| n.get() as u32))
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::thread::available_parallelism()
            .ok()
            .map(|n| n.get() as u32)
    }
}

fn probe_total_memory_bytes() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        run_trimmed("/usr/sbin/sysctl", &["-n", "hw.memsize"]).and_then(|s| s.parse::<u64>().ok())
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// Parses POSIX `df -Pk <path>` output (`1024-blocks Used Available Capacity Mounted on`).
pub fn parse_df_pk_output(stdout: &str) -> (Option<u64>, Option<u64>) {
    let mut lines = stdout.lines().filter(|l| !l.trim().is_empty());
    let _header = lines.next();
    let Some(row) = lines.next() else {
        return (None, None);
    };
    let cols: Vec<&str> = row.split_whitespace().collect();
    // POSIX `df -Pk`: col[0]=Filesystem, col[1]=1024-blocks, col[2]=Used, col[3]=Available
    if cols.len() < 4 {
        return (None, None);
    }
    let total = cols[1].parse::<u64>().ok().map(|kb| kb.saturating_mul(1024));
    let avail = cols[3].parse::<u64>().ok().map(|kb| kb.saturating_mul(1024));
    (total, avail)
}

fn probe_disk_bytes(path: &Path) -> (Option<u64>, Option<u64>) {
    let path_str = path.to_string_lossy();
    let output = Command::new("/bin/df")
        .args(["-Pk", &path_str])
        .output()
        .or_else(|_| Command::new("df").args(["-Pk", &path_str]).output());
    let Ok(out) = output else {
        return (None, None);
    };
    if !out.status.success() {
        return (None, None);
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_df_pk_output(&stdout)
}

fn macos_supports_mps(version: Option<&str>) -> bool {
    let Some(ver) = version else {
        return false;
    };
    let mut parts = ver.split('.');
    let major = parts.next().and_then(|p| p.parse::<u32>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|p| p.parse::<u32>().ok()).unwrap_or(0);
    major > 12 || (major == 12 && minor >= 3)
}

/// Resolves the `uv` executable path cleanly even when launched from macOS Finder/Dock
/// (where `PATH` is bare `/usr/bin:/bin:/usr/sbin:/sbin`).
/// Precedence: explicit override -> bundled sidecar next to current_exe -> `PATH` -> standard macOS install dirs.
pub fn resolve_uv_binary(uv_override: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = uv_override {
        if p.is_file() {
            return Some(p.to_path_buf());
        }
        return None;
    }

    // 1. Check bundled arm64 sidecar inside SilicoKit.app/Contents/MacOS/ first.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for sidecar in ["uv-aarch64-apple-darwin", "uv"] {
                let candidate = dir.join(sidecar);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    // 2. Check current PATH entries.
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("uv");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    // 3. Check standard macOS / Unix user & Homebrew installation directories.
    let mut fallbacks: Vec<PathBuf> = vec![
        PathBuf::from("/opt/homebrew/bin/uv"),
        PathBuf::from("/usr/local/bin/uv"),
    ];
    if let Some(home) = dirs::home_dir() {
        fallbacks.push(home.join(".local/bin/uv"));
        fallbacks.push(home.join(".cargo/bin/uv"));
    }
    for candidate in fallbacks {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn probe_uv(uv_override: Option<&Path>) -> (bool, Option<String>, Option<String>) {
    let mut candidates: Vec<(String, bool)> = Vec::new();
    if let Some(resolved) = resolve_uv_binary(uv_override) {
        candidates.push((resolved.to_string_lossy().into_owned(), true));
    } else if let Some(p) = uv_override {
        candidates.push((p.to_string_lossy().into_owned(), true));
    } else {
        candidates.push(("uv".to_string(), false));
    }

    for (candidate, is_explicit_path) in candidates {
        if let Ok(out) = Command::new(&candidate).arg("--version").output() {
            if out.status.success() {
                let ver = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let resolved_path = if is_explicit_path {
                    Some(candidate)
                } else {
                    run_trimmed("/usr/bin/which", &["uv"]).or(Some("uv".to_string()))
                };
                return (true, resolved_path, Some(ver));
            }
        }
    }
    (false, None, None)
}
