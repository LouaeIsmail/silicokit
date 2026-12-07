use crate::report::{write_report_files, ReportDocument, ReportFormat};
use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::{json, Value};
use silicokit_core::{
    default_global_data_dir, evaluate_assertion, export_project_bundle, import_project_bundle,
    inspect_bundle, parse_assertion_yaml, plan_sensitivity_matrix, run_preflight,
    validate_workflow_dag, AssertionRevision, BundleExportOptions, BundleImportOptions,
    CoverageIndex, CoverageQuery, EvaluationContext, GlobalStore, PreflightContext, ProjectStore,
    SensitivityMatrixSpec, WorkflowRevision, SCHEMA_VERSION,
};
use silicokit_installer::{
    CancellationToken, HardwarePreflight, HfHubResolver, ModelCasStore, ModelDownloader,
    ModelRegistryManifest,
};
use silicokit_security::{PolicyEngine, Redactor};
use silicokit_workers::mcp::{LocalProjectMcpBackend, McpServer, McpServerPolicy};
use silicokit_workers::remote::{
    DefaultRemoteWorkerHandler, MtlsRemoteServer, MtlsServerConfig, RemoteWorkerCapabilities,
};
use silicokit_workers::{
    FramingMode, ProjectScope, RpcMethod, SecretScrubber, WorkerHandle, WorkerSpawnConfig,
    RPC_PROTOCOL_VERSION,
};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Parser)]
#[command(
    name = "silicokit",
    version,
    about = "SilicoKit — local-first computational biology and scientific model workbench CLI"
)]
pub struct Cli {
    /// Emit machine-readable JSON output
    #[arg(long, global = true)]
    pub json: bool,

    /// Enforce offline mode kill-switch (blocks all network operations)
    #[arg(long, global = true)]
    pub offline: bool,

    /// Override SilicoKit global data directory (models CAS, global index, coverage catalog)
    #[arg(long, global = true)]
    pub data_dir: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ReportFormatArg {
    #[value(alias = "md")]
    Markdown,
    Html,
    Pdf,
    All,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Print runtime version, hardware preflight, and protocol schema metadata
    Info,
    /// Run live Apple Silicon hardware & disk preflight check
    Preflight {
        /// Optional path to check available disk space on
        #[arg(long)]
        path: Option<PathBuf>,
    },
    /// Model registry, resolution, installation, verification, and safe uninstall (M01)
    Models {
        #[command(subcommand)]
        action: ModelCommands,
    },
    /// Local project workspace management and dual-source reindexing (M02)
    Project {
        #[command(subcommand)]
        action: ProjectCommands,
    },
    /// Deterministic M06 scientific preflight linter
    Validate {
        /// Path to PreflightContext JSON file
        #[arg(long)]
        context: PathBuf,
        /// Return exit code 0 even when blocking errors are reported
        #[arg(long)]
        no_fail_on_error: bool,
    },
    /// Execute a validated scientific run via isolated Python worker JSON-RPC
    Run {
        /// Project root directory
        #[arg(long)]
        project: PathBuf,
        /// Scientific adapter ID (e.g., esm2-t6-8m-ur50d)
        #[arg(long)]
        adapter: String,
        /// Task ID declared by the adapter
        #[arg(long)]
        task: String,
        /// Path to JSON parameters file
        #[arg(long)]
        params: Option<PathBuf>,
        /// Isolated Python interpreter for worker RPC
        #[arg(long)]
        worker_python: PathBuf,
        /// Requested compute backend (e.g., pytorch_mps, pytorch_cpu)
        #[arg(long, default_value = "pytorch_cpu")]
        backend: String,
    },
    /// Run independent evaluation & matched baselines via Python worker RPC (M07)
    #[command(alias = "evaluate")]
    Eval {
        /// Project root directory
        #[arg(long)]
        project: PathBuf,
        /// Evaluation configuration JSON file
        #[arg(long)]
        config: PathBuf,
        /// Isolated Python interpreter for worker RPC
        #[arg(long)]
        worker_python: PathBuf,
    },
    /// Evaluate a typed scientific assertion YAML/JSON against persisted project metrics (M08)
    Assert {
        /// Project root directory
        #[arg(long)]
        project: PathBuf,
        /// Path to AssertionRevision YAML or JSON file
        #[arg(long)]
        spec: PathBuf,
        /// Optional run ID filter
        #[arg(long)]
        run_id: Option<String>,
    },
    /// Local cached perturbation coverage explorer (M09)
    Coverage {
        #[command(subcommand)]
        action: CoverageCommands,
    },
    /// Scientific sensitivity matrix planner (M10)
    Sensitivity {
        #[command(subcommand)]
        action: SensitivityCommands,
    },
    /// Typed workflow DAG validation (M11)
    Workflow {
        #[command(subcommand)]
        action: WorkflowCommands,
    },
    /// Portable secret-free project bundle export/inspect/import (M11)
    Bundle {
        #[command(subcommand)]
        action: BundleCommands,
    },
    /// Offline scientific report generator (Markdown, HTML, pure-Rust PDF) (M05)
    Report {
        #[command(subcommand)]
        action: ReportCommands,
    },
    /// Local scoped MCP server (`silicokit mcp serve`) (M13)
    Mcp {
        #[command(subcommand)]
        action: McpCommands,
    },
    /// Authenticated mutual-TLS remote compute worker (`silicokit worker serve`) (M15)
    Worker {
        #[command(subcommand)]
        action: WorkerCommands,
    },
}

#[derive(Debug, Subcommand)]
pub enum ModelCommands {
    /// List discovered adapter manifests and locally installed revisions
    List {
        /// Directory containing adapter subdirectories with manifest.json
        #[arg(long, default_value = "adapters")]
        adapters_dir: PathBuf,
    },
    /// Resolve immutable upstream commit SHA and truthful download bytes (never hardcoded)
    Resolve {
        /// Path to adapter manifest.json
        manifest: PathBuf,
        /// Variant ID declared in manifest
        #[arg(long, default_value = "default")]
        variant: String,
        /// Optional asset paths or decoder names to include
        #[arg(long = "optional")]
        optional_assets: Vec<String>,
        /// Optional HF Hub base URL override
        #[arg(long)]
        hf_base_url: Option<String>,
    },
    /// Download, verify SHA-256, and stage a model revision into CAS
    Install {
        /// Path to adapter manifest.json
        manifest: PathBuf,
        /// Variant ID declared in manifest
        #[arg(long, default_value = "default")]
        variant: String,
        /// Explicit acceptance of upstream model license/terms
        #[arg(long)]
        accept_license: bool,
        /// Optional asset paths or decoder names to include
        #[arg(long = "optional")]
        optional_assets: Vec<String>,
        /// Optional HF Hub base URL override
        #[arg(long)]
        hf_base_url: Option<String>,
    },
    /// Re-verify SHA-256 digests of all CAS blobs for an installed revision
    Verify {
        /// Installed revision ID (`adapter:variant:sha12`)
        revision_id: String,
    },
    /// Preview or execute refcounted uninstall preserving shared blobs and run references
    Uninstall {
        /// Installed revision ID
        revision_id: String,
        /// Preview reclaimable vs shared bytes without deleting
        #[arg(long)]
        dry_run: bool,
        /// Force removal even if referenced by existing runs
        #[arg(long)]
        force: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ProjectCommands {
    /// Create a new local SilicoKit project workspace
    #[command(alias = "init")]
    Create {
        /// Target project directory
        path: PathBuf,
        /// Human-readable project name
        #[arg(long)]
        name: String,
        /// Optional project description
        #[arg(long, default_value = "")]
        description: String,
        /// Optional searchable tags
        #[arg(long = "tag")]
        tags: Vec<String>,
    },
    /// Open an existing project workspace and display summary metadata
    #[command(alias = "status")]
    Open {
        /// Project directory
        path: PathBuf,
    },
    /// List recent projects from the global index
    List {
        /// Include archived projects
        #[arg(long)]
        include_archived: bool,
    },
    /// Rebuild project.sqlite from recoverable .silicokit/records/ JSON files
    Reindex {
        /// Project directory
        #[arg(long)]
        project: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
pub enum CoverageCommands {
    /// Search local cached perturbation coverage catalog (returns non-novelty disclaimer)
    Search {
        /// Path to coverage SQLite DB (defaults to <data_dir>/coverage.sqlite)
        #[arg(long)]
        db: Option<PathBuf>,
        #[arg(long)]
        cell_context: Option<String>,
        #[arg(long)]
        perturbation: Option<String>,
        #[arg(long)]
        assay: Option<String>,
        #[arg(long)]
        organism: Option<String>,
        #[arg(long)]
        query: Option<String>,
        #[arg(long)]
        limit: Option<usize>,
    },
}

#[derive(Debug, Subcommand)]
pub enum SensitivityCommands {
    /// Plan a bounded Cartesian sensitivity matrix with preflight & cache-reuse analysis
    Plan {
        /// Path to SensitivityMatrixSpec JSON file
        #[arg(long)]
        spec: PathBuf,
        /// Optional project directory to match existing completed cached runs
        #[arg(long)]
        project: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub enum WorkflowCommands {
    /// Validate a typed WorkflowRevision DAG (semantic ports + cycle rejection)
    Validate {
        /// Path to WorkflowRevision JSON file
        #[arg(long)]
        spec: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
pub enum BundleCommands {
    /// Export a secret-free portable `.silicokit-bundle.tar.gz` archive
    Export {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        output: PathBuf,
        /// Include dataset blobs only when dataset.redistribution_allowed is true
        #[arg(long)]
        include_licensed_data: bool,
    },
    /// Inspect a portable bundle and verify all SHA-256 checksums without mounting
    Inspect { archive: PathBuf },
    /// Safely import a portable bundle into a fresh workspace directory
    Import {
        archive: PathBuf,
        #[arg(long)]
        dest: PathBuf,
        /// Explicit user trust confirmation before extracting and indexing
        #[arg(long)]
        trust_approved: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ReportCommands {
    /// Render Markdown, self-contained HTML, and/or pure-Rust PDF from a ReportDocument JSON
    Render {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        output_dir: PathBuf,
        #[arg(long, default_value = "silicokit-report")]
        stem: String,
        #[arg(long, value_enum, default_value = "all")]
        format: ReportFormatArg,
    },
}

#[derive(Debug, Subcommand)]
pub enum McpCommands {
    /// Start the local project-scoped MCP server over stdio (read-only by default)
    Serve {
        /// Project root directory (strictly jailed)
        #[arg(long)]
        project: PathBuf,
        /// Allow mutating draft/export tools
        #[arg(long)]
        allow_write: bool,
        /// Allow compute run/cancel tools
        #[arg(long)]
        allow_compute: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum WorkerCommands {
    /// Start an authenticated mutual-TLS remote compute worker (zero unauthenticated bind)
    Serve {
        /// Socket address to bind (e.g. 127.0.0.1:9443)
        #[arg(long, default_value = "127.0.0.1:9443")]
        bind: SocketAddr,
        /// Required explicit opt-in to bind non-loopback interfaces
        #[arg(long)]
        allow_non_loopback: bool,
        /// Path to client CA PEM certificate for mTLS verification
        #[arg(long)]
        ca_cert: PathBuf,
        /// Path to server TLS certificate PEM
        #[arg(long)]
        server_cert: PathBuf,
        /// Path to server TLS private key PEM
        #[arg(long)]
        server_key: PathBuf,
        /// Remote workspace jail directory
        #[arg(long)]
        workspace: PathBuf,
    },
}

#[derive(Debug, Serialize)]
struct InfoReport {
    name: &'static str,
    version: &'static str,
    schema_version: u32,
    rpc_protocol_version: &'static str,
    offline_mode: bool,
    preflight: HardwarePreflight,
}

fn resolve_data_dir(cli: &Cli) -> PathBuf {
    cli.data_dir
        .clone()
        .unwrap_or_else(default_global_data_dir)
}

fn print_output<T: Serialize>(json_mode: bool, value: &T, human_line: impl FnOnce() -> String) -> Result<()> {
    if json_mode {
        println!("{}", serde_json::to_string_pretty(value)?);
    } else {
        println!("{}", human_line());
    }
    Ok(())
}

pub async fn run_cli(cli: Cli) -> Result<()> {
    let data_dir = resolve_data_dir(&cli);
    let redactor = Arc::new(Redactor::default());
    let policy = PolicyEngine::new(redactor);
    policy.set_offline_mode(cli.offline);

    match &cli.command {
        Commands::Info => {
            let preflight = HardwarePreflight::detect_for_path(&data_dir, None, cli.offline);
            let report = InfoReport {
                name: "SilicoKit",
                version: env!("CARGO_PKG_VERSION"),
                schema_version: SCHEMA_VERSION,
                rpc_protocol_version: RPC_PROTOCOL_VERSION,
                offline_mode: cli.offline,
                preflight,
            };
            print_output(cli.json, &report, || {
                format!(
                    "SilicoKit {} (schema v{}, rpc v{}, {}/{}, offline={})",
                    report.version,
                    report.schema_version,
                    report.rpc_protocol_version,
                    report.preflight.os,
                    report.preflight.arch,
                    report.offline_mode
                )
            })?;
        }

        Commands::Preflight { path } => {
            let probe = path.as_deref().unwrap_or(data_dir.as_path());
            let preflight = HardwarePreflight::detect_for_path(probe, None, cli.offline);
            print_output(cli.json, &preflight, || {
                format!(
                    "Host: {} {} ({}) | CPU: {} | RAM: {} B | Disk avail: {} B | MPS: {} | uv: {}",
                    preflight.os,
                    preflight.os_version.as_deref().unwrap_or("?"),
                    preflight.arch,
                    preflight.cpu_brand.as_deref().unwrap_or("unknown"),
                    preflight
                        .unified_memory_bytes
                        .map(|b| b.to_string())
                        .unwrap_or_else(|| "unknown".into()),
                    preflight
                        .available_disk_bytes
                        .map(|b| b.to_string())
                        .unwrap_or_else(|| "unknown".into()),
                    preflight.mps_capable,
                    preflight.uv_version.as_deref().unwrap_or("not found")
                )
            })?;
        }

        Commands::Models { action } => {
            handle_models(action, &data_dir, &policy, cli.json).await?;
        }

        Commands::Project { action } => {
            handle_project(action, &data_dir, cli.json)?;
        }

        Commands::Validate {
            context,
            no_fail_on_error,
        } => {
            let raw = fs::read_to_string(context)
                .with_context(|| format!("reading preflight context {}", context.display()))?;
            let ctx: PreflightContext = serde_json::from_str(&raw)?;
            let report = run_preflight(&ctx);
            print_output(cli.json, &report, || {
                format!(
                    "Preflight can_execute={} (errors={}, warnings={}, unknown={})",
                    report.can_execute, report.error_count, report.warning_count, report.unknown_count
                )
            })?;
            if !report.can_execute && !no_fail_on_error {
                bail!(
                    "Deterministic M06 preflight blocked execution with {} error(s) and {} unacknowledged warning(s).",
                    report.error_count,
                    report.unacknowledged_warning_ids.len()
                );
            }
        }

        Commands::Run {
            project,
            adapter,
            task,
            params,
            worker_python,
            backend,
        } => {
            let store = ProjectStore::open(project)?;
            let params_val: Value = match params {
                Some(p) => serde_json::from_str(&fs::read_to_string(p)?)?,
                None => json!({}),
            };
            let output_dir = store.root_path().join("outputs").join("cli-runs");
            fs::create_dir_all(&output_dir)?;

            let mut cfg = WorkerSpawnConfig::new(
                worker_python,
                vec!["-m".into(), "silicokit_worker.protocol".into()],
                store.root_path(),
            );
            cfg.framing = FramingMode::Ndjson;
            cfg.offline_mode = cli.offline;
            let handle = WorkerHandle::spawn(cfg)
                .await
                .context("spawning isolated Python worker")?;

            let scope = ProjectScope {
                project_id: store.project_id().to_string(),
                project_root: store.root_path().to_path_buf(),
                offline_mode: cli.offline,
            };
            let _handshake = handle
                .call_raw(
                    RpcMethod::Handshake,
                    Some(scope.clone()),
                    json!({ "client_version": env!("CARGO_PKG_VERSION") }),
                    None,
                    None,
                )
                .await?;
            let run_result = handle
                .call_raw(
                    RpcMethod::Run,
                    Some(scope),
                    json!({
                        "adapter_id": adapter,
                        "task_id": task,
                        "params": params_val,
                        "backend": backend,
                        "output_dir": output_dir.display().to_string()
                    }),
                    None,
                    None,
                )
                .await?;
            let _ = handle.shutdown().await;
            print_output(cli.json, &run_result, || {
                format!("Worker run response: {}", run_result)
            })?;
        }

        Commands::Eval {
            project,
            config,
            worker_python,
        } => {
            let store = ProjectStore::open(project)?;
            let eval_cfg: Value = serde_json::from_str(&fs::read_to_string(config)?)?;
            let mut cfg = WorkerSpawnConfig::new(
                worker_python,
                vec!["-m".into(), "silicokit_worker.protocol".into()],
                store.root_path(),
            );
            cfg.framing = FramingMode::Ndjson;
            cfg.offline_mode = cli.offline;
            let handle = WorkerHandle::spawn(cfg)
                .await
                .context("spawning isolated Python worker for evaluation")?;

            let scope = ProjectScope {
                project_id: store.project_id().to_string(),
                project_root: store.root_path().to_path_buf(),
                offline_mode: cli.offline,
            };
            let _ = handle
                .call_raw(RpcMethod::Handshake, Some(scope.clone()), json!({}), None, None)
                .await?;
            let eval_result = handle
                .call_raw(RpcMethod::Evaluate, Some(scope), eval_cfg, None, None)
                .await?;
            let _ = handle.shutdown().await;
            print_output(cli.json, &eval_result, || {
                format!("Evaluation result: {}", eval_result)
            })?;
        }

        Commands::Assert {
            project,
            spec,
            run_id,
        } => {
            let mut store = ProjectStore::open(project)?;
            let raw = fs::read_to_string(spec)?;
            let rev: AssertionRevision = if spec
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("yaml") || e.eq_ignore_ascii_case("yml"))
                .unwrap_or(false)
            {
                parse_assertion_yaml(&raw)?
            } else {
                serde_json::from_str(&raw)?
            };
            let metrics = match run_id {
                Some(rid) => store.list_metrics_for_run(rid)?,
                None => store.list_all_metrics()?,
            };
            let ctx = EvaluationContext::from_records(
                run_id.clone(),
                &metrics,
                &metrics,
                BTreeMap::new(),
            );
            let evaluation = evaluate_assertion(&rev, &ctx);
            let _ = store.insert_assertion_revision(&rev);
            store.insert_assertion_evaluation(&evaluation)?;
            print_output(cli.json, &evaluation, || {
                format!(
                    "Assertion {} -> {:?} (caveats: {})",
                    rev.assertion_id,
                    evaluation.status,
                    evaluation.caveats.len()
                )
            })?;
        }

        Commands::Coverage { action } => match action {
            CoverageCommands::Search {
                db,
                cell_context,
                perturbation,
                assay,
                organism,
                query,
                limit,
            } => {
                let db_path = db
                    .clone()
                    .unwrap_or_else(|| data_dir.join("coverage.sqlite"));
                let index = CoverageIndex::open(&db_path)?;
                let q = CoverageQuery {
                    cell_context: cell_context.clone(),
                    perturbation: perturbation.clone(),
                    assay: assay.clone(),
                    organism: organism.clone(),
                    free_text: query.clone(),
                    limit: *limit,
                    ..Default::default()
                };
                let res = index.search(&q)?;
                print_output(cli.json, &res, || {
                    format!(
                        "Coverage status={:?} | hits={} | indexed={}\nNote: {}",
                        res.overall_status,
                        res.hits.len(),
                        res.total_indexed_entries,
                        res.disclaimer
                    )
                })?;
            }
        },

        Commands::Sensitivity { action } => match action {
            SensitivityCommands::Plan { spec, project } => {
                let raw = fs::read_to_string(spec)?;
                let matrix_spec: SensitivityMatrixSpec = serde_json::from_str(&raw)?;
                let mut cache_runs = HashMap::new();
                if let Some(proj_dir) = project {
                    let store = ProjectStore::open(proj_dir)?;
                    for run in store.list_runs()? {
                        if run.status == silicokit_core::RunStatus::Completed {
                            cache_runs.insert(run.cache_key, run.id);
                        }
                    }
                }
                let plan = plan_sensitivity_matrix(&matrix_spec, &cache_runs)?;
                print_output(cli.json, &plan, || {
                    format!(
                        "Sensitivity plan: {} branch(es) (cache_hits={}, blocked={})",
                        plan.total_branches, plan.cached_reuse_branches, plan.blocked_branches
                    )
                })?;
            }
        },

        Commands::Workflow { action } => match action {
            WorkflowCommands::Validate { spec } => {
                let raw = fs::read_to_string(spec)?;
                let rev: WorkflowRevision = serde_json::from_str(&raw)?;
                let report = validate_workflow_dag(&rev)?;
                print_output(cli.json, &report, || {
                    format!(
                        "Workflow valid={} | order={:?} | issues={}",
                        report.valid,
                        report.topological_order,
                        report.issues.len()
                    )
                })?;
                if !report.valid {
                    bail!(
                        "Workflow DAG validation failed with {} issue(s).",
                        report.issues.len()
                    );
                }
            }
        },

        Commands::Bundle { action } => match action {
            BundleCommands::Export {
                project,
                output,
                include_licensed_data,
            } => {
                let store = ProjectStore::open(project)?;
                let opts = BundleExportOptions {
                    include_licensed_data: *include_licensed_data,
                    ..Default::default()
                };
                let res = export_project_bundle(&store, output, &opts)?;
                print_output(cli.json, &res, || {
                    format!(
                        "Exported bundle: {} ({} bytes, sha256={})",
                        res.archive_path.display(),
                        res.archive_bytes,
                        res.archive_sha256
                    )
                })?;
            }
            BundleCommands::Inspect { archive } => {
                let report = inspect_bundle(archive, Default::default())?;
                print_output(cli.json, &report, || {
                    format!(
                        "Bundle {} | checksums_valid={} | verified_files={} | warnings={}",
                        archive.display(),
                        report.checksums_valid,
                        report.verified_file_count,
                        report.warnings.len()
                    )
                })?;
            }
            BundleCommands::Import {
                archive,
                dest,
                trust_approved,
            } => {
                let opts = BundleImportOptions {
                    trust_approved: *trust_approved,
                    ..Default::default()
                };
                let res = import_project_bundle(archive, dest, &opts)?;
                print_output(cli.json, &res, || {
                    format!(
                        "Imported project '{}' into {} ({} verified files)",
                        res.project.name,
                        dest.display(),
                        res.verified_files
                    )
                })?;
            }
        },

        Commands::Report { action } => match action {
            ReportCommands::Render {
                input,
                output_dir,
                stem,
                format,
            } => {
                let raw = fs::read_to_string(input)?;
                let doc: ReportDocument = serde_json::from_str(&raw)?;
                let formats = match format {
                    ReportFormatArg::Markdown => vec![ReportFormat::Markdown],
                    ReportFormatArg::Html => vec![ReportFormat::Html],
                    ReportFormatArg::Pdf => vec![ReportFormat::Pdf],
                    ReportFormatArg::All => {
                        vec![ReportFormat::Markdown, ReportFormat::Html, ReportFormat::Pdf]
                    }
                };
                let generated = write_report_files(&doc, output_dir, stem, &formats)?;
                print_output(cli.json, &generated, || {
                    generated
                        .iter()
                        .map(|item| {
                            format!(
                                "Wrote {:?}: {} ({} bytes, sha256={})",
                                item.format,
                                item.path.display(),
                                item.byte_size,
                                item.sha256
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })?;
            }
        },

        Commands::Mcp { action } => match action {
            McpCommands::Serve {
                project,
                allow_write,
                allow_compute,
            } => {
                let canonical_root = project
                    .canonicalize()
                    .with_context(|| format!("project root not found: {}", project.display()))?;
                let mcp_policy = McpServerPolicy {
                    project_root: canonical_root,
                    allow_write: *allow_write,
                    allow_compute: *allow_compute,
                    offline_mode: cli.offline,
                };
                let server = McpServer::new(
                    mcp_policy,
                    Arc::new(LocalProjectMcpBackend::new()),
                    SecretScrubber::default(),
                );
                let stdin = tokio::io::BufReader::new(tokio::io::stdin());
                let stdout = tokio::io::stdout();
                server.serve_streams(stdin, stdout).await?;
            }
        },

        Commands::Worker { action } => match action {
            WorkerCommands::Serve {
                bind,
                allow_non_loopback,
                ca_cert,
                server_cert,
                server_key,
                workspace,
            } => {
                let ca_cert_pem = fs::read(ca_cert)?;
                let server_cert_pem = fs::read(server_cert)?;
                let server_key_pem = fs::read(server_key)?;
                let preflight = HardwarePreflight::detect_for_path(workspace, None, cli.offline);
                let caps = RemoteWorkerCapabilities {
                    protocol_version: RPC_PROTOCOL_VERSION.to_string(),
                    schema_version: SCHEMA_VERSION,
                    worker_version: env!("CARGO_PKG_VERSION").to_string(),
                    platform: format!("{}-{}", preflight.os, preflight.arch),
                    gpu_label: preflight.cpu_brand,
                    vram_bytes: preflight.unified_memory_bytes,
                    workspace_jail_path: workspace.display().to_string(),
                    adapters: Vec::new(),
                    model_revision_shas: HashMap::new(),
                    env_lock_shas: HashMap::new(),
                };
                let cfg = MtlsServerConfig {
                    bind_addr: *bind,
                    allow_non_loopback_bind: *allow_non_loopback,
                    ca_cert_pem,
                    server_cert_pem,
                    server_key_pem,
                };
                let server = MtlsRemoteServer::start(
                    cfg,
                    Arc::new(DefaultRemoteWorkerHandler::new(caps)),
                    SecretScrubber::default(),
                )
                .await?;
                eprintln!(
                    "SilicoKit mTLS remote worker listening on {} (Ctrl+C to stop)",
                    server.local_addr()
                );
                tokio::signal::ctrl_c().await?;
                server.shutdown().await;
            }
        },
    }

    Ok(())
}

async fn handle_models(
    action: &ModelCommands,
    data_dir: &Path,
    policy: &PolicyEngine,
    json_mode: bool,
) -> Result<()> {
    let cas = ModelCasStore::new(data_dir)?;
    match action {
        ModelCommands::List { adapters_dir } => {
            let mut manifests = Vec::new();
            if adapters_dir.is_dir() {
                for entry in fs::read_dir(adapters_dir)? {
                    let entry = entry?;
                    let manifest_path = entry.path().join("manifest.json");
                    if manifest_path.is_file() {
                        if let Ok(m) = ModelRegistryManifest::load_from_file(&manifest_path) {
                            manifests.push(m);
                        }
                    }
                }
            }
            let ledger = cas.load_ledger()?;
            let payload = json!({
                "catalog_manifests": manifests,
                "installed_revisions": ledger.revisions,
            });
            print_output(json_mode, &payload, || {
                format!(
                    "Catalog manifests: {} | Installed revisions: {}",
                    manifests.len(),
                    ledger.revisions.len()
                )
            })?;
        }
        ModelCommands::Resolve {
            manifest,
            variant,
            optional_assets,
            hf_base_url,
        } => {
            let m = ModelRegistryManifest::load_from_file(manifest)?;
            let resolver = match hf_base_url {
                Some(url) => HfHubResolver::with_base_url(url)?,
                None => HfHubResolver::new()?,
            };
            let plan = resolver
                .resolve_install_plan(
                    &m,
                    variant,
                    optional_assets,
                    &cas.existing_sha256_set(),
                    &BTreeMap::new(),
                    cas.root(),
                    None,
                    None,
                    Some(policy),
                )
                .await?;
            print_output(json_mode, &plan, || {
                format!(
                    "{} ({}) -> {} [sha={}]",
                    m.display_name,
                    variant,
                    plan.quote.action_label(),
                    plan.pinned_commit_sha
                )
            })?;
        }
        ModelCommands::Install {
            manifest,
            variant,
            accept_license,
            optional_assets,
            hf_base_url,
        } => {
            let m = ModelRegistryManifest::load_from_file(manifest)?;
            let resolver = match hf_base_url {
                Some(url) => HfHubResolver::with_base_url(url)?,
                None => HfHubResolver::new()?,
            };
            let plan = resolver
                .resolve_install_plan(
                    &m,
                    variant,
                    optional_assets,
                    &cas.existing_sha256_set(),
                    &BTreeMap::new(),
                    cas.root(),
                    None,
                    None,
                    Some(policy),
                )
                .await?;
            let downloader = ModelDownloader::new()?;
            let installed = downloader
                .download_plan(
                    &plan,
                    &cas,
                    *accept_license,
                    None,
                    Some(policy),
                    &CancellationToken::new(),
                    |_ev| {},
                )
                .await?;
            print_output(json_mode, &installed, || {
                format!(
                    "Downloaded {} ({} files; state={:?}; run smoke test before Ready)",
                    installed.revision_id,
                    installed.files.len(),
                    installed.install_state
                )
            })?;
        }
        ModelCommands::Verify { revision_id } => {
            let report = cas.verify_revision(revision_id)?;
            print_output(json_mode, &report, || {
                format!(
                    "Revision {} healthy={} (verified={}, missing={}, corrupted={})",
                    report.revision_id,
                    report.healthy,
                    report.verified_files,
                    report.missing_files.len(),
                    report.corrupted_files.len()
                )
            })?;
            if !report.healthy {
                bail!("Revision '{}' failed integrity verification.", revision_id);
            }
        }
        ModelCommands::Uninstall {
            revision_id,
            dry_run,
            force,
        } => {
            if *dry_run {
                let impact = cas.uninstall_preview(revision_id)?;
                print_output(json_mode, &impact, || {
                    format!(
                        "Uninstall preview {}: reclaimable={} B, shared_preserved={} B, blocked_by_runs={}",
                        impact.revision_id,
                        impact.reclaimable_bytes,
                        impact.shared_preserved_bytes,
                        impact.blocked_by_runs
                    )
                })?;
            } else {
                let reclaimed = cas.uninstall_revision(revision_id, *force)?;
                let payload = json!({
                    "revision_id": revision_id,
                    "reclaimed_bytes": reclaimed,
                });
                print_output(json_mode, &payload, || {
                    format!("Uninstalled {} (reclaimed {} bytes)", revision_id, reclaimed)
                })?;
            }
        }
    }
    Ok(())
}

fn handle_project(action: &ProjectCommands, data_dir: &Path, json_mode: bool) -> Result<()> {
    let mut global = GlobalStore::open(data_dir)?;
    match action {
        ProjectCommands::Create {
            path,
            name,
            description,
            tags,
        } => {
            let store = ProjectStore::create(path, name, description, tags.clone())?;
            let project = store.get_project()?;
            global.record_recent_project(&project)?;
            print_output(json_mode, &project, || {
                format!("Created project '{}' ({}) at {}", project.name, project.id, project.root_path)
            })?;
        }
        ProjectCommands::Open { path } => {
            let store = ProjectStore::open(path)?;
            let project = store.get_project()?;
            global.record_recent_project(&project)?;
            let summary = json!({
                "project": project,
                "datasets": store.list_datasets()?.len(),
                "runs": store.list_runs()?.len(),
                "metrics": store.list_all_metrics()?.len(),
                "assertions": store.list_all_assertion_revisions()?.len(),
            });
            print_output(json_mode, &summary, || {
                format!(
                    "Project '{}' ({}) | datasets={} runs={} metrics={} assertions={}",
                    summary["project"]["name"].as_str().unwrap_or(""),
                    summary["project"]["id"].as_str().unwrap_or(""),
                    summary["datasets"],
                    summary["runs"],
                    summary["metrics"],
                    summary["assertions"]
                )
            })?;
        }
        ProjectCommands::List { include_archived } => {
            let recent = global.list_recent_projects(*include_archived)?;
            print_output(json_mode, &recent, || {
                if recent.is_empty() {
                    "No recent projects recorded.".to_string()
                } else {
                    recent
                        .iter()
                        .map(|r| format!("{} ({}) — {}", r.name, r.project_id, r.root_path))
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            })?;
        }
        ProjectCommands::Reindex { project } => {
            let mut store = ProjectStore::open(project)?;
            let report = store.reindex_from_records()?;
            print_output(json_mode, &report, || {
                format!(
                    "Reindexed project {}: total_records={} ({:?})",
                    report.project_id, report.total_records, report.counts_by_table
                )
            })?;
        }
    }
    Ok(())
}
