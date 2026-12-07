use crate::ipc_types::{
    map_core_err, map_io_err, CreateProjectRequest, FileContent, FileMeta, IpcReindexReport,
    IpcResult, ProjectSummary, ProjectTreeNode, SavedProjectLayout,
};
use crate::state::{expand_tilde_path, AppState};
use chrono::Utc;
use silicokit_core::{
    atomic_write_bytes, resolve_contained_path, sha256_bytes, slugify, ErrorCode, Project,
    ProjectStore, StructuredError, UiLayoutState,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use tauri::State;

pub fn project_list_recent_impl(state: &AppState) -> IpcResult<Vec<ProjectSummary>> {
    let global = state.open_global_store()?;
    let entries = global
        .list_recent_projects(true)
        .map_err(map_core_err)?;
    Ok(entries
        .into_iter()
        .map(|e| ProjectSummary {
            id: e.project_id,
            slug: slugify(&e.name),
            name: e.name,
            root_path: e.root_path,
            tags: e.tags,
            updated_at: e.last_opened_at,
            archived: e.archived_at.is_some(),
        })
        .collect())
}

pub fn project_create_impl(state: &AppState, req: CreateProjectRequest) -> IpcResult<Project> {
    let root = expand_tilde_path(&req.root_path);
    let store = ProjectStore::create(
        &root,
        req.name,
        req.description.unwrap_or_default(),
        req.tags.unwrap_or_default(),
    )
    .map_err(map_core_err)?;
    let proj = store.get_project().map_err(map_core_err)?;
    state.register_open_project(&proj.id, store.root_path().to_path_buf());
    let mut global = state.open_global_store()?;
    global
        .record_recent_project(&proj)
        .map_err(map_core_err)?;
    Ok(proj)
}

pub fn project_open_impl(state: &AppState, path: &str) -> IpcResult<Project> {
    let resolved = expand_tilde_path(path);
    let store = ProjectStore::open(&resolved).map_err(map_core_err)?;
    let proj = store.get_project().map_err(map_core_err)?;
    state.register_open_project(&proj.id, store.root_path().to_path_buf());
    let mut global = state.open_global_store()?;
    global
        .record_recent_project(&proj)
        .map_err(map_core_err)?;
    Ok(proj)
}

pub fn project_open_example_impl(
    state: &AppState,
    example_id: &str,
    dest_dir: &str,
) -> IpcResult<Project> {
    let examples_root = state.examples_dir();
    let example_src = resolve_contained_path(&examples_root, Path::new(example_id))
        .map_err(map_core_err)?;
    if !example_src.is_dir() {
        return Err(StructuredError::new(
            ErrorCode::NotFound,
            format!("Example project '{example_id}' not found under examples/."),
            true,
        ));
    }

    let dest = expand_tilde_path(dest_dir);
    let mut store = if dest.join("project.silicokit.json").is_file()
        && dest.join(".silicokit").join("project.sqlite").is_file()
    {
        ProjectStore::open(&dest).map_err(map_core_err)?
    } else {
        let display_name = fs::read_to_string(example_src.join("project.silicokit.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(|s| s.to_string()))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| example_id.to_string());
        ProjectStore::create(
            &dest,
            display_name,
            format!("Reference example copied from examples/{example_id}"),
            vec!["example".into(), example_id.to_string()],
        )
        .map_err(map_core_err)?
    };

    // Copy non-symlink example reference files cleanly into the new project workspace.
    copy_example_files(&example_src, store.root_path()).map_err(map_io_err)?;
    let _ = store.reindex_from_records();

    let proj = store.get_project().map_err(map_core_err)?;
    state.register_open_project(&proj.id, store.root_path().to_path_buf());
    let mut global = state.open_global_store()?;
    global
        .record_recent_project(&proj)
        .map_err(map_core_err)?;
    Ok(proj)
}

pub fn project_duplicate_impl(
    state: &AppState,
    project_id: &str,
    new_name: &str,
    dest_dir: &str,
) -> IpcResult<Project> {
    let store = state.open_project_store_by_id(project_id)?;
    let dest = expand_tilde_path(dest_dir);
    let dup = store.duplicate(new_name, &dest).map_err(map_core_err)?;
    let proj = dup.get_project().map_err(map_core_err)?;
    state.register_open_project(&proj.id, dup.root_path().to_path_buf());
    let mut global = state.open_global_store()?;
    global
        .record_recent_project(&proj)
        .map_err(map_core_err)?;
    Ok(proj)
}

pub fn project_archive_impl(state: &AppState, project_id: &str) -> IpcResult<Project> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let proj = store.archive_project().map_err(map_core_err)?;
    let mut global = state.open_global_store()?;
    global
        .record_recent_project(&proj)
        .map_err(map_core_err)?;
    Ok(proj)
}

pub fn project_tree_list_impl(
    state: &AppState,
    project_id: &str,
) -> IpcResult<Vec<ProjectTreeNode>> {
    let store = state.open_project_store_by_id(project_id)?;
    let datasets = store.list_datasets().map_err(map_core_err)?;
    let runs = store.list_runs().map_err(map_core_err)?;
    let workflows = store.list_workflow_revisions().map_err(map_core_err)?;
    let assertions = store.list_all_assertion_revisions().map_err(map_core_err)?;
    let notes = store.list_notes().map_err(map_core_err)?;
    let artifacts = store.list_artifacts().map_err(map_core_err)?;

    Ok(vec![
        ProjectTreeNode {
            id: "section:data".into(),
            section: "data".into(),
            label: "Datasets".into(),
            relative_path: None,
            entity_id: None,
            is_dir: true,
            children: Some(
                datasets
                    .into_iter()
                    .map(|d| ProjectTreeNode {
                        id: format!("dataset:{}", d.id),
                        section: "data".into(),
                        label: d.name,
                        relative_path: None,
                        entity_id: Some(d.id),
                        is_dir: false,
                        children: None,
                    })
                    .collect(),
            ),
        },
        ProjectTreeNode {
            id: "section:experiments".into(),
            section: "experiments".into(),
            label: "Runs".into(),
            relative_path: None,
            entity_id: None,
            is_dir: true,
            children: Some(
                runs.into_iter()
                    .map(|r| ProjectTreeNode {
                        id: format!("run:{}", r.id),
                        section: "experiments".into(),
                        label: format!("{} · {}", r.adapter_id, r.task_id),
                        relative_path: None,
                        entity_id: Some(r.id),
                        is_dir: false,
                        children: None,
                    })
                    .collect(),
            ),
        },
        ProjectTreeNode {
            id: "section:workflows".into(),
            section: "workflows".into(),
            label: "Workflows".into(),
            relative_path: Some("workflows".into()),
            entity_id: None,
            is_dir: true,
            children: Some(
                workflows
                    .into_iter()
                    .map(|w| ProjectTreeNode {
                        id: format!("workflow:{}", w.id),
                        section: "workflows".into(),
                        label: format!("{} (v{})", w.name, w.version_num),
                        relative_path: Some(format!("workflows/{}.json", w.id)),
                        entity_id: Some(w.id),
                        is_dir: false,
                        children: None,
                    })
                    .collect(),
            ),
        },
        ProjectTreeNode {
            id: "section:assertions".into(),
            section: "assertions".into(),
            label: "Assertions".into(),
            relative_path: Some("assertions".into()),
            entity_id: None,
            is_dir: true,
            children: Some(
                assertions
                    .into_iter()
                    .map(|a| ProjectTreeNode {
                        id: format!("assertion:{}", a.id),
                        section: "assertions".into(),
                        label: format!("{} (v{})", a.assertion_id, a.version_num),
                        relative_path: Some(format!("assertions/{}.yaml", a.id)),
                        entity_id: Some(a.id),
                        is_dir: false,
                        children: None,
                    })
                    .collect(),
            ),
        },
        ProjectTreeNode {
            id: "section:notes".into(),
            section: "notes".into(),
            label: "Notes".into(),
            relative_path: Some("notes".into()),
            entity_id: None,
            is_dir: true,
            children: Some(
                notes
                    .into_iter()
                    .map(|n| ProjectTreeNode {
                        id: format!("note:{}", n.slug),
                        section: "notes".into(),
                        label: n.title,
                        relative_path: Some(n.relative_path),
                        entity_id: None,
                        is_dir: false,
                        children: None,
                    })
                    .collect(),
            ),
        },
        ProjectTreeNode {
            id: "section:outputs".into(),
            section: "outputs".into(),
            label: "Outputs".into(),
            relative_path: Some("outputs".into()),
            entity_id: None,
            is_dir: true,
            children: Some(
                artifacts
                    .into_iter()
                    .map(|a| ProjectTreeNode {
                        id: format!("artifact:{}", a.id),
                        section: "outputs".into(),
                        label: a.relative_path.clone(),
                        relative_path: Some(a.relative_path),
                        entity_id: Some(a.id),
                        is_dir: false,
                        children: None,
                    })
                    .collect(),
            ),
        },
    ])
}

pub fn project_file_read_impl(
    state: &AppState,
    project_id: &str,
    rel_path: &str,
    byte_limit: Option<usize>,
) -> IpcResult<FileContent> {
    let store = state.open_project_store_by_id(project_id)?;
    let full =
        resolve_contained_path(store.root_path(), Path::new(rel_path)).map_err(map_core_err)?;
    let bytes = fs::read(&full).map_err(map_io_err)?;
    let total_size = bytes.len() as u64;
    let sha = sha256_bytes(&bytes);
    let limit = byte_limit.unwrap_or(512 * 1024);
    let truncated = bytes.len() > limit;
    let slice = if truncated { &bytes[..limit] } else { &bytes };
    let content = String::from_utf8_lossy(slice).into_owned();
    Ok(FileContent {
        relative_path: rel_path.to_string(),
        content,
        truncated,
        byte_size: total_size,
        sha256: sha,
    })
}

pub fn project_file_write_impl(
    state: &AppState,
    project_id: &str,
    rel_path: &str,
    content: &str,
) -> IpcResult<FileMeta> {
    let store = state.open_project_store_by_id(project_id)?;
    let canonical_root = store.root_path().canonicalize().map_err(map_io_err)?;
    let full =
        resolve_contained_path(&canonical_root, Path::new(rel_path)).map_err(map_core_err)?;
    let normalized_rel = full.strip_prefix(&canonical_root).map_err(|_| {
        StructuredError::new(
            ErrorCode::PathOutsideRoot,
            format!("Resolved path '{}' escapes project root.", full.display()),
            false,
        )
    })?;
    // Disallow overwriting internal SQLite database, records, CAS, or manifest via generic file editor
    // using the canonicalized relative path so `./.silicokit/...` and traversal variants cannot bypass.
    if normalized_rel.starts_with(".silicokit")
        || normalized_rel == Path::new("project.silicokit.json")
    {
        return Err(StructuredError::new(
            ErrorCode::ValidationError,
            "Direct edits to internal '.silicokit/' metadata or 'project.silicokit.json' are forbidden; use typed workspace commands.",
            true,
        ));
    }
    let bytes = content.as_bytes();
    atomic_write_bytes(&full, bytes).map_err(map_core_err)?;
    Ok(FileMeta {
        relative_path: normalized_rel.to_string_lossy().replace('\\', "/"),
        byte_size: bytes.len() as u64,
        sha256: sha256_bytes(bytes),
        updated_at: Utc::now(),
    })
}

pub fn project_layout_save_impl(
    state: &AppState,
    project_id: &str,
    layout: SavedProjectLayout,
) -> IpcResult<()> {
    let store = state.open_project_store_by_id(project_id)?;
    let ui = UiLayoutState {
        open_tabs: layout.open_tab_ids,
        active_tab: layout.active_tab_id,
        sidebar_collapsed: false,
        inspector_width_px: layout.sidebar_width.unwrap_or(320),
        scroll_positions: layout.scroll_positions.unwrap_or_default(),
        selections: BTreeMap::new(),
        updated_at: Some(Utc::now()),
    };
    store.save_ui_layout(&ui).map_err(map_core_err)
}

pub fn project_layout_load_impl(
    state: &AppState,
    project_id: &str,
) -> IpcResult<Option<SavedProjectLayout>> {
    let store = state.open_project_store_by_id(project_id)?;
    let loaded = store.load_ui_layout().map_err(map_core_err)?;
    Ok(loaded.map(|ui| SavedProjectLayout {
        open_tab_ids: ui.open_tabs,
        active_tab_id: ui.active_tab,
        sidebar_width: Some(ui.inspector_width_px),
        scroll_positions: Some(ui.scroll_positions),
    }))
}

pub fn project_reindex_impl(state: &AppState, project_id: &str) -> IpcResult<IpcReindexReport> {
    let mut store = state.open_project_store_by_id(project_id)?;
    let report = store.reindex_from_records().map_err(map_core_err)?;
    Ok(IpcReindexReport {
        project_id: report.project_id,
        records_reindexed: report.total_records,
        warnings: vec![],
        reindexed_at: Utc::now(),
    })
}

fn copy_example_files(src: &Path, dst: &Path) -> std::io::Result<()> {
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let src_p = entry.path();
        let dst_p = dst.join(&name);
        let meta = fs::symlink_metadata(&src_p)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            fs::create_dir_all(&dst_p)?;
            copy_example_files(&src_p, &dst_p)?;
        } else if meta.is_file() && !dst_p.exists() {
            fs::copy(&src_p, &dst_p)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tauri 2 IPC Command Wrappers
// ---------------------------------------------------------------------------

#[tauri::command(rename_all = "snake_case")]
pub fn project_list_recent(state: State<'_, AppState>) -> IpcResult<Vec<ProjectSummary>> {
    project_list_recent_impl(&state)
}

#[tauri::command(rename_all = "snake_case")]
pub fn project_create(
    state: State<'_, AppState>,
    req: CreateProjectRequest,
) -> IpcResult<Project> {
    project_create_impl(&state, req)
}

#[tauri::command(rename_all = "snake_case")]
pub fn project_open(state: State<'_, AppState>, path: String) -> IpcResult<Project> {
    project_open_impl(&state, &path)
}

#[tauri::command(rename_all = "snake_case")]
pub fn project_open_example(
    state: State<'_, AppState>,
    example_id: String,
    dest_dir: String,
) -> IpcResult<Project> {
    project_open_example_impl(&state, &example_id, &dest_dir)
}

#[tauri::command(rename_all = "snake_case")]
pub fn project_duplicate(
    state: State<'_, AppState>,
    project_id: String,
    new_name: String,
    dest_dir: String,
) -> IpcResult<Project> {
    project_duplicate_impl(&state, &project_id, &new_name, &dest_dir)
}

#[tauri::command(rename_all = "snake_case")]
pub fn project_archive(state: State<'_, AppState>, project_id: String) -> IpcResult<Project> {
    project_archive_impl(&state, &project_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn project_tree_list(
    state: State<'_, AppState>,
    project_id: String,
) -> IpcResult<Vec<ProjectTreeNode>> {
    project_tree_list_impl(&state, &project_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn project_file_read(
    state: State<'_, AppState>,
    project_id: String,
    rel_path: String,
    byte_limit: Option<usize>,
) -> IpcResult<FileContent> {
    project_file_read_impl(&state, &project_id, &rel_path, byte_limit)
}

#[tauri::command(rename_all = "snake_case")]
pub fn project_file_write(
    state: State<'_, AppState>,
    project_id: String,
    rel_path: String,
    content: String,
) -> IpcResult<FileMeta> {
    project_file_write_impl(&state, &project_id, &rel_path, &content)
}

#[tauri::command(rename_all = "snake_case")]
pub fn project_layout_save(
    state: State<'_, AppState>,
    project_id: String,
    layout: SavedProjectLayout,
) -> IpcResult<()> {
    project_layout_save_impl(&state, &project_id, layout)
}

#[tauri::command(rename_all = "snake_case")]
pub fn project_layout_load(
    state: State<'_, AppState>,
    project_id: String,
) -> IpcResult<Option<SavedProjectLayout>> {
    project_layout_load_impl(&state, &project_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn project_reindex(
    state: State<'_, AppState>,
    project_id: String,
) -> IpcResult<IpcReindexReport> {
    project_reindex_impl(&state, &project_id)
}
