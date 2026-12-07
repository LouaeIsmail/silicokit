import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import {
  BookMarked,
  Check,
  ChevronDown,
  ChevronRight,
  Clock,
  Download,
  ExternalLink,
  Link2,
  Loader2,
  Plus,
  Search,
  Trash2,
  X,
} from "lucide-react";
import { EmptyState } from "@silicokit/ui";
import type { Citation } from "@silicokit/contracts";
import {
  deleteProjectCitation,
  exportProjectCitations,
  formatCitationsBibtexClient,
  formatCitationsRisClient,
  isTauriRuntime,
  linkProjectCitation,
  listProjectCitations,
  normalizeDoi,
  normalizePmid,
  openExternalPublicationUrl,
  resolvePublicationUrl,
  saveCitationToProject,
  searchLiteraturePaged,
  unlinkProjectCitation,
  type CitationExportFormat,
  type LiteratureSearchSource,
} from "../ipc/literatureClient.js";
import type { CitationCandidate } from "../ipc/types.js";
import {
  buttonStyle,
  cardStyle,
  inputStyle,
  screenContainerStyle,
  ScreenErrorRegion,
  ScreenHeader,
  ScreenLoadingSkeleton,
  sectionLabelStyle,
} from "./screenChrome.js";
import type { ScreenErrorState } from "./screenChrome.js";

export interface CitationItem {
  id: string;
  title: string;
  authors: readonly string[];
  venue?: string;
  year?: number;
  doi?: string;
  pmid?: string;
  arxivId?: string;
  url?: string;
  abstractExcerpt?: string;
  sourceApi: string;
  retrievedAt: string;
  license?: string;
  notes?: string;
  linkedEntityIds: readonly string[];
}

export interface LiteratureLibraryScreenProps {
  citations: readonly CitationItem[];
  searchCandidates: readonly CitationItem[];
  projectId?: string | null;
  offlineMode?: boolean;
  loading?: boolean;
  error?: ScreenErrorState | null;
  onSearchLiterature: (source: LiteratureSearchSource, query: string) => void;
  onSaveCitation: (candidate: CitationItem) => void;
  onLinkCitationToNode: (citationId: string, entityId: string) => void;
  onRemoveCitation?: (citationId: string) => void;
  onUnlinkCitation?: (citationId: string, entityId: string) => void;
  onCitationsChanged?: (citations: CitationItem[]) => void;
  onExportCitations?: (format: CitationExportFormat) => void;
  onOpenExternalUrl?: (url: string) => void;
}

interface RecentSearchEntry {
  source: LiteratureSearchSource;
  query: string;
}

const RECENT_SEARCHES_KEY = "silicokit.literature.recentSearches.v1";

const SOURCE_LABELS: Record<LiteratureSearchSource, string> = {
  pubmed: "PubMed",
  europe_pmc: "Europe PMC",
  crossref: "Crossref",
  biomcp: "BioMCP",
};

function mapBackendCitation(c: Citation): CitationItem {
  return {
    id: c.id,
    title: c.title,
    authors: c.authors,
    venue: c.venue ?? undefined,
    year: c.year ?? undefined,
    doi: c.doi ?? undefined,
    pmid: c.pmid ?? undefined,
    arxivId: c.arxiv_id ?? undefined,
    url: c.url ?? resolvePublicationUrl({ doi: c.doi, pmid: c.pmid, arxiv_id: c.arxiv_id }) ?? undefined,
    sourceApi: c.source_api,
    retrievedAt: typeof c.retrieved_at === "string" ? c.retrieved_at.slice(0, 10) : "",
    license: c.license ?? undefined,
    notes: c.notes ?? undefined,
    linkedEntityIds: c.linked_entity_ids ?? [],
  };
}

function mapCandidateToItem(c: CitationCandidate, idx: number): CitationItem {
  const url = resolvePublicationUrl({
    url: c.url,
    doi: c.doi,
    pmid: c.pmid,
    arxiv_id: c.arxiv_id,
  });
  return {
    id: c.doi ?? c.pmid ?? `${c.source_api}-${idx}-${c.title.slice(0, 24)}`,
    title: c.title,
    authors: c.authors,
    venue: c.venue ?? undefined,
    year: c.year ?? undefined,
    doi: c.doi ?? undefined,
    pmid: c.pmid ?? undefined,
    arxivId: c.arxiv_id ?? undefined,
    url: url ?? undefined,
    abstractExcerpt: c.abstract_excerpt ?? undefined,
    sourceApi: c.source_api,
    retrievedAt: new Date().toISOString().slice(0, 10),
    license: c.license ?? undefined,
    linkedEntityIds: [],
  };
}

function toLocalError(err: unknown, fallbackCode: string): ScreenErrorState {
  if (err && typeof err === "object") {
    const obj = err as Record<string, unknown>;
    if (typeof obj["message"] === "string") {
      return {
        code: typeof obj["code"] === "string" ? obj["code"] : fallbackCode,
        message: obj["message"],
        remediation: typeof obj["remediation"] === "string" ? obj["remediation"] : undefined,
        recoverable: typeof obj["recoverable"] === "boolean" ? obj["recoverable"] : true,
      };
    }
  }
  return {
    code: fallbackCode,
    message: err instanceof Error ? err.message : String(err),
    recoverable: true,
  };
}

function citationsMatch(a: CitationItem, b: CitationItem): boolean {
  const doiA = normalizeDoi(a.doi);
  const doiB = normalizeDoi(b.doi);
  if (doiA && doiB && doiA === doiB) return true;
  const pmidA = normalizePmid(a.pmid);
  const pmidB = normalizePmid(b.pmid);
  if (pmidA && pmidB && pmidA === pmidB) return true;
  return a.id === b.id;
}

function loadRecentSearches(): RecentSearchEntry[] {
  if (typeof window === "undefined") return [];
  try {
    const raw = window.localStorage.getItem(RECENT_SEARCHES_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter(
        (x): x is RecentSearchEntry =>
          Boolean(x) &&
          typeof x.query === "string" &&
          x.query.trim().length > 0 &&
          (x.source === "pubmed" || x.source === "europe_pmc" || x.source === "crossref" || x.source === "biomcp"),
      )
      .slice(0, 8);
  } catch {
    return [];
  }
}

function persistRecentSearches(items: readonly RecentSearchEntry[]): void {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(RECENT_SEARCHES_KEY, JSON.stringify(items.slice(0, 8)));
  } catch {
    // Non-fatal in restricted storage environments.
  }
}

function triggerBrowserDownload(filename: string, content: string, mimeType: string): void {
  if (typeof document === "undefined" || typeof URL === "undefined") return;
  const blob = new Blob([content], { type: mimeType });
  const blobUrl = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = blobUrl;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  document.body.removeChild(a);
  URL.revokeObjectURL(blobUrl);
}

/**
 * M14 Literature & Reference Library Screen:
 * Strictly separates Live Search Results from Saved Project Citations.
 * Queries real public literature APIs (PubMed, Europe PMC, Crossref, optional BioMCP)
 * with pagination, abstracts, verified https:// URL opening, DOI/PMID deduplication,
 * entity linking/unlinking, and BibTeX/RIS export — zero LLM required.
 */
export function LiteratureLibraryScreen({
  citations,
  searchCandidates,
  projectId = null,
  offlineMode = false,
  loading = false,
  error,
  onSearchLiterature,
  onSaveCitation,
  onLinkCitationToNode,
  onRemoveCitation,
  onUnlinkCitation,
  onCitationsChanged,
  onExportCitations,
  onOpenExternalUrl,
}: LiteratureLibraryScreenProps) {
  const nativeTauri = isTauriRuntime();

  const [source, setSource] = useState<LiteratureSearchSource>("pubmed");
  const [query, setQuery] = useState("");
  const [activeView, setActiveView] = useState<"search" | "saved">(
    searchCandidates.length > 0 ? "search" : citations.length > 0 ? "saved" : "search",
  );

  // Live search state (strictly separate from saved project citations!)
  const [searching, setSearching] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [hasSearched, setHasSearched] = useState(searchCandidates.length > 0);
  const [lastSearchedQuery, setLastSearchedQuery] = useState("");
  const [lastSearchedSource, setLastSearchedSource] = useState<LiteratureSearchSource>("pubmed");
  const [liveCandidates, setLiveCandidates] = useState<CitationItem[] | null>(null);
  const [totalHits, setTotalHits] = useState<number | null>(null);
  const [nextOffset, setNextOffset] = useState<number | null>(null);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [hasMore, setHasMore] = useState(false);
  const [providerNote, setProviderNote] = useState<string | null>(null);
  const [localError, setLocalError] = useState<ScreenErrorState | null>(null);
  const [statusNotice, setStatusNotice] = useState<string | null>(null);

  // Saved citations state (hydrated from SQLite when projectId + Tauri are active)
  const [persistedCitations, setPersistedCitations] = useState<CitationItem[] | null>(null);
  const [savedFilter, setSavedFilter] = useState("");
  const [expandedIds, setExpandedIds] = useState<Record<string, boolean>>({});
  const [linkDraftById, setLinkDraftById] = useState<Record<string, string>>({});
  const [recentSearches, setRecentSearches] = useState<RecentSearchEntry[]>(() => loadRecentSearches());

  // Hydrate persisted citations from SQLite ProjectStore whenever the active project changes in Tauri.
  useEffect(() => {
    if (!nativeTauri || !projectId) {
      setPersistedCitations(null);
      return;
    }
    let cancelled = false;
    void listProjectCitations(projectId)
      .then((rows) => {
        if (cancelled) return;
        const mapped = rows.map(mapBackendCitation);
        setPersistedCitations(mapped);
        onCitationsChanged?.(mapped);
      })
      .catch(() => {
        // Non-fatal if project is a transient draft not yet persisted on disk.
      });
    return () => {
      cancelled = true;
    };
  }, [nativeTauri, onCitationsChanged, projectId]);

  const effectiveSaved = persistedCitations ?? citations;
  const effectiveSearchResults = liveCandidates ?? searchCandidates;
  const effectiveLoading = loading || searching;
  const effectiveError = localError ?? error ?? null;

  const filteredSaved = useMemo(() => {
    const q = savedFilter.trim().toLowerCase();
    if (!q) return effectiveSaved;
    return effectiveSaved.filter(
      (c) =>
        c.title.toLowerCase().includes(q) ||
        c.authors.some((a) => a.toLowerCase().includes(q)) ||
        (c.venue ?? "").toLowerCase().includes(q) ||
        (c.doi ?? "").toLowerCase().includes(q) ||
        (c.pmid ?? "").toLowerCase().includes(q) ||
        (c.notes ?? "").toLowerCase().includes(q) ||
        c.linkedEntityIds.some((id) => id.toLowerCase().includes(q)),
    );
  }, [effectiveSaved, savedFilter]);

  const recordRecentSearch = useCallback((src: LiteratureSearchSource, q: string) => {
    setRecentSearches((prev) => {
      const next = [
        { source: src, query: q },
        ...prev.filter((item) => !(item.source === src && item.query.toLowerCase() === q.toLowerCase())),
      ].slice(0, 8);
      persistRecentSearches(next);
      return next;
    });
  }, []);

  const executeSearch = useCallback(
    async (src: LiteratureSearchSource, rawQuery: string) => {
      const trimmed = rawQuery.trim();
      if (!trimmed) return;

      setActiveView("search");
      setLocalError(null);
      setStatusNotice(null);
      setLastSearchedQuery(trimmed);
      setLastSearchedSource(src);
      recordRecentSearch(src, trimmed);

      if (offlineMode) {
        setLocalError({
          code: "OFFLINE_MODE_BLOCKED",
          message: `Offline Mode is active; live ${SOURCE_LABELS[src]} search is disabled.`,
          remediation: "Disable Offline Mode in the status bar or Settings to search live literature APIs.",
          recoverable: true,
        });
        return;
      }

      if (!nativeTauri) {
        setHasSearched(true);
        onSearchLiterature(src, trimmed);
        return;
      }

      setSearching(true);
      setHasSearched(true);
      setProviderNote(null);
      try {
        const page = await searchLiteraturePaged(src, trimmed, { limit: 10, offset: 0, cursor: null });
        setLiveCandidates(page.candidates.map(mapCandidateToItem));
        setTotalHits(page.total_count);
        setNextOffset(page.next_offset ?? null);
        setNextCursor(page.next_cursor ?? null);
        setHasMore(page.has_more);
        setProviderNote(page.provider_note ?? null);
      } catch (err) {
        setLiveCandidates([]);
        setTotalHits(0);
        setHasMore(false);
        setLocalError(toLocalError(err, "LIT_SEARCH_FAILED"));
      } finally {
        setSearching(false);
      }
    },
    [nativeTauri, offlineMode, onSearchLiterature, recordRecentSearch],
  );

  const handleSearchSubmit = (e: FormEvent) => {
    e.preventDefault();
    void executeSearch(source, query);
  };

  const handleLoadMore = async () => {
    if (!nativeTauri || !hasMore || loadingMore || offlineMode) return;
    setLoadingMore(true);
    setLocalError(null);
    try {
      const page = await searchLiteraturePaged(lastSearchedSource, lastSearchedQuery, {
        limit: 10,
        offset: nextOffset ?? effectiveSearchResults.length,
        cursor: nextCursor,
      });
      const existing = liveCandidates ?? [];
      const incoming = page.candidates.map((c, idx) => mapCandidateToItem(c, existing.length + idx));
      setLiveCandidates([...existing, ...incoming]);
      setTotalHits(page.total_count);
      setNextOffset(page.next_offset ?? null);
      setNextCursor(page.next_cursor ?? null);
      setHasMore(page.has_more);
    } catch (err) {
      setLocalError(toLocalError(err, "LIT_PAGINATION_FAILED"));
    } finally {
      setLoadingMore(false);
    }
  };

  const handleSave = async (cand: CitationItem) => {
    setLocalError(null);
    setStatusNotice(null);
    const shortTitle = `${cand.title.slice(0, 60)}${cand.title.length > 60 ? "…" : ""}`;
    if (nativeTauri && projectId) {
      try {
        const saved = await saveCitationToProject(projectId, {
          doi: cand.doi ?? null,
          pmid: cand.pmid ?? null,
          arxiv_id: cand.arxivId ?? null,
          title: cand.title,
          authors: [...cand.authors],
          venue: cand.venue ?? null,
          year: cand.year ?? null,
          url: resolvePublicationUrl(cand),
          source_api: (cand.sourceApi as Citation["source_api"]) || "pubmed",
          license: cand.license ?? null,
          notes: cand.notes ?? null,
          linked_entity_ids: [...cand.linkedEntityIds],
        });
        const mapped = mapBackendCitation(saved);
        setPersistedCitations((prev) => {
          const base = prev ?? [...citations];
          const exists = base.some((item) => citationsMatch(item, mapped));
          const updated = exists ? base.map((item) => (citationsMatch(item, mapped) ? mapped : item)) : [mapped, ...base];
          onCitationsChanged?.(updated);
          return updated;
        });
        if (!onCitationsChanged) {
          onSaveCitation(mapped);
        }
        setStatusNotice(`Saved "${shortTitle}" to project.`);
        return;
      } catch (err) {
        setLocalError(toLocalError(err, "CITATION_SAVE_FAILED"));
        return;
      }
    }
    onSaveCitation(cand);
    setStatusNotice(
      nativeTauri
        ? `Saved "${shortTitle}" for this session. Open or create a project to persist citations across restarts.`
        : `Saved "${shortTitle}".`,
    );
  };

  const handleRemove = async (cit: CitationItem) => {
    setLocalError(null);
    setStatusNotice(null);
    if (nativeTauri && projectId) {
      try {
        await deleteProjectCitation(projectId, cit.id);
        setPersistedCitations((prev) => {
          const base = prev ?? [...citations];
          const updated = base.filter((item) => item.id !== cit.id);
          onCitationsChanged?.(updated);
          return updated;
        });
        if (!onCitationsChanged) {
          onRemoveCitation?.(cit.id);
        }
        setStatusNotice("Removed citation from project.");
        return;
      } catch (err) {
        setLocalError(toLocalError(err, "CITATION_DELETE_FAILED"));
        return;
      }
    }
    onRemoveCitation?.(cit.id);
  };

  const handleLink = async (citId: string) => {
    const target = (linkDraftById[citId] ?? "").trim();
    if (!target) return;
    setLocalError(null);
    if (nativeTauri && projectId) {
      try {
        const updated = mapBackendCitation(await linkProjectCitation(projectId, citId, target));
        setPersistedCitations((prev) => {
          const base = prev ?? [...citations];
          const next = base.map((item) => (item.id === citId ? updated : item));
          onCitationsChanged?.(next);
          return next;
        });
        if (!onCitationsChanged) {
          onLinkCitationToNode(citId, target);
        }
        setLinkDraftById((prev) => ({ ...prev, [citId]: "" }));
        setStatusNotice(`Linked citation to ${target}.`);
        return;
      } catch (err) {
        setLocalError(toLocalError(err, "CITATION_LINK_FAILED"));
        return;
      }
    }
    onLinkCitationToNode(citId, target);
    setLinkDraftById((prev) => ({ ...prev, [citId]: "" }));
  };

  const handleUnlink = async (citId: string, entityId: string) => {
    setLocalError(null);
    if (nativeTauri && projectId) {
      try {
        const updated = mapBackendCitation(await unlinkProjectCitation(projectId, citId, entityId));
        setPersistedCitations((prev) => {
          const base = prev ?? [...citations];
          const next = base.map((item) => (item.id === citId ? updated : item));
          onCitationsChanged?.(next);
          return next;
        });
        if (!onCitationsChanged) {
          onUnlinkCitation?.(citId, entityId);
        }
        return;
      } catch (err) {
        setLocalError(toLocalError(err, "CITATION_UNLINK_FAILED"));
        return;
      }
    }
    onUnlinkCitation?.(citId, entityId);
  };

  const handleExport = async (format: CitationExportFormat) => {
    setLocalError(null);
    setStatusNotice(null);
    if (effectiveSaved.length === 0) return;

    const ext = format === "bibtex" ? "bib" : "ris";
    const mime = format === "bibtex" ? "application/x-bibtex;charset=utf-8" : "application/x-research-info-systems;charset=utf-8";

    if (nativeTauri && projectId) {
      try {
        const res = await exportProjectCitations(projectId, format, {
          outputRelativePath: `outputs/citations/silicokit-references.${ext}`,
        });
        triggerBrowserDownload(`silicokit-references.${ext}`, res.content, mime);
        onExportCitations?.(format);
        setStatusNotice(
          res.output_path
            ? `Exported ${res.citation_count} citation(s) to ${res.output_path}.`
            : `Exported ${res.citation_count} citation(s) as .${ext}.`,
        );
        return;
      } catch (err) {
        setLocalError(toLocalError(err, "CITATION_EXPORT_FAILED"));
        return;
      }
    }

    const content =
      format === "bibtex"
        ? formatCitationsBibtexClient(effectiveSaved)
        : formatCitationsRisClient(effectiveSaved);
    triggerBrowserDownload(`silicokit-references.${ext}`, content, mime);
    onExportCitations?.(format);
    setStatusNotice(`Exported ${effectiveSaved.length} citation(s) as .${ext}.`);
  };

  const handleOpenUrl = async (item: CitationItem) => {
    const url = resolvePublicationUrl(item);
    if (!url) return;
    setLocalError(null);
    if (onOpenExternalUrl) {
      onOpenExternalUrl(url);
      return;
    }
    try {
      await openExternalPublicationUrl(url);
    } catch (err) {
      setLocalError(toLocalError(err, "OPEN_URL_FAILED"));
    }
  };

  const toggleExpanded = (id: string) => {
    setExpandedIds((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  const tabButtonStyle = (selected: boolean) => ({
    ...buttonStyle(selected ? "primary" : "default"),
    height: "28px",
    fontSize: "var(--sk-text-xs)",
  });

  return (
    <main aria-label="Literature and reference library" style={screenContainerStyle}>
      <ScreenHeader
        title="Literature Library"
        subtitle="Search primary literature and link citations to project artifacts."
        icon={<BookMarked size={18} aria-hidden="true" />}
        actions={
          <div style={{ display: "flex", gap: "6px", flexWrap: "wrap" }}>
            <button
              type="button"
              disabled={effectiveSaved.length === 0}
              onClick={() => void handleExport("bibtex")}
              className="sk-focusable"
              style={buttonStyle("default", effectiveSaved.length === 0)}
              title="Export saved project citations as BibTeX (.bib)"
            >
              <Download size={13} aria-hidden="true" />
              Export BibTeX
            </button>
            <button
              type="button"
              disabled={effectiveSaved.length === 0}
              onClick={() => void handleExport("ris")}
              className="sk-focusable"
              style={buttonStyle("default", effectiveSaved.length === 0)}
              title="Export saved project citations as RIS (.ris)"
            >
              <Download size={13} aria-hidden="true" />
              Export RIS
            </button>
          </div>
        }
      />

      {offlineMode && (
        <div
          role="status"
          style={{
            padding: "8px 12px",
            borderRadius: "var(--sk-radius-sm)",
            border: "1px solid var(--sk-status-warn-border, var(--sk-border-default))",
            backgroundColor: "var(--sk-status-warn-bg, var(--sk-bg-surface-subtle))",
            color: "var(--sk-text-primary)",
            fontSize: "var(--sk-text-xs)",
          }}
        >
          <strong>Offline Mode active:</strong> Live queries to PubMed, Europe PMC, Crossref, and BioMCP are paused. Your saved project citations remain available offline.
        </div>
      )}

      <ScreenErrorRegion
        error={effectiveError}
        onRetry={
          lastSearchedQuery && !offlineMode
            ? () => void executeSearch(lastSearchedSource, lastSearchedQuery)
            : undefined
        }
        onDismiss={() => setLocalError(null)}
      />

      {statusNotice && (
        <div
          role="status"
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: "8px",
            padding: "6px 10px",
            borderRadius: "var(--sk-radius-sm)",
            border: "1px solid var(--sk-border-subtle)",
            backgroundColor: "var(--sk-bg-surface-subtle)",
            fontSize: "var(--sk-text-xs)",
            color: "var(--sk-text-secondary)",
          }}
        >
          <span>{statusNotice}</span>
          <button
            type="button"
            aria-label="Dismiss notice"
            onClick={() => setStatusNotice(null)}
            style={{
              background: "none",
              border: "none",
              color: "var(--sk-text-muted)",
              cursor: "pointer",
              padding: "2px",
              display: "inline-flex",
            }}
          >
            <X size={12} aria-hidden="true" />
          </button>
        </div>
      )}

      {/* Search Bar & Recent History */}
      <section aria-label="Search public literature APIs" style={cardStyle}>
        <form onSubmit={handleSearchSubmit} style={{ display: "flex", gap: "6px", flexWrap: "wrap", alignItems: "center" }}>
          <select
            aria-label="Literature API source"
            value={source}
            onChange={(e) => setSource(e.target.value as LiteratureSearchSource)}
            className="sk-focusable"
            style={inputStyle}
          >
            <option value="pubmed">PubMed</option>
            <option value="europe_pmc">Europe PMC</option>
            <option value="crossref">Crossref</option>
            <option value="biomcp">BioMCP</option>
          </select>
          <input
            type="search"
            aria-label="Literature search query"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="DOI (10.1016/...), PMID (27984733), paper title, author, or keywords…"
            className="sk-focusable"
            style={{ ...inputStyle, flex: 1, minWidth: "220px" }}
          />
          <button
            type="submit"
            disabled={offlineMode || !query.trim() || effectiveLoading}
            title={
              offlineMode
                ? "Literature search unavailable in Offline Mode"
                : `Search ${SOURCE_LABELS[source]} (press Enter)`
            }
            className="sk-focusable"
            style={buttonStyle("primary", offlineMode || !query.trim() || effectiveLoading)}
          >
            {effectiveLoading ? (
              <Loader2 size={13} aria-hidden="true" className="sk-spin" />
            ) : (
              <Search size={13} aria-hidden="true" />
            )}
            {effectiveLoading ? "Searching…" : "Search"}
          </button>
        </form>

        {recentSearches.length > 0 && (
          <div style={{ display: "flex", alignItems: "center", gap: "6px", flexWrap: "wrap" }}>
            <span
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: "4px",
                fontSize: "var(--sk-text-xs)",
                color: "var(--sk-text-muted)",
              }}
            >
              <Clock size={11} aria-hidden="true" />
              Recent:
            </span>
            {recentSearches.map((item) => (
              <button
                key={`${item.source}:${item.query}`}
                type="button"
                onClick={() => {
                  setSource(item.source);
                  setQuery(item.query);
                  void executeSearch(item.source, item.query);
                }}
                className="sk-focusable"
                style={{
                  padding: "2px 8px",
                  borderRadius: "999px",
                  border: "1px solid var(--sk-border-subtle)",
                  backgroundColor: "var(--sk-bg-canvas)",
                  color: "var(--sk-text-secondary)",
                  fontSize: "var(--sk-text-xs)",
                  cursor: "pointer",
                }}
              >
                {SOURCE_LABELS[item.source]}: {item.query.length > 32 ? `${item.query.slice(0, 32)}…` : item.query}
              </button>
            ))}
            <button
              type="button"
              onClick={() => {
                setRecentSearches([]);
                persistRecentSearches([]);
              }}
              style={{
                background: "none",
                border: "none",
                color: "var(--sk-text-muted)",
                fontSize: "var(--sk-text-xs)",
                cursor: "pointer",
                padding: "2px 4px",
              }}
            >
              Clear
            </button>
          </div>
        )}
      </section>

      {/* Strictly Separated Sub-Views: Live Search Results vs Saved Project Citations */}
      <div
        role="tablist"
        aria-label="Literature views"
        style={{ display: "flex", alignItems: "center", gap: "8px", flexWrap: "wrap" }}
      >
        <button
          type="button"
          role="tab"
          aria-selected={activeView === "search"}
          onClick={() => setActiveView("search")}
          className="sk-focusable"
          style={tabButtonStyle(activeView === "search")}
        >
          <Search size={12} aria-hidden="true" />
          Search Results
          {hasSearched && (
            <span className="sk-mono">
              ({effectiveSearchResults.length}
              {totalHits != null && totalHits > effectiveSearchResults.length
                ? ` / ${totalHits.toLocaleString()}`
                : ""}
              )
            </span>
          )}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={activeView === "saved"}
          onClick={() => setActiveView("saved")}
          className="sk-focusable"
          style={tabButtonStyle(activeView === "saved")}
        >
          <BookMarked size={12} aria-hidden="true" />
          Saved Citations ({effectiveSaved.length})
        </button>
      </div>

      {/* VIEW 1: Live Search Results */}
      {activeView === "search" && (
        <section aria-label="Live literature search results" data-literature-pane="search" style={cardStyle}>
          {effectiveLoading ? (
            <ScreenLoadingSkeleton
              label={`Searching ${SOURCE_LABELS[lastSearchedSource]} for "${lastSearchedQuery || query.trim()}"…`}
              rows={4}
            />
          ) : !hasSearched && effectiveSearchResults.length === 0 ? (
            <EmptyState
              title="Search peer-reviewed literature"
              description="Query PubMed, Europe PMC, Crossref, or BioMCP by keyword, paper title, DOI, or PMID. No LLM API key required."
              icon={<Search size={18} aria-hidden="true" />}
            />
          ) : effectiveSearchResults.length === 0 ? (
            <EmptyState
              title="No matching publications found"
              description={
                lastSearchedQuery
                  ? `No results returned by ${SOURCE_LABELS[lastSearchedSource]} for "${lastSearchedQuery}". Try broader keywords, an exact DOI, or another source.`
                  : "No results matched your search query."
              }
              icon={<Search size={18} aria-hidden="true" />}
            />
          ) : (
            <>
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: "8px",
                  flexWrap: "wrap",
                }}
              >
                <h2 style={sectionLabelStyle}>
                  {SOURCE_LABELS[lastSearchedSource]} Results · Showing {effectiveSearchResults.length}
                  {totalHits != null ? ` of ${totalHits.toLocaleString()}` : ""}
                </h2>
                {providerNote && (
                  <span style={{ fontSize: "var(--sk-text-xs)", color: "var(--sk-text-muted)" }}>
                    {providerNote}
                  </span>
                )}
              </div>

              <div style={{ display: "flex", flexDirection: "column", gap: "8px" }}>
                {effectiveSearchResults.map((cand) => {
                  const isSaved = effectiveSaved.some((s) => citationsMatch(s, cand));
                  const expanded = Boolean(expandedIds[cand.id]);
                  const pubUrl = resolvePublicationUrl(cand);
                  return (
                    <article
                      key={cand.id}
                      style={{
                        padding: "10px 12px",
                        borderRadius: "var(--sk-radius-sm)",
                        border: "1px solid var(--sk-border-subtle)",
                        backgroundColor: "var(--sk-bg-canvas)",
                        fontSize: "var(--sk-text-xs)",
                        display: "flex",
                        flexDirection: "column",
                        gap: "6px",
                      }}
                    >
                      <div
                        style={{
                          display: "flex",
                          alignItems: "flex-start",
                          justifyContent: "space-between",
                          gap: "10px",
                        }}
                      >
                        <div style={{ minWidth: 0, flex: 1 }}>
                          <div style={{ fontWeight: 600, fontSize: "var(--sk-text-sm)", lineHeight: 1.35 }}>
                            {cand.title}
                          </div>
                          <div style={{ color: "var(--sk-text-secondary)", marginTop: "3px" }}>
                            {cand.authors.length > 0
                              ? `${cand.authors.slice(0, 5).join(", ")}${cand.authors.length > 5 ? ` et al. (${cand.authors.length})` : ""}`
                              : "Authors unavailable"}
                            {" · "}
                            <span>{cand.venue ?? SOURCE_LABELS[lastSearchedSource]}</span>
                            {" "}
                            ({cand.year ?? "n.d."})
                          </div>
                          <div
                            className="sk-mono"
                            style={{
                              color: "var(--sk-text-muted)",
                              marginTop: "4px",
                              display: "flex",
                              gap: "10px",
                              flexWrap: "wrap",
                            }}
                          >
                            {cand.doi && <span>DOI: {cand.doi}</span>}
                            {cand.pmid && <span>PMID: {cand.pmid}</span>}
                            {cand.license && <span>{cand.license}</span>}
                          </div>
                        </div>

                        <div style={{ display: "flex", gap: "6px", flexShrink: 0, flexWrap: "wrap" }}>
                          {pubUrl && (
                            <button
                              type="button"
                              onClick={() => void handleOpenUrl(cand)}
                              className="sk-focusable"
                              style={{ ...buttonStyle("default"), height: "26px", fontSize: "var(--sk-text-xs)" }}
                              title={`Open ${pubUrl}`}
                            >
                              <ExternalLink size={12} aria-hidden="true" />
                              Open Publication
                            </button>
                          )}
                          <button
                            type="button"
                            onClick={() => void handleSave(cand)}
                            disabled={isSaved}
                            className="sk-focusable"
                            style={{
                              ...buttonStyle(isSaved ? "default" : "primary", isSaved),
                              height: "26px",
                              fontSize: "var(--sk-text-xs)",
                            }}
                          >
                            {isSaved ? (
                              <>
                                <Check size={12} aria-hidden="true" />
                                Saved ✓
                              </>
                            ) : (
                              <>
                                <Plus size={12} aria-hidden="true" />
                                Save to Project
                              </>
                            )}
                          </button>
                        </div>
                      </div>

                      {(cand.abstractExcerpt || cand.authors.length > 5) && (
                        <div>
                          <button
                            type="button"
                            onClick={() => toggleExpanded(cand.id)}
                            style={{
                              display: "inline-flex",
                              alignItems: "center",
                              gap: "4px",
                              background: "none",
                              border: "none",
                              padding: 0,
                              color: "var(--sk-accent-text)",
                              fontSize: "var(--sk-text-xs)",
                              cursor: "pointer",
                            }}
                          >
                            {expanded ? (
                              <ChevronDown size={12} aria-hidden="true" />
                            ) : (
                              <ChevronRight size={12} aria-hidden="true" />
                            )}
                            {expanded ? "Hide details & abstract" : "Show details & abstract"}
                          </button>
                          {expanded && (
                            <div
                              style={{
                                marginTop: "6px",
                                padding: "8px 10px",
                                borderRadius: "var(--sk-radius-sm)",
                                backgroundColor: "var(--sk-bg-surface)",
                                border: "1px solid var(--sk-border-subtle)",
                                color: "var(--sk-text-secondary)",
                                lineHeight: 1.5,
                              }}
                            >
                              {cand.abstractExcerpt ? (
                                <p style={{ margin: 0 }}>{cand.abstractExcerpt}</p>
                              ) : (
                                <p style={{ margin: 0, color: "var(--sk-text-muted)" }}>
                                  No abstract provided by {SOURCE_LABELS[lastSearchedSource]} for this record.
                                </p>
                              )}
                              {cand.authors.length > 5 && (
                                <p style={{ margin: "6px 0 0 0", color: "var(--sk-text-muted)" }}>
                                  <strong>All authors:</strong> {cand.authors.join(", ")}
                                </p>
                              )}
                            </div>
                          )}
                        </div>
                      )}
                    </article>
                  );
                })}
              </div>

              {hasMore && (
                <div style={{ display: "flex", justifyContent: "center", paddingTop: "6px" }}>
                  <button
                    type="button"
                    disabled={loadingMore || offlineMode}
                    onClick={() => void handleLoadMore()}
                    className="sk-focusable"
                    style={buttonStyle("default", loadingMore || offlineMode)}
                  >
                    {loadingMore ? (
                      <>
                        <Loader2 size={13} aria-hidden="true" />
                        Loading more…
                      </>
                    ) : (
                      <>
                        Load More
                        {totalHits != null &&
                          ` (${Math.max(0, totalHits - effectiveSearchResults.length).toLocaleString()} remaining)`}
                      </>
                    )}
                  </button>
                </div>
              )}
            </>
          )}
        </section>
      )}

      {/* VIEW 2: Saved Project Citations */}
      {activeView === "saved" && (
        <section aria-label="Saved project citations" data-literature-pane="saved" style={cardStyle}>
          {effectiveSaved.length === 0 ? (
            <EmptyState
              title="No saved citations"
              description="Save references from Search Results to link them to experiments, assertions, and BibTeX/RIS exports."
              icon={<BookMarked size={18} aria-hidden="true" />}
            />
          ) : (
            <>
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  flexWrap: "wrap",
                  gap: "8px",
                }}
              >
                <h2 style={sectionLabelStyle}>
                  Saved Citations ({filteredSaved.length}
                  {savedFilter.trim() ? ` / ${effectiveSaved.length}` : ""})
                </h2>
                <input
                  type="search"
                  aria-label="Filter saved citations"
                  value={savedFilter}
                  onChange={(e) => setSavedFilter(e.target.value)}
                  placeholder="Filter saved title, author, DOI, PMID, link…"
                  className="sk-focusable"
                  style={{ ...inputStyle, width: "260px", height: "26px", fontSize: "var(--sk-text-xs)" }}
                />
              </div>

              <div style={{ display: "flex", flexDirection: "column", gap: "8px" }}>
                {filteredSaved.map((cit) => {
                  const pubUrl = resolvePublicationUrl(cit);
                  const linkVal = linkDraftById[cit.id] ?? "";
                  return (
                    <article
                      key={cit.id}
                      style={{
                        padding: "10px 12px",
                        borderRadius: "var(--sk-radius-sm)",
                        border: "1px solid var(--sk-border-subtle)",
                        backgroundColor: "var(--sk-bg-canvas)",
                        fontSize: "var(--sk-text-xs)",
                        display: "flex",
                        flexDirection: "column",
                        gap: "6px",
                      }}
                    >
                      <div
                        style={{
                          display: "flex",
                          alignItems: "flex-start",
                          justifyContent: "space-between",
                          gap: "10px",
                        }}
                      >
                        <div style={{ minWidth: 0, flex: 1 }}>
                          <div style={{ fontWeight: 600, fontSize: "var(--sk-text-sm)", lineHeight: 1.35 }}>
                            {cit.title}
                          </div>
                          <div style={{ color: "var(--sk-text-secondary)", marginTop: "2px" }}>
                            {cit.authors.join(", ") || "Authors unavailable"} · {cit.venue ?? "—"} ({cit.year ?? "n.d."})
                          </div>
                          <div
                            className="sk-mono"
                            style={{
                              color: "var(--sk-text-muted)",
                              marginTop: "3px",
                              display: "flex",
                              gap: "10px",
                              flexWrap: "wrap",
                            }}
                          >
                            {cit.doi && <span>DOI: {cit.doi}</span>}
                            {cit.pmid && <span>PMID: {cit.pmid}</span>}
                            <span>Source: {cit.sourceApi}</span>
                            <span>Retrieved: {cit.retrievedAt}</span>
                          </div>
                          {cit.notes && (
                            <div style={{ color: "var(--sk-text-secondary)", marginTop: "4px" }}>
                              Note: {cit.notes}
                            </div>
                          )}
                        </div>

                        <div style={{ display: "flex", gap: "6px", flexShrink: 0, flexWrap: "wrap" }}>
                          {pubUrl && (
                            <button
                              type="button"
                              onClick={() => void handleOpenUrl(cit)}
                              className="sk-focusable"
                              style={{ ...buttonStyle("default"), height: "26px", fontSize: "var(--sk-text-xs)" }}
                              title={`Open ${pubUrl}`}
                            >
                              <ExternalLink size={12} aria-hidden="true" />
                              Open Publication
                            </button>
                          )}
                          <button
                            type="button"
                            onClick={() => void handleRemove(cit)}
                            className="sk-focusable"
                            style={{ ...buttonStyle("danger"), height: "26px", fontSize: "var(--sk-text-xs)" }}
                            title="Remove citation from project"
                          >
                            <Trash2 size={12} aria-hidden="true" />
                            Remove
                          </button>
                        </div>
                      </div>

                      {/* Linked Experiments / Assertions & Inline Linker */}
                      <div
                        style={{
                          display: "flex",
                          alignItems: "center",
                          gap: "6px",
                          flexWrap: "wrap",
                          paddingTop: "4px",
                          borderTop: "1px solid var(--sk-border-subtle)",
                        }}
                      >
                        <span style={{ color: "var(--sk-text-muted)" }}>Linked artifacts:</span>
                        {cit.linkedEntityIds.length === 0 ? (
                          <span style={{ color: "var(--sk-text-muted)" }}>None</span>
                        ) : (
                          cit.linkedEntityIds.map((entityId) => (
                            <span
                              key={entityId}
                              className="sk-mono"
                              style={{
                                display: "inline-flex",
                                alignItems: "center",
                                gap: "4px",
                                padding: "1px 6px",
                                borderRadius: "999px",
                                border: "1px solid var(--sk-border-default)",
                                backgroundColor: "var(--sk-bg-surface)",
                                fontSize: "var(--sk-text-xs)",
                              }}
                            >
                              {entityId}
                              <button
                                type="button"
                                aria-label={`Unlink ${entityId}`}
                                onClick={() => void handleUnlink(cit.id, entityId)}
                                style={{
                                  background: "none",
                                  border: "none",
                                  color: "var(--sk-text-muted)",
                                  cursor: "pointer",
                                  padding: 0,
                                  display: "inline-flex",
                                }}
                              >
                                <X size={10} aria-hidden="true" />
                              </button>
                            </span>
                          ))
                        )}
                        <div style={{ display: "inline-flex", gap: "4px", marginLeft: "auto", alignItems: "center" }}>
                          <input
                            type="text"
                            aria-label={`Link experiment or assertion ID to ${cit.title}`}
                            value={linkVal}
                            onChange={(e) =>
                              setLinkDraftById((prev) => ({ ...prev, [cit.id]: e.target.value }))
                            }
                            onKeyDown={(e) => {
                              if (e.key === "Enter") {
                                e.preventDefault();
                                void handleLink(cit.id);
                              }
                            }}
                            placeholder="Run / assertion ID…"
                            className="sk-focusable sk-mono"
                            style={{ ...inputStyle, width: "160px", height: "24px", fontSize: "var(--sk-text-xs)" }}
                          />
                          <button
                            type="button"
                            disabled={!linkVal.trim()}
                            onClick={() => void handleLink(cit.id)}
                            className="sk-focusable"
                            style={{
                              ...buttonStyle("default", !linkVal.trim()),
                              height: "24px",
                              padding: "0 8px",
                              fontSize: "var(--sk-text-xs)",
                            }}
                          >
                            <Link2 size={11} aria-hidden="true" />
                            Link
                          </button>
                        </div>
                      </div>
                    </article>
                  );
                })}
              </div>
            </>
          )}
        </section>
      )}
    </main>
  );
}
