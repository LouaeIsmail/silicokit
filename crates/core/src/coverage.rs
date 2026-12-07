use crate::error::{CoreError, Result};
use crate::storage::{open_project_db, ProjectLock};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MANDATORY_COVERAGE_DISCLAIMER: &str = "Coverage reflects only the bounded local catalog snapshot (source revision & refresh date shown). 'no_indexed_match' indicates absence from this local index — it does NOT establish biological novelty or absence of published literature.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageMatchStatus {
    MeasuredExact,
    MeasuredPartial,
    NoIndexedMatch,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageCatalogSource {
    pub source_id: String,
    pub name: String,
    pub source_url: String,
    pub revision: String,
    pub license: String,
    pub refreshed_at: DateTime<Utc>,
    pub record_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoverageEntry {
    pub id: String,
    pub source_id: String,
    pub source_revision: String,
    pub accession: String,
    pub cell_context: String,
    pub perturbation: String,
    pub perturbation_modality: String,
    pub assay: String,
    pub organism: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dose: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timepoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell_count: Option<u64>,
    pub license: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publication_doi: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publication_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageQuery {
    pub cell_context: Option<String>,
    pub perturbation: Option<String>,
    pub assay: Option<String>,
    pub organism: Option<String>,
    pub dose: Option<String>,
    pub timepoint: Option<String>,
    pub source_id: Option<String>,
    pub free_text: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoverageMatchHit {
    pub entry: CoverageEntry,
    pub match_status: CoverageMatchStatus,
    pub match_reasons: Vec<String>,
    pub mismatches: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoverageSearchResult {
    pub overall_status: CoverageMatchStatus,
    pub disclaimer: String,
    pub catalog_sources: Vec<CoverageCatalogSource>,
    pub hits: Vec<CoverageMatchHit>,
    pub total_indexed_entries: usize,
}

/// Prefilled manual experiment draft produced from a compatible coverage catalog entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompatibleExperimentDraft {
    pub compatible: bool,
    pub compatibility_reason: String,
    pub adapter_id: Option<String>,
    pub task_id: Option<String>,
    pub decoder_id: Option<String>,
    pub cell_context: String,
    pub perturbation: String,
    pub perturbation_modality: String,
    pub assay: String,
    pub organism: String,
    pub source_accession: String,
    pub source_revision: String,
    pub citation_doi: Option<String>,
    pub prefilled_params: BTreeMap<String, Value>,
}

/// Local cached SQLite + FTS5 index of declared public perturbation datasets (M09).
pub struct CoverageIndex {
    db_path: PathBuf,
    lock_path: PathBuf,
    conn: Connection,
    fts5_enabled: bool,
}

impl CoverageIndex {
    pub fn open(db_path: &Path) -> Result<Self> {
        let lock_path = db_path.with_extension("lock");
        let _lock = ProjectLock::acquire_exclusive(&lock_path)?;
        let conn = open_project_db(db_path)?;

        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS coverage_sources (
                source_id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                source_url TEXT NOT NULL,
                revision TEXT NOT NULL,
                license TEXT NOT NULL,
                refreshed_at TEXT NOT NULL,
                record_count INTEGER NOT NULL,
                record_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS coverage_entries (
                id TEXT PRIMARY KEY,
                source_id TEXT NOT NULL REFERENCES coverage_sources(source_id) ON DELETE CASCADE,
                source_revision TEXT NOT NULL,
                accession TEXT NOT NULL,
                cell_context TEXT NOT NULL,
                cell_context_norm TEXT NOT NULL,
                perturbation TEXT NOT NULL,
                perturbation_norm TEXT NOT NULL,
                perturbation_modality TEXT NOT NULL,
                assay TEXT NOT NULL,
                assay_norm TEXT NOT NULL,
                organism TEXT NOT NULL,
                organism_norm TEXT NOT NULL,
                dose TEXT,
                timepoint TEXT,
                license TEXT NOT NULL,
                publication_doi TEXT,
                record_json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_cov_pert ON coverage_entries(perturbation_norm);
            CREATE INDEX IF NOT EXISTS idx_cov_ctx ON coverage_entries(cell_context_norm);
            CREATE INDEX IF NOT EXISTS idx_cov_assay ON coverage_entries(assay_norm);
            CREATE INDEX IF NOT EXISTS idx_cov_org ON coverage_entries(organism_norm);
            "#,
        )?;

        let fts5_enabled = conn
            .execute_batch(
                r#"
                CREATE VIRTUAL TABLE IF NOT EXISTS coverage_fts USING fts5(
                    entry_id UNINDEXED,
                    accession,
                    cell_context,
                    perturbation,
                    assay,
                    organism,
                    publication_title
                );
                "#,
            )
            .is_ok();

        Ok(Self {
            db_path: db_path.to_path_buf(),
            lock_path,
            conn,
            fts5_enabled,
        })
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn fts5_enabled(&self) -> bool {
        self.fts5_enabled
    }

    /// Atomically replaces all indexed entries for a declared catalog source snapshot.
    pub fn upsert_catalog_snapshot(
        &mut self,
        mut source: CoverageCatalogSource,
        entries: &[CoverageEntry],
    ) -> Result<CoverageCatalogSource> {
        let _lock = ProjectLock::acquire_exclusive(&self.lock_path)?;
        source.record_count = entries.len();
        let src_json = serde_json::to_string(&source)?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if self.fts5_enabled {
            tx.execute(
                "DELETE FROM coverage_fts WHERE entry_id IN (SELECT id FROM coverage_entries WHERE source_id = ?1)",
                params![&source.source_id],
            )?;
        }
        tx.execute(
            "DELETE FROM coverage_entries WHERE source_id = ?1",
            params![&source.source_id],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO coverage_sources (source_id, name, source_url, revision, license, refreshed_at, record_count, record_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                &source.source_id,
                &source.name,
                &source.source_url,
                &source.revision,
                &source.license,
                source.refreshed_at.to_rfc3339(),
                source.record_count as i64,
                &src_json
            ],
        )?;

        for e in entries {
            if e.source_id != source.source_id {
                return Err(CoreError::Validation(format!(
                    "coverage entry '{}' source_id '{}' does not match snapshot source_id '{}'",
                    e.id, e.source_id, source.source_id
                )));
            }
            let e_json = serde_json::to_string(e)?;
            tx.execute(
                "INSERT OR REPLACE INTO coverage_entries (
                    id, source_id, source_revision, accession,
                    cell_context, cell_context_norm, perturbation, perturbation_norm,
                    perturbation_modality, assay, assay_norm, organism, organism_norm,
                    dose, timepoint, license, publication_doi, record_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
                params![
                    &e.id,
                    &e.source_id,
                    &e.source_revision,
                    &e.accession,
                    &e.cell_context,
                    norm(&e.cell_context),
                    &e.perturbation,
                    norm(&e.perturbation),
                    &e.perturbation_modality,
                    &e.assay,
                    norm(&e.assay),
                    &e.organism,
                    norm(&e.organism),
                    &e.dose,
                    &e.timepoint,
                    &e.license,
                    &e.publication_doi,
                    &e_json
                ],
            )?;

            if self.fts5_enabled {
                tx.execute(
                    "INSERT INTO coverage_fts (entry_id, accession, cell_context, perturbation, assay, organism, publication_title)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        &e.id,
                        &e.accession,
                        &e.cell_context,
                        &e.perturbation,
                        &e.assay,
                        &e.organism,
                        e.publication_title.as_deref().unwrap_or("")
                    ],
                )?;
            }
        }
        tx.commit()?;
        Ok(source)
    }

    pub fn list_sources(&self) -> Result<Vec<CoverageCatalogSource>> {
        let mut stmt = self
            .conn
            .prepare("SELECT record_json FROM coverage_sources ORDER BY name ASC")?;
        let mut out = Vec::new();
        for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
            out.push(serde_json::from_str(&row?)?);
        }
        Ok(out)
    }

    pub fn total_entries(&self) -> Result<usize> {
        let count: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM coverage_entries", [], |r| r.get(0))?;
        Ok(count.max(0) as usize)
    }

    /// Searches the local cached perturbation catalog, returning honest classification:
    /// `measured_exact`, `measured_partial`, `no_indexed_match`, or `unknown`,
    /// always paired with `MANDATORY_COVERAGE_DISCLAIMER`.
    pub fn search(&self, query: &CoverageQuery) -> Result<CoverageSearchResult> {
        let catalog_sources = self.list_sources()?;
        let total_indexed_entries = self.total_entries()?;

        let q_ctx = clean_opt(&query.cell_context);
        let q_pert = clean_opt(&query.perturbation);
        let q_assay = clean_opt(&query.assay);
        let q_org = clean_opt(&query.organism);
        let q_dose = clean_opt(&query.dose);
        let q_time = clean_opt(&query.timepoint);
        let q_src = clean_opt(&query.source_id);
        let q_text = clean_opt(&query.free_text);

        // Unidentifiable / empty or explicitly "unknown" identifier returns `Unknown` (never guessing).
        let is_unmapped_id = |s: &Option<String>| {
            s.as_deref()
                .map(|v| matches!(v, "unknown" | "unmapped" | "na" | "n/a" | "?"))
                .unwrap_or(false)
        };
        if (q_ctx.is_none() && q_pert.is_none() && q_assay.is_none() && q_text.is_none())
            || is_unmapped_id(&q_pert)
            || is_unmapped_id(&q_ctx)
        {
            return Ok(CoverageSearchResult {
                overall_status: CoverageMatchStatus::Unknown,
                disclaimer: MANDATORY_COVERAGE_DISCLAIMER.to_string(),
                catalog_sources,
                hits: Vec::new(),
                total_indexed_entries,
            });
        }

        // Candidate retrieval via FTS5 (when free_text is set and FTS5 is available) or indexed SQL.
        let candidates: Vec<CoverageEntry> = if let (Some(ref text), true) = (&q_text, self.fts5_enabled) {
            let fts_term = sanitize_fts_query(text);
            let mut stmt = self.conn.prepare(
                "SELECT e.record_json FROM coverage_fts f
                 JOIN coverage_entries e ON e.id = f.entry_id
                 WHERE coverage_fts MATCH ?1
                 LIMIT 200",
            )?;
            let mut list = Vec::new();
            for row in stmt.query_map(params![fts_term], |r| r.get::<_, String>(0))? {
                list.push(serde_json::from_str(&row?)?);
            }
            list
        } else {
            let mut stmt = self
                .conn
                .prepare("SELECT record_json FROM coverage_entries ORDER BY accession ASC, id ASC")?;
            let mut list = Vec::new();
            for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
                list.push(serde_json::from_str(&row?)?);
            }
            list
        };

        let mut hits = Vec::new();
        for entry in candidates {
            if let Some(ref src) = q_src {
                if norm(&entry.source_id) != *src {
                    continue;
                }
            }
            if let Some(ref text) = q_text {
                if !self.fts5_enabled {
                    let hay = format!(
                        "{} {} {} {} {} {}",
                        entry.accession,
                        entry.cell_context,
                        entry.perturbation,
                        entry.assay,
                        entry.organism,
                        entry.publication_title.as_deref().unwrap_or("")
                    )
                    .to_ascii_lowercase();
                    if !hay.contains(text) {
                        continue;
                    }
                }
            }

            let mut reasons = Vec::new();
            let mut mismatches = Vec::new();
            let mut matched_any_core = false;

            if let Some(ref p) = q_pert {
                if norm(&entry.perturbation) == *p {
                    reasons.push(format!("perturbation exact match: {}", entry.perturbation));
                    matched_any_core = true;
                } else {
                    mismatches.push(format!(
                        "perturbation differs (queried '{p}', indexed '{}')",
                        entry.perturbation
                    ));
                }
            }

            if let Some(ref c) = q_ctx {
                if norm(&entry.cell_context) == *c {
                    reasons.push(format!("cell_context exact match: {}", entry.cell_context));
                    matched_any_core = true;
                } else {
                    mismatches.push(format!(
                        "cell_context differs (queried '{c}', indexed '{}')",
                        entry.cell_context
                    ));
                }
            }

            if let Some(ref a) = q_assay {
                if norm(&entry.assay) == *a {
                    reasons.push(format!("assay exact match: {}", entry.assay));
                    matched_any_core = true;
                } else {
                    mismatches.push(format!(
                        "assay differs (queried '{a}', indexed '{}')",
                        entry.assay
                    ));
                }
            }

            if let Some(ref o) = q_org {
                if norm(&entry.organism) == *o {
                    reasons.push(format!("organism exact match: {}", entry.organism));
                } else {
                    mismatches.push(format!(
                        "organism differs (queried '{o}', indexed '{}')",
                        entry.organism
                    ));
                }
            }

            if let Some(ref d) = q_dose {
                match entry.dose.as_deref().map(norm) {
                    Some(ref ed) if ed == d => {
                        reasons.push(format!("dose exact match: {}", entry.dose.as_deref().unwrap_or("")));
                    }
                    Some(ed) => mismatches.push(format!("dose differs (queried '{d}', indexed '{ed}')")),
                    None => mismatches.push("dose not documented in catalog entry".into()),
                }
            }

            if let Some(ref t) = q_time {
                match entry.timepoint.as_deref().map(norm) {
                    Some(ref et) if et == t => {
                        reasons.push(format!(
                            "timepoint exact match: {}",
                            entry.timepoint.as_deref().unwrap_or("")
                        ));
                    }
                    Some(et) => {
                        mismatches.push(format!("timepoint differs (queried '{t}', indexed '{et}')"))
                    }
                    None => mismatches.push("timepoint not documented in catalog entry".into()),
                }
            }

            if q_text.is_some() && !matched_any_core && reasons.is_empty() {
                reasons.push("matched full-text search".into());
                matched_any_core = true;
            }

            if !matched_any_core {
                continue;
            }

            // Require cell_context + perturbation (or all queried fields) to match for MeasuredExact.
            let status = if mismatches.is_empty() {
                CoverageMatchStatus::MeasuredExact
            } else {
                CoverageMatchStatus::MeasuredPartial
            };

            hits.push(CoverageMatchHit {
                entry,
                match_status: status,
                match_reasons: reasons,
                mismatches,
            });
        }

        hits.sort_by_key(|h| match h.match_status {
            CoverageMatchStatus::MeasuredExact => 0,
            CoverageMatchStatus::MeasuredPartial => 1,
            CoverageMatchStatus::Unknown => 2,
            CoverageMatchStatus::NoIndexedMatch => 3,
        });

        let limit = query.limit.unwrap_or(50);
        hits.truncate(limit);

        let overall_status = if hits
            .iter()
            .any(|h| h.match_status == CoverageMatchStatus::MeasuredExact)
        {
            CoverageMatchStatus::MeasuredExact
        } else if !hits.is_empty() {
            CoverageMatchStatus::MeasuredPartial
        } else {
            CoverageMatchStatus::NoIndexedMatch
        };

        Ok(CoverageSearchResult {
            overall_status,
            disclaimer: MANDATORY_COVERAGE_DISCLAIMER.to_string(),
            catalog_sources,
            hits,
            total_indexed_entries,
        })
    }
}

/// Prefills a compatible manual experiment draft from a coverage entry.
/// Never pretends an incompatible species/assay/modality pairing is compatible!
pub fn prefill_compatible_experiment_draft(entry: &CoverageEntry) -> CompatibleExperimentDraft {
    let org_l = entry.organism.to_ascii_lowercase();
    let assay_l = entry.assay.to_ascii_lowercase();
    let mod_l = entry.perturbation_modality.to_ascii_lowercase();
    let is_human = org_l.contains("human") || org_l.contains("homo sapiens");
    let is_rna = assay_l.contains("rna") || assay_l.contains("perturb") || assay_l.contains("transcript");

    let mut params = BTreeMap::new();
    params.insert("cell_context".into(), Value::String(entry.cell_context.clone()));
    params.insert("perturbation".into(), Value::String(entry.perturbation.clone()));
    if let Some(ref d) = entry.dose {
        params.insert("dose".into(), Value::String(d.clone()));
    }
    if let Some(ref t) = entry.timepoint {
        params.insert("timepoint".into(), Value::String(t.clone()));
    }

    if is_human && is_rna {
        let decoder = if mod_l.contains("crispr") || mod_l.contains("genetic") {
            Some("nadig/replogle".to_string())
        } else if mod_l.contains("drug") || mod_l.contains("small_molecule") || mod_l.contains("chemical") {
            Some("tahoe".to_string())
        } else if mod_l.contains("cytokine") || mod_l.contains("clinical") {
            Some("parse".to_string())
        } else {
            None
        };

        if let Some(dec) = decoder {
            params.insert("decoder_id".into(), Value::String(dec.clone()));
            return CompatibleExperimentDraft {
                compatible: true,
                compatibility_reason: format!(
                    "Human transcriptomic perturbation ({}) maps to CellGemma E4B decoder '{dec}'; verify gene vocabulary and matched controls in M06 preflight.",
                    entry.perturbation_modality
                ),
                adapter_id: Some("cellgemma-e4b".into()),
                task_id: Some("perturbation_prediction".into()),
                decoder_id: Some(dec),
                cell_context: entry.cell_context.clone(),
                perturbation: entry.perturbation.clone(),
                perturbation_modality: entry.perturbation_modality.clone(),
                assay: entry.assay.clone(),
                organism: entry.organism.clone(),
                source_accession: entry.accession.clone(),
                source_revision: entry.source_revision.clone(),
                citation_doi: entry.publication_doi.clone(),
                prefilled_params: params,
            };
        }
    }

    CompatibleExperimentDraft {
        compatible: false,
        compatibility_reason: format!(
            "Entry ({}, {}, {}) has no verified built-in CellGemma decoder pairing; inspect metadata or configure a compatible adapter manually.",
            entry.organism, entry.assay, entry.perturbation_modality
        ),
        adapter_id: None,
        task_id: None,
        decoder_id: None,
        cell_context: entry.cell_context.clone(),
        perturbation: entry.perturbation.clone(),
        perturbation_modality: entry.perturbation_modality.clone(),
        assay: entry.assay.clone(),
        organism: entry.organism.clone(),
        source_accession: entry.accession.clone(),
        source_revision: entry.source_revision.clone(),
        citation_doi: entry.publication_doi.clone(),
        prefilled_params: params,
    }
}

fn norm(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

fn clean_opt(opt: &Option<String>) -> Option<String> {
    opt.as_deref().map(norm).filter(|s| !s.is_empty())
}

fn sanitize_fts_query(raw: &str) -> String {
    let tokens: Vec<String> = raw
        .split_whitespace()
        .map(|tok| {
            let clean: String = tok
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                .collect();
            clean
        })
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{t}\""))
        .collect();
    if tokens.is_empty() {
        "\"\"".to_string()
    } else {
        tokens.join(" ")
    }
}
