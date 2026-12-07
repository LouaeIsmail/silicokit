use crate::downloader::{sha256_file, CancellationToken, InstallLedger, ModelCasStore};
use crate::error::{InstallerError, Result};
use serde::{Deserialize, Serialize};
use silicokit_security::{scrubbed_worker_env, PolicyEngine};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

/// Sends a POSIX signal to the entire process group `-pgid` (falling back to single `pgid`)
/// using `/bin/kill` so zero `unsafe` FFI is required and grandchild processes cannot orphan.
pub fn signal_process_group(pgid: u32, signal: &str) -> bool {
    let neg_pgid = format!("-{pgid}");
    let status = std::process::Command::new("/bin/kill")
        .args([&format!("-{signal}"), "--", &neg_pgid])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if matches!(status, Ok(s) if s.success()) {
        return true;
    }
    let fallback = std::process::Command::new("/bin/kill")
        .args([&format!("-{signal}"), &pgid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    matches!(fallback, Ok(s) if s.success())
}

/// Checks whether a process with `pid` is still alive via `/bin/kill -0`.
pub fn is_process_alive(pid: u32) -> bool {
    let status = std::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    matches!(status, Ok(s) if s.success())
}

/// Cleanly terminates an entire process group: sends `SIGTERM`, waits briefly (<= 150ms)
/// for graceful cleanup, then sends `SIGKILL` to the entire process group so zero
/// orphan `uv` or `python` grandchild processes can survive cancellation.
pub async fn terminate_process_group(pid: Option<u32>) {
    let Some(pgid) = pid else {
        return;
    };
    let _ = signal_process_group(pgid, "TERM");
    for _ in 0..6 {
        if !is_process_alive(pgid) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let _ = signal_process_group(pgid, "KILL");
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProvisionedEnvironment {
    pub env_lock_id: String,
    pub lock_sha256: String,
    pub venv_path: PathBuf,
    pub python_executable: PathBuf,
    pub offline_mode: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmokeTestResult {
    pub passed: bool,
    pub exit_code: i32,
    pub duration_ms: u64,
    pub backend_actual: Option<String>,
    pub summary: String,
}

/// Isolated `uv` Python environment provisioner (`ADR-005`).
/// Keeps SilicoKit Python runtimes completely separate from the user's global Python/shell.
pub struct UvEnvManager {
    uv_binary: PathBuf,
    data_root: PathBuf,
}

impl UvEnvManager {
    pub fn new(uv_binary: impl Into<PathBuf>, data_root: impl Into<PathBuf>) -> Result<Self> {
        let data_root = data_root.into();
        fs::create_dir_all(data_root.join("envs"))?;
        fs::create_dir_all(data_root.join("python"))?;
        fs::create_dir_all(data_root.join("cache").join("uv"))?;
        fs::create_dir_all(data_root.join("tmp"))?;
        Ok(Self {
            uv_binary: uv_binary.into(),
            data_root,
        })
    }

    pub fn venv_path_for_lock_sha(&self, lock_sha256: &str) -> PathBuf {
        let short = &lock_sha256[..lock_sha256.len().min(16)];
        self.data_root.join("envs").join(short)
    }

    /// Provisions an isolated `uv` virtual environment pinned by `project_dir/uv.lock`.
    /// In offline mode (`--offline`), succeeds only if packages are already in `UV_CACHE_DIR`.
    pub async fn provision_project_env(
        &self,
        project_dir: &Path,
        offline_mode: bool,
        policy: Option<&PolicyEngine>,
    ) -> Result<ProvisionedEnvironment> {
        let cancel = CancellationToken::new();
        self.provision_project_env_cancellable(project_dir, offline_mode, policy, &cancel)
            .await
    }

    /// Cancellable variant of `provision_project_env` that reuses an already-verified lock-matched
    /// venv immediately and terminates `uv sync` immediately if `cancel` is triggered.
    pub async fn provision_project_env_cancellable(
        &self,
        project_dir: &Path,
        offline_mode: bool,
        policy: Option<&PolicyEngine>,
        cancel: &CancellationToken,
    ) -> Result<ProvisionedEnvironment> {
        if cancel.is_cancelled() {
            return Err(InstallerError::Cancelled);
        }

        let effective_offline = offline_mode
            || policy.map(|p| p.is_offline_mode()).unwrap_or(false);

        let lock_file = project_dir.join("uv.lock");
        let hash_source = if lock_file.exists() {
            lock_file
        } else {
            let pyproj = project_dir.join("pyproject.toml");
            if !pyproj.exists() {
                return Err(InstallerError::Validation(format!(
                    "expected uv.lock or pyproject.toml in {}",
                    project_dir.display()
                )));
            }
            pyproj
        };

        let lock_sha256 = sha256_file(&hash_source)?;
        let venv_path = self.venv_path_for_lock_sha(&lock_sha256);
        let python_executable = venv_path.join("bin").join("python");
        let marker_path = venv_path.join(".silicokit_lock_sha");

        // Fast-path reuse if this exact lock hash was already provisioned and healthy.
        if python_executable.is_file()
            && fs::read_to_string(&marker_path)
                .map(|s| s.trim() == lock_sha256)
                .unwrap_or(false)
        {
            let mut probe_cmd = Command::new(&python_executable);
            probe_cmd
                .args(["-c", "import silicokit_worker"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            #[cfg(unix)]
            probe_cmd.process_group(0);

            if let Ok(mut probe_child) = probe_cmd.spawn() {
                let probe_pid = probe_child.id();
                let check = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        terminate_process_group(probe_pid).await;
                        let _ = probe_child.kill().await;
                        let _ = probe_child.wait().await;
                        return Err(InstallerError::Cancelled);
                    }
                    res = probe_child.wait() => res,
                };
                if check.map(|s| s.success()).unwrap_or(false) {
                    return Ok(ProvisionedEnvironment {
                        env_lock_id: format!("env_{}", &lock_sha256[..lock_sha256.len().min(16)]),
                        lock_sha256,
                        venv_path,
                        python_executable,
                        offline_mode: effective_offline,
                    });
                }
            }
        }

        let mut cmd = Command::new(&self.uv_binary);
        cmd.arg("sync")
            .arg("--project")
            .arg(project_dir)
            .arg("--no-dev")
            .arg("--no-editable")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        if project_dir.join("uv.lock").exists() {
            cmd.arg("--frozen");
        }
        if effective_offline {
            cmd.arg("--offline");
        }

        // Scrub inherited environment so no unrelated provider keys reach uv/pip build hooks.
        let mut env = scrubbed_worker_env(
            None,
            &self.data_root.join("cache").join("hf"),
            &self.data_root.join("tmp"),
            effective_offline,
        );
        env.insert(
            "UV_PROJECT_ENVIRONMENT".to_string(),
            venv_path.display().to_string(),
        );
        env.insert(
            "UV_PYTHON_INSTALL_DIR".to_string(),
            self.data_root.join("python").display().to_string(),
        );
        env.insert(
            "UV_CACHE_DIR".to_string(),
            self.data_root.join("cache").join("uv").display().to_string(),
        );

        cmd.env_clear().envs(&env);

        let had_valid_marker_before = marker_path.is_file();
        let mut child = cmd.spawn().map_err(|e| {
            InstallerError::EnvironmentProvision(format!(
                "failed to spawn uv binary '{}': {e}",
                self.uv_binary.display()
            ))
        })?;
        let child_pid = child.id();
        let mut stderr_pipe = child.stderr.take();
        let stderr_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            if let Some(ref mut s) = stderr_pipe {
                let _ = s.read_to_end(&mut buf).await;
            }
            buf
        });
        let mut stdout_pipe = child.stdout.take();
        let stdout_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            if let Some(ref mut s) = stdout_pipe {
                let _ = s.read_to_end(&mut buf).await;
            }
            buf
        });

        let status = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                terminate_process_group(child_pid).await;
                let _ = child.kill().await;
                let _ = child.wait().await;
                stdout_task.abort();
                stderr_task.abort();
                // Clean up half-provisioned venv directory so subsequent retry starts from a clean state.
                if !had_valid_marker_before && !marker_path.is_file() && venv_path.exists() {
                    let _ = fs::remove_dir_all(&venv_path);
                }
                return Err(InstallerError::Cancelled);
            }
            res = child.wait() => {
                res.map_err(|e| {
                    InstallerError::EnvironmentProvision(format!(
                        "uv sync failed while waiting for '{}': {e}",
                        self.uv_binary.display()
                    ))
                })?
            }
        };
        let _stdout = stdout_task.await.unwrap_or_default();
        let stderr_bytes = stderr_task.await.unwrap_or_default();

        if !status.success() {
            let stderr = String::from_utf8_lossy(&stderr_bytes);
            return Err(InstallerError::EnvironmentProvision(format!(
                "uv sync exited with {}: {}",
                status.code().unwrap_or(-1),
                stderr.trim()
            )));
        }

        let _ = fs::write(&marker_path, &lock_sha256);

        Ok(ProvisionedEnvironment {
            env_lock_id: format!("env_{}", &lock_sha256[..lock_sha256.len().min(16)]),
            lock_sha256,
            venv_path,
            python_executable,
            offline_mode: effective_offline,
        })
    }

    /// Executes a smoke test command inside the provisioned isolated environment and
    /// updates the revision ledger (`Ready` ONLY when `passed == true`).
    pub async fn run_smoke_test_gate(
        &self,
        cas: &ModelCasStore,
        revision_id: &str,
        env: &ProvisionedEnvironment,
        smoke_args: &[&str],
    ) -> Result<SmokeTestResult> {
        let cancel = CancellationToken::new();
        self.run_smoke_test_gate_cancellable(
            cas,
            revision_id,
            env,
            smoke_args,
            None,
            &[],
            &cancel,
        )
        .await
    }

    /// Cancellable smoke test gate with optional working directory and extra non-secret env vars.
    #[allow(clippy::too_many_arguments)]
    pub async fn run_smoke_test_gate_cancellable(
        &self,
        cas: &ModelCasStore,
        revision_id: &str,
        env: &ProvisionedEnvironment,
        smoke_args: &[&str],
        working_dir: Option<&Path>,
        extra_env: &[(&str, &str)],
        cancel: &CancellationToken,
    ) -> Result<SmokeTestResult> {
        if cancel.is_cancelled() {
            return Err(InstallerError::Cancelled);
        }

        let start = Instant::now();
        let mut cmd = Command::new(&env.python_executable);
        cmd.args(smoke_args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        if let Some(dir) = working_dir {
            cmd.current_dir(dir);
        }

        let mut scrubbed = scrubbed_worker_env(
            env.python_executable.parent(),
            &self.data_root.join("cache").join("hf"),
            &self.data_root.join("tmp"),
            true, // Smoke test after install must not require network!
        );
        for (k, v) in extra_env {
            scrubbed.insert((*k).to_string(), (*v).to_string());
        }
        cmd.env_clear().envs(&scrubbed);

        let mut child = cmd.spawn().map_err(|e| InstallerError::SmokeTestFailed {
            model_id: revision_id.to_string(),
            detail: format!("failed to launch smoke test python: {e}"),
        })?;
        let child_pid = child.id();
        let mut stdout_pipe = child.stdout.take();
        let stdout_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            if let Some(ref mut s) = stdout_pipe {
                let _ = s.read_to_end(&mut buf).await;
            }
            buf
        });
        let mut stderr_pipe = child.stderr.take();
        let stderr_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            if let Some(ref mut s) = stderr_pipe {
                let _ = s.read_to_end(&mut buf).await;
            }
            buf
        });

        let status = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                terminate_process_group(child_pid).await;
                let _ = child.kill().await;
                let _ = child.wait().await;
                stdout_task.abort();
                stderr_task.abort();
                return Err(InstallerError::Cancelled);
            }
            res = child.wait() => {
                res.map_err(|e| InstallerError::SmokeTestFailed {
                    model_id: revision_id.to_string(),
                    detail: format!("failed while running smoke test python: {e}"),
                })?
            }
        };

        let stdout_bytes = stdout_task.await.unwrap_or_default();
        let stderr_bytes = stderr_task.await.unwrap_or_default();
        let duration_ms = start.elapsed().as_millis() as u64;
        let exit_code = status.code().unwrap_or(-1);
        let passed = status.success();
        let stdout = String::from_utf8_lossy(&stdout_bytes).trim().to_string();
        let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();

        let summary = if passed {
            if stdout.is_empty() {
                "Smoke test passed".to_string()
            } else {
                stdout
            }
        } else if stderr.is_empty() {
            format!("exit {exit_code}: {stdout}")
        } else {
            format!("exit {exit_code}: {stderr}")
        };

        let mut ledger: InstallLedger = cas.load_ledger()?;
        if let Some(rec) = ledger.revisions.get_mut(revision_id) {
            rec.env_lock_id = Some(env.env_lock_id.clone());
        }
        ledger.record_smoke_test_result(revision_id, passed, summary.clone())?;
        cas.save_ledger(&ledger)?;

        let result = SmokeTestResult {
            passed,
            exit_code,
            duration_ms,
            backend_actual: None,
            summary: summary.clone(),
        };

        if !passed {
            return Err(InstallerError::SmokeTestFailed {
                model_id: revision_id.to_string(),
                detail: summary,
            });
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloader::InstalledModelRevision;
    use crate::registry::InstallState;
    use chrono::Utc;
    use std::collections::BTreeSet;
    use tempfile::tempdir;

    #[tokio::test]
    async fn smoke_test_cancel_kills_entire_process_group_leaving_zero_orphan_grandchildren() {
        let dir = tempdir().unwrap();
        let cas = ModelCasStore::new(dir.path().join("cas")).unwrap();
        let rev_id = "test-model:default:123456789012".to_string();
        let now = Utc::now();
        let mut ledger = cas.load_ledger().unwrap();
        ledger.revisions.insert(
            rev_id.clone(),
            InstalledModelRevision {
                revision_id: rev_id.clone(),
                adapter_id: "test-model".into(),
                variant_id: "default".into(),
                upstream_repo_id: None,
                pinned_commit_sha: "123456789012".into(),
                precision: "float32".into(),
                files: vec![],
                env_lock_id: None,
                install_state: InstallState::InstalledUnverified,
                smoke_test_passed: false,
                smoke_test_summary: None,
                referenced_run_ids: BTreeSet::new(),
                installed_at: now,
                updated_at: now,
            },
        );
        cas.save_ledger(&ledger).unwrap();

        let pid_file = dir.path().join("grandchild.pid");
        let py_script = format!(
            "import subprocess, time, pathlib; p = subprocess.Popen(['/bin/sleep', '60']); pathlib.Path({:?}).write_text(str(p.pid)); time.sleep(60)",
            pid_file.display().to_string()
        );

        let uv_mgr = UvEnvManager::new("uv", dir.path().join("uv_data")).unwrap();
        let env = ProvisionedEnvironment {
            env_lock_id: "env_pg_test".into(),
            lock_sha256: "b".repeat(64),
            venv_path: dir.path().to_path_buf(),
            python_executable: PathBuf::from("/usr/bin/python3"),
            offline_mode: true,
        };

        let cancel = CancellationToken::new();
        let cancel_bg = cancel.clone();
        let pid_file_bg = pid_file.clone();
        tokio::spawn(async move {
            // Wait until grandchild PID is written, then cancel!
            for _ in 0..100 {
                if pid_file_bg.is_file() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            cancel_bg.cancel();
        });

        let started = Instant::now();
        let err = uv_mgr
            .run_smoke_test_gate_cancellable(
                &cas,
                &rev_id,
                &env,
                &["-c", &py_script],
                None,
                &[],
                &cancel,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, InstallerError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(3));

        // Verify grandchild process was terminated by process-group kill (ZERO orphans!).
        let gc_pid: u32 = fs::read_to_string(&pid_file)
            .expect("grandchild pid recorded")
            .trim()
            .parse()
            .expect("numeric pid");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            !is_process_alive(gc_pid),
            "grandchild process {gc_pid} survived cancellation (orphan leak!)"
        );

        // Verify ledger was NOT corrupted to Ready!
        let after = cas.load_ledger().unwrap();
        assert_eq!(
            after.revisions[&rev_id].install_state,
            InstallState::InstalledUnverified
        );
    }

    #[tokio::test]
    async fn uv_env_provision_cancel_kills_process_group_and_removes_partial_venv() {
        let dir = tempdir().unwrap();
        let proj_dir = dir.path().join("proj");
        fs::create_dir_all(&proj_dir).unwrap();
        fs::write(proj_dir.join("pyproject.toml"), "[project]\nname='t'\n").unwrap();

        let pid_file = dir.path().join("uv_grandchild.pid");
        let fake_uv = dir.path().join("fake_uv.sh");
        let script = format!(
            "#!/bin/sh\nmkdir -p \"$UV_PROJECT_ENVIRONMENT/bin\"\ntouch \"$UV_PROJECT_ENVIRONMENT/bin/partial_marker\"\n/bin/sleep 60 &\necho $! > \"{}\"\nwait\n",
            pid_file.display()
        );
        fs::write(&fake_uv, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&fake_uv, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let data_root = dir.path().join("uv_data");
        let uv_mgr = UvEnvManager::new(&fake_uv, &data_root).unwrap();
        let lock_sha = sha256_file(&proj_dir.join("pyproject.toml")).unwrap();
        let expected_venv = uv_mgr.venv_path_for_lock_sha(&lock_sha);

        let cancel = CancellationToken::new();
        let cancel_bg = cancel.clone();
        let pid_file_bg = pid_file.clone();
        tokio::spawn(async move {
            for _ in 0..100 {
                if pid_file_bg.is_file() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            cancel_bg.cancel();
        });

        let started = Instant::now();
        let err = uv_mgr
            .provision_project_env_cancellable(&proj_dir, true, None, &cancel)
            .await
            .unwrap_err();
        assert!(matches!(err, InstallerError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(3));

        let gc_pid: u32 = fs::read_to_string(&pid_file)
            .expect("grandchild pid written")
            .trim()
            .parse()
            .expect("numeric pid");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            !is_process_alive(gc_pid),
            "uv grandchild {gc_pid} survived cancellation (orphan leak!)"
        );
        assert!(
            !expected_venv.exists(),
            "incomplete venv directory should be cleaned up on cancel"
        );
    }
}
