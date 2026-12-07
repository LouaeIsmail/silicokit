use crate::ipc_types::{
    AppSettings, BlindedCommitment, IpcResult, McpServerConfig, PluginRecord,
    ResolvedInstallPlanDto, SensitivityComparison, ThemeMode,
};
use silicokit_core::{
    default_global_data_dir, CoverageIndex, EntityId, ErrorCode, GlobalStore, ProjectStore,
    StructuredError,
};
use silicokit_installer::{
    CancellationToken as InstallCancelToken, InstallLedger, ModelCasStore, ModelRegistryManifest,
    ResolvedInstallPlan,
};
use silicokit_security::{
    ComputerUseGuard, PolicyEngine, Redactor, SecretManager, SecretStore, SessionSecretStore,
};
use silicokit_workers::compute::{
    BoundedJobQueue, ComputeTargetRegistry, IdleModelManager, MacOsResourceProbe, OfflineModeGuard,
};
use silicokit_workers::extensions::{PluginManager, PtySession};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

/// Stored resolved install plan paired with the manifest used to create it.
#[derive(Debug, Clone)]
pub struct CachedInstallPlan {
    pub manifest: ModelRegistryManifest,
    pub resolved: ResolvedInstallPlan,
    pub dto: ResolvedInstallPlanDto,
}

/// Active kernel metadata for lazy isolated notebooks.
#[derive(Debug, Clone)]
pub struct NotebookKernelEntry {
    pub kernel_id: String,
    pub project_id: EntityId,
    pub project_root: PathBuf,
    pub env_lock_id: EntityId,
    pub python_bin: PathBuf,
    pub active: bool,
}

/// Shared Tauri 2 application state.
/// Strict cold-start invariant: constructing `AppState` MUST NEVER spawn Python workers,
/// open PTYs, launch notebook kernels, query macOS TCC permissions, or make network calls.
pub struct AppState {
    pub data_root: PathBuf,
    pub repo_root: PathBuf,
    pub settings: RwLock<AppSettings>,
    pub secrets: Arc<SecretManager>,
    pub redactor: Arc<Redactor>,
    pub policy: Arc<PolicyEngine>,
    pub offline_guard: OfflineModeGuard,
    pub compute_registry: ComputeTargetRegistry,
    pub job_queue: Arc<BoundedJobQueue>,
    pub idle_models: Arc<IdleModelManager>,
    pub computer_use_guard: Arc<ComputerUseGuard>,
    pub plugin_manager: Arc<PluginManager>,
    /// Map of open `project_id -> canonical project root path` so commands resolve projects without global singletons.
    pub open_projects: RwLock<HashMap<EntityId, PathBuf>>,
    /// Cached resolved install plans keyed by `plan_id`.
    pub install_plans: RwLock<HashMap<EntityId, CachedInstallPlan>>,
    /// Active download cancellation tokens keyed by `job_id`.
    pub install_cancels: Arc<RwLock<HashMap<EntityId, InstallCancelToken>>>,
    /// Active install job metadata (`job_id -> adapter_id`) for immediate cancel event emission.
    pub install_jobs: Arc<RwLock<HashMap<EntityId, String>>>,
    /// Active run cancellation flags keyed by `run_id`.
    pub run_cancels: Arc<RwLock<HashMap<EntityId, silicokit_workers::CancellationToken>>>,
    /// Active agent session interrupt flags keyed by `session_id`.
    pub agent_cancels: Arc<RwLock<HashMap<EntityId, silicokit_workers::CancellationToken>>>,
    /// Per-session selected reasoning effort override (`low` | `medium` | `high` | `xhigh`).
    pub agent_reasoning_efforts: RwLock<HashMap<EntityId, String>>,
    /// Per-project Rust-enforced tool permission & approval gates (independent of LLM).
    pub agent_policy_gates: RwLock<HashMap<EntityId, Arc<silicokit_workers::agent::ToolPolicyGate>>>,
    /// Blinded validation commitments keyed by `(project_id, commitment_id)`.
    pub blinded_commitments: RwLock<HashMap<EntityId, BlindedCommitment>>,
    /// Sensitivity comparisons cached by `sensitivity_id`.
    pub sensitivity_results: RwLock<HashMap<EntityId, SensitivityComparison>>,
    /// Configured MCP servers.
    pub mcp_servers: RwLock<HashMap<String, McpServerConfig>>,
    /// Installed third-party plugin records.
    pub plugins: RwLock<HashMap<String, PluginRecord>>,
    /// Active PTY terminal sessions (only populated when user explicitly spawns terminal).
    pub terminals: Mutex<HashMap<String, Arc<PtySession>>>,
    /// Active notebook kernels (only populated when user explicitly starts a kernel).
    pub notebook_kernels: RwLock<HashMap<String, NotebookKernelEntry>>,
    /// Configured remote worker targets (config metadata).
    pub remote_configs: RwLock<HashMap<EntityId, crate::ipc_types::RemoteWorkerConfig>>,
}

impl AppState {
    /// Constructs production `AppState` using macOS Keychain + zeroized session secret store.
    /// Zero child processes or network requests are initiated during initialization.
    pub fn new_default() -> Self {
        let data_root = default_global_data_dir();
        let repo_root = detect_repo_root();
        let redactor = Arc::new(Redactor::new(Vec::<String>::new()));
        let secrets = Arc::new(SecretManager::with_macos_keychain(Arc::clone(&redactor)));
        Self::with_backends(data_root, repo_root, secrets, redactor)
    }

    /// Constructs isolated `AppState` for deterministic tests using an in-memory `SessionSecretStore`
    /// as the persistent mock backend so tests never touch the developer's macOS Login Keychain.
    pub fn new_for_tests(data_root: PathBuf, repo_root: PathBuf) -> Self {
        let redactor = Arc::new(Redactor::new(Vec::<String>::new()));
        let persistent_mock: Arc<dyn SecretStore> = Arc::new(SessionSecretStore::new());
        let secrets = Arc::new(SecretManager::new(persistent_mock, Arc::clone(&redactor)));
        Self::with_backends(data_root, repo_root, secrets, redactor)
    }

    fn with_backends(
        data_root: PathBuf,
        repo_root: PathBuf,
        secrets: Arc<SecretManager>,
        redactor: Arc<Redactor>,
    ) -> Self {
        let _ = fs::create_dir_all(&data_root);
        let projects_root = dirs::home_dir()
            .unwrap_or_else(|| data_root.clone())
            .join("SilicoKit Projects");
        let models_cache = data_root.join("cas");

        let mut initial_settings = AppSettings {
            theme: ThemeMode::System,
            font_ui: "Inter".to_string(),
            font_mono: "Source Code Pro".to_string(),
            offline_mode: false,
            projects_root_dir: projects_root.display().to_string(),
            models_cache_dir: models_cache.display().to_string(),
            max_concurrent_heavy_jobs: 1,
            idle_worker_unload_seconds: 600,
            check_github_updates_opt_in: false,
            computer_use_enabled: false,
        };

        // Load persisted non-secret settings from global.sqlite if present.
        if let Ok(global) = GlobalStore::open(&data_root) {
            if let Ok(Some(val)) = global.get_setting("app.settings") {
                if let Ok(saved) = serde_json::from_value::<AppSettings>(val) {
                    initial_settings = saved;
                }
            }
        }

        let offline = initial_settings.offline_mode;
        let policy = Arc::new(PolicyEngine::new(Arc::clone(&redactor)));
        policy.set_offline_mode(offline);

        let offline_guard = OfflineModeGuard::new(offline);
        let probe = MacOsResourceProbe;
        let compute_registry = ComputeTargetRegistry::with_local_defaults(&probe);
        let job_queue = Arc::new(BoundedJobQueue::default_local());
        let idle_models = Arc::new(IdleModelManager::new(Duration::from_secs(
            initial_settings.idle_worker_unload_seconds.max(60),
        )));
        let computer_use_guard = Arc::new(ComputerUseGuard::new());
        let plugin_manager = Arc::new(PluginManager::new());

        // Pre-populate optional disabled BioMCP template (never enabled until user explicitly activates).
        let mut default_mcp = HashMap::new();
        default_mcp.insert(
            "biomcp".to_string(),
            McpServerConfig {
                server_id: "biomcp".to_string(),
                display_name: "BioMCP (Optional Biomedical Literature & Trials)".to_string(),
                transport: "stdio".to_string(),
                command: Some("uvx".to_string()),
                args: vec!["biomcp".to_string(), "run".to_string()],
                endpoint_url: None,
                enabled: false,
                allowed_scopes: vec!["read_only".to_string(), "network_egress".to_string()],
                upstream_terms_note: Some(
                    "Disabled by default. Review BioMCP and NCBI/PubMed/ClinicalTrials upstream terms before enabling."
                        .to_string(),
                ),
            },
        );

        Self {
            data_root,
            repo_root,
            settings: RwLock::new(initial_settings),
            secrets,
            redactor,
            policy,
            offline_guard,
            compute_registry,
            job_queue,
            idle_models,
            computer_use_guard,
            plugin_manager,
            open_projects: RwLock::new(HashMap::new()),
            install_plans: RwLock::new(HashMap::new()),
            install_cancels: Arc::new(RwLock::new(HashMap::new())),
            install_jobs: Arc::new(RwLock::new(HashMap::new())),
            run_cancels: Arc::new(RwLock::new(HashMap::new())),
            agent_cancels: Arc::new(RwLock::new(HashMap::new())),
            agent_reasoning_efforts: RwLock::new(HashMap::new()),
            agent_policy_gates: RwLock::new(HashMap::new()),
            blinded_commitments: RwLock::new(HashMap::new()),
            sensitivity_results: RwLock::new(HashMap::new()),
            mcp_servers: RwLock::new(default_mcp),
            plugins: RwLock::new(HashMap::new()),
            terminals: Mutex::new(HashMap::new()),
            notebook_kernels: RwLock::new(HashMap::new()),
            remote_configs: RwLock::new(HashMap::new()),
        }
    }

    pub fn open_global_store(&self) -> IpcResult<GlobalStore> {
        GlobalStore::open(&self.data_root).map_err(crate::ipc_types::map_core_err)
    }

    pub fn open_coverage_index(&self) -> IpcResult<CoverageIndex> {
        let db = self.data_root.join("coverage.sqlite");
        CoverageIndex::open(&db).map_err(crate::ipc_types::map_core_err)
    }

    pub fn model_cas(&self) -> IpcResult<ModelCasStore> {
        ModelCasStore::new(self.data_root.clone()).map_err(crate::ipc_types::map_installer_err)
    }

    pub fn load_install_ledger(&self) -> IpcResult<InstallLedger> {
        self.model_cas()?
            .load_ledger()
            .map_err(crate::ipc_types::map_installer_err)
    }

    pub fn register_open_project(&self, project_id: &str, root_path: PathBuf) {
        if let Ok(mut map) = self.open_projects.write() {
            map.insert(project_id.to_string(), root_path);
        }
    }

    /// Resolves an open or recently-opened project by ID and opens its `ProjectStore`.
    pub fn open_project_store_by_id(&self, project_id: &str) -> IpcResult<ProjectStore> {
        if let Ok(map) = self.open_projects.read() {
            if let Some(path) = map.get(project_id) {
                return ProjectStore::open(path).map_err(crate::ipc_types::map_core_err);
            }
        }
        // Fallback: look up project root in global recent_projects index.
        if let Ok(global) = self.open_global_store() {
            if let Ok(recents) = global.list_recent_projects(true) {
                if let Some(found) = recents.into_iter().find(|r| r.project_id == project_id) {
                    let path = PathBuf::from(&found.root_path);
                    self.register_open_project(project_id, path.clone());
                    return ProjectStore::open(&path).map_err(crate::ipc_types::map_core_err);
                }
            }
        }
        Err(StructuredError::new(
            ErrorCode::NotFound,
            format!("Project '{project_id}' is not open or registered in recent projects."),
            true,
        ))
    }

    pub fn is_offline(&self) -> bool {
        self.offline_guard.is_offline()
    }

    /// Returns (or lazily initializes) the Rust-enforced `ToolPolicyGate` scoped to `project_root`.
    pub fn policy_gate_for_project(
        &self,
        project_id: &str,
        project_root: &Path,
    ) -> Arc<silicokit_workers::agent::ToolPolicyGate> {
        if let Ok(map) = self.agent_policy_gates.read() {
            if let Some(gate) = map.get(project_id) {
                return Arc::clone(gate);
            }
        }
        let gate = Arc::new(silicokit_workers::agent::ToolPolicyGate::new(
            project_root.to_path_buf(),
            self.offline_guard.clone(),
            silicokit_workers::SecretScrubber::new(Vec::<String>::new()),
        ));
        if let Ok(mut map) = self.agent_policy_gates.write() {
            map.insert(project_id.to_string(), Arc::clone(&gate));
        }
        gate
    }

    /// Discovers built-in adapter manifests under `<repo_root>/adapters/*/manifest.json`.
    pub fn discover_adapter_manifests(&self) -> Vec<ModelRegistryManifest> {
        let mut manifests = Vec::new();
        let adapters_dir = self.repo_root.join("adapters");
        if let Ok(entries) = fs::read_dir(&adapters_dir) {
            let mut dirs: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| p.is_dir())
                .collect();
            dirs.sort();
            for dir in dirs {
                let mf = dir.join("manifest.json");
                if mf.is_file() {
                    if let Ok(parsed) = ModelRegistryManifest::load_from_file(&mf) {
                        manifests.push(parsed);
                    }
                }
            }
        }
        manifests
    }

    pub fn adapters_dir(&self) -> PathBuf {
        self.repo_root.join("adapters")
    }

    pub fn examples_dir(&self) -> PathBuf {
        self.repo_root.join("examples")
    }

    pub fn fixtures_dir(&self) -> PathBuf {
        self.repo_root.join("fixtures")
    }

    pub fn worker_project_dir(&self) -> PathBuf {
        self.repo_root.join("workers").join("python")
    }

    pub fn resolve_uv_binary(&self) -> Option<PathBuf> {
        silicokit_installer::resolve_uv_binary(None)
    }

    /// Resolves the best available isolated Python executable for scientific workers:
    /// 1. Provisioned isolated venv matching `workers/python/uv.lock` under `data_root/envs/`
    /// 2. Any existing provisioned venv under `data_root/envs/`
    /// 3. Repo development `.venv` under `workers/python/.venv`
    pub fn resolve_worker_python(&self) -> Option<PathBuf> {
        let worker_dir = self.worker_project_dir();
        let lock_file = worker_dir.join("uv.lock");
        let hash_source = if lock_file.is_file() {
            Some(lock_file)
        } else if worker_dir.join("pyproject.toml").is_file() {
            Some(worker_dir.join("pyproject.toml"))
        } else {
            None
        };

        if let Some(src) = hash_source {
            if let Ok(sha) = silicokit_installer::sha256_file(&src) {
                let short = &sha[..sha.len().min(16)];
                let candidate = self.data_root.join("envs").join(short).join("bin").join("python");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }

        if let Ok(entries) = fs::read_dir(self.data_root.join("envs")) {
            for entry in entries.flatten() {
                let candidate = entry.path().join("bin").join("python");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }

        let dev_venv = worker_dir.join(".venv").join("bin").join("python");
        if dev_venv.is_file() {
            return Some(dev_venv);
        }

        None
    }
}

/// Expands a leading `~` or `~/` to the user's home directory so paths passed from
/// the UI (e.g. `~/SilicoKitProjects/esm2-ubiquitin-insulin`) resolve reliably even when
/// `SilicoKit.app` is launched from Finder with cwd `/`.
pub fn expand_tilde_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from(trimmed));
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(trimmed)
}

fn detect_repo_root() -> PathBuf {
    if let Ok(env_root) = std::env::var("SILICOKIT_REPO_ROOT") {
        let p = PathBuf::from(env_root);
        if p.join("adapters").exists() {
            return p;
        }
    }
    // Packaged macOS .app bundle: Contents/MacOS/silicokit-desktop -> Contents/Resources/
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(macos_dir) = exe_path.parent() {
            if let Some(contents_dir) = macos_dir.parent() {
                let resources_dir = contents_dir.join("Resources");
                if resources_dir.join("adapters").is_dir() && resources_dir.join("schemas").is_dir() {
                    return resources_dir;
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors() {
            if anc.join("adapters").is_dir() && anc.join("schemas").is_dir() {
                return anc.to_path_buf();
            }
        }
    }
    // Compile-time fallback for dev builds (`apps/desktop/src-tauri` -> repo root).
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    for anc in manifest_dir.ancestors() {
        if anc.join("adapters").is_dir() {
            return anc.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}
