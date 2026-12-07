import type { Citation, EntityId } from "@silicokit/contracts";
import {
  createNativeTauriTransport,
  isTauriRuntime,
  type IpcTransport,
} from "./tauriClient.js";
import type { CitationCandidate, CitationDraft } from "./types.js";

export type LiteratureSearchSource = "pubmed" | "europe_pmc" | "crossref" | "biomcp";

export type CitationExportFormat = "bibtex" | "ris";

export interface LiteratureSearchPage {
  source: Citation["source_api"];
  query: string;
  candidates: CitationCandidate[];
  total_count: number;
  page_size: number;
  offset: number;
  next_offset?: number | null;
  next_cursor?: string | null;
  has_more: boolean;
  provider_note?: string | null;
}

export interface CitationExportResult {
  format: CitationExportFormat;
  file_extension: "bib" | "ris";
  citation_count: number;
  content: string;
  output_path?: string | null;
}

export interface LiteratureSearchOptions {
  limit?: number;
  offset?: number;
  cursor?: string | null;
}

export interface CitationExportOptions {
  citationIds?: EntityId[];
  outputRelativePath?: string;
}

export function normalizeDoi(doi?: string | null): string | null {
  if (!doi) return null;
  const trimmed = doi.trim().toLowerCase();
  const stripped = trimmed
    .replace(/^https?:\/\/(dx\.)?doi\.org\//, "")
    .replace(/^doi:/, "")
    .trim();
  return stripped.length > 0 ? stripped : null;
}

export function normalizePmid(pmid?: string | null): string | null {
  if (!pmid) return null;
  const stripped = pmid.trim().replace(/^pmid:\s*/i, "").trim();
  return stripped.length > 0 ? stripped : null;
}

export function resolvePublicationUrl(input: {
  url?: string | null;
  doi?: string | null;
  pmid?: string | null;
  arxivId?: string | null;
  arxiv_id?: string | null;
}): string | null {
  const rawUrl = input.url?.trim();
  if (rawUrl && rawUrl.startsWith("https://")) {
    return rawUrl;
  }
  const doi = normalizeDoi(input.doi);
  if (doi) {
    return `https://doi.org/${doi}`;
  }
  const pmid = normalizePmid(input.pmid);
  if (pmid) {
    return `https://pubmed.ncbi.nlm.nih.gov/${pmid}/`;
  }
  const arxiv = (input.arxivId ?? input.arxiv_id)?.trim();
  if (arxiv) {
    return `https://arxiv.org/abs/${arxiv}`;
  }
  return null;
}

function getTransport(transport?: IpcTransport): IpcTransport {
  return transport ?? createNativeTauriTransport();
}

function isUnknownCommandError(err: unknown): boolean {
  const msg = err instanceof Error ? err.message : String(err);
  return (
    msg.includes("Command") &&
    (msg.includes("not found") || msg.includes("unknown"))
  );
}

/**
 * Queries real public literature APIs (PubMed, Europe PMC, Crossref, or configured BioMCP)
 * with pagination metadata (`total_count`, `next_offset`, `next_cursor`, `has_more`).
 * Falls back gracefully to the legacy `literature_search` command if needed.
 */
export async function searchLiteraturePaged(
  source: LiteratureSearchSource,
  query: string,
  options: LiteratureSearchOptions = {},
  transport?: IpcTransport,
): Promise<LiteratureSearchPage> {
  const t = getTransport(transport);
  const limit = options.limit ?? 10;
  const offset = options.offset ?? 0;
  const cursor = options.cursor ?? null;

  try {
    return await t.invoke<LiteratureSearchPage>("literature_search_paged", {
      source,
      query,
      limit,
      offset,
      cursor,
    });
  } catch (err) {
    if (!isUnknownCommandError(err)) {
      throw err;
    }
    const candidates = await t.invoke<CitationCandidate[]>("literature_search", {
      source,
      query,
      limit,
    });
    return {
      source,
      query,
      candidates,
      total_count: candidates.length,
      page_size: limit,
      offset: 0,
      next_offset: null,
      next_cursor: null,
      has_more: false,
      provider_note: null,
    };
  }
}

export async function saveCitationToProject(
  projectId: EntityId,
  citation: CitationDraft,
  transport?: IpcTransport,
): Promise<Citation> {
  return getTransport(transport).invoke<Citation>("citation_save", {
    project_id: projectId,
    citation,
  });
}

export async function listProjectCitations(
  projectId: EntityId,
  transport?: IpcTransport,
): Promise<Citation[]> {
  return getTransport(transport).invoke<Citation[]>("citation_list", {
    project_id: projectId,
  });
}

export async function deleteProjectCitation(
  projectId: EntityId,
  citationId: EntityId,
  transport?: IpcTransport,
): Promise<boolean> {
  return getTransport(transport).invoke<boolean>("citation_delete", {
    project_id: projectId,
    citation_id: citationId,
  });
}

export async function linkProjectCitation(
  projectId: EntityId,
  citationId: EntityId,
  entityId: EntityId,
  transport?: IpcTransport,
): Promise<Citation> {
  return getTransport(transport).invoke<Citation>("citation_link", {
    project_id: projectId,
    citation_id: citationId,
    entity_id: entityId,
  });
}

export async function unlinkProjectCitation(
  projectId: EntityId,
  citationId: EntityId,
  entityId: EntityId,
  transport?: IpcTransport,
): Promise<Citation> {
  return getTransport(transport).invoke<Citation>("citation_unlink", {
    project_id: projectId,
    citation_id: citationId,
    entity_id: entityId,
  });
}

export async function exportProjectCitations(
  projectId: EntityId,
  format: CitationExportFormat,
  options: CitationExportOptions = {},
  transport?: IpcTransport,
): Promise<CitationExportResult> {
  return getTransport(transport).invoke<CitationExportResult>("citation_export", {
    project_id: projectId,
    format,
    citation_ids: options.citationIds ?? null,
    output_relative_path: options.outputRelativePath ?? null,
  });
}

/**
 * Opens a verified `https://` publication URL via the native macOS opener command
 * (never allows `javascript:`, `file://`, or `http://`).
 */
export async function openExternalPublicationUrl(
  url: string,
  transport?: IpcTransport,
): Promise<void> {
  const trimmed = url.trim();
  if (!trimmed.startsWith("https://")) {
    throw new Error("Refusing to open non-HTTPS publication URL.");
  }
  const t = getTransport(transport);
  if (t.isAvailable()) {
    try {
      await t.invoke<void>("literature_open_url", { url: trimmed });
      return;
    } catch (err) {
      if (!isUnknownCommandError(err)) {
        throw err;
      }
    }
  }
  if (typeof window !== "undefined") {
    window.open(trimmed, "_blank", "noopener,noreferrer");
  }
}

export interface ExportableCitationLike {
  title: string;
  authors: readonly string[];
  venue?: string | null;
  year?: number | null;
  doi?: string | null;
  pmid?: string | null;
  arxivId?: string | null;
  url?: string | null;
  notes?: string | null;
}

function escapeBibtex(raw: string): string {
  return raw
    .replace(/\\/g, "\\textbackslash{}")
    .replace(/\{/g, "\\{")
    .replace(/\}/g, "\\}")
    .replace(/%/g, "\\%")
    .replace(/&/g, "\\&")
    .replace(/#/g, "\\#")
    .replace(/\$/g, "\\$")
    .replace(/\s+/g, " ")
    .trim();
}

function buildBibtexKey(cit: ExportableCitationLike): string {
  const firstAuthor = (cit.authors[0] ?? "ref").trim();
  const tokens = firstAuthor.split(/\s+/);
  let surname = tokens[tokens.length - 1] ?? "ref";
  if (tokens.length >= 2 && /^[A-Z.]{1,3}$/.test(surname)) {
    surname = tokens[0] ?? surname;
  }
  if (firstAuthor.includes(",")) {
    surname = firstAuthor.split(",")[0] ?? surname;
  }
  const authorClean = surname.toLowerCase().replace(/[^a-z0-9]/g, "") || "ref";
  const yearClean = cit.year ? String(cit.year) : "nd";
  const stopWords = new Set(["the", "and", "for", "with", "from", "into", "that", "this"]);
  const titleWord =
    cit.title
      .toLowerCase()
      .split(/[^a-z0-9]+/)
      .find((w) => w.length >= 3 && !stopWords.has(w)) ?? "paper";
  return `${authorClean}${yearClean}${titleWord}`;
}

export function formatCitationsBibtexClient(citations: readonly ExportableCitationLike[]): string {
  const seen = new Map<string, number>();
  const entries = citations.map((cit) => {
    const base = buildBibtexKey(cit);
    const idx = seen.get(base) ?? 0;
    seen.set(base, idx + 1);
    const key = idx === 0 ? base : `${base}${String.fromCharCode(97 + ((idx - 1) % 26))}`;
    const entryType = cit.venue?.trim() ? "article" : "misc";
    const lines = [`@${entryType}{${key},`, `  title = {{${escapeBibtex(cit.title)}}},`];
    if (cit.authors.length > 0) {
      lines.push(`  author = {${cit.authors.map(escapeBibtex).join(" and ")}},`);
    }
    if (cit.venue?.trim()) {
      lines.push(`  journal = {${escapeBibtex(cit.venue)}},`);
    }
    if (cit.year != null) {
      lines.push(`  year = {${cit.year}},`);
    }
    const doi = normalizeDoi(cit.doi);
    if (doi) {
      lines.push(`  doi = {${doi}},`);
    }
    const pmid = normalizePmid(cit.pmid);
    if (pmid) {
      lines.push(`  pmid = {${pmid}},`);
    }
    const url = resolvePublicationUrl(cit);
    if (url) {
      lines.push(`  url = {${url}},`);
    }
    if (cit.notes?.trim()) {
      lines.push(`  note = {${escapeBibtex(cit.notes)}},`);
    }
    lines.push("}");
    return lines.join("\n");
  });
  return entries.length > 0 ? `${entries.join("\n\n")}\n` : "";
}

export function formatCitationsRisClient(citations: readonly ExportableCitationLike[]): string {
  const records = citations.map((cit) => {
    const lines = [`TY  - ${cit.venue?.trim() ? "JOUR" : "GEN"}`];
    lines.push(`TI  - ${cit.title.replace(/\s+/g, " ").trim()}`);
    for (const author of cit.authors) {
      const clean = author.replace(/\s+/g, " ").trim();
      if (clean) lines.push(`AU  - ${clean}`);
    }
    if (cit.venue?.trim()) {
      const v = cit.venue.replace(/\s+/g, " ").trim();
      lines.push(`JO  - ${v}`);
      lines.push(`T2  - ${v}`);
    }
    if (cit.year != null) {
      lines.push(`PY  - ${cit.year}`);
    }
    const doi = normalizeDoi(cit.doi);
    if (doi) {
      lines.push(`DO  - ${doi}`);
    }
    const pmid = normalizePmid(cit.pmid);
    if (pmid) {
      lines.push(`AN  - PMID:${pmid}`);
    }
    const url = resolvePublicationUrl(cit);
    if (url) {
      lines.push(`UR  - ${url}`);
    }
    if (cit.notes?.trim()) {
      lines.push(`N1  - ${cit.notes.replace(/\s+/g, " ").trim()}`);
    }
    lines.push("ER  - ");
    return lines.join("\n");
  });
  return records.length > 0 ? `${records.join("\n\n")}\n` : "";
}

export { isTauriRuntime };
