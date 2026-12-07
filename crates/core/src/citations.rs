use crate::domain::{new_id, Citation, CitationSourceApi, EntityId, SCHEMA_VERSION};
use crate::error::{CoreError, Result};
use crate::store::{normalize_doi, normalize_pmid, ProjectStore};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Draft input for adding a primary bibliographic citation to the local reference manager (M14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CitationDraft {
    pub doi: Option<String>,
    pub pmid: Option<String>,
    pub arxiv_id: Option<String>,
    pub title: String,
    pub authors: Vec<String>,
    pub venue: Option<String>,
    pub year: Option<u32>,
    pub url: Option<String>,
    pub source_api: CitationSourceApi,
    pub retrieved_at: Option<DateTime<Utc>>,
    pub license: Option<String>,
    pub local_artifact_id: Option<EntityId>,
    pub notes: Option<String>,
    #[serde(default)]
    pub linked_entity_ids: Vec<EntityId>,
}

/// Distinct, explicitly labeled non-primary agent interpretation note (M14).
/// Never stored in the `citations` table as primary peer-reviewed literature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentLiteratureSummary {
    pub id: EntityId,
    pub session_id: EntityId,
    pub model_id: String,
    pub cited_citation_ids: Vec<EntityId>,
    pub summary_markdown: String,
    pub is_primary_literature: bool,
    pub generated_at: DateTime<Utc>,
}

impl AgentLiteratureSummary {
    pub fn new(
        session_id: EntityId,
        model_id: impl Into<String>,
        cited_citation_ids: Vec<EntityId>,
        summary_markdown: impl Into<String>,
    ) -> Self {
        Self {
            id: new_id("agsum"),
            session_id,
            model_id: model_id.into(),
            cited_citation_ids,
            summary_markdown: summary_markdown.into(),
            is_primary_literature: false,
            generated_at: Utc::now(),
        }
    }
}

/// Adds or deduplicates a citation in `ProjectStore` by normalized DOI or PMID,
/// preserving bibliographic provenance, retrieval date, license rights, notes,
/// and entity links to workflow nodes or assertions (M14).
pub fn add_or_merge_citation(store: &mut ProjectStore, draft: CitationDraft) -> Result<Citation> {
    if draft.title.trim().is_empty() {
        return Err(CoreError::Validation(
            "citation title cannot be empty".into(),
        ));
    }

    let citation = Citation {
        id: new_id("cit"),
        schema_version: SCHEMA_VERSION,
        project_id: store.project_id().to_string(),
        doi: draft
            .doi
            .as_deref()
            .map(normalize_doi)
            .filter(|s| !s.is_empty()),
        pmid: draft
            .pmid
            .as_deref()
            .map(normalize_pmid)
            .filter(|s| !s.is_empty()),
        arxiv_id: draft
            .arxiv_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        title: draft.title.trim().to_string(),
        authors: draft.authors,
        venue: draft.venue,
        year: draft.year,
        url: draft.url,
        source_api: draft.source_api,
        retrieved_at: draft.retrieved_at.unwrap_or_else(Utc::now),
        license: draft.license,
        local_artifact_id: draft.local_artifact_id,
        notes: draft.notes,
        linked_entity_ids: draft.linked_entity_ids,
    };

    store.upsert_citation_dedup(&citation)
}

/// Links an existing citation to a workflow node, assertion revision, run, or dataset entity.
pub fn link_citation_to_entity(
    store: &mut ProjectStore,
    citation_id: &str,
    entity_id: &str,
) -> Result<Citation> {
    let trimmed = entity_id.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Validation(
            "entity_id to link cannot be empty".into(),
        ));
    }
    let mut cit = store.get_citation(citation_id)?;
    if !cit.linked_entity_ids.iter().any(|id| id == trimmed) {
        cit.linked_entity_ids.push(trimmed.to_string());
    }
    store.replace_citation_links(citation_id, cit.linked_entity_ids)
}

/// Removes an entity link from an existing saved citation.
pub fn unlink_citation_from_entity(
    store: &mut ProjectStore,
    citation_id: &str,
    entity_id: &str,
) -> Result<Citation> {
    let trimmed = entity_id.trim();
    let cit = store.get_citation(citation_id)?;
    let remaining: Vec<EntityId> = cit
        .linked_entity_ids
        .into_iter()
        .filter(|id| id != trimmed)
        .collect();
    store.replace_citation_links(citation_id, remaining)
}

/// Permanently removes a saved citation from `ProjectStore` (SQLite + JSON mirror).
pub fn remove_citation(store: &mut ProjectStore, citation_id: &str) -> Result<bool> {
    store.delete_citation(citation_id)
}

/// Searches local citations by text across title, authors, venue, DOI, PMID, and notes.
pub fn search_citations(store: &ProjectStore, query: &str) -> Result<Vec<Citation>> {
    let q = query.trim().to_ascii_lowercase();
    let all = store.list_citations()?;
    if q.is_empty() {
        return Ok(all);
    }
    Ok(all
        .into_iter()
        .filter(|c| {
            c.title.to_ascii_lowercase().contains(&q)
                || c.authors
                    .iter()
                    .any(|a| a.to_ascii_lowercase().contains(&q))
                || c.doi
                    .as_deref()
                    .map(|d| d.to_ascii_lowercase().contains(&q))
                    .unwrap_or(false)
                || c.pmid
                    .as_deref()
                    .map(|p| p.to_ascii_lowercase().contains(&q))
                    .unwrap_or(false)
                || c.venue
                    .as_deref()
                    .map(|v| v.to_ascii_lowercase().contains(&q))
                    .unwrap_or(false)
                || c.notes
                    .as_deref()
                    .map(|n| n.to_ascii_lowercase().contains(&q))
                    .unwrap_or(false)
        })
        .collect())
}

/// Returns all citations linked to a specific workflow node or assertion entity ID.
pub fn citations_for_entity(store: &ProjectStore, entity_id: &str) -> Result<Vec<Citation>> {
    Ok(store
        .list_citations()?
        .into_iter()
        .filter(|c| c.linked_entity_ids.iter().any(|id| id == entity_id))
        .collect())
}

/// Resolves the canonical `https://` publication URL for a citation when available.
pub fn citation_resolved_url(citation: &Citation) -> Option<String> {
    if let Some(ref url) = citation.url {
        let trimmed = url.trim();
        if trimmed.starts_with("https://") {
            return Some(trimmed.to_string());
        }
    }
    if let Some(ref doi) = citation.doi {
        let norm = normalize_doi(doi);
        if !norm.is_empty() {
            return Some(format!("https://doi.org/{norm}"));
        }
    }
    if let Some(ref pmid) = citation.pmid {
        let norm = normalize_pmid(pmid);
        if !norm.is_empty() {
            return Some(format!("https://pubmed.ncbi.nlm.nih.gov/{norm}/"));
        }
    }
    if let Some(ref arxiv) = citation.arxiv_id {
        let trimmed = arxiv.trim();
        if !trimmed.is_empty() {
            return Some(format!("https://arxiv.org/abs/{trimmed}"));
        }
    }
    None
}

fn sanitize_bibtex_key_token(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn extract_surname(author: &str) -> String {
    let trimmed = author.trim();
    if let Some((before_comma, _)) = trimmed.split_once(',') {
        let tok = sanitize_bibtex_key_token(before_comma);
        if !tok.is_empty() {
            return tok;
        }
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.len() >= 2 {
        // PubMed style "Adamson B" -> surname is first token when second token is short initials.
        let last = parts[parts.len() - 1];
        if last.len() <= 3 && last.chars().all(|c| c.is_ascii_uppercase() || c == '.') {
            let tok = sanitize_bibtex_key_token(parts[0]);
            if !tok.is_empty() {
                return tok;
            }
        }
        let tok = sanitize_bibtex_key_token(last);
        if !tok.is_empty() {
            return tok;
        }
    }
    sanitize_bibtex_key_token(trimmed)
}

fn build_bibtex_base_key(citation: &Citation) -> String {
    const STOP_WORDS: &[&str] = &[
        "a", "an", "the", "of", "in", "on", "for", "and", "or", "to", "with", "by", "from", "at",
    ];
    let author_part = citation
        .authors
        .first()
        .map(|a| extract_surname(a))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "ref".to_string());
    let year_part = citation
        .year
        .map(|y| y.to_string())
        .unwrap_or_else(|| "nd".to_string());
    let title_word = citation
        .title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(|w| w.to_ascii_lowercase())
        .find(|w| w.len() >= 3 && !STOP_WORDS.contains(&w.as_str()))
        .unwrap_or_else(|| "paper".to_string());
    format!("{author_part}{year_part}{title_word}")
}

fn escape_bibtex_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str(r"\textbackslash{}"),
            '{' => out.push_str(r"\{"),
            '}' => out.push_str(r"\}"),
            '%' => out.push_str(r"\%"),
            '&' => out.push_str(r"\&"),
            '#' => out.push_str(r"\#"),
            '$' => out.push_str(r"\$"),
            '\r' | '\n' => out.push(' '),
            other => out.push(other),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn format_citation_bibtex_with_key(citation: &Citation, key: &str) -> String {
    let entry_type = if citation
        .venue
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some()
    {
        "article"
    } else {
        "misc"
    };

    let mut lines = Vec::new();
    lines.push(format!("@{entry_type}{{{key},"));
    lines.push(format!("  title = {{{{{}}}}},", escape_bibtex_value(&citation.title)));
    if !citation.authors.is_empty() {
        let authors_joined = citation
            .authors
            .iter()
            .map(|a| escape_bibtex_value(a))
            .filter(|a| !a.is_empty())
            .collect::<Vec<_>>()
            .join(" and ");
        if !authors_joined.is_empty() {
            lines.push(format!("  author = {{{authors_joined}}},"));
        }
    }
    if let Some(ref venue) = citation.venue {
        let v = escape_bibtex_value(venue);
        if !v.is_empty() {
            lines.push(format!("  journal = {{{v}}},"));
        }
    }
    if let Some(year) = citation.year {
        lines.push(format!("  year = {{{year}}},"));
    }
    if let Some(ref doi) = citation.doi {
        let d = normalize_doi(doi);
        if !d.is_empty() {
            lines.push(format!("  doi = {{{d}}},"));
        }
    }
    if let Some(ref pmid) = citation.pmid {
        let p = normalize_pmid(pmid);
        if !p.is_empty() {
            lines.push(format!("  pmid = {{{p}}},"));
        }
    }
    if let Some(ref arxiv) = citation.arxiv_id {
        let a = arxiv.trim();
        if !a.is_empty() {
            lines.push(format!("  eprint = {{{a}}},"));
            lines.push("  archivePrefix = {arXiv},".to_string());
        }
    }
    if let Some(url) = citation_resolved_url(citation) {
        lines.push(format!("  url = {{{url}}},"));
    }
    if let Some(ref notes) = citation.notes {
        let n = escape_bibtex_value(notes);
        if !n.is_empty() {
            lines.push(format!("  note = {{{n}}},"));
        }
    }
    lines.push("}".to_string());
    lines.join("\n")
}

/// Formats a single citation as a BibTeX entry (`.bib`).
pub fn format_citation_bibtex(citation: &Citation) -> String {
    let key = build_bibtex_base_key(citation);
    format_citation_bibtex_with_key(citation, &key)
}

/// Exports a slice of citations as a valid `.bib` document with deterministic unique keys.
pub fn export_citations_bibtex(citations: &[Citation]) -> String {
    let mut seen_counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut entries = Vec::with_capacity(citations.len());
    for cit in citations {
        let base = build_bibtex_base_key(cit);
        let count = seen_counts.entry(base.clone()).or_insert(0);
        let key = if *count == 0 {
            base
        } else {
            let suffix = (b'a' + ((*count - 1) % 26) as u8) as char;
            format!("{base}{suffix}")
        };
        *count += 1;
        entries.push(format_citation_bibtex_with_key(cit, &key));
    }
    if entries.is_empty() {
        String::new()
    } else {
        format!("{}\n", entries.join("\n\n"))
    }
}

fn clean_ris_value(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Formats a single citation as a standard RIS record (`.ris`).
pub fn format_citation_ris(citation: &Citation) -> String {
    let ty = if citation
        .venue
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some()
    {
        "JOUR"
    } else {
        "GEN"
    };
    let mut lines = Vec::new();
    lines.push(format!("TY  - {ty}"));
    lines.push(format!("TI  - {}", clean_ris_value(&citation.title)));
    for author in &citation.authors {
        let clean = clean_ris_value(author);
        if !clean.is_empty() {
            lines.push(format!("AU  - {clean}"));
        }
    }
    if let Some(ref venue) = citation.venue {
        let clean = clean_ris_value(venue);
        if !clean.is_empty() {
            lines.push(format!("JO  - {clean}"));
            lines.push(format!("T2  - {clean}"));
        }
    }
    if let Some(year) = citation.year {
        lines.push(format!("PY  - {year}"));
    }
    if let Some(ref doi) = citation.doi {
        let d = normalize_doi(doi);
        if !d.is_empty() {
            lines.push(format!("DO  - {d}"));
        }
    }
    if let Some(ref pmid) = citation.pmid {
        let p = normalize_pmid(pmid);
        if !p.is_empty() {
            lines.push(format!("AN  - PMID:{p}"));
        }
    }
    if let Some(url) = citation_resolved_url(citation) {
        lines.push(format!("UR  - {url}"));
    }
    if let Some(ref notes) = citation.notes {
        let clean = clean_ris_value(notes);
        if !clean.is_empty() {
            lines.push(format!("N1  - {clean}"));
        }
    }
    lines.push("ER  - ".to_string());
    lines.join("\n")
}

/// Exports a slice of citations as a valid `.ris` document.
pub fn export_citations_ris(citations: &[Citation]) -> String {
    if citations.is_empty() {
        return String::new();
    }
    let records: Vec<String> = citations.iter().map(format_citation_ris).collect();
    format!("{}\n", records.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_draft() -> CitationDraft {
        CitationDraft {
            doi: Some("https://doi.org/10.1016/j.cell.2016.11.048".into()),
            pmid: Some("PMID:27984733".into()),
            arxiv_id: None,
            title: "A Multiplexed Single-Cell CRISPR Screening Platform Enables Systematic Dissection of the Unfolded Protein Response".into(),
            authors: vec![
                "Adamson B".into(),
                "Norman TM".into(),
                "Jost M".into(),
            ],
            venue: Some("Cell".into()),
            year: Some(2016),
            url: Some("https://pubmed.ncbi.nlm.nih.gov/27984733/".into()),
            source_api: CitationSourceApi::Pubmed,
            retrieved_at: None,
            license: None,
            local_artifact_id: None,
            notes: Some("Key Perturb-seq reference (100% reproducible & verified).".into()),
            linked_entity_ids: vec!["run_01".into()],
        }
    }

    #[test]
    fn bibtex_and_ris_export_formatting_and_dedup_keys() {
        let dir = tempdir().expect("tempdir");
        let mut store =
            ProjectStore::create(dir.path(), "Export Test", "desc", vec![]).expect("create");
        let c1 = add_or_merge_citation(&mut store, sample_draft()).expect("save c1");
        let mut d2 = sample_draft();
        d2.doi = Some("10.1016/j.cell.2016.11.038".into());
        d2.pmid = Some("27984732".into());
        let c2 = add_or_merge_citation(&mut store, d2).expect("save c2");

        let bib = export_citations_bibtex(&[c1.clone(), c2.clone()]);
        assert!(bib.contains("@article{adamson2016multiplexed,"));
        assert!(bib.contains("@article{adamson2016multiplexeda,"));
        assert!(bib.contains("author = {Adamson B and Norman TM and Jost M},"));
        assert!(bib.contains("journal = {Cell},"));
        assert!(bib.contains("year = {2016},"));
        assert!(bib.contains("doi = {10.1016/j.cell.2016.11.048},"));
        assert!(bib.contains("pmid = {27984733},"));
        assert!(bib.contains(r"100\% reproducible \& verified"));

        let ris = export_citations_ris(&[c1]);
        assert!(ris.contains("TY  - JOUR\n"));
        assert!(ris.contains("AU  - Adamson B\n"));
        assert!(ris.contains("AU  - Norman TM\n"));
        assert!(ris.contains("JO  - Cell\n"));
        assert!(ris.contains("PY  - 2016\n"));
        assert!(ris.contains("DO  - 10.1016/j.cell.2016.11.048\n"));
        assert!(ris.contains("AN  - PMID:27984733\n"));
        assert!(ris.contains("ER  - "));
    }

    #[test]
    fn citation_link_unlink_delete_and_restart_persistence() {
        let dir = tempdir().expect("tempdir");
        let cit_id;
        {
            let mut store = ProjectStore::create(dir.path(), "Persist Lit", "desc", vec![])
                .expect("create");
            let saved = add_or_merge_citation(&mut store, sample_draft()).expect("save");
            cit_id = saved.id.clone();

            let linked =
                link_citation_to_entity(&mut store, &cit_id, "asrt_01").expect("link asrt");
            assert_eq!(linked.linked_entity_ids, vec!["run_01", "asrt_01"]);

            let unlinked =
                unlink_citation_from_entity(&mut store, &cit_id, "run_01").expect("unlink run");
            assert_eq!(unlinked.linked_entity_ids, vec!["asrt_01"]);
        }

        // Reopen store to verify SQLite + JSON mirror persistence across restarts.
        let mut reopened = ProjectStore::open(dir.path()).expect("reopen");
        let list = reopened.list_citations().expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, cit_id);
        assert_eq!(list[0].linked_entity_ids, vec!["asrt_01"]);

        // Delete and verify it stays deleted after another reopen & reindex.
        assert!(remove_citation(&mut reopened, &cit_id).expect("remove"));
        assert!(reopened.list_citations().expect("list after delete").is_empty());
        drop(reopened);

        let mut reopened2 = ProjectStore::open(dir.path()).expect("reopen2");
        reopened2.reindex_from_records().expect("reindex");
        assert!(reopened2.list_citations().expect("list after reindex").is_empty());
    }
}
