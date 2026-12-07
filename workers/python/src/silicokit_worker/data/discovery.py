"""Opt-in network metadata search clients (GEO, CELLxGENE, PubMed, Crossref, Europe PMC)
and local bounded scPerturb/Arc Coverage Explorer lookup (M04, M09, M14).

All remote clients strictly enforce `offline_mode=True` -> `OFFLINE_MODE_BLOCKED`
and support dependency-injected `httpx.BaseTransport` for deterministic offline tests.
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
from typing import Any

import httpx

from silicokit_worker.adapter_base import WorkerError
from silicokit_worker.models import utc_now_iso

COVERAGE_NON_NOVELTY_DISCLAIMER = (
    "Coverage reflects only the bounded local catalog snapshot (revision & date shown). "
    "'No indexed match' indicates absence from this index — it does NOT establish "
    "biological novelty or absence of published literature."
)

GEO_ESEARCH_URL = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esearch.fcgi"
GEO_ESUMMARY_URL = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi"
CELLXGENE_COLLECTIONS_URL = (
    "https://api.cellxgene.cziscience.com/curation/v1/collections"
)
EUROPE_PMC_SEARCH_URL = "https://www.ebi.ac.uk/europepmc/webservices/rest/search"
CROSSREF_WORKS_URL = "https://api.crossref.org/works"
USER_AGENT = "SilicoKit/0.1.0 (https://github.com/silicokit; research-workbench)"


def _require_online(offline_mode: bool, service: str) -> None:
    if offline_mode:
        raise WorkerError(
            "OFFLINE_MODE_BLOCKED",
            f"Cannot query remote service '{service}' while offline mode is active.",
            recoverable=True,
            remediation="Disable Offline Mode in Compute/Settings to run live metadata searches, or use the local cached catalog.",
        )


def _make_client(
    transport: httpx.BaseTransport | None = None, timeout: float = 15.0
) -> httpx.Client:
    return httpx.Client(
        timeout=timeout,
        headers={"User-Agent": USER_AGENT},
        transport=transport,
        follow_redirects=True,
    )


def search_geo(
    query: str,
    *,
    max_results: int = 10,
    offline_mode: bool = True,
    transport: httpx.BaseTransport | None = None,
) -> dict[str, Any]:
    """Search NCBI GEO DataSets (gds) using documented NCBI E-utilities."""
    _require_online(offline_mode, "NCBI GEO E-utilities")
    cleaned = query.strip()
    if not cleaned:
        raise WorkerError("VALIDATION_ERROR", "GEO search query must be non-empty.")

    retrieved_at = utc_now_iso()
    with _make_client(transport=transport) as client:
        esearch = client.get(
            GEO_ESEARCH_URL,
            params={
                "db": "gds",
                "term": f"{cleaned} AND gse[Entry Type]",
                "retmax": str(max(1, min(max_results, 50))),
                "retmode": "json",
            },
        )
        esearch.raise_for_status()
        id_list: list[str] = esearch.json().get("esearchresult", {}).get("idlist", [])
        if not id_list:
            return {
                "source": "geo",
                "query": cleaned,
                "retrieved_at": retrieved_at,
                "results": [],
            }

        esummary = client.get(
            GEO_ESUMMARY_URL,
            params={"db": "gds", "id": ",".join(id_list), "retmode": "json"},
        )
        esummary.raise_for_status()
        summary_root = esummary.json().get("result", {})

    results: list[dict[str, Any]] = []
    for uid in id_list:
        item = summary_root.get(uid)
        if not isinstance(item, dict):
            continue
        accession = item.get("accession") or f"GDS{uid}"
        results.append(
            {
                "accession": accession,
                "title": item.get("title", ""),
                "summary": item.get("summary", ""),
                "organism": item.get("taxon", ""),
                "assay": item.get("gdstype", ""),
                "sample_count": int(item.get("n_samples", 0) or 0),
                "pubmed_ids": item.get("pubmedids", []),
                "source": "geo",
                "source_url": f"https://www.ncbi.nlm.nih.gov/geo/query/acc.cgi?acc={accession}",
                "license": "Check GEO submission / NCBI public domain terms",
                "size_bytes": None,
                "retrieved_at": retrieved_at,
            }
        )

    return {
        "source": "geo",
        "query": cleaned,
        "retrieved_at": retrieved_at,
        "results": results,
    }


def search_cellxgene(
    query: str = "",
    *,
    organism: str | None = None,
    assay: str | None = None,
    max_results: int = 20,
    offline_mode: bool = True,
    transport: httpx.BaseTransport | None = None,
) -> dict[str, Any]:
    """Query CELLxGENE Discover Curation v1 public collections API."""
    _require_online(offline_mode, "CELLxGENE Discover API")
    retrieved_at = utc_now_iso()
    q_lower = query.strip().lower()
    org_lower = organism.strip().lower() if organism else None
    assay_lower = assay.strip().lower() if assay else None

    with _make_client(transport=transport) as client:
        resp = client.get(CELLXGENE_COLLECTIONS_URL)
        resp.raise_for_status()
        collections = resp.json()

    if not isinstance(collections, list):
        collections = []

    results: list[dict[str, Any]] = []
    for coll in collections:
        if not isinstance(coll, dict):
            continue
        coll_name = str(coll.get("name", ""))
        coll_desc = str(coll.get("description", ""))
        coll_doi = coll.get("doi")
        for ds in coll.get("datasets", []) or []:
            if not isinstance(ds, dict):
                continue
            ds_title = str(ds.get("title", ""))
            organisms = [
                str(o.get("label", ""))
                for o in (ds.get("organism") or [])
                if isinstance(o, dict)
            ]
            assays = [
                str(a.get("label", ""))
                for a in (ds.get("assay") or [])
                if isinstance(a, dict)
            ]
            tissues = [
                str(t.get("label", ""))
                for t in (ds.get("tissue") or [])
                if isinstance(t, dict)
            ]
            searchable = " ".join(
                [coll_name, coll_desc, ds_title, *organisms, *assays, *tissues]
            ).lower()
            if q_lower and q_lower not in searchable:
                continue
            if org_lower and not any(org_lower in o.lower() for o in organisms):
                continue
            if assay_lower and not any(assay_lower in a.lower() for a in assays):
                continue

            h5ad_asset = next(
                (
                    a
                    for a in (ds.get("assets") or [])
                    if isinstance(a, dict) and a.get("filetype") == "H5AD"
                ),
                None,
            )
            ds_id = str(ds.get("dataset_id", ""))
            results.append(
                {
                    "accession": ds_id,
                    "collection_id": coll.get("collection_id"),
                    "title": ds_title or coll_name,
                    "organism": ", ".join(organisms) or "unknown",
                    "assay": ", ".join(assays) or "unknown",
                    "tissues": tissues,
                    "cell_count": ds.get("cell_count"),
                    "citation_doi": coll_doi,
                    "license": "CC-BY-4.0 (CELLxGENE Discover; verify collection rights)",
                    "size_bytes": h5ad_asset.get("filesize") if h5ad_asset else None,
                    "download_url": h5ad_asset.get("url") if h5ad_asset else None,
                    "source": "cellxgene",
                    "source_url": coll.get("collection_url")
                    or f"https://cellxgene.cziscience.com/collections/{coll.get('collection_id', '')}",
                    "retrieved_at": retrieved_at,
                }
            )
            if len(results) >= max_results:
                break
        if len(results) >= max_results:
            break

    return {
        "source": "cellxgene",
        "query": query,
        "retrieved_at": retrieved_at,
        "results": results,
    }


def search_coverage_catalog(
    catalog_path: Path,
    *,
    cell_context: str | None = None,
    perturbation: str | None = None,
    assay: str | None = None,
    organism: str | None = None,
    query: str | None = None,
) -> dict[str, Any]:
    """Query bounded local scPerturb / Arc Virtual Cell Atlas coverage snapshot (M09, T08).

    Distinguishes exact_indexed_match, partial_match, no_indexed_match, and unknown.
    """
    if not catalog_path.is_file():
        raise WorkerError(
            "NOT_FOUND",
            f"Coverage catalog snapshot not found: {catalog_path}",
            recoverable=True,
        )
    catalog = json.loads(catalog_path.read_text(encoding="utf-8"))
    entries: list[dict[str, Any]] = catalog.get("entries", [])

    ctx_q = (cell_context or "").strip().lower()
    pert_q = (perturbation or "").strip().lower()
    assay_q = (assay or "").strip().lower()
    org_q = (organism or "").strip().lower()
    free_q = (query or "").strip().lower()

    if not any([ctx_q, pert_q, assay_q, org_q, free_q]):
        return {
            "catalog_id": catalog.get("catalog_id"),
            "source_revision": catalog.get("source_revision"),
            "refreshed_at": catalog.get("refreshed_at"),
            "sources": catalog.get("sources", []),
            "match_status": "unknown",
            "disclaimer": COVERAGE_NON_NOVELTY_DISCLAIMER,
            "matches": entries,
            "total_indexed_entries": len(entries),
        }

    # Explicit unknown check for unmapped / placeholder identifiers
    if pert_q in {"unknown", "unmapped", "na", "n/a"} or ctx_q in {
        "unknown",
        "unmapped",
        "na",
        "n/a",
    }:
        return {
            "catalog_id": catalog.get("catalog_id"),
            "source_revision": catalog.get("source_revision"),
            "refreshed_at": catalog.get("refreshed_at"),
            "sources": catalog.get("sources", []),
            "match_status": "unknown",
            "disclaimer": COVERAGE_NON_NOVELTY_DISCLAIMER,
            "matches": [],
            "total_indexed_entries": len(entries),
            "note": "Query contains unmapped or unknown identifier; cannot classify coverage.",
        }

    exact_matches: list[dict[str, Any]] = []
    partial_matches: list[dict[str, Any]] = []

    for entry in entries:
        e_ctx = str(entry.get("cell_context", "")).lower()
        e_pert = str(entry.get("perturbation", "")).lower()
        e_aliases = [str(a).lower() for a in entry.get("perturbation_aliases", [])]
        e_assay = str(entry.get("assay", "")).lower()
        e_org = str(entry.get("organism", "")).lower()

        if org_q and org_q not in e_org:
            continue

        pert_exact = bool(pert_q) and (pert_q == e_pert or pert_q in e_aliases)
        pert_partial = bool(pert_q) and (
            pert_q in e_pert or any(pert_q in a for a in e_aliases)
        )
        ctx_exact = bool(ctx_q) and (ctx_q == e_ctx)
        ctx_partial = bool(ctx_q) and (ctx_q in e_ctx or e_ctx in ctx_q)
        assay_exact = (not assay_q) or (assay_q == e_assay or assay_q in e_assay)

        if free_q:
            blob = json.dumps(entry).lower()
            if free_q not in blob:
                continue
            partial_matches.append({**entry, "match_kind": "partial_match"})
            continue

        if ctx_q and pert_q:
            if ctx_exact and pert_exact and assay_exact:
                exact_matches.append({**entry, "match_kind": "exact_indexed_match"})
            elif pert_exact or pert_partial or ctx_exact or ctx_partial:
                reason = []
                if not ctx_exact:
                    reason.append(f"different_cell_context ({entry.get('cell_context')})")
                if not pert_exact:
                    reason.append(f"approximate_perturbation ({entry.get('perturbation')})")
                if not assay_exact:
                    reason.append(f"different_assay ({entry.get('assay')})")
                partial_matches.append(
                    {
                        **entry,
                        "match_kind": "partial_match",
                        "partial_reason": ", ".join(reason),
                    }
                )
        elif pert_q:
            if pert_exact and assay_exact:
                exact_matches.append({**entry, "match_kind": "exact_indexed_match"})
            elif pert_partial:
                partial_matches.append({**entry, "match_kind": "partial_match"})
        elif ctx_q:
            if ctx_exact and assay_exact:
                exact_matches.append({**entry, "match_kind": "exact_indexed_match"})
            elif ctx_partial:
                partial_matches.append({**entry, "match_kind": "partial_match"})
        elif assay_q and assay_exact:
            exact_matches.append({**entry, "match_kind": "exact_indexed_match"})

    if exact_matches:
        overall = "exact_indexed_match"
        combined = exact_matches + partial_matches
    elif partial_matches:
        overall = "partial_match"
        combined = partial_matches
    else:
        overall = "no_indexed_match"
        combined = []

    return {
        "catalog_id": catalog.get("catalog_id"),
        "source_revision": catalog.get("source_revision"),
        "refreshed_at": catalog.get("refreshed_at"),
        "sources": catalog.get("sources", []),
        "match_status": overall,
        "disclaimer": COVERAGE_NON_NOVELTY_DISCLAIMER,
        "matches": combined,
        "exact_count": len(exact_matches),
        "partial_count": len(partial_matches),
        "total_indexed_entries": len(entries),
    }


def search_literature(
    query: str,
    *,
    sources: list[str] | None = None,
    max_results: int = 10,
    offline_mode: bool = True,
    cache_dir: Path | None = None,
    transport: httpx.BaseTransport | None = None,
) -> dict[str, Any]:
    """Search PubMed, Europe PMC, and Crossref public APIs with DOI/PMID deduplication (M14)."""
    cleaned = query.strip()
    if not cleaned:
        raise WorkerError("VALIDATION_ERROR", "Literature search query must be non-empty.")

    active_sources = sources or ["pubmed", "europe_pmc", "crossref"]
    cache_key = hashlib.sha256(
        f"{cleaned}|{','.join(sorted(active_sources))}|{max_results}".encode("utf-8")
    ).hexdigest()
    cache_file = (cache_dir / f"lit_{cache_key}.json") if cache_dir else None

    if offline_mode:
        if cache_file and cache_file.is_file():
            cached = json.loads(cache_file.read_text(encoding="utf-8"))
            cached["from_cache"] = True
            return cached
        _require_online(offline_mode, "Literature Search APIs (PubMed/EuropePMC/Crossref)")

    retrieved_at = utc_now_iso()
    raw_items: list[dict[str, Any]] = []
    source_errors: list[dict[str, str]] = []

    with _make_client(transport=transport) as client:
        if "pubmed" in active_sources:
            try:
                es = client.get(
                    GEO_ESEARCH_URL,
                    params={
                        "db": "pubmed",
                        "term": cleaned,
                        "retmax": str(max_results),
                        "retmode": "json",
                    },
                )
                es.raise_for_status()
                pmids = es.json().get("esearchresult", {}).get("idlist", [])
                if pmids:
                    esum = client.get(
                        GEO_ESUMMARY_URL,
                        params={"db": "pubmed", "id": ",".join(pmids), "retmode": "json"},
                    )
                    esum.raise_for_status()
                    root = esum.json().get("result", {})
                    for pmid in pmids:
                        rec = root.get(pmid)
                        if not isinstance(rec, dict):
                            continue
                        doi = next(
                            (
                                a.get("value")
                                for a in (rec.get("articleids") or [])
                                if isinstance(a, dict) and a.get("idtype") == "doi"
                            ),
                            None,
                        )
                        authors = [
                            str(a.get("name", ""))
                            for a in (rec.get("authors") or [])
                            if isinstance(a, dict) and a.get("name")
                        ]
                        pubdate = str(rec.get("pubdate", ""))
                        year = int(pubdate[:4]) if pubdate[:4].isdigit() else None
                        raw_items.append(
                            {
                                "doi": doi.lower() if isinstance(doi, str) else None,
                                "pmid": str(pmid),
                                "title": str(rec.get("title", "")).strip(),
                                "authors": authors,
                                "venue": rec.get("fulljournalname") or rec.get("source"),
                                "year": year,
                                "url": f"https://pubmed.ncbi.nlm.nih.gov/{pmid}/",
                                "source_api": "pubmed",
                                "retrieved_at": retrieved_at,
                                "record_kind": "bibliographic_metadata",
                            }
                        )
            except Exception as exc:
                source_errors.append({"source": "pubmed", "error": str(exc)})

        if "europe_pmc" in active_sources:
            try:
                resp = client.get(
                    EUROPE_PMC_SEARCH_URL,
                    params={
                        "query": cleaned,
                        "format": "json",
                        "pageSize": str(max_results),
                    },
                )
                resp.raise_for_status()
                for rec in resp.json().get("resultList", {}).get("result", []):
                    doi = rec.get("doi")
                    pmid = rec.get("pmid")
                    author_str = rec.get("authorString") or ""
                    authors = [a.strip() for a in author_str.split(",") if a.strip()]
                    pub_year = rec.get("pubYear")
                    raw_items.append(
                        {
                            "doi": doi.lower() if isinstance(doi, str) else None,
                            "pmid": str(pmid) if pmid else None,
                            "title": str(rec.get("title", "")).strip(),
                            "authors": authors,
                            "venue": rec.get("journalTitle"),
                            "year": int(pub_year)
                            if str(pub_year or "").isdigit()
                            else None,
                            "url": f"https://doi.org/{doi}"
                            if doi
                            else (
                                f"https://europepmc.org/article/MED/{pmid}"
                                if pmid
                                else None
                            ),
                            "source_api": "europe_pmc",
                            "retrieved_at": retrieved_at,
                            "record_kind": "bibliographic_metadata",
                        }
                    )
            except Exception as exc:
                source_errors.append({"source": "europe_pmc", "error": str(exc)})

        if "crossref" in active_sources:
            try:
                resp = client.get(
                    CROSSREF_WORKS_URL,
                    params={"query": cleaned, "rows": str(max_results)},
                )
                resp.raise_for_status()
                for rec in resp.json().get("message", {}).get("items", []):
                    doi = rec.get("DOI")
                    titles = rec.get("title") or []
                    title = str(titles[0]) if titles else ""
                    authors = [
                        f"{a.get('given', '')} {a.get('family', '')}".strip()
                        for a in (rec.get("author") or [])
                        if isinstance(a, dict)
                    ]
                    issued = (
                        rec.get("issued", {}).get("date-parts", [[None]])[0][0]
                        if isinstance(rec.get("issued"), dict)
                        else None
                    )
                    container = rec.get("container-title") or []
                    raw_items.append(
                        {
                            "doi": doi.lower() if isinstance(doi, str) else None,
                            "pmid": None,
                            "title": title,
                            "authors": [a for a in authors if a],
                            "venue": str(container[0]) if container else None,
                            "year": int(issued) if isinstance(issued, int) else None,
                            "url": f"https://doi.org/{doi}" if doi else rec.get("URL"),
                            "source_api": "crossref",
                            "retrieved_at": retrieved_at,
                            "record_kind": "bibliographic_metadata",
                        }
                    )
            except Exception as exc:
                source_errors.append({"source": "crossref", "error": str(exc)})

    # Deduplicate by normalized DOI, then PMID, then normalized title
    deduped: list[dict[str, Any]] = []
    seen_dois: set[str] = set()
    seen_pmids: set[str] = set()
    seen_titles: set[str] = set()

    for item in raw_items:
        doi = (item.get("doi") or "").strip().lower()
        pmid = (item.get("pmid") or "").strip()
        title_norm = " ".join(str(item.get("title") or "").lower().split())
        if doi and doi in seen_dois:
            continue
        if pmid and pmid in seen_pmids:
            continue
        if not doi and not pmid and title_norm in seen_titles:
            continue
        if doi:
            seen_dois.add(doi)
        if pmid:
            seen_pmids.add(pmid)
        if title_norm:
            seen_titles.add(title_norm)
        deduped.append(item)

    payload = {
        "query": cleaned,
        "sources": active_sources,
        "retrieved_at": retrieved_at,
        "from_cache": False,
        "total_raw": len(raw_items),
        "total_deduped": len(deduped),
        "results": deduped,
        "source_errors": source_errors,
    }
    if cache_file is not None:
        cache_file.parent.mkdir(parents=True, exist_ok=True)
        cache_file.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    return payload
