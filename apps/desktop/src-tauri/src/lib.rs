pub mod commands;
pub mod ipc_types;
pub mod menu;
pub mod state;

pub use state::AppState;

/// Canonical list of all 94 registered Tauri 2 IPC command names matching `apps/desktop/src/ipc/tauriClient.ts`.
pub const REGISTERED_IPC_COMMANDS: &[&str] = &[
    "system_preflight",
    "runtime_status",
    "settings_get",
    "settings_update",
    "settings_export_safe",
    "settings_import_safe",
    "offline_mode_set",
    "secret_store_set",
    "secret_store_delete",
    "secret_store_status",
    "secret_store_test",
    "models_list",
    "model_resolve_size",
    "model_install_start",
    "model_install_pause_or_cancel",
    "model_install_resume",
    "model_repair",
    "model_uninstall_preview",
    "model_uninstall_confirm",
    "project_list_recent",
    "project_create",
    "project_open",
    "project_open_example",
    "project_duplicate",
    "project_archive",
    "project_tree_list",
    "project_file_read",
    "project_file_write",
    "project_layout_save",
    "project_layout_load",
    "project_reindex",
    "dataset_search_public",
    "dataset_download_public",
    "dataset_import_local",
    "dataset_preview",
    "dataset_prepare",
    "dataset_export",
    "experiment_preflight",
    "experiment_run_start",
    "run_list",
    "run_get",
    "run_cancel",
    "run_fork_draft",
    "run_compare",
    "artifact_inspect",
    "report_generate",
    "validation_commit_blinded_split",
    "validation_evaluate",
    "assertion_upsert",
    "assertion_evaluate",
    "assertion_history",
    "evidence_graph_get",
    "coverage_search",
    "coverage_refresh_index",
    "coverage_create_draft",
    "sensitivity_preview",
    "sensitivity_run",
    "sensitivity_compare",
    "workflow_validate",
    "workflow_save",
    "workflow_run",
    "bundle_export",
    "bundle_inspect",
    "bundle_import",
    "literature_search",
    "citation_save",
    "citation_list",
    "agent_providers_discover",
    "agent_provider_list_models",
    "agent_session_create",
    "agent_session_send",
    "agent_session_interrupt",
    "approval_respond",
    "mcp_servers_list",
    "mcp_server_configure",
    "mcp_server_test",
    "plugins_list",
    "plugin_install_local",
    "skills_list",
    "terminal_spawn",
    "terminal_write",
    "terminal_resize",
    "terminal_kill",
    "notebook_kernel_start",
    "notebook_cell_execute",
    "notebook_kernel_interrupt",
    "notebook_kernel_shutdown",
    "computer_use_status",
    "computer_use_stop_all",
    "compute_targets_list",
    "compute_queue_status",
    "worker_unload_idle",
    "remote_worker_add",
    "remote_worker_test",
];

/// Extended Tauri 2 IPC commands registered alongside the 94 canonical `tauriClient.ts` commands
/// (native macOS window close, paged/persistent literature actions, and multi-session agent CRUD).
pub const EXTENDED_IPC_COMMANDS: &[&str] = &[
    "window_close_current",
    "literature_search_paged",
    "citation_delete",
    "citation_link",
    "citation_unlink",
    "citation_export",
    "literature_open_url",
    "agent_session_list",
    "agent_session_get_messages",
    "agent_session_rename",
    "agent_session_delete",
    "agent_session_update_config",
    "agent_workspace_context",
];

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    // Strict cold-start invariant: NEVER spawn Python workers, remote workers, PTYs,
    // notebook kernels, macOS TCC probes, or outbound network requests on startup.
    let app_state = AppState::new_default();

    tauri::Builder::default()
        .menu(menu::build_app_menu)
        .on_menu_event(menu::handle_menu_event)
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            // Native macOS Window & Menu Actions
            menu::window_close_current,
            // System & Settings
            commands::system_secrets::system_preflight,
            commands::system_secrets::runtime_status,
            commands::system_secrets::settings_get,
            commands::system_secrets::settings_update,
            commands::system_secrets::settings_export_safe,
            commands::system_secrets::settings_import_safe,
            commands::system_secrets::offline_mode_set,
            // Secrets (one-way write/delete/metadata status — ZERO plaintext IPC readback)
            commands::system_secrets::secret_store_set,
            commands::system_secrets::secret_store_delete,
            commands::system_secrets::secret_store_status,
            commands::system_secrets::secret_store_test,
            // Models & Installer (M01)
            commands::models::models_list,
            commands::models::model_resolve_size,
            commands::models::model_install_start,
            commands::models::model_install_pause_or_cancel,
            commands::models::model_install_resume,
            commands::models::model_repair,
            commands::models::model_uninstall_preview,
            commands::models::model_uninstall_confirm,
            // Projects & Workspace (M02)
            commands::projects::project_list_recent,
            commands::projects::project_create,
            commands::projects::project_open,
            commands::projects::project_open_example,
            commands::projects::project_duplicate,
            commands::projects::project_archive,
            commands::projects::project_tree_list,
            commands::projects::project_file_read,
            commands::projects::project_file_write,
            commands::projects::project_layout_save,
            commands::projects::project_layout_load,
            commands::projects::project_reindex,
            // Datasets (M04)
            commands::science::dataset_search_public,
            commands::science::dataset_download_public,
            commands::science::dataset_import_local,
            commands::science::dataset_preview,
            commands::science::dataset_prepare,
            commands::science::dataset_export,
            // Manual Experiments, Preflight & Runs (M03, M06)
            commands::science::experiment_preflight,
            commands::science::experiment_run_start,
            commands::science::run_list,
            commands::science::run_get,
            commands::science::run_cancel,
            commands::science::run_fork_draft,
            commands::science::run_compare,
            // Artifacts & Reports (M05)
            commands::science::artifact_inspect,
            commands::science::report_generate,
            // Blinded Validation & Assertions (M07, M08)
            commands::science::validation_commit_blinded_split,
            commands::science::validation_evaluate,
            commands::science::assertion_upsert,
            commands::science::assertion_evaluate,
            commands::science::assertion_history,
            commands::science::evidence_graph_get,
            // Coverage & Sensitivity (M09, M10)
            commands::science::coverage_search,
            commands::science::coverage_refresh_index,
            commands::science::coverage_create_draft,
            commands::science::sensitivity_preview,
            commands::science::sensitivity_run,
            commands::science::sensitivity_compare,
            // Workflows & Portable Bundles (M11)
            commands::science::workflow_validate,
            commands::science::workflow_save,
            commands::science::workflow_run,
            commands::science::bundle_export,
            commands::science::bundle_inspect,
            commands::science::bundle_import,
            // Literature (M14)
            commands::science::literature_search,
            commands::science::literature_search_paged,
            commands::science::citation_save,
            commands::science::citation_list,
            commands::science::citation_delete,
            commands::science::citation_link,
            commands::science::citation_unlink,
            commands::science::citation_export,
            commands::science::literature_open_url,
            // Optional Agent Harness (M12 — strictly separate from scientific models)
            commands::runtime::agent_providers_discover,
            commands::runtime::agent_provider_list_models,
            commands::runtime::agent_session_create,
            commands::runtime::agent_session_list,
            commands::runtime::agent_session_get_messages,
            commands::runtime::agent_session_rename,
            commands::runtime::agent_session_delete,
            commands::runtime::agent_session_update_config,
            commands::runtime::agent_workspace_context,
            commands::runtime::agent_session_send,
            commands::runtime::agent_session_interrupt,
            commands::runtime::approval_respond,
            // Extensions: MCP, Plugins, Skills (M13)
            commands::runtime::mcp_servers_list,
            commands::runtime::mcp_server_configure,
            commands::runtime::mcp_server_test,
            commands::runtime::plugins_list,
            commands::runtime::plugin_install_local,
            commands::runtime::skills_list,
            // Terminal & Notebooks (M13)
            commands::runtime::terminal_spawn,
            commands::runtime::terminal_write,
            commands::runtime::terminal_resize,
            commands::runtime::terminal_kill,
            commands::runtime::notebook_kernel_start,
            commands::runtime::notebook_cell_execute,
            commands::runtime::notebook_kernel_interrupt,
            commands::runtime::notebook_kernel_shutdown,
            // Opt-in Computer Use (M13 / ADR-015)
            commands::runtime::computer_use_status,
            commands::runtime::computer_use_stop_all,
            // Compute Queue & Remote Workers (M15)
            commands::runtime::compute_targets_list,
            commands::runtime::compute_queue_status,
            commands::runtime::worker_unload_idle,
            commands::runtime::remote_worker_add,
            commands::runtime::remote_worker_test,
        ])
        .run(tauri::generate_context!())
        .expect("error while running SilicoKit desktop application");
}
