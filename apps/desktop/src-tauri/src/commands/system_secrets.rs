use crate::ipc_types::{
    map_core_err, map_io_err, map_security_err, AppSettings, AppSettingsPatch, ExportResult,
    IpcResult, IpcSecretStatus, RuntimeDiagnostics, SecretTestResult,
};
use crate::state::AppState;
use chrono::Utc;
use silicokit_core::{atomic_write_bytes, sha256_bytes, ErrorCode, StructuredError, SCHEMA_VERSION};
use silicokit_installer::HardwarePreflight;
use silicokit_security::{SecretAccount, SecretPersistenceMode};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use tauri::State;

// ---------------------------------------------------------------------------
// Core testable service functions on `AppState`
// ---------------------------------------------------------------------------

pub fn system_preflight_impl(state: &AppState) -> IpcResult<HardwarePreflight> {
    let probe_path = state
        .settings
        .read()
        .map(|s| std::path::PathBuf::from(&s.models_cache_dir))
        .unwrap_or_else(|_| state.data_root.clone());
    Ok(HardwarePreflight::detect_for_path(
        &probe_path,
        None,
        state.is_offline(),
    ))
}

pub fn runtime_status_impl(state: &AppState) -> IpcResult<RuntimeDiagnostics> {
    let preflight = system_preflight_impl(state)?;
    let active_workers = state.job_queue.list_jobs().into_iter().filter(|j| {
        matches!(
            j.state,
            silicokit_workers::compute::QueueJobState::Running
        )
    }).count();
    Ok(RuntimeDiagnostics {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        schema_version: SCHEMA_VERSION,
        preflight,
        offline_mode: state.is_offline(),
        active_workers,
        keychain_available: cfg!(target_os = "macos"),
    })
}

pub fn settings_get_impl(state: &AppState) -> IpcResult<AppSettings> {
    state
        .settings
        .read()
        .map(|s| s.clone())
        .map_err(|_| StructuredError::new(ErrorCode::InternalError, "settings lock poisoned", false))
}

pub fn settings_update_impl(state: &AppState, patch: AppSettingsPatch) -> IpcResult<AppSettings> {
    let updated = {
        let mut guard = state.settings.write().map_err(|_| {
            StructuredError::new(ErrorCode::InternalError, "settings lock poisoned", false)
        })?;
        if let Some(theme) = patch.theme {
            guard.theme = theme;
        }
        if let Some(font_ui) = patch.font_ui {
            if !font_ui.trim().is_empty() {
                guard.font_ui = font_ui;
            }
        }
        if let Some(font_mono) = patch.font_mono {
            if !font_mono.trim().is_empty() {
                guard.font_mono = font_mono;
            }
        }
        if let Some(offline) = patch.offline_mode {
            guard.offline_mode = offline;
            state.offline_guard.set_offline(offline);
            state.policy.set_offline_mode(offline);
        }
        if let Some(p) = patch.projects_root_dir {
            if !p.trim().is_empty() {
                guard.projects_root_dir = p;
            }
        }
        if let Some(m) = patch.models_cache_dir {
            if !m.trim().is_empty() {
                guard.models_cache_dir = m;
            }
        }
        if let Some(max_jobs) = patch.max_concurrent_heavy_jobs {
            guard.max_concurrent_heavy_jobs = max_jobs.clamp(1, 8);
        }
        if let Some(idle_secs) = patch.idle_worker_unload_seconds {
            guard.idle_worker_unload_seconds = idle_secs.clamp(30, 86_400);
        }
        if let Some(opt_in) = patch.check_github_updates_opt_in {
            guard.check_github_updates_opt_in = opt_in;
        }
        if let Some(cu_enabled) = patch.computer_use_enabled {
            guard.computer_use_enabled = cu_enabled;
            if cu_enabled {
                state.computer_use_guard.enable();
            } else {
                state.computer_use_guard.trip_kill_switch();
            }
        }
        guard.clone()
    };

    let mut global = state.open_global_store()?;
    let val = serde_json::to_value(&updated)
        .map_err(|e| StructuredError::new(ErrorCode::InternalError, e.to_string(), false))?;
    global
        .set_setting("app.settings", &val)
        .map_err(map_core_err)?;
    Ok(updated)
}

pub fn settings_export_safe_impl(state: &AppState, dest_path: &str) -> IpcResult<ExportResult> {
    let settings = settings_get_impl(state)?;
    let pretty = serde_json::to_string_pretty(&settings)
        .map_err(|e| StructuredError::new(ErrorCode::InternalError, e.to_string(), false))?;

    // Hard secret leak gate before writing to disk.
    state
        .secrets
        .assert_no_secrets_in_text(&pretty)
        .map_err(map_security_err)?;

    let dest = Path::new(dest_path);
    let bytes = pretty.as_bytes();
    atomic_write_bytes(dest, bytes).map_err(map_core_err)?;
    Ok(ExportResult {
        output_path: dest.display().to_string(),
        sha256: sha256_bytes(bytes),
        byte_size: bytes.len() as u64,
    })
}

pub fn settings_import_safe_impl(state: &AppState, src_path: &str) -> IpcResult<AppSettings> {
    let raw = fs::read_to_string(src_path).map_err(map_io_err)?;
    state
        .secrets
        .assert_no_secrets_in_text(&raw)
        .map_err(map_security_err)?;

    let raw_val: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
        StructuredError::new(ErrorCode::ValidationError, format!("invalid settings JSON: {e}"), true)
    })?;
    if let Some(obj) = raw_val.as_object() {
        for key in obj.keys() {
            let lk = key.to_ascii_lowercase();
            if lk.contains("token")
                || lk.contains("secret")
                || lk.contains("api_key")
                || lk.contains("password")
            {
                return Err(StructuredError::new(
                    ErrorCode::ValidationError,
                    format!("Refused importing settings file containing secret key '{key}'."),
                    true,
                ));
            }
        }
    }

    let imported: AppSettings = serde_json::from_value(raw_val).map_err(|e| {
        StructuredError::new(ErrorCode::ValidationError, format!("invalid settings schema: {e}"), true)
    })?;
    settings_update_impl(
        state,
        AppSettingsPatch {
            theme: Some(imported.theme),
            font_ui: Some(imported.font_ui),
            font_mono: Some(imported.font_mono),
            offline_mode: Some(imported.offline_mode),
            projects_root_dir: Some(imported.projects_root_dir),
            models_cache_dir: Some(imported.models_cache_dir),
            max_concurrent_heavy_jobs: Some(imported.max_concurrent_heavy_jobs),
            idle_worker_unload_seconds: Some(imported.idle_worker_unload_seconds),
            check_github_updates_opt_in: Some(imported.check_github_updates_opt_in),
            computer_use_enabled: Some(imported.computer_use_enabled),
        },
    )
}

pub fn offline_mode_set_impl(state: &AppState, enabled: bool) -> IpcResult<bool> {
    let updated = settings_update_impl(
        state,
        AppSettingsPatch {
            offline_mode: Some(enabled),
            ..Default::default()
        },
    )?;
    Ok(updated.offline_mode)
}

pub fn secret_store_set_impl(
    state: &AppState,
    account: &str,
    value: &str,
    mode: SecretPersistenceMode,
) -> IpcResult<IpcSecretStatus> {
    if value.trim().is_empty() {
        return Err(StructuredError::new(
            ErrorCode::ValidationError,
            "Secret value cannot be empty; use delete to remove a credential.",
            true,
        ));
    }
    let st = state
        .secrets
        .set_secret(account, value, mode)
        .map_err(map_security_err)?;
    Ok(IpcSecretStatus {
        account: st.account,
        configured: st.configured,
        storage: st.storage,
        updated_at: Some(Utc::now()),
    })
}

pub fn secret_store_delete_impl(state: &AppState, account: &str) -> IpcResult<IpcSecretStatus> {
    let st = state
        .secrets
        .delete_secret(account)
        .map_err(map_security_err)?;
    Ok(IpcSecretStatus {
        account: st.account,
        configured: st.configured,
        storage: st.storage,
        updated_at: Some(Utc::now()),
    })
}

pub fn secret_store_status_impl(state: &AppState) -> IpcResult<BTreeMap<String, IpcSecretStatus>> {
    let mut accounts: Vec<String> = SecretAccount::builtin_accounts()
        .into_iter()
        .filter_map(|a| a.as_key().ok())
        .collect();
    if let Ok(mcp) = state.mcp_servers.read() {
        for id in mcp.keys() {
            accounts.push(format!("mcp:{id}"));
        }
    }
    let statuses = state
        .secrets
        .statuses_for_accounts(&accounts)
        .map_err(map_security_err)?;
    let mut out = BTreeMap::new();
    for (k, st) in statuses {
        out.insert(
            k,
            IpcSecretStatus {
                account: st.account,
                configured: st.configured,
                storage: st.storage,
                updated_at: None,
            },
        );
    }
    Ok(out)
}

pub fn secret_store_test_impl(state: &AppState, account: &str) -> IpcResult<SecretTestResult> {
    let st = state.secrets.status(account).map_err(map_security_err)?;
    if !st.configured {
        return Ok(SecretTestResult {
            account: account.to_string(),
            ok: false,
            message: format!("No credential configured for '{account}'."),
            checked_at: Utc::now(),
        });
    }
    if state.is_offline() {
        return Ok(SecretTestResult {
            account: account.to_string(),
            ok: false,
            message: "Offline Mode is active; remote credential validation is blocked. Credential is stored locally.".to_string(),
            checked_at: Utc::now(),
        });
    }
    // Verify the secret is readable internally without ever exposing plaintext.
    let readable = state.secrets.get_secret_internal(account).is_ok();
    Ok(SecretTestResult {
        account: account.to_string(),
        ok: readable,
        message: if readable {
            format!("Credential for '{account}' is configured in {:?} storage and readable by Rust core.", st.storage)
        } else {
            format!("Credential for '{account}' could not be read from secure storage.")
        },
        checked_at: Utc::now(),
    })
}

// ---------------------------------------------------------------------------
// Tauri 2 IPC Command Wrappers (`snake_case` args matching tauriClient.ts)
// ---------------------------------------------------------------------------

#[tauri::command(rename_all = "snake_case")]
pub fn system_preflight(state: State<'_, AppState>) -> IpcResult<HardwarePreflight> {
    system_preflight_impl(&state)
}

#[tauri::command(rename_all = "snake_case")]
pub fn runtime_status(state: State<'_, AppState>) -> IpcResult<RuntimeDiagnostics> {
    runtime_status_impl(&state)
}

#[tauri::command(rename_all = "snake_case")]
pub fn settings_get(state: State<'_, AppState>) -> IpcResult<AppSettings> {
    settings_get_impl(&state)
}

#[tauri::command(rename_all = "snake_case")]
pub fn settings_update(
    state: State<'_, AppState>,
    patch: AppSettingsPatch,
) -> IpcResult<AppSettings> {
    settings_update_impl(&state, patch)
}

#[tauri::command(rename_all = "snake_case")]
pub fn settings_export_safe(
    state: State<'_, AppState>,
    dest_path: String,
) -> IpcResult<ExportResult> {
    settings_export_safe_impl(&state, &dest_path)
}

#[tauri::command(rename_all = "snake_case")]
pub fn settings_import_safe(
    state: State<'_, AppState>,
    src_path: String,
) -> IpcResult<AppSettings> {
    settings_import_safe_impl(&state, &src_path)
}

#[tauri::command(rename_all = "snake_case")]
pub fn offline_mode_set(state: State<'_, AppState>, enabled: bool) -> IpcResult<bool> {
    offline_mode_set_impl(&state, enabled)
}

#[tauri::command(rename_all = "snake_case")]
pub fn secret_store_set(
    state: State<'_, AppState>,
    account: String,
    value: String,
    mode: SecretPersistenceMode,
) -> IpcResult<IpcSecretStatus> {
    secret_store_set_impl(&state, &account, &value, mode)
}

#[tauri::command(rename_all = "snake_case")]
pub fn secret_store_delete(
    state: State<'_, AppState>,
    account: String,
) -> IpcResult<IpcSecretStatus> {
    secret_store_delete_impl(&state, &account)
}

#[tauri::command(rename_all = "snake_case")]
pub fn secret_store_status(
    state: State<'_, AppState>,
) -> IpcResult<BTreeMap<String, IpcSecretStatus>> {
    secret_store_status_impl(&state)
}

#[tauri::command(rename_all = "snake_case")]
pub fn secret_store_test(
    state: State<'_, AppState>,
    account: String,
) -> IpcResult<SecretTestResult> {
    secret_store_test_impl(&state, &account)
}
