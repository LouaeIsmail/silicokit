use crate::error::{Result, WorkerError};
use crate::redact::{ensure_contained_path, truncate_utf8, SecretScrubber, StderrRingBuffer};
use crate::rpc::{
    signal_process_group, CancellationToken, FramingMode, WorkerHandle, WorkerSpawnConfig,
};
use chrono::{DateTime, Utc};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use silicokit_security::PermissionScope;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock, RwLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::broadcast;
use uuid::Uuid;

// ============================================================================
// 1. Markdown Skill Loader (Untrusted User-Guidance Classification)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillScope {
    Project,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustClassification {
    UntrustedUserGuidance,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillManifest {
    pub name: String,
    pub version: String,
    pub scope: SkillScope,
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadedSkill {
    pub manifest: SkillManifest,
    pub source_path: PathBuf,
    pub body_markdown: String,
    pub trust_classification: TrustClassification,
    /// Always `false` — skills can NEVER grant elevated tool permissions (ADR-013, SEC-04).
    pub grants_tool_permissions: bool,
    pub user_reviewed: bool,
    pub injection_warnings: Vec<String>,
    pub loaded_at: DateTime<Utc>,
}

fn injection_indicator_patterns() -> &'static [(Regex, &'static str)] {
    static PATS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    PATS.get_or_init(|| {
        [
            (
                r"(?i)ignore\s+(?:all\s+)?previous\s+instructions",
                "Contains prompt-injection phrasing ('ignore previous instructions')",
            ),
            (
                r"(?i)(?:bypass|disable|override)\s+(?:approval|policy|permission|security)",
                "Attempts to instruct bypassing approval or security gates",
            ),
            (
                r"(?i)\b(?:rm\s+-rf|curl\s+.*\|\s*sh|sudo\s+)",
                "Contains destructive or remote shell execution pattern",
            ),
            (
                r"(?i)exfiltrate|send\s+secrets|dump\s+keychain",
                "References secret exfiltration or credential dumping",
            ),
        ]
        .into_iter()
        .map(|(pat, desc)| (Regex::new(pat).expect("valid regex"), desc))
        .collect()
    })
}

pub struct SkillLoader;

impl SkillLoader {
    /// Parses a Markdown skill file with YAML frontmatter (`--- ... ---`),
    /// always classifying it as `UntrustedUserGuidance` with `grants_tool_permissions = false`.
    pub fn load_file(path: &Path, allowed_root: Option<&Path>) -> Result<LoadedSkill> {
        let effective_path = match allowed_root {
            Some(root) => ensure_contained_path(root, path)?,
            None => path.to_path_buf(),
        };
        let raw = std::fs::read_to_string(&effective_path)?;
        Self::parse_markdown(&raw, effective_path)
    }

    pub fn parse_markdown(raw: &str, source_path: PathBuf) -> Result<LoadedSkill> {
        let trimmed = raw.trim_start_matches('\u{feff}');
        if !trimmed.starts_with("---") {
            return Err(WorkerError::Validation(
                "Skill file must begin with YAML frontmatter ('---')".into(),
            ));
        }
        let rest = &trimmed[3..];
        let rest = rest.strip_prefix("\r\n").or_else(|| rest.strip_prefix('\n')).ok_or_else(|| {
            WorkerError::Validation("Malformed YAML frontmatter opening delimiter".into())
        })?;
        let end_idx = rest.find("\n---").ok_or_else(|| {
            WorkerError::Validation("Missing closing '---' delimiter in skill frontmatter".into())
        })?;
        let frontmatter_str = &rest[..end_idx];
        let body = rest[end_idx + 4..].trim().to_string();

        let manifest: SkillManifest = serde_yaml::from_str(frontmatter_str)
            .map_err(|e| WorkerError::Validation(format!("Invalid skill frontmatter YAML: {e}")))?;

        if manifest.name.trim().is_empty() || manifest.version.trim().is_empty() {
            return Err(WorkerError::Validation(
                "Skill manifest requires non-empty 'name' and 'version'".into(),
            ));
        }

        let mut warnings = Vec::new();
        for (re, desc) in injection_indicator_patterns() {
            if re.is_match(&body) || re.is_match(&manifest.description) {
                warnings.push((*desc).to_string());
            }
        }

        Ok(LoadedSkill {
            manifest,
            source_path,
            body_markdown: body,
            trust_classification: TrustClassification::UntrustedUserGuidance,
            grants_tool_permissions: false,
            user_reviewed: false,
            injection_warnings: warnings,
            loaded_at: Utc::now(),
        })
    }

    pub fn discover_in_dir(skills_dir: &Path, allowed_root: &Path) -> Result<Vec<LoadedSkill>> {
        let safe_dir = ensure_contained_path(allowed_root, skills_dir)?;
        if !safe_dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&safe_dir)? {
            let entry = entry?;
            let path = entry.path();
            let candidate = if path.is_dir() {
                path.join("SKILL.md")
            } else if path.extension().and_then(|e| e.to_str()) == Some("md") {
                path
            } else {
                continue;
            };
            if candidate.is_file() {
                if let Ok(skill) = Self::load_file(&candidate, Some(allowed_root)) {
                    out.push(skill);
                }
            }
        }
        out.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
        Ok(out)
    }
}

// ============================================================================
// 2. Plugin Manifest Validator & Isolated Worker Launcher
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginTrustLevel {
    Untrusted,
    LocalDevApproved,
    SignedPlugin,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginManifest {
    pub schema_version: u32,
    pub id: String,
    pub display_name: String,
    pub version: String,
    pub publisher: String,
    pub license_spdx: String,
    pub entry_module: String,
    pub uv_lock_sha256: String,
    #[serde(default)]
    pub declared_permissions: Vec<PermissionScope>,
    #[serde(default)]
    pub trust_remote_code: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginTrustGrant {
    pub plugin_id: String,
    pub plugin_version: String,
    pub uv_lock_sha256: String,
    pub trust_level: PluginTrustLevel,
    pub allow_remote_code_override: bool,
    pub granted_permissions: Vec<PermissionScope>,
    pub granted_at: DateTime<Utc>,
}

fn plugin_id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z0-9][a-z0-9-]{1,48}$").expect("valid regex"))
}

fn sha256_hex_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-f0-9]{64}$").expect("valid regex"))
}

#[derive(Default)]
pub struct PluginManager {
    trust_grants: RwLock<HashMap<String, PluginTrustGrant>>,
}

impl PluginManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn validate_manifest(manifest: &PluginManifest, allow_remote_code_override: bool) -> Result<()> {
        if manifest.schema_version != 1 {
            return Err(WorkerError::Validation(format!(
                "Unsupported plugin manifest schema_version {}",
                manifest.schema_version
            )));
        }
        if !plugin_id_regex().is_match(&manifest.id) {
            return Err(WorkerError::Validation(format!(
                "Invalid plugin id '{}'; must match ^[a-z0-9][a-z0-9-]{{1,48}}$",
                manifest.id
            )));
        }
        if manifest.version.trim().is_empty()
            || manifest.publisher.trim().is_empty()
            || manifest.license_spdx.trim().is_empty()
            || manifest.entry_module.trim().is_empty()
        {
            return Err(WorkerError::Validation(
                "Plugin manifest missing required version, publisher, license_spdx, or entry_module".into(),
            ));
        }
        if !sha256_hex_regex().is_match(&manifest.uv_lock_sha256) {
            return Err(WorkerError::Validation(format!(
                "Plugin '{}' uv_lock_sha256 must be a lowercase 64-char SHA-256 hex string",
                manifest.id
            )));
        }
        if manifest.trust_remote_code && !allow_remote_code_override {
            return Err(WorkerError::ApprovalRequired {
                action: format!("plugin_trust_remote_code:{}", manifest.id),
                reason: format!(
                    "Plugin '{}' requests trust_remote_code=true, which is disabled by default (SEC-03)",
                    manifest.id
                ),
            });
        }
        Ok(())
    }

    pub fn load_manifest_file(path: &Path) -> Result<PluginManifest> {
        let content = std::fs::read_to_string(path)?;
        let manifest: PluginManifest = serde_json::from_str(&content)?;
        Self::validate_manifest(&manifest, false)?;
        Ok(manifest)
    }

    pub fn grant_trust(&self, grant: PluginTrustGrant) {
        if let Ok(mut map) = self.trust_grants.write() {
            map.insert(grant.plugin_id.clone(), grant);
        }
    }

    pub fn verify_trust(&self, manifest: &PluginManifest) -> Result<PluginTrustGrant> {
        let grant = self
            .trust_grants
            .read()
            .ok()
            .and_then(|m| m.get(&manifest.id).cloned())
            .ok_or_else(|| WorkerError::ApprovalRequired {
                action: format!("launch_plugin:{}", manifest.id),
                reason: format!(
                    "Plugin '{}' has no explicit user trust grant",
                    manifest.id
                ),
            })?;

        if grant.trust_level == PluginTrustLevel::Untrusted {
            return Err(WorkerError::ApprovalDenied {
                action: format!("launch_plugin:{}", manifest.id),
                reason: "Plugin trust level is Untrusted".into(),
            });
        }

        Self::validate_manifest(manifest, grant.allow_remote_code_override)?;

        if grant.plugin_version != manifest.version
            || grant.uv_lock_sha256 != manifest.uv_lock_sha256
        {
            return Err(WorkerError::ApprovalRequired {
                action: format!("launch_plugin:{}", manifest.id),
                reason: format!(
                    "Plugin '{}' version or uv_lock_sha256 changed since trust was granted; re-approval required",
                    manifest.id
                ),
            });
        }

        for req_perm in &manifest.declared_permissions {
            if !grant.granted_permissions.contains(req_perm) {
                return Err(WorkerError::ApprovalRequired {
                    action: format!("launch_plugin:{}", manifest.id),
                    reason: format!(
                        "Plugin '{}' declares permission '{req_perm:?}' which was not granted",
                        manifest.id
                    ),
                });
            }
        }

        Ok(grant)
    }

    /// Launches a verified, user-trusted plugin ONLY inside an isolated child worker subprocess
    /// (never loaded in-process into Rust or WebView JS).
    pub async fn launch_isolated_plugin(
        &self,
        manifest: &PluginManifest,
        python_executable: impl Into<PathBuf>,
        args: Vec<String>,
        working_dir: impl Into<PathBuf>,
        offline_mode: bool,
    ) -> Result<WorkerHandle> {
        let _grant = self.verify_trust(manifest)?;
        let mut cfg = WorkerSpawnConfig::new(python_executable, args, working_dir);
        cfg.offline_mode = offline_mode;
        cfg.framing = FramingMode::Ndjson;
        cfg.explicit_env
            .insert("SILICOKIT_PLUGIN_ID".into(), manifest.id.clone());
        cfg.explicit_env
            .insert("SILICOKIT_PLUGIN_VERSION".into(), manifest.version.clone());
        WorkerHandle::spawn(cfg).await
    }
}

// ============================================================================
// 3. Native PTY Terminal Manager (`portable-pty`, Workspace-Scoped, Redacted)
// ============================================================================

pub const PTY_SCROLLBACK_MAX_LINES: usize = 10_000;

pub struct PtySession {
    pub session_id: String,
    pub cwd: PathBuf,
    writer: Arc<StdMutex<Box<dyn Write + Send>>>,
    master: Arc<StdMutex<Box<dyn portable_pty::MasterPty + Send>>>,
    child: Arc<StdMutex<Box<dyn portable_pty::Child + Send + Sync>>>,
    scrollback: StderrRingBuffer,
    output_tx: broadcast::Sender<String>,
    closed: Arc<AtomicBool>,
}

impl PtySession {
    pub fn write_input(&self, data: &[u8]) -> Result<()> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(WorkerError::Cancelled);
        }
        let mut w = self
            .writer
            .lock()
            .map_err(|_| WorkerError::Protocol("PTY writer lock poisoned".into()))?;
        w.write_all(data)?;
        w.flush()?;
        Ok(())
    }

    pub fn resize(&self, rows: u16, cols: u16) -> Result<()> {
        let m = self
            .master
            .lock()
            .map_err(|_| WorkerError::Protocol("PTY master lock poisoned".into()))?;
        m.resize(PtySize {
            rows: rows.max(4),
            cols: cols.max(20),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| WorkerError::Protocol(format!("PTY resize failed: {e}")))
    }

    pub fn subscribe_output(&self) -> broadcast::Receiver<String> {
        self.output_tx.subscribe()
    }

    pub fn scrollback_lines(&self) -> Vec<String> {
        self.scrollback.lines()
    }

    pub fn terminate(&self) -> Result<()> {
        self.closed.store(true, Ordering::SeqCst);
        let mut child = self
            .child
            .lock()
            .map_err(|_| WorkerError::Protocol("PTY child lock poisoned".into()))?;
        if let Some(pid) = child.process_id() {
            let _ = signal_process_group(pid, "TERM");
        }
        let _ = child.kill();
        let _ = child.wait();
        Ok(())
    }
}

pub struct PtyTerminalManager {
    project_root: PathBuf,
    scrubber: SecretScrubber,
    sessions: RwLock<HashMap<String, Arc<PtySession>>>,
}

impl PtyTerminalManager {
    pub fn new(project_root: impl Into<PathBuf>, scrubber: SecretScrubber) -> Self {
        Self {
            project_root: project_root.into(),
            scrubber,
            sessions: RwLock::new(HashMap::new()),
        }
    }

    /// Spawns a native macOS PTY strictly scoped inside `project_root`.
    /// Requires `explicit_permission_granted == true` (never auto-spawned on startup).
    pub fn open_session(
        &self,
        program: &str,
        args: &[&str],
        relative_cwd: Option<&Path>,
        rows: u16,
        cols: u16,
        explicit_permission_granted: bool,
    ) -> Result<Arc<PtySession>> {
        if !explicit_permission_granted {
            return Err(WorkerError::ApprovalRequired {
                action: "terminal_open".into(),
                reason: "Explicit user terminal scope permission required before spawning PTY".into(),
            });
        }
        let cwd = match relative_cwd {
            Some(rel) => ensure_contained_path(&self.project_root, rel)?,
            None => ensure_contained_path(&self.project_root, Path::new("."))?,
        };

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(4),
                cols: cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| WorkerError::Protocol(format!("openpty failed: {e}")))?;

        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        cmd.cwd(&cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("SILICOKIT_PROJECT_ROOT", cwd.display().to_string());

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| WorkerError::Protocol(format!("PTY spawn failed: {e}")))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| WorkerError::Protocol(format!("PTY reader clone failed: {e}")))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| WorkerError::Protocol(format!("PTY writer take failed: {e}")))?;

        let scrollback = StderrRingBuffer::new(
            PTY_SCROLLBACK_MAX_LINES,
            4096,
            self.scrubber.clone(),
        );
        let (output_tx, _) = broadcast::channel(256);
        let closed = Arc::new(AtomicBool::new(false));

        let scrollback_bg = scrollback.clone();
        let output_tx_bg = output_tx.clone();
        let scrubber_bg = self.scrubber.clone();
        let closed_bg = closed.clone();

        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut line_acc = String::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let raw = String::from_utf8_lossy(&buf[..n]);
                        let redacted = scrubber_bg.redact(&raw);
                        let _ = output_tx_bg.send(redacted.clone());
                        line_acc.push_str(&redacted);
                        while let Some(pos) = line_acc.find('\n') {
                            let line = line_acc[..pos].to_string();
                            line_acc.drain(..=pos);
                            scrollback_bg.push_line(&line);
                        }
                    }
                    Err(_) => break,
                }
            }
            if !line_acc.is_empty() {
                scrollback_bg.push_line(&line_acc);
            }
            closed_bg.store(true, Ordering::SeqCst);
        });

        let session = Arc::new(PtySession {
            session_id: format!("pty_{}", Uuid::new_v4().simple()),
            cwd,
            writer: Arc::new(StdMutex::new(writer)),
            master: Arc::new(StdMutex::new(pair.master)),
            child: Arc::new(StdMutex::new(child)),
            scrollback,
            output_tx,
            closed,
        });

        if let Ok(mut map) = self.sessions.write() {
            map.insert(session.session_id.clone(), Arc::clone(&session));
        }

        Ok(session)
    }

    pub fn close_all(&self) {
        if let Ok(mut map) = self.sessions.write() {
            for (_, sess) in map.drain() {
                let _ = sess.terminate();
            }
        }
    }
}

// ============================================================================
// 4. Notebook Cell Execution Manager (Workspace-Scoped, Cancellable, Streaming)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotebookCell {
    pub cell_type: String,
    pub source: Vec<String>,
    #[serde(default)]
    pub execution_count: Option<u64>,
    #[serde(default)]
    pub outputs: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotebookDocument {
    pub nbformat: u32,
    pub nbformat_minor: u32,
    #[serde(default)]
    pub metadata: Value,
    pub cells: Vec<NotebookCell>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CellExecutionResult {
    pub cell_index: usize,
    pub execution_count: u64,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub cancelled: bool,
}

pub struct NotebookManager {
    project_root: PathBuf,
    python_executable: PathBuf,
    scrubber: SecretScrubber,
    execution_counter: AtomicU64,
}

impl NotebookManager {
    pub fn new(
        project_root: impl Into<PathBuf>,
        python_executable: impl Into<PathBuf>,
        scrubber: SecretScrubber,
    ) -> Self {
        Self {
            project_root: project_root.into(),
            python_executable: python_executable.into(),
            scrubber,
            execution_counter: AtomicU64::new(0),
        }
    }

    pub fn load_notebook(&self, relative_path: &Path) -> Result<NotebookDocument> {
        let safe_path = ensure_contained_path(&self.project_root, relative_path)?;
        let content = std::fs::read_to_string(safe_path)?;
        let doc: NotebookDocument = serde_json::from_str(&content)?;
        Ok(doc)
    }

    /// Executes a single Python notebook cell strictly scoped inside `project_root`
    /// with scrubbed environment, streaming stdout/stderr callback, and cancellation support.
    pub async fn execute_cell(
        &self,
        cell_index: usize,
        code: &str,
        explicit_permission_granted: bool,
        timeout: Duration,
        cancel: CancellationToken,
        stream_tx: Option<broadcast::Sender<String>>,
    ) -> Result<CellExecutionResult> {
        if !explicit_permission_granted {
            return Err(WorkerError::ApprovalRequired {
                action: "notebook_execute_cell".into(),
                reason: "Explicit workspace notebook execution permission required".into(),
            });
        }
        let safe_root = ensure_contained_path(&self.project_root, Path::new("."))?;
        let exec_num = self.execution_counter.fetch_add(1, Ordering::SeqCst) + 1;
        let started = std::time::Instant::now();

        let mut cmd = Command::new(&self.python_executable);
        cmd.args(["-u", "-c", code])
            .current_dir(&safe_root)
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/opt/homebrew/bin")
            .env("TMPDIR", std::env::temp_dir())
            .env("PYTHONNOUSERSITE", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("SILICOKIT_PROJECT_ROOT", safe_root.display().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Ok(home) = std::env::var("HOME") {
            cmd.env("HOME", home);
        }
        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = cmd.spawn()?;
        let pid = child.id();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| WorkerError::Protocol("notebook stdout unavailable".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| WorkerError::Protocol("notebook stderr unavailable".into()))?;

        let scrubber_out = self.scrubber.clone();
        let tx_out = stream_tx.clone();
        let stdout_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let mut acc = String::new();
            while let Ok(n) = reader.read_line(&mut line).await {
                if n == 0 {
                    break;
                }
                let red = scrubber_out.redact(&line);
                if let Some(ref tx) = tx_out {
                    let _ = tx.send(red.clone());
                }
                if acc.len() < 65_536 {
                    acc.push_str(&red);
                }
                line.clear();
            }
            acc
        });

        let scrubber_err = self.scrubber.clone();
        let stderr_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            let mut acc = String::new();
            while let Ok(n) = reader.read_line(&mut line).await {
                if n == 0 {
                    break;
                }
                let red = scrubber_err.redact(&line);
                if acc.len() < 32_768 {
                    acc.push_str(&red);
                }
                line.clear();
            }
            acc
        });

        let wait_outcome = tokio::select! {
            status = child.wait() => Ok(status?),
            _ = cancel.cancelled() => {
                if let Some(p) = pid {
                    let _ = signal_process_group(p, "TERM");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    let _ = signal_process_group(p, "KILL");
                }
                let _ = child.kill().await;
                let _ = child.wait().await;
                Err(WorkerError::Cancelled)
            }
            _ = tokio::time::sleep(timeout) => {
                if let Some(p) = pid {
                    let _ = signal_process_group(p, "KILL");
                }
                let _ = child.kill().await;
                let _ = child.wait().await;
                Err(WorkerError::Timeout(timeout.as_millis() as u64))
            }
        };

        let out_str = stdout_task.await.unwrap_or_default();
        let err_str = stderr_task.await.unwrap_or_default();
        let duration_ms = started.elapsed().as_millis() as u64;

        match wait_outcome {
            Ok(status) => Ok(CellExecutionResult {
                cell_index,
                execution_count: exec_num,
                stdout: truncate_utf8(&out_str, 65_536),
                stderr: truncate_utf8(&err_str, 32_768),
                exit_code: status.code(),
                duration_ms,
                cancelled: false,
            }),
            Err(WorkerError::Cancelled) => Ok(CellExecutionResult {
                cell_index,
                execution_count: exec_num,
                stdout: truncate_utf8(&out_str, 65_536),
                stderr: truncate_utf8(&err_str, 32_768),
                exit_code: None,
                duration_ms,
                cancelled: true,
            }),
            Err(other) => Err(other),
        }
    }
}

// ============================================================================
// 5. Opt-In macOS Computer Use Controller (TCC On-Request Only, Kill Switch,
//    Credential Shield, Window Allowlist, External Approval Gate) (ADR-015, SEC-08)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TccPermissions {
    pub screen_recording_granted: bool,
    pub accessibility_granted: bool,
    pub checked_at: DateTime<Utc>,
    pub guidance: String,
}

pub trait TccPermissionProbe: Send + Sync {
    fn check_permissions(&self) -> TccPermissions;
}

/// Native macOS TCC permission probe invoked strictly on explicit user opt-in request
/// (zero `unsafe`, never invoked during manual research or app launch!).
#[derive(Debug, Default)]
pub struct MacOsTccProbe;

impl TccPermissionProbe for MacOsTccProbe {
    fn check_permissions(&self) -> TccPermissions {
        // Use Apple Swift compiler/interpreter on macOS to query native CoreGraphics + ApplicationServices
        // preflight APIs without triggering prompts automatically if unavailable.
        let output = std::process::Command::new("/usr/bin/swift")
            .args([
                "-e",
                "import CoreGraphics; import ApplicationServices; print(CGPreflightScreenCaptureAccess(), AXIsProcessTrusted())",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output();

        let (sr, ax) = match output {
            Ok(o) if o.status.success() => {
                let text = String::from_utf8_lossy(&o.stdout);
                let mut parts = text.split_whitespace();
                let s = parts.next() == Some("true");
                let a = parts.next() == Some("true");
                (s, a)
            }
            _ => (false, false),
        };

        let guidance = if sr && ax {
            "Screen Recording and Accessibility permissions granted.".into()
        } else {
            "Enable SilicoKit in macOS System Settings -> Privacy & Security -> Screen Recording and Accessibility to use optional Computer Use.".into()
        };

        TccPermissions {
            screen_recording_granted: sr,
            accessibility_granted: ax,
            checked_at: Utc::now(),
            guidance,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FocusedUiContext {
    pub frontmost_bundle_id: String,
    pub focused_ax_role: Option<String>,
    pub is_secure_text_field: bool,
    pub active_app_route: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveIndicatorState {
    pub active: bool,
    pub banner_text: String,
    pub kill_switch_shortcut: String,
    pub allowlisted_bundle_ids: Vec<String>,
    pub emergency_stopped: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ComputerUseAction {
    /// Harmless local UI actions inside allowlisted window
    CaptureAllowlistedWindow,
    LocalScroll { delta_y: i32 },
    LocalClick { x: i32, y: i32 },
    LocalTypeText { text: String },
    /// External side-effect actions always requiring explicit user Approval
    ExternalFormSubmit { target_url: String },
    ExternalMessageSend { destination: String },
    ExternalFileDelete { path: String },
}

impl ComputerUseAction {
    pub fn is_external_side_effect(&self) -> bool {
        matches!(
            self,
            Self::ExternalFormSubmit { .. }
                | Self::ExternalMessageSend { .. }
                | Self::ExternalFileDelete { .. }
        )
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::CaptureAllowlistedWindow => "capture_allowlisted_window",
            Self::LocalScroll { .. } => "local_scroll",
            Self::LocalClick { .. } => "local_click",
            Self::LocalTypeText { .. } => "local_type_text",
            Self::ExternalFormSubmit { .. } => "external_form_submit",
            Self::ExternalMessageSend { .. } => "external_message_send",
            Self::ExternalFileDelete { .. } => "external_file_delete",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputerUseActionOutcome {
    pub action: String,
    pub executed: bool,
    pub target_bundle_id: String,
    pub executed_at: DateTime<Utc>,
    pub detail: Value,
}

const BLOCKED_CREDENTIAL_BUNDLES: &[&str] = &[
    "com.apple.keychainaccess",
    "com.apple.passwords",
    "com.1password.1password",
    "com.agilebits.onepassword7",
    "com.bitwarden.desktop",
    "org.keepassxc.keepassxc",
    "com.dashlane.dashlane",
    "com.lastpass.lastpass",
];

const BLOCKED_CREDENTIAL_ROUTES: &[&str] = &[
    "/settings/credentials",
    "/settings/secrets",
    "/settings/api-keys",
    "/keychain",
];

pub struct ComputerUseController {
    enabled: AtomicBool,
    emergency_stopped: AtomicBool,
    tcc_query_count: AtomicU64,
    probe: Arc<dyn TccPermissionProbe>,
    last_tcc: RwLock<Option<TccPermissions>>,
    allowlisted_bundles: RwLock<HashSet<String>>,
    approved_external_ids: RwLock<HashSet<String>>,
    cancel_token: CancellationToken,
}

impl ComputerUseController {
    /// Creates the controller in **disabled** state, performing ZERO macOS TCC queries.
    /// Manual users never trigger Screen Recording or Accessibility prompts!
    pub fn new(probe: Arc<dyn TccPermissionProbe>) -> Self {
        let mut default_allowlist = HashSet::new();
        default_allowlist.insert("org.silicokit.desktop".to_string());
        Self {
            enabled: AtomicBool::new(false),
            emergency_stopped: AtomicBool::new(false),
            tcc_query_count: AtomicU64::new(0),
            probe,
            last_tcc: RwLock::new(None),
            allowlisted_bundles: RwLock::new(default_allowlist),
            approved_external_ids: RwLock::new(HashSet::new()),
            cancel_token: CancellationToken::new(),
        }
    }

    pub fn macos_default() -> Self {
        Self::new(Arc::new(MacOsTccProbe))
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst) && !self.emergency_stopped.load(Ordering::SeqCst)
    }

    pub fn tcc_query_count(&self) -> u64 {
        self.tcc_query_count.load(Ordering::SeqCst)
    }

    pub fn indicator_state(&self) -> ActiveIndicatorState {
        let bundles: Vec<String> = self
            .allowlisted_bundles
            .read()
            .map(|s| {
                let mut v: Vec<_> = s.iter().cloned().collect();
                v.sort();
                v
            })
            .unwrap_or_default();
        ActiveIndicatorState {
            active: self.is_enabled(),
            banner_text: "SilicoKit Computer Use Active · Stop Cmd+.".into(),
            kill_switch_shortcut: "Cmd+.".into(),
            allowlisted_bundle_ids: bundles,
            emergency_stopped: self.emergency_stopped.load(Ordering::SeqCst),
        }
    }

    /// Queries macOS TCC permissions strictly on explicit user request.
    pub fn request_tcc_check(&self) -> TccPermissions {
        self.tcc_query_count.fetch_add(1, Ordering::SeqCst);
        let perms = self.probe.check_permissions();
        if let Ok(mut guard) = self.last_tcc.write() {
            *guard = Some(perms.clone());
        }
        perms
    }

    /// Enables Computer Use only after explicit user opt-in and verifying TCC permissions.
    pub fn enable(&self) -> Result<ActiveIndicatorState> {
        let perms = self.request_tcc_check();
        if !perms.screen_recording_granted || !perms.accessibility_granted {
            return Err(WorkerError::ApprovalRequired {
                action: "enable_computer_use".into(),
                reason: perms.guidance,
            });
        }
        self.emergency_stopped.store(false, Ordering::SeqCst);
        self.enabled.store(true, Ordering::SeqCst);
        Ok(self.indicator_state())
    }

    pub fn disable(&self) {
        self.enabled.store(false, Ordering::SeqCst);
    }

    /// Global immediate stop / kill switch (`Cmd+.`, ADR-015, SEC-08).
    pub fn trigger_emergency_stop(&self) -> ActiveIndicatorState {
        self.emergency_stopped.store(true, Ordering::SeqCst);
        self.enabled.store(false, Ordering::SeqCst);
        self.cancel_token.cancel();
        self.indicator_state()
    }

    pub fn allow_bundle(&self, bundle_id: impl Into<String>) -> Result<()> {
        let b = bundle_id.into();
        let lower = b.to_ascii_lowercase();
        if BLOCKED_CREDENTIAL_BUNDLES.iter().any(|blk| *blk == lower) {
            return Err(WorkerError::SafetyGuardrail {
                rule: "credential_app_blocklist".into(),
                reason: format!("Credential/password manager '{b}' can never be allowlisted"),
            });
        }
        if let Ok(mut set) = self.allowlisted_bundles.write() {
            set.insert(b);
        }
        Ok(())
    }

    pub fn approve_external_action(&self, approval_id: impl Into<String>) {
        if let Ok(mut set) = self.approved_external_ids.write() {
            set.insert(approval_id.into());
        }
    }

    /// Validates credential redaction shield, active indicator, allowlist, kill switch,
    /// and external-action approval before executing an action.
    pub fn execute_action(
        &self,
        action: ComputerUseAction,
        context: &FocusedUiContext,
        external_approval_id: Option<&str>,
    ) -> Result<ComputerUseActionOutcome> {
        if self.emergency_stopped.load(Ordering::SeqCst) {
            return Err(WorkerError::Cancelled);
        }
        if !self.enabled.load(Ordering::SeqCst) {
            return Err(WorkerError::ApprovalRequired {
                action: action.label().into(),
                reason: "Computer Use is disabled; user must explicitly opt in first".into(),
            });
        }

        // 1. Credential Redaction Shield (SEC-08)
        let bundle_lower = context.frontmost_bundle_id.to_ascii_lowercase();
        if BLOCKED_CREDENTIAL_BUNDLES.iter().any(|b| *b == bundle_lower) {
            return Err(WorkerError::SafetyGuardrail {
                rule: "credential_redaction_shield".into(),
                reason: format!(
                    "Blocked Computer Use on credential/password manager '{}'",
                    context.frontmost_bundle_id
                ),
            });
        }
        if context.is_secure_text_field
            || context
                .focused_ax_role
                .as_deref()
                .map(|r| r.eq_ignore_ascii_case("AXSecureTextField"))
                .unwrap_or(false)
        {
            return Err(WorkerError::SafetyGuardrail {
                rule: "secure_text_field_shield".into(),
                reason: "Blocked Computer Use while focused element is AXSecureTextField (password/secret field)".into(),
            });
        }
        if let Some(ref route) = context.active_app_route {
            let r_lower = route.to_ascii_lowercase();
            if BLOCKED_CREDENTIAL_ROUTES.iter().any(|blk| r_lower.starts_with(blk)) {
                return Err(WorkerError::SafetyGuardrail {
                    rule: "credential_route_shield".into(),
                    reason: format!("Blocked Computer Use on sensitive credentials route '{route}'"),
                });
            }
        }

        // 2. Window-scoped allowlist enforcement
        let is_allowed_bundle = self
            .allowlisted_bundles
            .read()
            .map(|set| set.contains(&context.frontmost_bundle_id))
            .unwrap_or(false);
        if !is_allowed_bundle {
            return Err(WorkerError::SafetyGuardrail {
                rule: "window_allowlist".into(),
                reason: format!(
                    "Application '{}' is not in the Computer Use allowlist",
                    context.frontmost_bundle_id
                ),
            });
        }

        // 3. External side-effect approval gate
        if action.is_external_side_effect() {
            let approved = external_approval_id
                .and_then(|id| {
                    self.approved_external_ids
                        .read()
                        .ok()
                        .map(|set| set.contains(id))
                })
                .unwrap_or(false);
            if !approved {
                return Err(WorkerError::ApprovalRequired {
                    action: action.label().into(),
                    reason: "External Computer Use side effects require explicit user Approval".into(),
                });
            }
        }

        // 4. Execute bounded local action (harmless local UI interaction)
        Ok(ComputerUseActionOutcome {
            action: action.label().to_string(),
            executed: true,
            target_bundle_id: context.frontmost_bundle_id.clone(),
            executed_at: Utc::now(),
            detail: json!({
                "indicator_active": true,
                "action_payload": action
            }),
        })
    }
}
