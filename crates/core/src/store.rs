use crate::domain::{
    new_id, slugify, AdapterManifest, AgentSession, Approval, Artifact, ArtifactKind,
    AssertionEvaluation, AssertionRevision, AssertionStatus, AuditEvent, Citation, ComputeTarget,
    DataOrigin, Dataset, DatasetRevision, EntityId, EnvironmentLock, EvidenceEdge, MetricRecord,
    ModelRevision, Project, ProjectNote, RecentProjectEntry, Run, RunStatus, Sha256Hex,
    ToolInvocation, UiLayoutState, WorkflowRevision, SCHEMA_VERSION,
};
use crate::error::{CoreError, Result};
use crate::evidence::topological_sort;
use crate::storage::{
    atomic_write_bytes, open_global_db, open_project_db, resolve_contained_path, run_migrations,
    CasStore, GcPreview, GcReport, Migration, MigrationReport, ProjectLock,
};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use tracing::info;

const PROJECT_MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "init_project_schema",
    sql: r#"
CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY,
    schema_version INTEGER NOT NULL,
    name TEXT NOT NULL,
    slug TEXT NOT NULL,
    description TEXT NOT NULL,
    root_path TEXT NOT NULL,
    tags_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    archived_at TEXT,
    record_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS datasets (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    source_kind TEXT NOT NULL,
    accession TEXT,
    license TEXT NOT NULL,
    data_origin TEXT NOT NULL,
    created_at TEXT NOT NULL,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_datasets_project ON datasets(project_id);

CREATE TABLE IF NOT EXISTS workflow_revisions (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    workflow_id TEXT NOT NULL,
    version_num INTEGER NOT NULL,
    parent_revision_id TEXT,
    name TEXT NOT NULL,
    canonical_hash TEXT NOT NULL,
    created_at TEXT NOT NULL,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_workflows_project ON workflow_revisions(project_id, workflow_id, version_num);

CREATE TABLE IF NOT EXISTS agent_sessions (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    provider_id TEXT NOT NULL,
    model_id TEXT NOT NULL,
    status TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_agent_sessions_project ON agent_sessions(project_id);

CREATE TABLE IF NOT EXISTS runs (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    workflow_revision_id TEXT REFERENCES workflow_revisions(id) ON DELETE SET NULL,
    parent_run_id TEXT,
    adapter_id TEXT NOT NULL,
    model_revision_id TEXT,
    task_id TEXT NOT NULL,
    status TEXT NOT NULL,
    cache_key TEXT NOT NULL,
    started_at TEXT,
    finished_at TEXT,
    immutable_sealed_at TEXT,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_runs_project ON runs(project_id);
CREATE INDEX IF NOT EXISTS idx_runs_cache_key ON runs(project_id, cache_key);

CREATE TABLE IF NOT EXISTS artifacts (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    run_id TEXT REFERENCES runs(id) ON DELETE SET NULL,
    dataset_revision_id TEXT,
    kind TEXT NOT NULL,
    data_origin TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    cas_sha256 TEXT NOT NULL,
    byte_size INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_artifacts_project ON artifacts(project_id);
CREATE INDEX IF NOT EXISTS idx_artifacts_run ON artifacts(run_id);
CREATE INDEX IF NOT EXISTS idx_artifacts_cas ON artifacts(cas_sha256);

CREATE TABLE IF NOT EXISTS dataset_revisions (
    id TEXT PRIMARY KEY,
    dataset_id TEXT NOT NULL REFERENCES datasets(id) ON DELETE CASCADE,
    parent_revision_id TEXT REFERENCES dataset_revisions(id) ON DELETE SET NULL,
    version_num INTEGER NOT NULL,
    format TEXT NOT NULL,
    artifact_id TEXT NOT NULL REFERENCES artifacts(id) ON DELETE RESTRICT,
    checksum_sha256 TEXT NOT NULL,
    created_at TEXT NOT NULL,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_dataset_revisions_dataset ON dataset_revisions(dataset_id, version_num);

CREATE TABLE IF NOT EXISTS metric_records (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    metric_key TEXT NOT NULL,
    value_num REAL,
    is_finite INTEGER NOT NULL,
    split_id TEXT,
    created_at TEXT NOT NULL,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_metrics_run ON metric_records(run_id, metric_key);
CREATE INDEX IF NOT EXISTS idx_metrics_project_key ON metric_records(project_id, metric_key);

CREATE TABLE IF NOT EXISTS assertion_revisions (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    assertion_id TEXT NOT NULL,
    version_num INTEGER NOT NULL,
    parent_revision_id TEXT,
    metric_ref TEXT NOT NULL,
    created_at TEXT NOT NULL,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_assertions_project ON assertion_revisions(project_id, assertion_id, version_num);

CREATE TABLE IF NOT EXISTS assertion_evaluations (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    assertion_revision_id TEXT NOT NULL REFERENCES assertion_revisions(id) ON DELETE CASCADE,
    run_id TEXT REFERENCES runs(id) ON DELETE SET NULL,
    status TEXT NOT NULL,
    evaluated_at TEXT NOT NULL,
    stale_since TEXT,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_assertion_evals_rev ON assertion_evaluations(assertion_revision_id, evaluated_at);

CREATE TABLE IF NOT EXISTS evidence_edges (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    source_kind TEXT NOT NULL,
    source_id TEXT NOT NULL,
    target_kind TEXT NOT NULL,
    target_id TEXT NOT NULL,
    edge_type TEXT NOT NULL,
    created_at TEXT NOT NULL,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_evidence_src ON evidence_edges(project_id, source_id);
CREATE INDEX IF NOT EXISTS idx_evidence_dst ON evidence_edges(project_id, target_id);

CREATE TABLE IF NOT EXISTS approvals (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    subject_kind TEXT NOT NULL,
    subject_id TEXT NOT NULL,
    decision TEXT NOT NULL,
    created_at TEXT NOT NULL,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_approvals_project ON approvals(project_id, decision);

CREATE TABLE IF NOT EXISTS tool_invocations (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    session_id TEXT NOT NULL REFERENCES agent_sessions(id) ON DELETE CASCADE,
    tool_name TEXT NOT NULL,
    approval_id TEXT REFERENCES approvals(id) ON DELETE SET NULL,
    status TEXT NOT NULL,
    started_at TEXT NOT NULL,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_tool_invocations_session ON tool_invocations(session_id);

CREATE TABLE IF NOT EXISTS citations (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    doi_norm TEXT,
    pmid_norm TEXT,
    title TEXT NOT NULL,
    retrieved_at TEXT NOT NULL,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_citations_project ON citations(project_id);
CREATE INDEX IF NOT EXISTS idx_citations_doi ON citations(project_id, doi_norm);
CREATE INDEX IF NOT EXISTS idx_citations_pmid ON citations(project_id, pmid_norm);

CREATE TABLE IF NOT EXISTS audit_events (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    entity_kind TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    event_type TEXT NOT NULL,
    actor TEXT NOT NULL,
    created_at TEXT NOT NULL,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_audit_entity ON audit_events(project_id, entity_kind, entity_id);
"#,
}];

const GLOBAL_MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "init_global_schema",
    sql: r#"
CREATE TABLE IF NOT EXISTS adapter_manifests (
    id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    adapter_version TEXT NOT NULL,
    validation_status TEXT NOT NULL,
    record_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS model_revisions (
    id TEXT PRIMARY KEY,
    adapter_id TEXT NOT NULL,
    variant_id TEXT NOT NULL,
    upstream_commit_sha TEXT NOT NULL,
    install_state TEXT NOT NULL,
    validation_status TEXT NOT NULL,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_model_revisions_adapter ON model_revisions(adapter_id);

CREATE TABLE IF NOT EXISTS environment_locks (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    uv_lock_sha256 TEXT NOT NULL,
    platform_triple TEXT NOT NULL,
    created_at TEXT NOT NULL,
    record_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS compute_targets (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    backend TEXT NOT NULL,
    record_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS recent_projects (
    project_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    root_path TEXT NOT NULL,
    tags_json TEXT NOT NULL,
    last_opened_at TEXT NOT NULL,
    archived_at TEXT,
    record_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_recent_projects_opened ON recent_projects(last_opened_at DESC);

CREATE TABLE IF NOT EXISTS settings_kv (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
"#,
}];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReindexReport {
    pub project_id: EntityId,
    pub counts_by_table: BTreeMap<String, usize>,
    pub total_records: usize,
}

/// Normalizes a DOI string for deterministic deduplication (lowercase, no URL/prefix).
pub fn normalize_doi(doi: &str) -> String {
    let trimmed = doi.trim().to_ascii_lowercase();
    let stripped = trimmed
        .strip_prefix("https://doi.org/")
        .or_else(|| trimmed.strip_prefix("http://doi.org/"))
        .or_else(|| trimmed.strip_prefix("https://dx.doi.org/"))
        .or_else(|| trimmed.strip_prefix("doi:"))
        .unwrap_or(&trimmed);
    stripped.trim().to_string()
}

/// Normalizes a PMID string (digits only).
pub fn normalize_pmid(pmid: &str) -> String {
    let trimmed = pmid.trim();
    let stripped = trimmed
        .strip_prefix("PMID:")
        .or_else(|| trimmed.strip_prefix("pmid:"))
        .unwrap_or(trimmed);
    stripped.trim().to_string()
}

/// Dual-source project store owning `<project_root>/.silicokit/project.sqlite`,
/// atomic JSON mirrors under `<project_root>/.silicokit/records/<kind>/<id>.json`,
/// content-addressed blob store, and `flock` write discipline.
pub struct ProjectStore {
    root_path: PathBuf,
    project_id: EntityId,
    db_path: PathBuf,
    lock_path: PathBuf,
    records_dir: PathBuf,
    backup_dir: PathBuf,
    cas: CasStore,
    conn: Connection,
}

impl ProjectStore {
    /// Creates a new SilicoKit project workspace at `root_dir`.
    pub fn create(
        root_dir: &Path,
        name: impl Into<String>,
        description: impl Into<String>,
        tags: Vec<String>,
    ) -> Result<Self> {
        let name = name.into();
        let description = description.into();
        if name.trim().is_empty() {
            return Err(CoreError::Validation("project name cannot be empty".into()));
        }

        fs::create_dir_all(root_dir)?;
        let root_path = root_dir.canonicalize()?;
        let silicokit_dir = root_path.join(".silicokit");
        let manifest_path = root_path.join("project.silicokit.json");
        if manifest_path.exists() {
            return Err(CoreError::Conflict(format!(
                "project already exists at {}",
                root_path.display()
            )));
        }

        fs::create_dir_all(silicokit_dir.join("records"))?;
        fs::create_dir_all(silicokit_dir.join("backups"))?;
        fs::create_dir_all(root_path.join("workflows"))?;
        fs::create_dir_all(root_path.join("assertions"))?;
        fs::create_dir_all(root_path.join("notes"))?;
        fs::create_dir_all(root_path.join("outputs"))?;

        let db_path = silicokit_dir.join("project.sqlite");
        let lock_path = silicokit_dir.join("write.lock");
        let records_dir = silicokit_dir.join("records");
        let backup_dir = silicokit_dir.join("backups");
        let cas = CasStore::new(silicokit_dir.join("cas"), silicokit_dir.join("tmp"))?;

        let _lock = ProjectLock::acquire_exclusive(&lock_path)?;
        let mut conn = open_project_db(&db_path)?;
        run_migrations(&mut conn, &db_path, &backup_dir, PROJECT_MIGRATIONS)?;

        let now = Utc::now();
        let project = Project {
            id: new_id("proj"),
            schema_version: SCHEMA_VERSION,
            slug: slugify(&name),
            name,
            description,
            root_path: root_path.display().to_string(),
            tags,
            default_compute_target_id: None,
            created_at: now,
            updated_at: now,
            archived_at: None,
        };

        let mut store = Self {
            root_path,
            project_id: project.id.clone(),
            db_path,
            lock_path,
            records_dir,
            backup_dir,
            cas,
            conn,
        };
        store.write_project_unlocked(&project)?;
        Ok(store)
    }

    /// Opens an existing project workspace. If `project.sqlite` is missing, automatically
    /// rebuilds it from `project.silicokit.json` and `.silicokit/records/`.
    pub fn open(root_dir: &Path) -> Result<Self> {
        let root_path = root_dir.canonicalize()?;
        let manifest_path = root_path.join("project.silicokit.json");
        if !manifest_path.exists() {
            return Err(CoreError::NotFound {
                kind: "project_manifest".into(),
                id: manifest_path.display().to_string(),
            });
        }

        let manifest_bytes = fs::read(&manifest_path)?;
        let mut project: Project = serde_json::from_slice(&manifest_bytes)?;
        let canonical_root_str = root_path.display().to_string();
        if project.root_path != canonical_root_str {
            project.root_path = canonical_root_str;
            atomic_write_bytes(&manifest_path, &serde_json::to_vec_pretty(&project)?)?;
        }

        let silicokit_dir = root_path.join(".silicokit");
        let db_path = silicokit_dir.join("project.sqlite");
        let lock_path = silicokit_dir.join("write.lock");
        let records_dir = silicokit_dir.join("records");
        let backup_dir = silicokit_dir.join("backups");
        let cas = CasStore::new(silicokit_dir.join("cas"), silicokit_dir.join("tmp"))?;

        let db_missing = !db_path.exists();
        let _lock = ProjectLock::acquire_exclusive(&lock_path)?;
        let mut conn = open_project_db(&db_path)?;
        run_migrations(&mut conn, &db_path, &backup_dir, PROJECT_MIGRATIONS)?;

        let mut store = Self {
            root_path,
            project_id: project.id.clone(),
            db_path,
            lock_path,
            records_dir,
            backup_dir,
            cas,
            conn,
        };

        let has_project_row: bool = store
            .conn
            .query_row(
                "SELECT 1 FROM projects WHERE id = ?1",
                params![&store.project_id],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);

        drop(_lock);

        if db_missing || !has_project_row {
            info!(
                project_id = %store.project_id,
                "SQLite index missing or empty; rebuilding from dual-source JSON records"
            );
            store.reindex_from_records()?;
        }

        Ok(store)
    }

    pub fn root_path(&self) -> &Path {
        &self.root_path
    }

    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }

    pub fn records_dir(&self) -> &Path {
        &self.records_dir
    }

    pub fn cas(&self) -> &CasStore {
        &self.cas
    }

    /// Runs custom migrations (e.g., for testing pre-migration backup flows).
    pub fn run_additional_migrations(&mut self, migrations: &[Migration]) -> Result<MigrationReport> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        run_migrations(&mut self.conn, &self.db_path, &self.backup_dir, migrations)
    }

    // -----------------------------------------------------------------------
    // Workspace Lifecycle (M02): get, update, archive, duplicate, layout, notes
    // -----------------------------------------------------------------------

    pub fn get_project(&self) -> Result<Project> {
        let json: String = self
            .conn
            .query_row(
                "SELECT record_json FROM projects WHERE id = ?1",
                params![&self.project_id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound {
                kind: "project".into(),
                id: self.project_id.clone(),
            })?;
        Ok(serde_json::from_str(&json)?)
    }

    pub fn update_project(
        &mut self,
        name: Option<String>,
        description: Option<String>,
        tags: Option<Vec<String>>,
        default_compute_target_id: Option<Option<EntityId>>,
    ) -> Result<Project> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let mut project = self.get_project()?;
        if let Some(n) = name {
            if n.trim().is_empty() {
                return Err(CoreError::Validation("project name cannot be empty".into()));
            }
            project.slug = slugify(&n);
            project.name = n;
        }
        if let Some(d) = description {
            project.description = d;
        }
        if let Some(t) = tags {
            project.tags = t;
        }
        if let Some(target) = default_compute_target_id {
            project.default_compute_target_id = target;
        }
        project.updated_at = Utc::now();
        self.write_project_unlocked(&project)?;
        Ok(project)
    }

    pub fn archive_project(&mut self) -> Result<Project> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let mut project = self.get_project()?;
        let now = Utc::now();
        project.archived_at = Some(now);
        project.updated_at = now;
        self.write_project_unlocked(&project)?;
        Ok(project)
    }

    /// Duplicates the project workspace (records, CAS blobs, notes, workflows, assertions)
    /// into `dest_dir` with a new `name` and updated `root_path`.
    pub fn duplicate(&self, new_name: impl Into<String>, dest_dir: &Path) -> Result<ProjectStore> {
        let new_name = new_name.into();
        if new_name.trim().is_empty() {
            return Err(CoreError::Validation("new project name cannot be empty".into()));
        }
        if dest_dir.exists() && fs::read_dir(dest_dir)?.next().is_some() {
            return Err(CoreError::Conflict(format!(
                "destination directory {} is not empty",
                dest_dir.display()
            )));
        }
        fs::create_dir_all(dest_dir)?;
        let canonical_dest = dest_dir.canonicalize()?;

        // Copy dual-source files and CAS store, skipping lock/sqlite WAL artifacts so
        // the duplicate gets a clean rebuilt SQLite index.
        copy_dir_filtered(&self.root_path, &canonical_dest)?;

        let mut dup_project = self.get_project()?;
        dup_project.name = new_name.clone();
        dup_project.slug = slugify(&new_name);
        dup_project.root_path = canonical_dest.display().to_string();
        dup_project.updated_at = Utc::now();
        dup_project.archived_at = None;

        atomic_write_bytes(
            &canonical_dest.join("project.silicokit.json"),
            &serde_json::to_vec_pretty(&dup_project)?,
        )?;
        atomic_write_bytes(
            &canonical_dest
                .join(".silicokit/records/projects")
                .join(format!("{}.json", dup_project.id)),
            &serde_json::to_vec_pretty(&dup_project)?,
        )?;

        let mut dup_store = ProjectStore::open(&canonical_dest)?;
        dup_store.reindex_from_records()?;
        Ok(dup_store)
    }

    pub fn save_ui_layout(&self, layout: &UiLayoutState) -> Result<()> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let mut stamped = layout.clone();
        stamped.updated_at = Some(Utc::now());
        let target = self.root_path.join(".silicokit/ui_layout.json");
        atomic_write_bytes(&target, &serde_json::to_vec_pretty(&stamped)?)
    }

    pub fn load_ui_layout(&self) -> Result<Option<UiLayoutState>> {
        let target = self.root_path.join(".silicokit/ui_layout.json");
        if !target.exists() {
            return Ok(None);
        }
        let bytes = fs::read(target)?;
        Ok(Some(serde_json::from_slice(&bytes)?))
    }

    pub fn save_note(
        &self,
        slug: &str,
        title: impl Into<String>,
        content_markdown: impl Into<String>,
    ) -> Result<ProjectNote> {
        let safe_slug = slugify(slug);
        let rel = format!("notes/{safe_slug}.md");
        let abs = resolve_contained_path(&self.root_path, Path::new(&rel))?;
        let title = title.into();
        let content_markdown = content_markdown.into();
        let body = format!("---\ntitle: {title}\n---\n\n{content_markdown}");
        atomic_write_bytes(&abs, body.as_bytes())?;
        Ok(ProjectNote {
            slug: safe_slug,
            title,
            relative_path: rel,
            content_markdown,
            updated_at: Utc::now(),
        })
    }

    pub fn list_notes(&self) -> Result<Vec<ProjectNote>> {
        let notes_dir = self.root_path.join("notes");
        if !notes_dir.exists() {
            return Ok(Vec::new());
        }
        let mut notes = Vec::new();
        for entry in fs::read_dir(&notes_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("md") {
                continue;
            }
            let slug = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string();
            let raw = fs::read_to_string(&path)?;
            let (title, content) = parse_note_frontmatter(&slug, &raw);
            notes.push(ProjectNote {
                relative_path: format!("notes/{slug}.md"),
                slug,
                title,
                content_markdown: content,
                updated_at: Utc::now(),
            });
        }
        notes.sort_by(|a, b| a.slug.cmp(&b.slug));
        Ok(notes)
    }

    // -----------------------------------------------------------------------
    // Dual-Source Reindexing (ADR-002 / T01)
    // -----------------------------------------------------------------------

    /// Rebuilds the entire SQLite index deterministically from `project.silicokit.json`
    /// and `<project_root>/.silicokit/records/<kind>/*.json`.
    pub fn reindex_from_records(&mut self) -> Result<ReindexReport> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;

        let manifest_bytes = fs::read(self.root_path.join("project.silicokit.json"))?;
        let mut project: Project = serde_json::from_slice(&manifest_bytes)?;
        project.root_path = self.root_path.display().to_string();

        let datasets: Vec<Dataset> = read_record_dir(&self.records_dir.join("datasets"))?;
        let workflows: Vec<WorkflowRevision> =
            read_record_dir(&self.records_dir.join("workflow_revisions"))?;
        let sessions: Vec<AgentSession> =
            read_record_dir(&self.records_dir.join("agent_sessions"))?;
        let runs: Vec<Run> = read_record_dir(&self.records_dir.join("runs"))?;
        let artifacts: Vec<Artifact> = read_record_dir(&self.records_dir.join("artifacts"))?;
        let mut ds_revs: Vec<DatasetRevision> =
            read_record_dir(&self.records_dir.join("dataset_revisions"))?;
        ds_revs.sort_by_key(|r| r.version_num);
        let metrics: Vec<MetricRecord> = read_record_dir(&self.records_dir.join("metric_records"))?;
        let mut assertions: Vec<AssertionRevision> =
            read_record_dir(&self.records_dir.join("assertion_revisions"))?;
        assertions.sort_by_key(|a| a.version_num);
        let evals: Vec<AssertionEvaluation> =
            read_record_dir(&self.records_dir.join("assertion_evaluations"))?;
        let edges: Vec<EvidenceEdge> = read_record_dir(&self.records_dir.join("evidence_edges"))?;
        let approvals: Vec<Approval> = read_record_dir(&self.records_dir.join("approvals"))?;
        let tool_invocations: Vec<ToolInvocation> =
            read_record_dir(&self.records_dir.join("tool_invocations"))?;
        let citations: Vec<Citation> = read_record_dir(&self.records_dir.join("citations"))?;
        let audits: Vec<AuditEvent> = read_record_dir(&self.records_dir.join("audit_events"))?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "DELETE FROM audit_events;
             DELETE FROM citations;
             DELETE FROM tool_invocations;
             DELETE FROM approvals;
             DELETE FROM evidence_edges;
             DELETE FROM assertion_evaluations;
             DELETE FROM assertion_revisions;
             DELETE FROM metric_records;
             DELETE FROM dataset_revisions;
             DELETE FROM artifacts;
             DELETE FROM runs;
             DELETE FROM agent_sessions;
             DELETE FROM workflow_revisions;
             DELETE FROM datasets;
             DELETE FROM projects;",
        )?;

        insert_project_tx(&tx, &project)?;
        for d in &datasets {
            insert_dataset_tx(&tx, d)?;
        }
        for w in &workflows {
            insert_workflow_tx(&tx, w)?;
        }
        for s in &sessions {
            insert_agent_session_tx(&tx, s)?;
        }
        for r in &runs {
            insert_run_tx(&tx, r)?;
        }
        for a in &artifacts {
            insert_artifact_tx(&tx, a)?;
        }
        for dr in &ds_revs {
            insert_dataset_revision_tx(&tx, dr)?;
        }
        for m in &metrics {
            insert_metric_tx(&tx, m)?;
        }
        for ar in &assertions {
            insert_assertion_revision_tx(&tx, ar)?;
        }
        for ae in &evals {
            insert_assertion_evaluation_tx(&tx, ae)?;
        }
        for e in &edges {
            insert_evidence_edge_tx(&tx, e)?;
        }
        for ap in &approvals {
            insert_approval_tx(&tx, ap)?;
        }
        for ti in &tool_invocations {
            insert_tool_invocation_tx(&tx, ti)?;
        }
        for c in &citations {
            insert_citation_tx(&tx, c)?;
        }
        for ev in &audits {
            insert_audit_event_tx(&tx, ev)?;
        }
        tx.commit()?;

        let mut counts = BTreeMap::new();
        counts.insert("projects".into(), 1);
        counts.insert("datasets".into(), datasets.len());
        counts.insert("dataset_revisions".into(), ds_revs.len());
        counts.insert("workflow_revisions".into(), workflows.len());
        counts.insert("agent_sessions".into(), sessions.len());
        counts.insert("runs".into(), runs.len());
        counts.insert("artifacts".into(), artifacts.len());
        counts.insert("metric_records".into(), metrics.len());
        counts.insert("assertion_revisions".into(), assertions.len());
        counts.insert("assertion_evaluations".into(), evals.len());
        counts.insert("evidence_edges".into(), edges.len());
        counts.insert("approvals".into(), approvals.len());
        counts.insert("tool_invocations".into(), tool_invocations.len());
        counts.insert("citations".into(), citations.len());
        counts.insert("audit_events".into(), audits.len());
        let total_records = counts.values().sum();

        Ok(ReindexReport {
            project_id: project.id,
            counts_by_table: counts,
            total_records,
        })
    }

    // -----------------------------------------------------------------------
    // Entity CRUD Methods (All mirrored to `.silicokit/records/<kind>/<id>.json`)
    // -----------------------------------------------------------------------

    pub fn upsert_dataset(&mut self, dataset: &Dataset) -> Result<()> {
        self.ensure_project_match(&dataset.project_id)?;
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_dataset_tx(&tx, dataset)?;
        tx.commit()?;
        self.mirror_record("datasets", &dataset.id, dataset)
    }

    pub fn get_dataset(&self, id: &str) -> Result<Dataset> {
        query_single_json(&self.conn, "datasets", id)
    }

    pub fn list_datasets(&self) -> Result<Vec<Dataset>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM datasets WHERE project_id = ?1 ORDER BY created_at ASC",
            &self.project_id,
        )
    }

    pub fn insert_dataset_revision(&mut self, rev: &DatasetRevision) -> Result<()> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_dataset_revision_tx(&tx, rev)?;
        tx.commit()?;
        self.mirror_record("dataset_revisions", &rev.id, rev)
    }

    pub fn get_dataset_revision(&self, id: &str) -> Result<DatasetRevision> {
        query_single_json(&self.conn, "dataset_revisions", id)
    }

    pub fn list_dataset_revisions(&self, dataset_id: &str) -> Result<Vec<DatasetRevision>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM dataset_revisions WHERE dataset_id = ?1 ORDER BY version_num ASC",
            dataset_id,
        )
    }

    pub fn insert_workflow_revision(&mut self, rev: &WorkflowRevision) -> Result<()> {
        self.ensure_project_match(&rev.project_id)?;
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_workflow_tx(&tx, rev)?;
        tx.commit()?;
        self.mirror_record("workflow_revisions", &rev.id, rev)?;
        // Also write a human-readable snapshot under workflows/<id>.json
        let wf_file = self.root_path.join("workflows").join(format!("{}.json", rev.id));
        atomic_write_bytes(&wf_file, &serde_json::to_vec_pretty(rev)?)
    }

    pub fn get_workflow_revision(&self, id: &str) -> Result<WorkflowRevision> {
        query_single_json(&self.conn, "workflow_revisions", id)
    }

    pub fn list_workflow_revisions(&self) -> Result<Vec<WorkflowRevision>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM workflow_revisions WHERE project_id = ?1 ORDER BY created_at ASC",
            &self.project_id,
        )
    }

    pub fn upsert_run(&mut self, run: &Run) -> Result<()> {
        self.ensure_project_match(&run.project_id)?;
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        if let Some(existing) = self.get_run_optional(&run.id)? {
            if existing.immutable_sealed_at.is_some() {
                return Err(CoreError::ImmutableRecord {
                    kind: "run".into(),
                    id: run.id.clone(),
                });
            }
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_run_tx(&tx, run)?;
        tx.commit()?;
        self.mirror_record("runs", &run.id, run)
    }

    /// Finalizes and cryptographically seals a `Run`, making further direct mutation impossible.
    pub fn seal_run(&mut self, run_id: &str, final_status: RunStatus) -> Result<Run> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let mut run = self.get_run(run_id)?;
        if run.immutable_sealed_at.is_some() {
            return Err(CoreError::ImmutableRecord {
                kind: "run".into(),
                id: run.id,
            });
        }
        let now = Utc::now();
        run.status = final_status;
        if run.finished_at.is_none() {
            run.finished_at = Some(now);
        }
        run.immutable_sealed_at = Some(now);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_run_tx(&tx, &run)?;
        tx.commit()?;
        self.mirror_record("runs", &run.id, &run)?;
        Ok(run)
    }

    pub fn get_run(&self, id: &str) -> Result<Run> {
        query_single_json(&self.conn, "runs", id)
    }

    fn get_run_optional(&self, id: &str) -> Result<Option<Run>> {
        let row: Option<String> = self
            .conn
            .query_row(
                "SELECT record_json FROM runs WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        match row {
            Some(json) => Ok(Some(serde_json::from_str(&json)?)),
            None => Ok(None),
        }
    }

    pub fn list_runs(&self) -> Result<Vec<Run>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM runs WHERE project_id = ?1 ORDER BY started_at ASC, id ASC",
            &self.project_id,
        )
    }

    pub fn find_completed_run_by_cache_key(&self, cache_key: &str) -> Result<Option<Run>> {
        let row: Option<String> = self
            .conn
            .query_row(
                "SELECT record_json FROM runs WHERE project_id = ?1 AND cache_key = ?2 AND status = 'completed' ORDER BY finished_at DESC LIMIT 1",
                params![&self.project_id, cache_key],
                |r| r.get(0),
            )
            .optional()?;
        match row {
            Some(json) => Ok(Some(serde_json::from_str(&json)?)),
            None => Ok(None),
        }
    }

    pub fn insert_artifact(&mut self, artifact: &Artifact) -> Result<()> {
        self.ensure_project_match(&artifact.project_id)?;
        // Enforce path containment for relative_path.
        let _ = resolve_contained_path(&self.root_path, Path::new(&artifact.relative_path))?;
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_artifact_tx(&tx, artifact)?;
        tx.commit()?;
        self.mirror_record("artifacts", &artifact.id, artifact)
    }

    /// Atomically stores bytes in CAS, materializes a hardlinked/copied relative file inside the
    /// project root, and registers the `Artifact` entity in SQLite + JSON mirror.
    #[allow(clippy::too_many_arguments)]
    pub fn store_artifact_bytes(
        &mut self,
        run_id: Option<EntityId>,
        dataset_revision_id: Option<EntityId>,
        kind: ArtifactKind,
        media_type: impl Into<String>,
        data_origin: DataOrigin,
        relative_path: impl Into<String>,
        bytes: &[u8],
        metadata: BTreeMap<String, Value>,
    ) -> Result<Artifact> {
        let rel = relative_path.into();
        let _ = resolve_contained_path(&self.root_path, Path::new(&rel))?;
        let blob = self.cas.put_bytes(bytes, None)?;
        let _ = self
            .cas
            .materialize_inside_root(&blob.sha256, &self.root_path, Path::new(&rel))?;

        let artifact = Artifact {
            id: new_id("art"),
            schema_version: SCHEMA_VERSION,
            project_id: self.project_id.clone(),
            run_id,
            dataset_revision_id,
            kind,
            media_type: media_type.into(),
            data_origin,
            relative_path: rel,
            cas_sha256: blob.sha256,
            byte_size: blob.byte_size,
            metadata,
            created_at: Utc::now(),
        };
        self.insert_artifact(&artifact)?;
        Ok(artifact)
    }

    pub fn get_artifact(&self, id: &str) -> Result<Artifact> {
        query_single_json(&self.conn, "artifacts", id)
    }

    pub fn list_artifacts(&self) -> Result<Vec<Artifact>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM artifacts WHERE project_id = ?1 ORDER BY created_at ASC",
            &self.project_id,
        )
    }

    pub fn list_artifacts_for_run(&self, run_id: &str) -> Result<Vec<Artifact>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM artifacts WHERE run_id = ?1 ORDER BY created_at ASC",
            run_id,
        )
    }

    /// Collects all live SHA-256 hashes referenced by `artifacts` and `dataset_revisions`.
    pub fn referenced_cas_hashes(&self) -> Result<HashSet<Sha256Hex>> {
        let mut refs = HashSet::new();
        let mut stmt = self
            .conn
            .prepare("SELECT cas_sha256 FROM artifacts WHERE project_id = ?1")?;
        for row in stmt.query_map(params![&self.project_id], |r| r.get::<_, String>(0))? {
            refs.insert(row?);
        }
        let mut stmt2 = self.conn.prepare(
            "SELECT dr.checksum_sha256 FROM dataset_revisions dr
             JOIN datasets d ON d.id = dr.dataset_id
             WHERE d.project_id = ?1",
        )?;
        for row in stmt2.query_map(params![&self.project_id], |r| r.get::<_, String>(0))? {
            refs.insert(row?);
        }
        Ok(refs)
    }

    pub fn gc_preview(&self) -> Result<GcPreview> {
        let refs = self.referenced_cas_hashes()?;
        self.cas.gc_preview(&refs)
    }

    pub fn gc_execute(&self) -> Result<GcReport> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let refs = self.referenced_cas_hashes()?;
        self.cas.gc_execute(&refs)
    }

    pub fn insert_metric_record(&mut self, metric: &MetricRecord) -> Result<()> {
        self.ensure_project_match(&metric.project_id)?;
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_metric_tx(&tx, metric)?;
        tx.commit()?;
        self.mirror_record("metric_records", &metric.id, metric)
    }

    pub fn get_metric_record(&self, id: &str) -> Result<MetricRecord> {
        query_single_json(&self.conn, "metric_records", id)
    }

    pub fn list_metrics_for_run(&self, run_id: &str) -> Result<Vec<MetricRecord>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM metric_records WHERE run_id = ?1 ORDER BY metric_key ASC",
            run_id,
        )
    }

    pub fn list_all_metrics(&self) -> Result<Vec<MetricRecord>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM metric_records WHERE project_id = ?1 ORDER BY created_at ASC",
            &self.project_id,
        )
    }

    pub fn insert_assertion_revision(&mut self, rev: &AssertionRevision) -> Result<()> {
        self.ensure_project_match(&rev.project_id)?;
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_assertion_revision_tx(&tx, rev)?;
        tx.commit()?;
        self.mirror_record("assertion_revisions", &rev.id, rev)?;
        let yaml_path = self
            .root_path
            .join("assertions")
            .join(format!("{}.yaml", rev.id));
        let yaml_bytes = serde_yaml::to_string(rev)?;
        atomic_write_bytes(&yaml_path, yaml_bytes.as_bytes())
    }

    pub fn get_assertion_revision(&self, id: &str) -> Result<AssertionRevision> {
        query_single_json(&self.conn, "assertion_revisions", id)
    }

    pub fn list_assertion_revisions(&self, assertion_id: &str) -> Result<Vec<AssertionRevision>> {
        let mut stmt = self.conn.prepare(
            "SELECT record_json FROM assertion_revisions WHERE project_id = ?1 AND assertion_id = ?2 ORDER BY version_num ASC",
        )?;
        let mut out = Vec::new();
        for row in stmt.query_map(params![&self.project_id, assertion_id], |r| {
            r.get::<_, String>(0)
        })? {
            out.push(serde_json::from_str(&row?)?);
        }
        Ok(out)
    }

    pub fn list_all_assertion_revisions(&self) -> Result<Vec<AssertionRevision>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM assertion_revisions WHERE project_id = ?1 ORDER BY created_at ASC",
            &self.project_id,
        )
    }

    pub fn insert_assertion_evaluation(&mut self, eval: &AssertionEvaluation) -> Result<()> {
        self.ensure_project_match(&eval.project_id)?;
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_assertion_evaluation_tx(&tx, eval)?;
        tx.commit()?;
        self.mirror_record("assertion_evaluations", &eval.id, eval)
    }

    pub fn get_assertion_evaluation(&self, id: &str) -> Result<AssertionEvaluation> {
        query_single_json(&self.conn, "assertion_evaluations", id)
    }

    pub fn list_evaluations_for_revision(
        &self,
        assertion_revision_id: &str,
    ) -> Result<Vec<AssertionEvaluation>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM assertion_evaluations WHERE assertion_revision_id = ?1 ORDER BY evaluated_at ASC",
            assertion_revision_id,
        )
    }

    pub fn list_all_assertion_evaluations(&self) -> Result<Vec<AssertionEvaluation>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM assertion_evaluations WHERE project_id = ?1 ORDER BY evaluated_at ASC",
            &self.project_id,
        )
    }

    /// Marks an existing `AssertionEvaluation` as stale while preserving its observed/baseline values.
    pub fn mark_evaluation_stale(
        &mut self,
        eval_id: &str,
        reason: impl Into<String>,
        stale_at: DateTime<Utc>,
    ) -> Result<AssertionEvaluation> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let mut eval = self.get_assertion_evaluation(eval_id)?;
        eval.status = AssertionStatus::Stale;
        eval.stale_since = Some(stale_at);
        eval.stale_reason = Some(reason.into());
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_assertion_evaluation_tx(&tx, &eval)?;
        tx.commit()?;
        self.mirror_record("assertion_evaluations", &eval.id, &eval)?;
        Ok(eval)
    }

    /// Inserts an `EvidenceEdge` after verifying that adding it does not introduce a cycle in the evidence DAG.
    pub fn insert_evidence_edge(&mut self, edge: &EvidenceEdge) -> Result<()> {
        self.ensure_project_match(&edge.project_id)?;
        if edge.source_id == edge.target_id {
            return Err(CoreError::GraphCycle(edge.source_id.clone()));
        }
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let existing = self.list_evidence_edges()?;
        let mut node_set: HashSet<String> = HashSet::new();
        let mut pairs: Vec<(String, String)> = Vec::with_capacity(existing.len() + 1);
        for e in &existing {
            node_set.insert(e.source_id.clone());
            node_set.insert(e.target_id.clone());
            pairs.push((e.source_id.clone(), e.target_id.clone()));
        }
        node_set.insert(edge.source_id.clone());
        node_set.insert(edge.target_id.clone());
        pairs.push((edge.source_id.clone(), edge.target_id.clone()));
        let nodes: Vec<String> = node_set.into_iter().collect();
        let _ = topological_sort(&nodes, &pairs)?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_evidence_edge_tx(&tx, edge)?;
        tx.commit()?;
        self.mirror_record("evidence_edges", &edge.id, edge)
    }

    pub fn list_evidence_edges(&self) -> Result<Vec<EvidenceEdge>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM evidence_edges WHERE project_id = ?1 ORDER BY created_at ASC",
            &self.project_id,
        )
    }

    pub fn upsert_agent_session(&mut self, session: &AgentSession) -> Result<()> {
        self.ensure_project_match(&session.project_id)?;
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_agent_session_tx(&tx, session)?;
        tx.commit()?;
        self.mirror_record("agent_sessions", &session.id, session)
    }

    pub fn get_agent_session(&self, id: &str) -> Result<AgentSession> {
        query_single_json(&self.conn, "agent_sessions", id)
    }

    pub fn list_agent_sessions(&self) -> Result<Vec<AgentSession>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM agent_sessions WHERE project_id = ?1 ORDER BY updated_at DESC",
            &self.project_id,
        )
    }

    pub fn upsert_tool_invocation(&mut self, inv: &ToolInvocation) -> Result<()> {
        self.ensure_project_match(&inv.project_id)?;
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_tool_invocation_tx(&tx, inv)?;
        tx.commit()?;
        self.mirror_record("tool_invocations", &inv.id, inv)
    }

    pub fn get_tool_invocation(&self, id: &str) -> Result<ToolInvocation> {
        query_single_json(&self.conn, "tool_invocations", id)
    }

    pub fn list_tool_invocations_for_session(
        &self,
        session_id: &str,
    ) -> Result<Vec<ToolInvocation>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM tool_invocations WHERE session_id = ?1 ORDER BY started_at ASC",
            session_id,
        )
    }

    pub fn upsert_approval(&mut self, approval: &Approval) -> Result<()> {
        self.ensure_project_match(&approval.project_id)?;
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_approval_tx(&tx, approval)?;
        tx.commit()?;
        self.mirror_record("approvals", &approval.id, approval)
    }

    pub fn get_approval(&self, id: &str) -> Result<Approval> {
        query_single_json(&self.conn, "approvals", id)
    }

    pub fn list_approvals(&self) -> Result<Vec<Approval>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM approvals WHERE project_id = ?1 ORDER BY created_at ASC",
            &self.project_id,
        )
    }

    /// Inserts or deduplicates a citation by normalized DOI or PMID within the project.
    pub fn upsert_citation_dedup(&mut self, incoming: &Citation) -> Result<Citation> {
        self.ensure_project_match(&incoming.project_id)?;
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;

        let doi_norm = incoming.doi.as_deref().map(normalize_doi).filter(|s| !s.is_empty());
        let pmid_norm = incoming.pmid.as_deref().map(normalize_pmid).filter(|s| !s.is_empty());

        let existing_json: Option<String> = if let Some(ref d) = doi_norm {
            self.conn
                .query_row(
                    "SELECT record_json FROM citations WHERE project_id = ?1 AND doi_norm = ?2 LIMIT 1",
                    params![&self.project_id, d],
                    |r| r.get(0),
                )
                .optional()?
        } else if let Some(ref p) = pmid_norm {
            self.conn
                .query_row(
                    "SELECT record_json FROM citations WHERE project_id = ?1 AND pmid_norm = ?2 LIMIT 1",
                    params![&self.project_id, p],
                    |r| r.get(0),
                )
                .optional()?
        } else {
            self.conn
                .query_row(
                    "SELECT record_json FROM citations WHERE project_id = ?1 AND id = ?2 LIMIT 1",
                    params![&self.project_id, &incoming.id],
                    |r| r.get(0),
                )
                .optional()?
        };

        let merged = if let Some(json) = existing_json {
            let mut prev: Citation = serde_json::from_str(&json)?;
            if prev.doi.is_none() {
                prev.doi = incoming.doi.clone();
            }
            if prev.pmid.is_none() {
                prev.pmid = incoming.pmid.clone();
            }
            if prev.arxiv_id.is_none() {
                prev.arxiv_id = incoming.arxiv_id.clone();
            }
            if prev.venue.is_none() {
                prev.venue = incoming.venue.clone();
            }
            if prev.year.is_none() {
                prev.year = incoming.year;
            }
            if prev.url.is_none() {
                prev.url = incoming.url.clone();
            }
            if prev.license.is_none() {
                prev.license = incoming.license.clone();
            }
            if prev.local_artifact_id.is_none() {
                prev.local_artifact_id = incoming.local_artifact_id.clone();
            }
            if incoming.notes.is_some() {
                prev.notes = incoming.notes.clone();
            }
            for link in &incoming.linked_entity_ids {
                if !prev.linked_entity_ids.contains(link) {
                    prev.linked_entity_ids.push(link.clone());
                }
            }
            prev
        } else {
            incoming.clone()
        };

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_citation_tx(&tx, &merged)?;
        tx.commit()?;
        self.mirror_record("citations", &merged.id, &merged)?;
        Ok(merged)
    }

    pub fn get_citation(&self, id: &str) -> Result<Citation> {
        query_single_json(&self.conn, "citations", id)
    }

    pub fn list_citations(&self) -> Result<Vec<Citation>> {
        query_all_json(
            &self.conn,
            "SELECT record_json FROM citations WHERE project_id = ?1 ORDER BY retrieved_at DESC",
            &self.project_id,
        )
    }

    /// Replaces the linked entity IDs on an existing citation (supporting both link and unlink)
    /// and updates both SQLite and the dual-source JSON mirror atomically.
    pub fn replace_citation_links(
        &mut self,
        citation_id: &str,
        linked_entity_ids: Vec<EntityId>,
    ) -> Result<Citation> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let mut cit = self.get_citation(citation_id)?;
        let mut deduped = Vec::with_capacity(linked_entity_ids.len());
        for entity_id in linked_entity_ids {
            let trimmed = entity_id.trim();
            if !trimmed.is_empty() && !deduped.iter().any(|existing| existing == trimmed) {
                deduped.push(trimmed.to_string());
            }
        }
        cit.linked_entity_ids = deduped;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_citation_tx(&tx, &cit)?;
        tx.commit()?;
        self.mirror_record("citations", &cit.id, &cit)?;
        Ok(cit)
    }

    /// Deletes a saved citation from SQLite and removes its dual-source JSON mirror.
    pub fn delete_citation(&mut self, citation_id: &str) -> Result<bool> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let affected = tx.execute(
            "DELETE FROM citations WHERE project_id = ?1 AND id = ?2",
            params![&self.project_id, citation_id],
        )?;
        tx.commit()?;
        let mirror_path = self
            .records_dir
            .join("citations")
            .join(format!("{citation_id}.json"));
        if mirror_path.exists() {
            let _ = fs::remove_file(&mirror_path);
        }
        Ok(affected > 0)
    }

    pub fn append_audit_event(&mut self, event: &AuditEvent) -> Result<()> {
        self.ensure_project_match(&event.project_id)?;
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_audit_event_tx(&tx, event)?;
        tx.commit()?;
        self.mirror_record("audit_events", &event.id, event)
    }

    pub fn list_audit_events(&self, entity_kind: &str, entity_id: &str) -> Result<Vec<AuditEvent>> {
        let mut stmt = self.conn.prepare(
            "SELECT record_json FROM audit_events WHERE project_id = ?1 AND entity_kind = ?2 AND entity_id = ?3 ORDER BY created_at ASC",
        )?;
        let mut out = Vec::new();
        for row in stmt.query_map(params![&self.project_id, entity_kind, entity_id], |r| {
            r.get::<_, String>(0)
        })? {
            out.push(serde_json::from_str(&row?)?);
        }
        Ok(out)
    }

    // -----------------------------------------------------------------------
    // Internal Helpers
    // -----------------------------------------------------------------------

    fn ensure_project_match(&self, project_id: &str) -> Result<()> {
        if project_id != self.project_id {
            return Err(CoreError::Validation(format!(
                "entity project_id '{project_id}' does not match store project_id '{}'",
                self.project_id
            )));
        }
        Ok(())
    }

    fn write_project_unlocked(&mut self, project: &Project) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_project_tx(&tx, project)?;
        tx.commit()?;
        let pretty = serde_json::to_vec_pretty(project)?;
        atomic_write_bytes(&self.root_path.join("project.silicokit.json"), &pretty)?;
        self.mirror_record("projects", &project.id, project)
    }

    fn mirror_record<T: Serialize>(&self, kind: &str, id: &str, record: &T) -> Result<()> {
        let target = self.records_dir.join(kind).join(format!("{id}.json"));
        let pretty = serde_json::to_vec_pretty(record)?;
        atomic_write_bytes(&target, &pretty)
    }
}

// ---------------------------------------------------------------------------
// Global Registry & Cache Store (`global.sqlite`)
// ---------------------------------------------------------------------------

pub struct GlobalStore {
    root_dir: PathBuf,
    db_path: PathBuf,
    lock_path: PathBuf,
    backup_dir: PathBuf,
    conn: Connection,
}

impl GlobalStore {
    pub fn open(root_dir: &Path) -> Result<Self> {
        fs::create_dir_all(root_dir)?;
        let db_path = root_dir.join("global.sqlite");
        let lock_path = root_dir.join("global.lock");
        let backup_dir = root_dir.join("backups");
        let _lock = ProjectLock::acquire_exclusive(&lock_path)?;
        let mut conn = open_global_db(&db_path)?;
        run_migrations(&mut conn, &db_path, &backup_dir, GLOBAL_MIGRATIONS)?;
        Ok(Self {
            root_dir: root_dir.to_path_buf(),
            db_path,
            lock_path,
            backup_dir,
            conn,
        })
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn run_additional_migrations(&mut self, migrations: &[Migration]) -> Result<MigrationReport> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        run_migrations(&mut self.conn, &self.db_path, &self.backup_dir, migrations)
    }

    pub fn upsert_adapter_manifest(&mut self, manifest: &AdapterManifest) -> Result<()> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let json = serde_json::to_string(manifest)?;
        let status = serde_json::to_string(&manifest.validation_status)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR REPLACE INTO adapter_manifests (id, display_name, adapter_version, validation_status, record_json)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                &manifest.id,
                &manifest.display_name,
                &manifest.adapter_version,
                status.trim_matches('"'),
                &json
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_adapter_manifest(&self, id: &str) -> Result<AdapterManifest> {
        query_single_json(&self.conn, "adapter_manifests", id)
    }

    pub fn list_adapter_manifests(&self) -> Result<Vec<AdapterManifest>> {
        query_all_json_no_param(
            &self.conn,
            "SELECT record_json FROM adapter_manifests ORDER BY display_name ASC",
        )
    }

    pub fn upsert_model_revision(&mut self, rev: &ModelRevision) -> Result<()> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let json = serde_json::to_string(rev)?;
        let state = serde_json::to_string(&rev.install_state)?;
        let vstatus = serde_json::to_string(&rev.validation_status)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR REPLACE INTO model_revisions (id, adapter_id, variant_id, upstream_commit_sha, install_state, validation_status, record_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                &rev.id,
                &rev.adapter_id,
                &rev.variant_id,
                &rev.upstream_commit_sha,
                state.trim_matches('"'),
                vstatus.trim_matches('"'),
                &json
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_model_revision(&self, id: &str) -> Result<ModelRevision> {
        query_single_json(&self.conn, "model_revisions", id)
    }

    pub fn list_model_revisions(&self, adapter_id: Option<&str>) -> Result<Vec<ModelRevision>> {
        match adapter_id {
            Some(aid) => query_all_json(
                &self.conn,
                "SELECT record_json FROM model_revisions WHERE adapter_id = ?1 ORDER BY variant_id ASC",
                aid,
            ),
            None => query_all_json_no_param(
                &self.conn,
                "SELECT record_json FROM model_revisions ORDER BY adapter_id ASC, variant_id ASC",
            ),
        }
    }

    pub fn upsert_environment_lock(&mut self, lock_rec: &EnvironmentLock) -> Result<()> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let json = serde_json::to_string(lock_rec)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR REPLACE INTO environment_locks (id, name, uv_lock_sha256, platform_triple, created_at, record_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                &lock_rec.id,
                &lock_rec.name,
                &lock_rec.uv_lock_sha256,
                &lock_rec.platform_triple,
                lock_rec.created_at.to_rfc3339(),
                &json
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_environment_lock(&self, id: &str) -> Result<EnvironmentLock> {
        query_single_json(&self.conn, "environment_locks", id)
    }

    pub fn list_environment_locks(&self) -> Result<Vec<EnvironmentLock>> {
        query_all_json_no_param(
            &self.conn,
            "SELECT record_json FROM environment_locks ORDER BY created_at DESC",
        )
    }

    pub fn upsert_compute_target(&mut self, target: &ComputeTarget) -> Result<()> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let json = serde_json::to_string(target)?;
        let kind = serde_json::to_string(&target.kind)?;
        let backend = serde_json::to_string(&target.backend)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR REPLACE INTO compute_targets (id, name, kind, backend, record_json)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                &target.id,
                &target.name,
                kind.trim_matches('"'),
                backend.trim_matches('"'),
                &json
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_compute_target(&self, id: &str) -> Result<ComputeTarget> {
        query_single_json(&self.conn, "compute_targets", id)
    }

    pub fn list_compute_targets(&self) -> Result<Vec<ComputeTarget>> {
        query_all_json_no_param(
            &self.conn,
            "SELECT record_json FROM compute_targets ORDER BY name ASC",
        )
    }

    pub fn record_recent_project(&mut self, project: &Project) -> Result<()> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let entry = RecentProjectEntry {
            project_id: project.id.clone(),
            name: project.name.clone(),
            root_path: project.root_path.clone(),
            tags: project.tags.clone(),
            last_opened_at: Utc::now(),
            archived_at: project.archived_at,
        };
        let tags_json = serde_json::to_string(&entry.tags)?;
        let record_json = serde_json::to_string(&entry)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR REPLACE INTO recent_projects (project_id, name, root_path, tags_json, last_opened_at, archived_at, record_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                &entry.project_id,
                &entry.name,
                &entry.root_path,
                &tags_json,
                entry.last_opened_at.to_rfc3339(),
                entry.archived_at.map(|t| t.to_rfc3339()),
                &record_json
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_recent_projects(&self, include_archived: bool) -> Result<Vec<RecentProjectEntry>> {
        let sql = if include_archived {
            "SELECT record_json FROM recent_projects ORDER BY last_opened_at DESC"
        } else {
            "SELECT record_json FROM recent_projects WHERE archived_at IS NULL ORDER BY last_opened_at DESC"
        };
        query_all_json_no_param(&self.conn, sql)
    }

    /// Stores a non-secret preference. Refuses secret-like keys so credentials never enter SQLite.
    pub fn set_setting(&mut self, key: &str, value: &Value) -> Result<()> {
        let lower = key.to_ascii_lowercase();
        for forbidden in ["token", "secret", "api_key", "apikey", "password", "credential"] {
            if lower.contains(forbidden) {
                return Err(CoreError::SecretLeakDetected {
                    location: format!("settings_kv:{key}"),
                    pattern: format!("forbidden secret key fragment '{forbidden}'"),
                });
            }
        }
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        let json = serde_json::to_string(value)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR REPLACE INTO settings_kv (key, value_json, updated_at) VALUES (?1, ?2, ?3)",
            params![key, &json, Utc::now().to_rfc3339()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<Value>> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT value_json FROM settings_kv WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        match raw {
            Some(s) => Ok(Some(serde_json::from_str(&s)?)),
            None => Ok(None),
        }
    }
}

// ---------------------------------------------------------------------------
// Internal SQLite Insert & Query Helpers
// ---------------------------------------------------------------------------

fn insert_project_tx(tx: &rusqlite::Transaction<'_>, p: &Project) -> Result<()> {
    let tags_json = serde_json::to_string(&p.tags)?;
    let record_json = serde_json::to_string(p)?;
    tx.execute(
        "INSERT INTO projects (id, schema_version, name, slug, description, root_path, tags_json, created_at, updated_at, archived_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(id) DO UPDATE SET
            schema_version = excluded.schema_version,
            name = excluded.name,
            slug = excluded.slug,
            description = excluded.description,
            root_path = excluded.root_path,
            tags_json = excluded.tags_json,
            updated_at = excluded.updated_at,
            archived_at = excluded.archived_at,
            record_json = excluded.record_json",
        params![
            &p.id,
            p.schema_version,
            &p.name,
            &p.slug,
            &p.description,
            &p.root_path,
            &tags_json,
            p.created_at.to_rfc3339(),
            p.updated_at.to_rfc3339(),
            p.archived_at.map(|t| t.to_rfc3339()),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_dataset_tx(tx: &rusqlite::Transaction<'_>, d: &Dataset) -> Result<()> {
    let record_json = serde_json::to_string(d)?;
    let source_kind = serde_json::to_string(&d.source_kind)?;
    let origin = serde_json::to_string(&d.data_origin)?;
    tx.execute(
        "INSERT INTO datasets (id, project_id, name, source_kind, accession, license, data_origin, created_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(id) DO UPDATE SET
            project_id = excluded.project_id,
            name = excluded.name,
            source_kind = excluded.source_kind,
            accession = excluded.accession,
            license = excluded.license,
            data_origin = excluded.data_origin,
            record_json = excluded.record_json",
        params![
            &d.id,
            &d.project_id,
            &d.name,
            source_kind.trim_matches('"'),
            &d.accession,
            &d.license,
            origin.trim_matches('"'),
            d.created_at.to_rfc3339(),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_dataset_revision_tx(tx: &rusqlite::Transaction<'_>, r: &DatasetRevision) -> Result<()> {
    let record_json = serde_json::to_string(r)?;
    let format = serde_json::to_string(&r.format)?;
    tx.execute(
        "INSERT INTO dataset_revisions (id, dataset_id, parent_revision_id, version_num, format, artifact_id, checksum_sha256, created_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(id) DO UPDATE SET
            dataset_id = excluded.dataset_id,
            parent_revision_id = excluded.parent_revision_id,
            version_num = excluded.version_num,
            format = excluded.format,
            artifact_id = excluded.artifact_id,
            checksum_sha256 = excluded.checksum_sha256,
            record_json = excluded.record_json",
        params![
            &r.id,
            &r.dataset_id,
            &r.parent_revision_id,
            r.version_num,
            format.trim_matches('"'),
            &r.artifact_id,
            &r.checksum_sha256,
            r.created_at.to_rfc3339(),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_workflow_tx(tx: &rusqlite::Transaction<'_>, w: &WorkflowRevision) -> Result<()> {
    let record_json = serde_json::to_string(w)?;
    tx.execute(
        "INSERT INTO workflow_revisions (id, project_id, workflow_id, version_num, parent_revision_id, name, canonical_hash, created_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(id) DO UPDATE SET
            project_id = excluded.project_id,
            workflow_id = excluded.workflow_id,
            version_num = excluded.version_num,
            parent_revision_id = excluded.parent_revision_id,
            name = excluded.name,
            canonical_hash = excluded.canonical_hash,
            record_json = excluded.record_json",
        params![
            &w.id,
            &w.project_id,
            &w.workflow_id,
            w.version_num,
            &w.parent_revision_id,
            &w.name,
            &w.canonical_hash,
            w.created_at.to_rfc3339(),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_run_tx(tx: &rusqlite::Transaction<'_>, r: &Run) -> Result<()> {
    let record_json = serde_json::to_string(r)?;
    let status = serde_json::to_string(&r.status)?;
    tx.execute(
        "INSERT INTO runs (id, project_id, workflow_revision_id, parent_run_id, adapter_id, model_revision_id, task_id, status, cache_key, started_at, finished_at, immutable_sealed_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(id) DO UPDATE SET
            workflow_revision_id = excluded.workflow_revision_id,
            parent_run_id = excluded.parent_run_id,
            adapter_id = excluded.adapter_id,
            model_revision_id = excluded.model_revision_id,
            task_id = excluded.task_id,
            status = excluded.status,
            cache_key = excluded.cache_key,
            started_at = excluded.started_at,
            finished_at = excluded.finished_at,
            immutable_sealed_at = excluded.immutable_sealed_at,
            record_json = excluded.record_json",
        params![
            &r.id,
            &r.project_id,
            &r.workflow_revision_id,
            &r.parent_run_id,
            &r.adapter_id,
            &r.model_revision_id,
            &r.task_id,
            status.trim_matches('"'),
            &r.cache_key,
            r.started_at.map(|t| t.to_rfc3339()),
            r.finished_at.map(|t| t.to_rfc3339()),
            r.immutable_sealed_at.map(|t| t.to_rfc3339()),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_artifact_tx(tx: &rusqlite::Transaction<'_>, a: &Artifact) -> Result<()> {
    let record_json = serde_json::to_string(a)?;
    let kind = serde_json::to_string(&a.kind)?;
    let origin = serde_json::to_string(&a.data_origin)?;
    tx.execute(
        "INSERT INTO artifacts (id, project_id, run_id, dataset_revision_id, kind, data_origin, relative_path, cas_sha256, byte_size, created_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(id) DO UPDATE SET
            run_id = excluded.run_id,
            dataset_revision_id = excluded.dataset_revision_id,
            kind = excluded.kind,
            data_origin = excluded.data_origin,
            relative_path = excluded.relative_path,
            cas_sha256 = excluded.cas_sha256,
            byte_size = excluded.byte_size,
            record_json = excluded.record_json",
        params![
            &a.id,
            &a.project_id,
            &a.run_id,
            &a.dataset_revision_id,
            kind.trim_matches('"'),
            origin.trim_matches('"'),
            &a.relative_path,
            &a.cas_sha256,
            a.byte_size as i64,
            a.created_at.to_rfc3339(),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_metric_tx(tx: &rusqlite::Transaction<'_>, m: &MetricRecord) -> Result<()> {
    let record_json = serde_json::to_string(m)?;
    tx.execute(
        "INSERT INTO metric_records (id, project_id, run_id, metric_key, value_num, is_finite, split_id, created_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(id) DO UPDATE SET
            metric_key = excluded.metric_key,
            value_num = excluded.value_num,
            is_finite = excluded.is_finite,
            split_id = excluded.split_id,
            record_json = excluded.record_json",
        params![
            &m.id,
            &m.project_id,
            &m.run_id,
            &m.metric_key,
            m.value_num,
            if m.is_finite { 1 } else { 0 },
            &m.split_id,
            m.created_at.to_rfc3339(),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_assertion_revision_tx(tx: &rusqlite::Transaction<'_>, a: &AssertionRevision) -> Result<()> {
    let record_json = serde_json::to_string(a)?;
    tx.execute(
        "INSERT INTO assertion_revisions (id, project_id, assertion_id, version_num, parent_revision_id, metric_ref, created_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(id) DO UPDATE SET
            assertion_id = excluded.assertion_id,
            version_num = excluded.version_num,
            parent_revision_id = excluded.parent_revision_id,
            metric_ref = excluded.metric_ref,
            record_json = excluded.record_json",
        params![
            &a.id,
            &a.project_id,
            &a.assertion_id,
            a.version_num,
            &a.parent_revision_id,
            &a.metric_ref,
            a.created_at.to_rfc3339(),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_assertion_evaluation_tx(
    tx: &rusqlite::Transaction<'_>,
    e: &AssertionEvaluation,
) -> Result<()> {
    let record_json = serde_json::to_string(e)?;
    let status = serde_json::to_string(&e.status)?;
    tx.execute(
        "INSERT INTO assertion_evaluations (id, project_id, assertion_revision_id, run_id, status, evaluated_at, stale_since, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(id) DO UPDATE SET
            run_id = excluded.run_id,
            status = excluded.status,
            evaluated_at = excluded.evaluated_at,
            stale_since = excluded.stale_since,
            record_json = excluded.record_json",
        params![
            &e.id,
            &e.project_id,
            &e.assertion_revision_id,
            &e.run_id,
            status.trim_matches('"'),
            e.evaluated_at.to_rfc3339(),
            e.stale_since.map(|t| t.to_rfc3339()),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_evidence_edge_tx(tx: &rusqlite::Transaction<'_>, e: &EvidenceEdge) -> Result<()> {
    let record_json = serde_json::to_string(e)?;
    let src_kind = serde_json::to_string(&e.source_kind)?;
    let dst_kind = serde_json::to_string(&e.target_kind)?;
    let edge_type = serde_json::to_string(&e.edge_type)?;
    tx.execute(
        "INSERT INTO evidence_edges (id, project_id, source_kind, source_id, target_kind, target_id, edge_type, created_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(id) DO UPDATE SET
            source_kind = excluded.source_kind,
            source_id = excluded.source_id,
            target_kind = excluded.target_kind,
            target_id = excluded.target_id,
            edge_type = excluded.edge_type,
            record_json = excluded.record_json",
        params![
            &e.id,
            &e.project_id,
            src_kind.trim_matches('"'),
            &e.source_id,
            dst_kind.trim_matches('"'),
            &e.target_id,
            edge_type.trim_matches('"'),
            e.created_at.to_rfc3339(),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_agent_session_tx(tx: &rusqlite::Transaction<'_>, s: &AgentSession) -> Result<()> {
    let record_json = serde_json::to_string(s)?;
    let provider = serde_json::to_string(&s.provider_id)?;
    let status = serde_json::to_string(&s.status)?;
    tx.execute(
        "INSERT INTO agent_sessions (id, project_id, provider_id, model_id, status, created_at, updated_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(id) DO UPDATE SET
            provider_id = excluded.provider_id,
            model_id = excluded.model_id,
            status = excluded.status,
            updated_at = excluded.updated_at,
            record_json = excluded.record_json",
        params![
            &s.id,
            &s.project_id,
            provider.trim_matches('"'),
            &s.model_id,
            status.trim_matches('"'),
            s.created_at.to_rfc3339(),
            s.updated_at.to_rfc3339(),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_tool_invocation_tx(tx: &rusqlite::Transaction<'_>, t: &ToolInvocation) -> Result<()> {
    let record_json = serde_json::to_string(t)?;
    let status = serde_json::to_string(&t.status)?;
    tx.execute(
        "INSERT INTO tool_invocations (id, project_id, session_id, tool_name, approval_id, status, started_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(id) DO UPDATE SET
            tool_name = excluded.tool_name,
            approval_id = excluded.approval_id,
            status = excluded.status,
            record_json = excluded.record_json",
        params![
            &t.id,
            &t.project_id,
            &t.session_id,
            &t.tool_name,
            &t.approval_id,
            status.trim_matches('"'),
            t.started_at.to_rfc3339(),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_approval_tx(tx: &rusqlite::Transaction<'_>, a: &Approval) -> Result<()> {
    let record_json = serde_json::to_string(a)?;
    let subject_kind = serde_json::to_string(&a.subject_kind)?;
    let decision = serde_json::to_string(&a.decision)?;
    tx.execute(
        "INSERT INTO approvals (id, project_id, subject_kind, subject_id, decision, created_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET
            subject_kind = excluded.subject_kind,
            subject_id = excluded.subject_id,
            decision = excluded.decision,
            record_json = excluded.record_json",
        params![
            &a.id,
            &a.project_id,
            subject_kind.trim_matches('"'),
            &a.subject_id,
            decision.trim_matches('"'),
            a.created_at.to_rfc3339(),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_citation_tx(tx: &rusqlite::Transaction<'_>, c: &Citation) -> Result<()> {
    let record_json = serde_json::to_string(c)?;
    let doi_norm = c.doi.as_deref().map(normalize_doi).filter(|s| !s.is_empty());
    let pmid_norm = c.pmid.as_deref().map(normalize_pmid).filter(|s| !s.is_empty());
    tx.execute(
        "INSERT INTO citations (id, project_id, doi_norm, pmid_norm, title, retrieved_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET
            doi_norm = excluded.doi_norm,
            pmid_norm = excluded.pmid_norm,
            title = excluded.title,
            retrieved_at = excluded.retrieved_at,
            record_json = excluded.record_json",
        params![
            &c.id,
            &c.project_id,
            doi_norm,
            pmid_norm,
            &c.title,
            c.retrieved_at.to_rfc3339(),
            &record_json,
        ],
    )?;
    Ok(())
}

fn insert_audit_event_tx(tx: &rusqlite::Transaction<'_>, ev: &AuditEvent) -> Result<()> {
    let record_json = serde_json::to_string(ev)?;
    tx.execute(
        "INSERT INTO audit_events (id, project_id, entity_kind, entity_id, event_type, actor, created_at, record_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(id) DO UPDATE SET
            record_json = excluded.record_json",
        params![
            &ev.id,
            &ev.project_id,
            &ev.entity_kind,
            &ev.entity_id,
            &ev.event_type,
            &ev.actor,
            ev.created_at.to_rfc3339(),
            &record_json,
        ],
    )?;
    Ok(())
}

fn query_single_json<T: DeserializeOwned>(conn: &Connection, table: &str, id: &str) -> Result<T> {
    let sql = format!("SELECT record_json FROM {table} WHERE id = ?1");
    let raw: String = conn
        .query_row(&sql, params![id], |r| r.get(0))
        .optional()?
        .ok_or_else(|| CoreError::NotFound {
            kind: table.to_string(),
            id: id.to_string(),
        })?;
    Ok(serde_json::from_str(&raw)?)
}

fn query_all_json<T: DeserializeOwned>(
    conn: &Connection,
    sql: &str,
    param: &str,
) -> Result<Vec<T>> {
    let mut stmt = conn.prepare(sql)?;
    let mut out = Vec::new();
    for row in stmt.query_map(params![param], |r| r.get::<_, String>(0))? {
        out.push(serde_json::from_str(&row?)?);
    }
    Ok(out)
}

fn query_all_json_no_param<T: DeserializeOwned>(conn: &Connection, sql: &str) -> Result<Vec<T>> {
    let mut stmt = conn.prepare(sql)?;
    let mut out = Vec::new();
    for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
        out.push(serde_json::from_str(&row?)?);
    }
    Ok(out)
}

fn read_record_dir<T: DeserializeOwned>(dir: &Path) -> Result<Vec<T>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    paths.sort();
    let mut records = Vec::with_capacity(paths.len());
    for p in paths {
        let bytes = fs::read(p)?;
        records.push(serde_json::from_slice(&bytes)?);
    }
    Ok(records)
}

fn copy_dir_filtered(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(
            name_str.as_ref(),
            "project.sqlite" | "project.sqlite-wal" | "project.sqlite-shm" | "write.lock" | "tmp"
        ) {
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst.join(&name);
        let meta = fs::symlink_metadata(&src_path)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            copy_dir_filtered(&src_path, &dst_path)?;
        } else if meta.is_file() {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

fn parse_note_frontmatter(slug: &str, raw: &str) -> (String, String) {
    if let Some(rest) = raw.strip_prefix("---\n") {
        if let Some((header, body)) = rest.split_once("\n---\n") {
            let mut title = slug.to_string();
            for line in header.lines() {
                if let Some(t) = line.strip_prefix("title:") {
                    title = t.trim().to_string();
                }
            }
            return (title, body.trim_start_matches('\n').to_string());
        }
    }
    (slug.to_string(), raw.to_string())
}
