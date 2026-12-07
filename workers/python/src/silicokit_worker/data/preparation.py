"""Immutable, reversible dataset preparation & full-resolution export (M04, M05, T05).

Rules enforced:
- Original input file is NEVER modified.
- Sparse matrices stay sparse during filtering, normalize_total, and log1p.
- Double normalization (e.g. normalizing already-normalized data or log1p twice) is blocked.
- Every transformation records exact library name, version, parameters, and timestamp.
"""

from __future__ import annotations

import importlib.metadata
import json
import math
from pathlib import Path
from typing import Any

import anndata as ad
import numpy as np
import pandas as pd
import pyarrow as pa
import pyarrow.parquet as pq
import scipy
import scipy.sparse as sp

from silicokit_worker.adapter_base import WorkerError
from silicokit_worker.data.importers import (
    MAX_DENSE_ELEMENTS,
    detect_feature_namespace,
    detect_normalization_state,
    infer_format,
)
from silicokit_worker.models import TransformStep, utc_now_iso
from silicokit_worker.telemetry import sha256_file


def _prepare_h5ad(
    source_path: Path,
    output_path: Path,
    steps: list[dict[str, Any]],
) -> dict[str, Any]:
    parent_sha = sha256_file(source_path)
    adata_backed = ad.read_h5ad(source_path, backed="r")
    try:
        n_obs, n_vars = adata_backed.shape
        x_is_sparse = sp.issparse(adata_backed.X) or hasattr(adata_backed.X, "backend")
        if (not x_is_sparse) and (n_obs * n_vars > MAX_DENSE_ELEMENTS):
            raise WorkerError(
                "INSUFFICIENT_MEMORY",
                f"Dense matrix ({n_obs}x{n_vars}) exceeds safe in-memory limit ({MAX_DENSE_ELEMENTS:,}).",
                remediation="Convert to sparse CSR H5AD or subset before loading.",
            )
    finally:
        adata_backed.file.close()

    # Load keeping sparse CSR/CSC intact (never densifying sparse matrices)
    adata = ad.read_h5ad(source_path)
    is_sparse = sp.issparse(adata.X)
    if is_sparse:
        adata.X = adata.X.tocsr(copy=True).astype(np.float32)
        sample_vals = adata.X.data[:100_000]
    else:
        adata.X = np.array(adata.X, dtype=np.float32, copy=True)
        sample_vals = adata.X.ravel()[:100_000]

    uns_hints = {
        k: adata.uns[k]
        for k in ("silicokit_normalization_state", "log1p")
        if k in adata.uns
    }
    norm_state = detect_normalization_state(sample_vals, explicit_uns=uns_hints)
    already_normalized = norm_state in {"cp10k_log1p", "zscore", "other_normalized"}
    already_log1p = norm_state == "cp10k_log1p" or ("log1p" in adata.uns)

    executed_steps: list[dict[str, Any]] = []
    step_reports: list[dict[str, Any]] = []

    for step in steps:
        op = str(step.get("op", ""))
        params = dict(step.get("params") or {})

        if op == "filter_cells":
            min_genes = int(params.get("min_genes", 0))
            min_counts = float(params.get("min_counts", 0.0))
            if sp.issparse(adata.X):
                genes_per_cell = np.asarray((adata.X > 0).sum(axis=1)).ravel()
                counts_per_cell = np.asarray(adata.X.sum(axis=1)).ravel()
            else:
                genes_per_cell = (adata.X > 0).sum(axis=1)
                counts_per_cell = adata.X.sum(axis=1)
            keep = (genes_per_cell >= min_genes) & (counts_per_cell >= min_counts)
            before = adata.n_obs
            adata = adata[keep, :].copy()
            step_reports.append({"op": op, "before_obs": before, "after_obs": adata.n_obs})
            lib_name, lib_ver = "anndata", importlib.metadata.version("anndata")

        elif op == "filter_genes":
            min_cells = int(params.get("min_cells", 0))
            gene_whitelist = params.get("gene_list")
            if sp.issparse(adata.X):
                cells_per_gene = np.asarray((adata.X > 0).sum(axis=0)).ravel()
            else:
                cells_per_gene = (adata.X > 0).sum(axis=0)
            keep = cells_per_gene >= min_cells
            if gene_whitelist is not None:
                allowed = {str(g).upper() for g in gene_whitelist}
                keep = keep & np.array([str(g).upper() in allowed for g in adata.var_names])
            before = adata.n_vars
            adata = adata[:, keep].copy()
            step_reports.append({"op": op, "before_vars": before, "after_vars": adata.n_vars})
            lib_name, lib_ver = "anndata", importlib.metadata.version("anndata")

        elif op == "map_feature_ids":
            mapping: dict[str, str] = params.get("mapping") or {}
            drop_unmapped = bool(params.get("drop_unmapped", False))
            if not mapping:
                raise WorkerError(
                    "VALIDATION_ERROR",
                    "map_feature_ids requires an explicit 'mapping' dict; SilicoKit never silently guesses feature IDs.",
                )
            old_names = [str(v) for v in adata.var_names]
            adata.var["original_feature_id"] = old_names
            mapped_names: list[str] = []
            mapped_mask: list[bool] = []
            unmapped_count = 0
            for old in old_names:
                if old in mapping:
                    mapped_names.append(str(mapping[old]))
                    mapped_mask.append(True)
                else:
                    mapped_names.append(old)
                    mapped_mask.append(False)
                    unmapped_count += 1
            adata.var_names = pd.Index(mapped_names)
            if drop_unmapped:
                adata = adata[:, np.array(mapped_mask, dtype=bool)].copy()
            step_reports.append(
                {
                    "op": op,
                    "mapped_count": len(old_names) - unmapped_count,
                    "unmapped_count": unmapped_count,
                    "dropped_unmapped": drop_unmapped,
                }
            )
            lib_name, lib_ver = "pandas", pd.__version__

        elif op == "drop_duplicates":
            obs_keep = ~adata.obs_names.duplicated(keep="first")
            var_keep = ~adata.var_names.duplicated(keep="first")
            removed_obs = int((~obs_keep).sum())
            removed_vars = int((~var_keep).sum())
            adata = adata[obs_keep, var_keep].copy()
            step_reports.append(
                {"op": op, "removed_obs": removed_obs, "removed_vars": removed_vars}
            )
            lib_name, lib_ver = "anndata", importlib.metadata.version("anndata")

        elif op == "normalize_total":
            if already_normalized and not params.get("allow_renormalize", False):
                raise WorkerError(
                    "COMPATIBILITY_MISMATCH",
                    f"Double-normalization blocked: dataset is already in state '{norm_state}'.",
                    remediation="Start from the raw_counts parent revision instead of normalizing twice.",
                )
            target_sum = float(params.get("target_sum", 1e4))
            if sp.issparse(adata.X):
                row_sums = np.asarray(adata.X.sum(axis=1)).ravel().astype(np.float64)
                scale = np.where(row_sums > 0, target_sum / row_sums, 0.0)
                adata.X = sp.diags(scale) @ adata.X
                adata.X = adata.X.tocsr().astype(np.float32)
            else:
                row_sums = adata.X.sum(axis=1, keepdims=True).astype(np.float64)
                scale = np.where(row_sums > 0, target_sum / row_sums, 0.0)
                adata.X = (adata.X * scale).astype(np.float32)
            already_normalized = True
            norm_state = "other_normalized"
            adata.uns["silicokit_normalization_state"] = norm_state
            step_reports.append({"op": op, "target_sum": target_sum})
            lib_name, lib_ver = "scipy", scipy.__version__

        elif op == "log1p":
            if already_log1p and not params.get("allow_double_log1p", False):
                raise WorkerError(
                    "COMPATIBILITY_MISMATCH",
                    "Double log1p transformation blocked: dataset is already log1p-transformed.",
                    remediation="Start from the unlogged parent revision.",
                )
            if sp.issparse(adata.X):
                if adata.X.data.size > 0 and float(adata.X.data.min()) < 0.0:
                    raise WorkerError(
                        "VALIDATION_ERROR",
                        "Cannot apply log1p to negative expression values.",
                    )
                adata.X.data = np.log1p(adata.X.data).astype(np.float32)
            else:
                if adata.X.size > 0 and float(adata.X.min()) < 0.0:
                    raise WorkerError(
                        "VALIDATION_ERROR",
                        "Cannot apply log1p to negative expression values.",
                    )
                adata.X = np.log1p(adata.X).astype(np.float32)
            already_log1p = True
            norm_state = "cp10k_log1p"
            adata.uns["log1p"] = {"base": None}
            adata.uns["silicokit_normalization_state"] = norm_state
            step_reports.append({"op": op, "base": "natural"})
            lib_name, lib_ver = "numpy", np.__version__

        elif op == "split_holdout":
            group_col = str(params.get("group_column", "perturbation"))
            eval_fraction = float(params.get("eval_fraction", 0.2))
            seed = int(params.get("seed", 42))
            control_label = str(params.get("control_label", "control"))
            if group_col not in adata.obs.columns:
                raise WorkerError(
                    "VALIDATION_ERROR",
                    f"split_holdout column '{group_col}' not found in obs columns: {list(adata.obs.columns)}",
                )
            rng = np.random.default_rng(seed)
            unique_groups = sorted(
                g
                for g in adata.obs[group_col].astype(str).unique().tolist()
                if g.lower() != control_label.lower()
            )
            n_eval = max(1, int(round(len(unique_groups) * eval_fraction)))
            shuffled = list(unique_groups)
            rng.shuffle(shuffled)
            eval_groups = set(shuffled[:n_eval])
            fit_groups = set(shuffled[n_eval:])
            splits = []
            for val in adata.obs[group_col].astype(str).tolist():
                if val.lower() == control_label.lower():
                    splits.append("control")
                elif val in eval_groups:
                    splits.append("eval_split")
                else:
                    splits.append("fit_split")
            adata.obs["silicokit_split"] = splits
            step_reports.append(
                {
                    "op": op,
                    "group_column": group_col,
                    "fit_groups": sorted(fit_groups),
                    "eval_groups": sorted(eval_groups),
                    "seed": seed,
                }
            )
            lib_name, lib_ver = "numpy", np.__version__

        else:
            raise WorkerError("VALIDATION_ERROR", f"Unsupported preparation step: '{op}'")

        executed_steps.append(
            TransformStep(
                op=op,
                params=params,
                library_name=lib_name,
                library_version=lib_ver,
                executed_at=utc_now_iso(),
            ).model_dump(mode="json")
        )

    # Persist lineage inside uns and write derived file (never modifying source)
    if output_path.resolve() == source_path.resolve():
        raise WorkerError(
            "CONFLICT",
            "Output path cannot overwrite the immutable original dataset file.",
            remediation="Provide a new derived dataset path.",
        )

    adata.uns["silicokit_parent_sha256"] = parent_sha
    adata.uns["silicokit_transform_recipe_json"] = json.dumps(executed_steps)
    output_path.parent.mkdir(parents=True, exist_ok=True)
    adata.write_h5ad(output_path)

    derived_sha = sha256_file(output_path)
    return {
        "parent_path": str(source_path),
        "parent_checksum_sha256": parent_sha,
        "output_path": str(output_path),
        "checksum_sha256": derived_sha,
        "byte_size": output_path.stat().st_size,
        "format": "h5ad",
        "row_count": int(adata.n_obs),
        "col_count": int(adata.n_vars),
        "is_sparse": bool(sp.issparse(adata.X)),
        "feature_namespace": detect_feature_namespace([str(v) for v in adata.var_names[:2000]]),
        "normalization_state": norm_state,
        "transform_recipe": executed_steps,
        "step_reports": step_reports,
    }


def _prepare_tabular(
    source_path: Path,
    fmt: str,
    output_path: Path,
    steps: list[dict[str, Any]],
) -> dict[str, Any]:
    parent_sha = sha256_file(source_path)
    if output_path.resolve() == source_path.resolve():
        raise WorkerError(
            "CONFLICT",
            "Output path cannot overwrite the immutable original dataset file.",
        )

    if fmt == "parquet":
        df = pq.read_table(source_path).to_pandas()
    else:
        sep = "\t" if fmt == "tsv" else ","
        df = pd.read_csv(source_path, sep=sep)

    executed_steps: list[dict[str, Any]] = []
    step_reports: list[dict[str, Any]] = []

    for step in steps:
        op = str(step.get("op", ""))
        params = dict(step.get("params") or {})

        if op == "drop_duplicates":
            subset = params.get("subset")
            before = len(df)
            df = df.drop_duplicates(subset=subset, keep="first")
            step_reports.append({"op": op, "before_rows": before, "after_rows": len(df)})
            lib_name, lib_ver = "pandas", pd.__version__

        elif op == "drop_missing":
            subset = params.get("subset")
            before = len(df)
            df = df.dropna(subset=subset)
            step_reports.append({"op": op, "before_rows": before, "after_rows": len(df)})
            lib_name, lib_ver = "pandas", pd.__version__

        elif op == "map_feature_ids":
            col = params.get("column")
            mapping: dict[str, str] = params.get("mapping") or {}
            if not mapping:
                raise WorkerError("VALIDATION_ERROR", "map_feature_ids requires explicit 'mapping'.")
            if col and col in df.columns:
                df[f"{col}_original"] = df[col]
                df[col] = df[col].map(lambda x: mapping.get(str(x), x))
            else:
                df = df.rename(columns=mapping)
            step_reports.append({"op": op, "mapped_keys": len(mapping)})
            lib_name, lib_ver = "pandas", pd.__version__

        elif op == "rename_columns":
            mapping = params.get("mapping") or {}
            df = df.rename(columns=mapping)
            step_reports.append({"op": op, "renamed": len(mapping)})
            lib_name, lib_ver = "pandas", pd.__version__

        elif op == "split_holdout":
            group_col = str(params.get("group_column", "condition"))
            eval_fraction = float(params.get("eval_fraction", 0.2))
            seed = int(params.get("seed", 42))
            if group_col not in df.columns:
                raise WorkerError("VALIDATION_ERROR", f"Column '{group_col}' not found.")
            rng = np.random.default_rng(seed)
            groups = sorted(df[group_col].astype(str).unique().tolist())
            rng.shuffle(groups)
            n_eval = max(1, int(round(len(groups) * eval_fraction)))
            eval_set = set(groups[:n_eval])
            df["silicokit_split"] = [
                "eval_split" if str(v) in eval_set else "fit_split"
                for v in df[group_col].tolist()
            ]
            step_reports.append({"op": op, "eval_groups": sorted(eval_set), "seed": seed})
            lib_name, lib_ver = "numpy", np.__version__

        else:
            raise WorkerError("VALIDATION_ERROR", f"Unsupported tabular preparation step: '{op}'")

        executed_steps.append(
            TransformStep(
                op=op,
                params=params,
                library_name=lib_name,
                library_version=lib_ver,
                executed_at=utc_now_iso(),
            ).model_dump(mode="json")
        )

    out_fmt = infer_format(output_path)
    output_path.parent.mkdir(parents=True, exist_ok=True)
    if out_fmt == "parquet":
        table = pa.Table.from_pandas(df, preserve_index=False)
        existing_meta = dict(table.schema.metadata or {})
        existing_meta[b"silicokit_parent_sha256"] = parent_sha.encode("utf-8")
        existing_meta[b"silicokit_transform_recipe"] = json.dumps(executed_steps).encode("utf-8")
        table = table.replace_schema_metadata(existing_meta)
        pq.write_table(table, output_path)
    elif out_fmt == "tsv":
        df.to_csv(output_path, sep="\t", index=False)
    else:
        df.to_csv(output_path, index=False)

    return {
        "parent_path": str(source_path),
        "parent_checksum_sha256": parent_sha,
        "output_path": str(output_path),
        "checksum_sha256": sha256_file(output_path),
        "byte_size": output_path.stat().st_size,
        "format": out_fmt,
        "row_count": int(len(df)),
        "col_count": int(len(df.columns)),
        "is_sparse": False,
        "feature_namespace": detect_feature_namespace(list(df.columns)),
        "normalization_state": "not_applicable",
        "transform_recipe": executed_steps,
        "step_reports": step_reports,
    }


def prepare_dataset(
    source_path: Path,
    output_path: Path,
    steps: list[dict[str, Any]],
    *,
    expected_input_format: str | None = None,
) -> dict[str, Any]:
    """Run reversible dataset preparation preserving the immutable original file."""
    if not source_path.is_file():
        raise WorkerError("NOT_FOUND", f"Source dataset not found: {source_path}")
    fmt = infer_format(source_path, expected_input_format)
    if fmt == "h5ad":
        return _prepare_h5ad(source_path, output_path, steps)
    if fmt in {"csv", "tsv", "parquet"}:
        return _prepare_tabular(source_path, fmt, output_path, steps)
    raise WorkerError(
        "VALIDATION_ERROR",
        f"Dataset preparation is supported for h5ad/csv/tsv/parquet, got '{fmt}'.",
    )


def _render_scatter_svg(
    rows: list[dict[str, Any]],
    x_col: str,
    y_col: str,
    title: str,
    x_label: str,
    y_label: str,
) -> str:
    xs, ys = [], []
    for r in rows:
        try:
            xv, yv = float(r[x_col]), float(r[y_col])
            if math.isfinite(xv) and math.isfinite(yv):
                xs.append(xv)
                ys.append(yv)
        except (KeyError, TypeError, ValueError):
            continue
    width, height, pad = 640, 420, 56
    if not xs:
        return (
            f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}">'
            f'<rect width="100%" height="100%" fill="#F7F8F9"/>'
            f'<text x="320" y="210" text-anchor="middle" font-family="Inter, sans-serif" '
            f'font-size="14" fill="#1F2328">No finite numeric points for {x_col} vs {y_col}</text></svg>'
        )
    xmin, xmax = min(xs), max(xs)
    ymin, ymax = min(ys), max(ys)
    if xmin == xmax:
        xmin -= 1.0
        xmax += 1.0
    if ymin == ymax:
        ymin -= 1.0
        ymax += 1.0

    def sx(v: float) -> float:
        return pad + (v - xmin) / (xmax - xmin) * (width - 2 * pad)

    def sy(v: float) -> float:
        return height - pad - (v - ymin) / (ymax - ymin) * (height - 2 * pad)

    circles = "\n".join(
        f'  <circle cx="{sx(x):.2f}" cy="{sy(y):.2f}" r="3.5" fill="#2F9484" fill-opacity="0.78" stroke="#1F2328" stroke-width="0.6"/>'
        for x, y in zip(xs, ys)
    )
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">\n'
        f'  <rect width="100%" height="100%" fill="#FFFFFF"/>\n'
        f'  <text x="{width/2:.1f}" y="26" text-anchor="middle" font-family="Inter, sans-serif" font-size="14" font-weight="600" fill="#1F2328">{title} (n={len(xs)})</text>\n'
        f'  <line x1="{pad}" y1="{height-pad}" x2="{width-pad}" y2="{height-pad}" stroke="#1F2328" stroke-width="1.2"/>\n'
        f'  <line x1="{pad}" y1="{pad}" x2="{pad}" y2="{height-pad}" stroke="#1F2328" stroke-width="1.2"/>\n'
        f"{circles}\n"
        f'  <text x="{width/2:.1f}" y="{height-16}" text-anchor="middle" font-family="Inter, sans-serif" font-size="12" fill="#1F2328">{x_label}</text>\n'
        f'  <text x="16" y="{height/2:.1f}" text-anchor="middle" transform="rotate(-90 16 {height/2:.1f})" font-family="Inter, sans-serif" font-size="12" fill="#1F2328">{y_label}</text>\n'
        f"</svg>\n"
    )


def export_artifact(
    source_artifacts: list[str],
    fmt: str,
    output_path: Path,
    options: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Export full-resolution tabular, JSON, Markdown, HTML, or SVG scientific artifacts."""
    opts = options or {}
    if not source_artifacts:
        raise WorkerError("VALIDATION_ERROR", "source_artifacts must contain at least one path.")
    src = Path(source_artifacts[0])
    if not src.is_file():
        raise WorkerError("NOT_FOUND", f"Source artifact not found: {src}")

    src_fmt = infer_format(src)
    target_fmt = fmt.lower().lstrip(".")
    output_path.parent.mkdir(parents=True, exist_ok=True)

    # Load tabular view when exporting tables or SVG plots
    df: pd.DataFrame | None = None
    if src_fmt == "parquet":
        df = pq.read_table(src).to_pandas()
    elif src_fmt == "csv":
        df = pd.read_csv(src)
    elif src_fmt == "tsv":
        df = pd.read_csv(src, sep="\t")
    elif src_fmt == "json":
        payload = json.loads(src.read_text(encoding="utf-8"))
        if isinstance(payload, list):
            df = pd.DataFrame(payload)
        elif isinstance(payload, dict) and isinstance(payload.get("rows"), list):
            df = pd.DataFrame(payload["rows"])
        elif isinstance(payload, dict):
            df = pd.DataFrame([payload])
    elif src_fmt == "h5ad":
        adata = ad.read_h5ad(src, backed="r")
        try:
            df = adata.obs.copy()
            df.insert(0, "obs_id", adata.obs_names.astype(str))
        finally:
            adata.file.close()

    if target_fmt == "csv":
        if df is None:
            raise WorkerError("VALIDATION_ERROR", f"Cannot export {src_fmt} as CSV.")
        df.to_csv(output_path, index=False)
    elif target_fmt == "tsv":
        if df is None:
            raise WorkerError("VALIDATION_ERROR", f"Cannot export {src_fmt} as TSV.")
        df.to_csv(output_path, sep="\t", index=False)
    elif target_fmt == "parquet":
        if df is None:
            raise WorkerError("VALIDATION_ERROR", f"Cannot export {src_fmt} as Parquet.")
        pq.write_table(pa.Table.from_pandas(df, preserve_index=False), output_path)
    elif target_fmt == "json":
        if df is not None:
            output_path.write_text(df.to_json(orient="records", indent=2) + "\n", encoding="utf-8")
        else:
            output_path.write_text(src.read_text(encoding="utf-8"), encoding="utf-8")
    elif target_fmt in {"md", "markdown"}:
        title = str(opts.get("title") or f"SilicoKit Export — {src.name}")
        lines = [f"# {title}", "", f"- Source: `{src.name}`", f"- Source SHA-256: `{sha256_file(src)}`", ""]
        if df is not None:
            preview = df.head(int(opts.get("max_rows", 100)))
            cols = list(preview.columns)
            lines.append("| " + " | ".join(str(c) for c in cols) + " |")
            lines.append("| " + " | ".join("---" for _ in cols) + " |")
            for _, row in preview.iterrows():
                lines.append("| " + " | ".join(str(row[c]) for c in cols) + " |")
        output_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    elif target_fmt == "html":
        title = str(opts.get("title") or f"SilicoKit Export — {src.name}")
        table_html = df.head(int(opts.get("max_rows", 500))).to_html(index=False) if df is not None else "<pre></pre>"
        html = (
            "<!doctype html><html lang='en'><head><meta charset='utf-8'/>"
            f"<title>{title}</title>"
            "<style>body{font-family:Inter,system-ui,sans-serif;color:#1F2328;background:#F7F8F9;padding:24px;}"
            "table{border-collapse:collapse;background:#fff;font-size:13px;}th,td{border:1px solid #D0D7DE;padding:6px 10px;}</style>"
            f"</head><body><h1>{title}</h1><p>Source SHA-256: <code>{sha256_file(src)}</code></p>{table_html}</body></html>\n"
        )
        output_path.write_text(html, encoding="utf-8")
    elif target_fmt == "svg":
        if df is None:
            raise WorkerError("VALIDATION_ERROR", "SVG scatter export requires tabular source artifact.")
        x_col = str(opts.get("x_col") or df.columns[0])
        y_col = str(opts.get("y_col") or (df.columns[1] if len(df.columns) > 1 else df.columns[0]))
        svg = _render_scatter_svg(
            df.to_dict(orient="records"),
            x_col=x_col,
            y_col=y_col,
            title=str(opts.get("title") or f"{y_col} vs {x_col}"),
            x_label=str(opts.get("x_label") or x_col),
            y_label=str(opts.get("y_label") or y_col),
        )
        output_path.write_text(svg, encoding="utf-8")
    else:
        raise WorkerError("VALIDATION_ERROR", f"Unsupported export format: '{fmt}'")

    return {
        "output_path": str(output_path),
        "format": target_fmt,
        "sha256": sha256_file(output_path),
        "byte_size": output_path.stat().st_size,
    }
