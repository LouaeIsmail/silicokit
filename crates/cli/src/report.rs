//! Deterministic, offline scientific report renderer for SilicoKit (M05).
//!
//! Exports one structured `ReportDocument` into:
//! - Markdown (`.md`) with YAML frontmatter and provenance tables
//! - Self-contained HTML (`.html`) with SilicoKit graphite/teal design tokens,
//!   non-color-only data-origin badges, strict CSP, and complete XSS escaping
//! - Standards-compliant vector PDF 1.4 (`.pdf`) generated purely in Rust with
//!   zero network or headless browser dependencies

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_RESEARCH_ONLY_NOTICE: &str = "Research use only. Outputs represent computational model predictions and statistical summaries, not clinical recommendations, validated therapies, or laboratory proof.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportFormat {
    Markdown,
    Html,
    Pdf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MethodsSection {
    pub heading: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProvenanceEntry {
    pub category: String,
    pub name: String,
    pub revision: String,
    pub sha256: String,
    pub license: String,
    pub data_origin: String,
    #[serde(default)]
    pub backend_actual: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportMetricRow {
    pub metric_key: String,
    pub display_name: String,
    pub value_formatted: String,
    pub unit: String,
    pub data_origin: String,
    pub denominator_n: u64,
    pub missing_n: u64,
    #[serde(default)]
    pub split_id: Option<String>,
    #[serde(default)]
    pub training_exposure: Option<String>,
    #[serde(default)]
    pub caveats: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportAssertionRow {
    pub assertion_id: String,
    pub claim_text: String,
    pub criterion_summary: String,
    pub status: String,
    pub observed_summary: String,
    #[serde(default)]
    pub baseline_summary: Option<String>,
    #[serde(default)]
    pub caveats: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportFigure {
    pub figure_id: String,
    pub title: String,
    pub caption: String,
    pub data_origin: String,
    #[serde(default)]
    pub downsampling_note: Option<String>,
    #[serde(default)]
    pub relative_path: Option<String>,
    #[serde(default)]
    pub svg_markup: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportDocument {
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    pub project_name: String,
    pub generated_at: String,
    #[serde(default = "default_notice")]
    pub research_only_notice: String,
    #[serde(default)]
    pub methods_sections: Vec<MethodsSection>,
    #[serde(default)]
    pub provenance: Vec<ProvenanceEntry>,
    #[serde(default)]
    pub metrics: Vec<ReportMetricRow>,
    #[serde(default)]
    pub assertions: Vec<ReportAssertionRow>,
    #[serde(default)]
    pub figures: Vec<ReportFigure>,
    #[serde(default)]
    pub caveats: Vec<String>,
}

fn default_notice() -> String {
    DEFAULT_RESEARCH_ONLY_NOTICE.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratedReportFile {
    pub format: ReportFormat,
    pub path: PathBuf,
    pub byte_size: u64,
    pub sha256: String,
}

/// Renders the report into deterministic Markdown with YAML provenance frontmatter.
pub fn render_markdown(doc: &ReportDocument) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "schema_version: 1");
    let _ = writeln!(out, "title: {}", yaml_quote(&doc.title));
    let _ = writeln!(out, "project: {}", yaml_quote(&doc.project_name));
    let _ = writeln!(out, "generated_at: {}", yaml_quote(&doc.generated_at));
    let _ = writeln!(out, "provenance_records: {}", doc.provenance.len());
    let _ = writeln!(out, "metrics_count: {}", doc.metrics.len());
    let _ = writeln!(out, "assertions_count: {}", doc.assertions.len());
    let _ = writeln!(out, "---\n");

    let _ = writeln!(out, "# {}\n", doc.title);
    if let Some(sub) = &doc.subtitle {
        let _ = writeln!(out, "_{}_\n", sub);
    }
    let _ = writeln!(
        out,
        "**Project:** {} | **Generated:** {}\n",
        doc.project_name, doc.generated_at
    );
    let _ = writeln!(out, "> **Notice:** {}\n", doc.research_only_notice);

    if !doc.methods_sections.is_empty() {
        let _ = writeln!(out, "## Methods\n");
        for sec in &doc.methods_sections {
            let _ = writeln!(out, "### {}\n", sec.heading);
            let _ = writeln!(out, "{}\n", sec.body);
        }
    }

    if !doc.provenance.is_empty() {
        let _ = writeln!(out, "## Provenance (Models, Datasets, Environment)\n");
        let _ = writeln!(
            out,
            "| Category | Name | Revision | SHA-256 | License | Origin | Backend |"
        );
        let _ = writeln!(out, "|---|---|---|---|---|---|---|");
        for p in &doc.provenance {
            let _ = writeln!(
                out,
                "| {} | {} | `{}` | `{}` | {} | {} | {} |",
                md_cell(&p.category),
                md_cell(&p.name),
                md_cell(&p.revision),
                md_cell(&p.sha256),
                md_cell(&p.license),
                md_cell(&p.data_origin),
                md_cell(p.backend_actual.as_deref().unwrap_or("—")),
            );
        }
        let _ = writeln!(out);
    }

    if !doc.metrics.is_empty() {
        let _ = writeln!(out, "## Computed Metrics\n");
        let _ = writeln!(
            out,
            "| Metric | Value | Unit | Origin | n | Missing | Split | Training Exposure |"
        );
        let _ = writeln!(out, "|---|---|---|---|---:|---:|---|---|");
        for m in &doc.metrics {
            let _ = writeln!(
                out,
                "| {} (`{}`) | `{}` | {} | {} | {} | {} | {} | {} |",
                md_cell(&m.display_name),
                md_cell(&m.metric_key),
                md_cell(&m.value_formatted),
                md_cell(&m.unit),
                md_cell(&m.data_origin),
                m.denominator_n,
                m.missing_n,
                md_cell(m.split_id.as_deref().unwrap_or("—")),
                md_cell(m.training_exposure.as_deref().unwrap_or("unknown")),
            );
        }
        let _ = writeln!(out);
    }

    if !doc.assertions.is_empty() {
        let _ = writeln!(out, "## Scientific Assertions & Evidence\n");
        let _ = writeln!(
            out,
            "| ID | Researcher Claim | Criterion | Status | Observed | Baseline |"
        );
        let _ = writeln!(out, "|---|---|---|---|---|---|");
        for a in &doc.assertions {
            let _ = writeln!(
                out,
                "| `{}` | {} | `{}` | **{}** | {} | {} |",
                md_cell(&a.assertion_id),
                md_cell(&a.claim_text),
                md_cell(&a.criterion_summary),
                md_cell(&a.status),
                md_cell(&a.observed_summary),
                md_cell(a.baseline_summary.as_deref().unwrap_or("—")),
            );
        }
        let _ = writeln!(out);
    }

    if !doc.figures.is_empty() {
        let _ = writeln!(out, "## Figures\n");
        for f in &doc.figures {
            let _ = writeln!(out, "### {} — {} [{}]\n", f.figure_id, f.title, f.data_origin);
            if let Some(rel) = &f.relative_path {
                let _ = writeln!(out, "![{}]({})\n", f.title, rel);
            }
            let _ = writeln!(out, "{}\n", f.caption);
            if let Some(ds) = &f.downsampling_note {
                let _ = writeln!(out, "_Downsampling note: {}_\n", ds);
            }
        }
    }

    let mut all_caveats = doc.caveats.clone();
    if !doc.assertions.is_empty() {
        all_caveats.push(
            "Assertion evaluation states (criterion_met / criterion_not_met / inconclusive / stale) evaluate declared computational criteria and do not constitute automatic biological proof.".to_string(),
        );
    }
    if !all_caveats.is_empty() {
        let _ = writeln!(out, "## Caveats & Limitations\n");
        for c in &all_caveats {
            let _ = writeln!(out, "- {}", c);
        }
        let _ = writeln!(out);
    }

    out
}

/// Renders a self-contained HTML5 report with SilicoKit graphite/teal design tokens,
/// zero external network calls, strict CSP, and full XSS escaping.
pub fn render_html(doc: &ReportDocument) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "<!doctype html>");
    let _ = writeln!(out, "<html lang=\"en\">");
    let _ = writeln!(out, "<head>");
    let _ = writeln!(out, "  <meta charset=\"utf-8\" />");
    let _ = writeln!(
        out,
        "  <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:;\" />"
    );
    let _ = writeln!(
        out,
        "  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" />"
    );
    let _ = writeln!(out, "  <title>{} — SilicoKit Report</title>", escape_html(&doc.title));
    let _ = writeln!(
        out,
        r#"  <style>
    :root {{
      --sk-graphite: #1f2328;
      --sk-teal: #2f9484;
      --sk-teal-text: #1d6b5e;
      --sk-cool-gray: #8a949e;
      --sk-bg: #f7f8f9;
      --sk-surface: #ffffff;
      --sk-border: #d0d7de;
      --sk-text: #1f2328;
      --sk-muted: #57606a;
    }}
    @media (prefers-color-scheme: dark) {{
      :root {{
        --sk-bg: #16191d;
        --sk-surface: #1f2328;
        --sk-border: #363d46;
        --sk-text: #f0f2f5;
        --sk-muted: #9aa4ae;
        --sk-teal-text: #4bc7b4;
      }}
    }}
    body {{
      margin: 0;
      padding: 28px;
      background: var(--sk-bg);
      color: var(--sk-text);
      font-family: "Inter", -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif;
      font-size: 13.5px;
      line-height: 1.55;
    }}
    .container {{ max-width: 1020px; margin: 0 auto; }}
    header {{
      border-bottom: 2px solid var(--sk-teal);
      padding-bottom: 12px;
      margin-bottom: 18px;
    }}
    h1 {{ margin: 0 0 4px 0; font-size: 22px; letter-spacing: -0.01em; }}
    h2 {{ margin: 24px 0 10px 0; font-size: 15px; border-bottom: 1px solid var(--sk-border); padding-bottom: 4px; }}
    h3 {{ margin: 14px 0 6px 0; font-size: 13.5px; }}
    .meta {{ color: var(--sk-muted); font-size: 12px; }}
    .notice {{
      background: var(--sk-surface);
      border: 1px solid var(--sk-border);
      border-left: 4px solid var(--sk-teal);
      padding: 10px 14px;
      border-radius: 4px;
      margin: 14px 0 20px 0;
      font-size: 12.5px;
    }}
    table {{
      width: 100%;
      border-collapse: collapse;
      background: var(--sk-surface);
      border: 1px solid var(--sk-border);
      font-size: 12.5px;
      margin-bottom: 16px;
    }}
    th, td {{
      padding: 7px 9px;
      border: 1px solid var(--sk-border);
      text-align: left;
      vertical-align: top;
      word-break: break-word;
    }}
    th {{ background: rgba(138, 148, 158, 0.12); font-weight: 600; }}
    code {{
      font-family: "Source Code Pro", ui-monospace, "SF Mono", Menlo, monospace;
      font-size: 11.5px;
    }}
    .origin-badge {{
      display: inline-block;
      padding: 1px 6px;
      border-radius: 3px;
      font-family: "Source Code Pro", ui-monospace, monospace;
      font-size: 11px;
      border: 1px solid var(--sk-border);
    }}
    .origin-measured {{ border-style: solid; }}
    .origin-predicted {{ border-style: dashed; }}
    .origin-computed {{ border-style: dotted; }}
    .origin-synthetic {{ border-style: double; }}
    .status-pill {{
      display: inline-block;
      padding: 1px 7px;
      border-radius: 3px;
      border: 1px solid var(--sk-teal-text);
      color: var(--sk-teal-text);
      font-weight: 600;
      font-size: 11.5px;
    }}
    figure {{
      margin: 14px 0;
      padding: 12px;
      background: var(--sk-surface);
      border: 1px solid var(--sk-border);
      border-radius: 4px;
    }}
    figcaption {{ margin-top: 8px; color: var(--sk-muted); font-size: 12px; }}
  </style>"#
    );
    let _ = writeln!(out, "</head>");
    let _ = writeln!(out, "<body>");
    let _ = writeln!(out, "<div class=\"container\">");

    let _ = writeln!(out, "  <header>");
    let _ = writeln!(out, "    <h1>{}</h1>", escape_html(&doc.title));
    if let Some(sub) = &doc.subtitle {
        let _ = writeln!(out, "    <div class=\"meta\">{}</div>", escape_html(sub));
    }
    let _ = writeln!(
        out,
        "    <div class=\"meta\">SilicoKit Report &middot; Project: {} &middot; Generated: {}</div>",
        escape_html(&doc.project_name),
        escape_html(&doc.generated_at)
    );
    let _ = writeln!(out, "  </header>");

    let _ = writeln!(
        out,
        "  <div class=\"notice\"><strong>Research Use Only:</strong> {}</div>",
        escape_html(&doc.research_only_notice)
    );

    if !doc.methods_sections.is_empty() {
        let _ = writeln!(out, "  <section><h2>Methods</h2>");
        for sec in &doc.methods_sections {
            let _ = writeln!(out, "    <h3>{}</h3>", escape_html(&sec.heading));
            let _ = writeln!(out, "    <p>{}</p>", escape_html(&sec.body));
        }
        let _ = writeln!(out, "  </section>");
    }

    if !doc.provenance.is_empty() {
        let _ = writeln!(
            out,
            "  <section><h2>Provenance</h2><table><thead><tr><th>Category</th><th>Name</th><th>Revision</th><th>SHA-256</th><th>License</th><th>Origin</th><th>Backend</th></tr></thead><tbody>"
        );
        for p in &doc.provenance {
            let _ = writeln!(
                out,
                "    <tr><td>{}</td><td>{}</td><td><code>{}</code></td><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape_html(&p.category),
                escape_html(&p.name),
                escape_html(&p.revision),
                escape_html(&p.sha256),
                escape_html(&p.license),
                origin_badge_html(&p.data_origin),
                escape_html(p.backend_actual.as_deref().unwrap_or("—")),
            );
        }
        let _ = writeln!(out, "  </tbody></table></section>");
    }

    if !doc.metrics.is_empty() {
        let _ = writeln!(
            out,
            "  <section><h2>Computed Metrics</h2><table><thead><tr><th>Metric</th><th>Value</th><th>Unit</th><th>Origin</th><th>n</th><th>Missing</th><th>Split</th><th>Training Exposure</th></tr></thead><tbody>"
        );
        for m in &doc.metrics {
            let _ = writeln!(
                out,
                "    <tr><td>{} <br/><code>{}</code></td><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape_html(&m.display_name),
                escape_html(&m.metric_key),
                escape_html(&m.value_formatted),
                escape_html(&m.unit),
                origin_badge_html(&m.data_origin),
                m.denominator_n,
                m.missing_n,
                escape_html(m.split_id.as_deref().unwrap_or("—")),
                escape_html(m.training_exposure.as_deref().unwrap_or("unknown")),
            );
        }
        let _ = writeln!(out, "  </tbody></table></section>");
    }

    if !doc.assertions.is_empty() {
        let _ = writeln!(
            out,
            "  <section><h2>Scientific Assertions &amp; Evidence</h2><table><thead><tr><th>ID</th><th>Researcher Claim</th><th>Criterion</th><th>Status</th><th>Observed</th><th>Baseline</th></tr></thead><tbody>"
        );
        for a in &doc.assertions {
            let _ = writeln!(
                out,
                "    <tr><td><code>{}</code></td><td>{}</td><td><code>{}</code></td><td><span class=\"status-pill\">{}</span></td><td>{}</td><td>{}</td></tr>",
                escape_html(&a.assertion_id),
                escape_html(&a.claim_text),
                escape_html(&a.criterion_summary),
                escape_html(&a.status),
                escape_html(&a.observed_summary),
                escape_html(a.baseline_summary.as_deref().unwrap_or("—")),
            );
        }
        let _ = writeln!(out, "  </tbody></table></section>");
    }

    if !doc.figures.is_empty() {
        let _ = writeln!(out, "  <section><h2>Figures</h2>");
        for f in &doc.figures {
            let _ = writeln!(out, "    <figure>");
            let _ = writeln!(
                out,
                "      <div><strong>{} — {}</strong> {}</div>",
                escape_html(&f.figure_id),
                escape_html(&f.title),
                origin_badge_html(&f.data_origin)
            );
            if let Some(svg) = &f.svg_markup {
                if let Some(safe_svg) = sanitize_svg_fragment(svg) {
                    let _ = writeln!(out, "      <div class=\"figure-svg\">{}</div>", safe_svg);
                } else {
                    let _ = writeln!(
                        out,
                        "      <div class=\"meta\">[Inline SVG omitted by security sanitizer]</div>"
                    );
                }
            }
            let _ = writeln!(out, "      <figcaption>{}", escape_html(&f.caption));
            if let Some(ds) = &f.downsampling_note {
                let _ = write!(out, " <em>({})</em>", escape_html(ds));
            }
            let _ = writeln!(out, "</figcaption>");
            let _ = writeln!(out, "    </figure>");
        }
        let _ = writeln!(out, "  </section>");
    }

    let mut all_caveats = doc.caveats.clone();
    if !doc.assertions.is_empty() {
        all_caveats.push(
            "Assertion evaluation states evaluate declared computational criteria and do not constitute automatic biological proof.".to_string(),
        );
    }
    if !all_caveats.is_empty() {
        let _ = writeln!(out, "  <section><h2>Caveats &amp; Limitations</h2><ul>");
        for c in &all_caveats {
            let _ = writeln!(out, "    <li>{}</li>", escape_html(c));
        }
        let _ = writeln!(out, "  </ul></section>");
    }

    let _ = writeln!(out, "</div>");
    let _ = writeln!(out, "</body>");
    let _ = writeln!(out, "</html>");
    out
}

/// Renders a valid, multi-page PDF 1.4 binary purely in Rust with zero external
/// network, browser, or system tool dependencies.
pub fn render_pdf(doc: &ReportDocument) -> Vec<u8> {
    let mut layout = PdfPageBuilder::new();

    // Header band in SilicoKit Graphite (#1F2328) + Teal accent rule (#2F9484)
    layout.draw_header_banner(&doc.title, doc.subtitle.as_deref(), &doc.project_name, &doc.generated_at);

    // Research-only disclaimer box
    layout.draw_callout_box("RESEARCH USE ONLY", &doc.research_only_notice);

    // Methods
    if !doc.methods_sections.is_empty() {
        layout.draw_section_heading("Methods");
        for sec in &doc.methods_sections {
            layout.draw_subheading(&sec.heading);
            layout.draw_wrapped_paragraph(&sec.body, PdfFont::Regular, 9.5, 13.0, 0.0);
            layout.advance(4.0);
        }
    }

    // Provenance table
    if !doc.provenance.is_empty() {
        layout.draw_section_heading("Provenance (Models, Datasets, Environment)");
        for p in &doc.provenance {
            let short_sha = if p.sha256.len() > 16 {
                format!("{}...", &p.sha256[..16])
            } else {
                p.sha256.clone()
            };
            let line = format!(
                "[{}] {} | rev: {} | sha256: {} | license: {} | origin: {} | backend: {}",
                p.category,
                p.name,
                p.revision,
                short_sha,
                p.license,
                p.data_origin,
                p.backend_actual.as_deref().unwrap_or("-")
            );
            layout.draw_wrapped_paragraph(&line, PdfFont::Mono, 8.2, 11.5, 4.0);
        }
        layout.advance(4.0);
    }

    // Metrics
    if !doc.metrics.is_empty() {
        layout.draw_section_heading("Computed Metrics");
        for m in &doc.metrics {
            let line = format!(
                "{} ({}) = {} {} [origin: {}, n={}, missing={}, split={}, exposure={}]",
                m.display_name,
                m.metric_key,
                m.value_formatted,
                m.unit,
                m.data_origin,
                m.denominator_n,
                m.missing_n,
                m.split_id.as_deref().unwrap_or("-"),
                m.training_exposure.as_deref().unwrap_or("unknown")
            );
            layout.draw_wrapped_paragraph(&line, PdfFont::Mono, 8.2, 11.5, 4.0);
        }
        layout.advance(4.0);
    }

    // Assertions
    if !doc.assertions.is_empty() {
        layout.draw_section_heading("Scientific Assertions & Evidence");
        for a in &doc.assertions {
            let head = format!(
                "{} [{}]  criterion: {}",
                a.assertion_id, a.status, a.criterion_summary
            );
            layout.draw_wrapped_paragraph(&head, PdfFont::Bold, 9.0, 12.5, 2.0);
            let claim = format!("Claim: {}", a.claim_text);
            layout.draw_wrapped_paragraph(&claim, PdfFont::Regular, 8.8, 12.0, 8.0);
            let obs = format!(
                "Observed: {} | Baseline: {}",
                a.observed_summary,
                a.baseline_summary.as_deref().unwrap_or("-")
            );
            layout.draw_wrapped_paragraph(&obs, PdfFont::Mono, 8.2, 11.5, 8.0);
            layout.advance(3.0);
        }
    }

    // Figures & Captions
    if !doc.figures.is_empty() {
        layout.draw_section_heading("Figures");
        for f in &doc.figures {
            let mut body = format!("{} [{}]\n{}", f.title, f.data_origin, f.caption);
            if let Some(ds) = &f.downsampling_note {
                let _ = write!(body, "\nDownsampling: {ds}");
            }
            if let Some(rel) = &f.relative_path {
                let _ = write!(body, "\nArtifact: {rel}");
            }
            layout.draw_callout_box(&format!("FIGURE {}", f.figure_id), &body);
        }
    }

    // Caveats
    let mut all_caveats = doc.caveats.clone();
    if !doc.assertions.is_empty() {
        all_caveats.push(
            "Assertion states reflect declared computational criteria and are not automatic biological proof.".to_string(),
        );
    }
    if !all_caveats.is_empty() {
        layout.draw_section_heading("Caveats & Limitations");
        for c in &all_caveats {
            layout.draw_wrapped_paragraph(&format!("- {c}"), PdfFont::Regular, 9.0, 12.5, 4.0);
        }
    }

    layout.finish_pdf()
}

/// Writes the requested report formats to `output_dir/<stem>.<ext>` and returns
/// verified SHA-256 digests and exact byte sizes.
pub fn write_report_files(
    doc: &ReportDocument,
    output_dir: &Path,
    stem: &str,
    formats: &[ReportFormat],
) -> std::io::Result<Vec<GeneratedReportFile>> {
    fs::create_dir_all(output_dir)?;
    let mut results = Vec::with_capacity(formats.len());

    for &fmt in formats {
        let (ext, bytes): (&str, Vec<u8>) = match fmt {
            ReportFormat::Markdown => ("md", render_markdown(doc).into_bytes()),
            ReportFormat::Html => ("html", render_html(doc).into_bytes()),
            ReportFormat::Pdf => ("pdf", render_pdf(doc)),
        };
        let path = output_dir.join(format!("{stem}.{ext}"));
        fs::write(&path, &bytes)?;
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        results.push(GeneratedReportFile {
            format: fmt,
            path,
            byte_size: bytes.len() as u64,
            sha256: hex::encode(hasher.finalize()),
        });
    }

    Ok(results)
}

pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Conservative SVG allowlist check rejecting scripts, inline JS handlers, foreignObject, and iframes.
fn sanitize_svg_fragment(svg: &str) -> Option<String> {
    let trimmed = svg.trim();
    if !trimmed.starts_with("<svg") || !trimmed.ends_with("</svg>") {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let forbidden = [
        "<script",
        "javascript:",
        "vbscript:",
        "<foreignobject",
        "<iframe",
        "<object",
        "<embed",
        "onload=",
        "onerror=",
        "onclick=",
        "onmouseover=",
        "onfocus=",
    ];
    if forbidden.iter().any(|tok| lower.contains(tok)) {
        return None;
    }
    Some(trimmed.to_string())
}

fn origin_badge_html(origin: &str) -> String {
    let lower = origin.to_ascii_lowercase();
    let class = if lower.contains("measured") {
        "origin-measured"
    } else if lower.contains("predicted") {
        "origin-predicted"
    } else if lower.contains("synthetic") {
        "origin-synthetic"
    } else {
        "origin-computed"
    };
    format!(
        "<span class=\"origin-badge {class}\">{}</span>",
        escape_html(origin)
    )
}

fn md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

fn yaml_quote(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

// --- Pure-Rust PDF 1.4 Page Layout & Serializer ---

const PAGE_W: f64 = 612.0; // US Letter width in points
const PAGE_H: f64 = 792.0; // US Letter height in points
const MARGIN_X: f64 = 48.0;
const MARGIN_TOP: f64 = 52.0;
const MARGIN_BOTTOM: f64 = 54.0;

#[derive(Clone, Copy)]
enum PdfFont {
    Regular,
    Bold,
    Mono,
}

impl PdfFont {
    fn resource_name(self) -> &'static str {
        match self {
            Self::Regular => "/F1",
            Self::Bold => "/F2",
            Self::Mono => "/F3",
        }
    }

    fn avg_char_width_em(self) -> f64 {
        match self {
            Self::Regular => 0.50,
            Self::Bold => 0.54,
            Self::Mono => 0.60,
        }
    }
}

struct PdfPageBuilder {
    pages: Vec<String>,
    current: String,
    cursor_y: f64,
}

impl PdfPageBuilder {
    fn new() -> Self {
        Self {
            pages: Vec::new(),
            current: String::new(),
            cursor_y: PAGE_H - MARGIN_TOP,
        }
    }

    fn ensure_space(&mut self, needed_pt: f64) {
        if self.cursor_y - needed_pt < MARGIN_BOTTOM {
            let finished = std::mem::take(&mut self.current);
            self.pages.push(finished);
            self.cursor_y = PAGE_H - MARGIN_TOP;
        }
    }

    fn advance(&mut self, pt: f64) {
        self.cursor_y -= pt;
    }

    fn draw_header_banner(
        &mut self,
        title: &str,
        subtitle: Option<&str>,
        project: &str,
        generated_at: &str,
    ) {
        let banner_h = 68.0;
        let top = PAGE_H - 28.0;
        let bottom = top - banner_h;

        // Graphite rectangle (#1F2328 -> 0.122, 0.137, 0.157)
        let _ = writeln!(
            self.current,
            "q 0.122 0.137 0.157 rg {MARGIN_X:.1} {bottom:.1} {:.1} {banner_h:.1} re f Q",
            PAGE_W - 2.0 * MARGIN_X
        );
        // Teal bottom accent stripe (#2F9484 -> 0.184, 0.580, 0.518)
        let _ = writeln!(
            self.current,
            "q 0.184 0.580 0.518 rg {MARGIN_X:.1} {bottom:.1} {:.1} 3.0 re f Q",
            PAGE_W - 2.0 * MARGIN_X
        );

        // Title in white
        self.draw_text_line(
            MARGIN_X + 12.0,
            top - 24.0,
            title,
            PdfFont::Bold,
            15.0,
            (0.969, 0.973, 0.976),
        );
        if let Some(sub) = subtitle {
            self.draw_text_line(
                MARGIN_X + 12.0,
                top - 41.0,
                sub,
                PdfFont::Regular,
                9.5,
                (0.78, 0.82, 0.85),
            );
        }
        let meta = format!("SilicoKit | Project: {project} | Generated: {generated_at}");
        self.draw_text_line(
            MARGIN_X + 12.0,
            bottom + 10.0,
            &meta,
            PdfFont::Mono,
            8.0,
            (0.541, 0.580, 0.620),
        );

        self.cursor_y = bottom - 16.0;
    }

    fn draw_callout_box(&mut self, label: &str, text: &str) {
        let lines = wrap_text(text, PAGE_W - 2.0 * MARGIN_X - 24.0, PdfFont::Regular, 8.8);
        let box_h = 20.0 + (lines.len() as f64) * 11.8 + 8.0;
        self.ensure_space(box_h + 8.0);

        let top = self.cursor_y;
        let bottom = top - box_h;
        let width = PAGE_W - 2.0 * MARGIN_X;

        // Off-white fill (#F7F8F9) + Cool Gray border + Teal left bar
        let _ = writeln!(
            self.current,
            "q 0.969 0.973 0.976 rg 0.816 0.843 0.871 RG 0.7 w {MARGIN_X:.1} {bottom:.1} {width:.1} {box_h:.1} re B Q"
        );
        let _ = writeln!(
            self.current,
            "q 0.184 0.580 0.518 rg {MARGIN_X:.1} {bottom:.1} 3.5 {box_h:.1} re f Q"
        );

        let mut y = top - 14.0;
        self.draw_text_line(
            MARGIN_X + 10.0,
            y,
            label,
            PdfFont::Bold,
            8.5,
            (0.114, 0.420, 0.369),
        );
        y -= 13.0;
        for line in &lines {
            self.draw_text_line(MARGIN_X + 10.0, y, line, PdfFont::Regular, 8.8, (0.122, 0.137, 0.157));
            y -= 11.8;
        }
        self.cursor_y = bottom - 10.0;
    }

    fn draw_section_heading(&mut self, heading: &str) {
        self.ensure_space(28.0);
        self.cursor_y -= 4.0;
        self.draw_text_line(
            MARGIN_X,
            self.cursor_y,
            heading,
            PdfFont::Bold,
            12.0,
            (0.122, 0.137, 0.157),
        );
        let rule_y = self.cursor_y - 4.0;
        let _ = writeln!(
            self.current,
            "q 0.184 0.580 0.518 RG 0.8 w {MARGIN_X:.1} {rule_y:.1} m {:.1} {rule_y:.1} l S Q",
            PAGE_W - MARGIN_X
        );
        self.cursor_y -= 18.0;
    }

    fn draw_subheading(&mut self, heading: &str) {
        self.ensure_space(18.0);
        self.draw_text_line(
            MARGIN_X,
            self.cursor_y,
            heading,
            PdfFont::Bold,
            10.0,
            (0.122, 0.137, 0.157),
        );
        self.cursor_y -= 14.0;
    }

    fn draw_wrapped_paragraph(
        &mut self,
        text: &str,
        font: PdfFont,
        size: f64,
        leading: f64,
        indent: f64,
    ) {
        let max_w = PAGE_W - 2.0 * MARGIN_X - indent;
        for line in wrap_text(text, max_w, font, size) {
            self.ensure_space(leading + 2.0);
            self.draw_text_line(
                MARGIN_X + indent,
                self.cursor_y,
                &line,
                font,
                size,
                (0.122, 0.137, 0.157),
            );
            self.cursor_y -= leading;
        }
    }

    fn draw_text_line(
        &mut self,
        x: f64,
        y: f64,
        text: &str,
        font: PdfFont,
        size: f64,
        rgb: (f64, f64, f64),
    ) {
        let escaped = pdf_escape_literal(text);
        let _ = writeln!(
            self.current,
            "BT {:.3} {:.3} {:.3} rg {} {:.1} Tf 1 0 0 1 {:.1} {:.1} Tm ({}) Tj ET",
            rgb.0,
            rgb.1,
            rgb.2,
            font.resource_name(),
            size,
            x,
            y,
            escaped
        );
    }

    fn finish_pdf(mut self) -> Vec<u8> {
        if !self.current.is_empty() || self.pages.is_empty() {
            self.pages.push(self.current);
        }

        let total_pages = self.pages.len();
        for (idx, stream) in self.pages.iter_mut().enumerate() {
            let footer = format!(
                "SilicoKit Scientific Report - Research Use Only - Page {} of {}",
                idx + 1,
                total_pages
            );
            let _ = writeln!(
                stream,
                "q 0.816 0.843 0.871 RG 0.5 w {MARGIN_X:.1} 38.0 m {:.1} 38.0 l S Q",
                PAGE_W - MARGIN_X
            );
            let _ = writeln!(
                stream,
                "BT 0.341 0.376 0.416 rg /F1 8.0 Tf 1 0 0 1 {MARGIN_X:.1} 26.0 Tm ({}) Tj ET",
                pdf_escape_literal(&footer)
            );
        }

        // Object layout:
        // 1: Catalog
        // 2: Pages
        // 3: Font F1 (Helvetica)
        // 4: Font F2 (Helvetica-Bold)
        // 5: Font F3 (Courier)
        // For page i (0..N):
        //   6 + 2*i: Page object
        //   7 + 2*i: Content stream object
        let mut objects: Vec<Vec<u8>> = Vec::with_capacity(5 + 2 * total_pages);
        let kids: Vec<String> = (0..total_pages).map(|i| format!("{} 0 R", 6 + 2 * i)).collect();

        objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
        objects.push(
            format!(
                "<< /Type /Pages /Kids [{}] /Count {} >>",
                kids.join(" "),
                total_pages
            )
            .into_bytes(),
        );
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>".to_vec());
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".to_vec());

        for (i, stream) in self.pages.iter().enumerate() {
            let content_obj_num = 7 + 2 * i;
            let page_dict = format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W:.0} {PAGE_H:.0}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R >> >> /Contents {content_obj_num} 0 R >>"
            );
            objects.push(page_dict.into_bytes());

            let stream_bytes = stream.as_bytes();
            let mut content = format!("<< /Length {} >>\nstream\n", stream_bytes.len()).into_bytes();
            content.extend_from_slice(stream_bytes);
            content.extend_from_slice(b"endstream");
            objects.push(content);
        }

        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

        let mut offsets: Vec<usize> = Vec::with_capacity(objects.len() + 1);
        offsets.push(0);

        for (idx, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            let obj_num = idx + 1;
            pdf.extend_from_slice(format!("{obj_num} 0 obj\n").as_bytes());
            pdf.extend_from_slice(body);
            pdf.extend_from_slice(b"\nendobj\n");
        }

        let xref_offset = pdf.len();
        pdf.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
        pdf.extend_from_slice(b"0000000000 65535 f \n");
        for offset in offsets.iter().skip(1) {
            pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
                objects.len() + 1,
                xref_offset
            )
            .as_bytes(),
        );
        pdf
    }
}

fn wrap_text(text: &str, max_width_pt: f64, font: PdfFont, size: f64) -> Vec<String> {
    let chars_per_line = ((max_width_pt / (size * font.avg_char_width_em())).floor() as usize).max(20);
    let mut out = Vec::new();
    for raw_para in text.split('\n') {
        if raw_para.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let mut current = String::new();
        for word in raw_para.split_whitespace() {
            if current.is_empty() {
                if word.len() > chars_per_line {
                    for chunk in word.as_bytes().chunks(chars_per_line) {
                        out.push(String::from_utf8_lossy(chunk).into_owned());
                    }
                } else {
                    current.push_str(word);
                }
            } else if current.len() + 1 + word.len() <= chars_per_line {
                current.push(' ');
                current.push_str(word);
            } else {
                out.push(std::mem::take(&mut current));
                if word.len() > chars_per_line {
                    for chunk in word.as_bytes().chunks(chars_per_line) {
                        out.push(String::from_utf8_lossy(chunk).into_owned());
                    }
                } else {
                    current.push_str(word);
                }
            }
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn pdf_escape_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '—' | '–' => out.push('-'),
            '·' | '•' => out.push_str(" | "),
            '“' | '”' => out.push('"'),
            '‘' | '’' => out.push('\''),
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            c if c.is_whitespace() => out.push(' '),
            _ => out.push('?'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_doc() -> ReportDocument {
        ReportDocument {
            title: "CellGemma E4B Reference Perturbation Report".to_string(),
            subtitle: Some("Two-stage residual token and ExpressionDecoder evaluation".to_string()),
            project_name: "k562-reference-study".to_string(),
            generated_at: "2026-12-06T07:30:00Z".to_string(),
            research_only_notice: DEFAULT_RESEARCH_ONLY_NOTICE.to_string(),
            methods_sections: vec![MethodsSection {
                heading: "Model Execution".to_string(),
                body: "Executed pinned CellGemma E4B revision in bfloat16 on PyTorch MPS with official ExpressionDecoder.".to_string(),
            }],
            provenance: vec![
                ProvenanceEntry {
                    category: "Model".to_string(),
                    name: "google/cellgemma-e4b".to_string(),
                    revision: "6212145e0131d3744171739ea5232afc6aaa7c76".to_string(),
                    sha256: "a".repeat(64),
                    license: "Apache-2.0".to_string(),
                    data_origin: "predicted".to_string(),
                    backend_actual: Some("pytorch_mps".to_string()),
                },
                ProvenanceEntry {
                    category: "Dataset".to_string(),
                    name: "controls_sample.json".to_string(),
                    revision: "v1".to_string(),
                    sha256: "b".repeat(64),
                    license: "Apache-2.0".to_string(),
                    data_origin: "measured".to_string(),
                    backend_actual: None,
                },
            ],
            metrics: vec![ReportMetricRow {
                metric_key: "metrics/delta_pearson_top50".to_string(),
                display_name: "Delta Pearson r (Top 50 DEGs)".to_string(),
                value_formatted: "0.742".to_string(),
                unit: "pearson_r".to_string(),
                data_origin: "computed".to_string(),
                denominator_n: 50,
                missing_n: 0,
                split_id: Some("heldout-v1".to_string()),
                training_exposure: Some("domain_overlap_possible".to_string()),
                caveats: vec!["Synthetic fixture example for unit test only.".to_string()],
            }],
            assertions: vec![ReportAssertionRow {
                assertion_id: "assert-baseline-01".to_string(),
                claim_text: "Model correlation exceeds zero-change baseline by >= 0.05 on held-out split.".to_string(),
                criterion_summary: "difference_gte(0.05)".to_string(),
                status: "criterion_met".to_string(),
                observed_summary: "0.742".to_string(),
                baseline_summary: Some("0.510".to_string()),
                caveats: vec![],
            }],
            figures: vec![ReportFigure {
                figure_id: "Fig1".to_string(),
                title: "Predicted vs Observed Delta Expression".to_string(),
                caption: "Scatter plot comparing Stage 2 continuous LFC predictions against held-out observations.".to_string(),
                data_origin: "predicted".to_string(),
                downsampling_note: Some("Displayed 2,000 of 19,200 genes via stratified decimation; full data in Parquet.".to_string()),
                relative_path: Some("plots/fig1.svg".to_string()),
                svg_markup: Some("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"40\"><rect width=\"120\" height=\"40\" fill=\"#2f9484\"/></svg>".to_string()),
            }],
            caveats: vec![
                "Training exposure status for overlapping cell lines must be verified before generalization claims.".to_string(),
            ],
        }
    }

    #[test]
    fn renders_valid_pdf_structure_xref_and_content_stream() {
        let doc = sample_doc();
        let pdf = render_pdf(&doc);
        let text = String::from_utf8_lossy(&pdf);

        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(text.contains("xref\n0 "));
        assert!(text.contains("trailer\n<< /Size "));
        assert!(text.contains("startxref\n"));
        assert!(text.ends_with("%%EOF\n"));
        assert!(text.contains("CellGemma E4B Reference Perturbation Report"));
        assert!(text.contains("RESEARCH USE ONLY"));
        assert!(text.contains("6212145e0131d3744171739ea5232afc6aaa7c76"));
        assert!(text.contains("assert-baseline-01"));
        assert!(text.contains("FIGURE Fig1"));
        assert!(text.contains("Page 1 of "));
    }

    #[test]
    fn html_escapes_xss_payloads_and_sanitizes_malicious_svg() {
        let mut doc = sample_doc();
        doc.title = "Report <script>alert('xss')</script>".to_string();
        doc.metrics[0].display_name = "<img src=x onerror=alert(1)>".to_string();
        doc.assertions[0].claim_text = "\" onclick=\"evil()".to_string();
        doc.figures.push(ReportFigure {
            figure_id: "FigEvil".to_string(),
            title: "Malicious SVG".to_string(),
            caption: "Attempted injection".to_string(),
            data_origin: "synthetic".to_string(),
            downsampling_note: None,
            relative_path: None,
            svg_markup: Some("<svg><script>alert(1)</script></svg>".to_string()),
        });

        let html = render_html(&doc);
        assert!(!html.contains("<script>alert"));
        assert!(!html.contains("<img src=x onerror="));
        assert!(html.contains("&lt;script&gt;alert(&#39;xss&#39;)&lt;/script&gt;"));
        assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
        assert!(html.contains("Inline SVG omitted by security sanitizer"));
        // Safe SVG still embedded
        assert!(html.contains("fill=\"#2f9484\""));
        // Strict CSP present
        assert!(html.contains("Content-Security-Policy"));
    }

    #[test]
    fn markdown_and_file_writer_preserve_complete_provenance() {
        let doc = sample_doc();
        let md = render_markdown(&doc);
        assert!(md.contains("schema_version: 1"));
        assert!(md.contains("google/cellgemma-e4b"));
        assert!(md.contains("6212145e0131d3744171739ea5232afc6aaa7c76"));
        assert!(md.contains("criterion_met"));
        assert!(md.contains("do not constitute automatic biological proof"));

        let dir = tempdir().unwrap();
        let written = write_report_files(
            &doc,
            dir.path(),
            "report-01",
            &[ReportFormat::Markdown, ReportFormat::Html, ReportFormat::Pdf],
        )
        .unwrap();
        assert_eq!(written.len(), 3);
        for item in &written {
            assert!(item.path.is_file());
            assert!(item.byte_size > 100);
            assert_eq!(item.sha256.len(), 64);
        }
    }
}
