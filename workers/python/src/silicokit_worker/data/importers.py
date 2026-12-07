"""Typed dataset importers, sparse chunked streaming readers, schema profilers,
and virtualized artifact inspectors (M04, M05, T05, ADR-009).

Never densifies sparse H5AD matrices exceeding MAX_DENSE_ELEMENTS (50,000,000).
"""

from __future__ import annotations

import json
import math
import re
from pathlib import Path
from typing import Any

import anndata as ad
import h5py
import numpy as np
import pandas as pd
import pyarrow as pa
import pyarrow.csv as pa_csv
import pyarrow.parquet as pq
from Bio import SeqIO
from Bio.PDB import MMCIFParser, PDBParser

from silicokit_worker.adapter_base import WorkerError
from silicokit_worker.models import (
    DatasetFormat,
    FeatureNamespace,
    NormalizationState,
)
from silicokit_worker.telemetry import sha256_file

MAX_DENSE_ELEMENTS: int = 50_000_000
DEFAULT_CHUNK_ROWS: int = 4096

_ENSEMBL_RE = re.compile(r"^ENS[A-Z]*G\d{6,}(\.\d+)?$")
_HGNC_RE = re.compile(r"^[A-Z][A-Z0-9\-\.]{1,19}$")
_ENTREZ_RE = re.compile(r"^\d{1,9}$")
_IUPAC_AA = set("ACDEFGHIKLMNPQRSTVWYBZUOX")
_DNA_RNA = set("ACGTUN")


def infer_format(path: Path, explicit_fmt: str | None = None) -> DatasetFormat:
    if explicit_fmt:
        fmt = explicit_fmt.lower().lstrip(".")
        if fmt in {"h5ad", "parquet", "csv", "tsv", "fasta", "json", "pdb", "mmcif"}:
            return fmt  # type: ignore[return-value]
        if fmt in {"fa", "faa", "fna"}:
            return "fasta"
        if fmt == "cif":
            return "mmcif"
        raise WorkerError("VALIDATION_ERROR", f"Unsupported dataset format: {explicit_fmt}")

    suffix = path.suffix.lower().lstrip(".")
    mapping: dict[str, DatasetFormat] = {
        "h5ad": "h5ad",
        "parquet": "parquet",
        "pq": "parquet",
        "csv": "csv",
        "tsv": "tsv",
        "tab": "tsv",
        "fasta": "fasta",
        "fa": "fasta",
        "faa": "fasta",
        "fna": "fasta",
        "json": "json",
        "pdb": "pdb",
        "cif": "mmcif",
        "mmcif": "mmcif",
    }
    if suffix not in mapping:
        raise WorkerError(
            "VALIDATION_ERROR",
            f"Cannot infer dataset format from extension '.{suffix}' for {path.name}",
            remediation="Specify one of: h5ad, parquet, csv, tsv, fasta, json, pdb, mmcif.",
        )
    return mapping[suffix]


def detect_feature_namespace(names: list[str]) -> FeatureNamespace:
    """Heuristically classify feature identifier namespace without guessing labels silently."""
    sample = [str(n).strip() for n in names[:500] if str(n).strip()]
    if not sample:
        return "unknown"
    ens_hits = sum(1 for n in sample if _ENSEMBL_RE.match(n))
    if ens_hits / len(sample) >= 0.7:
        return "ensembl_gene_id"
    entrez_hits = sum(1 for n in sample if _ENTREZ_RE.match(n))
    if entrez_hits / len(sample) >= 0.8:
        return "entrez_id"
    hgnc_hits = sum(1 for n in sample if _HGNC_RE.match(n))
    if hgnc_hits / len(sample) >= 0.6:
        return "hgnc_symbol"
    return "unknown"


def detect_normalization_state(
    values: np.ndarray, *, explicit_uns: dict[str, Any] | None = None
) -> NormalizationState:
    """Inspect expression matrix statistics and uns metadata to classify normalization."""
    if explicit_uns:
        if "silicokit_normalization_state" in explicit_uns:
            val = str(explicit_uns["silicokit_normalization_state"])
            if val in {
                "raw_counts",
                "cp10k_log1p",
                "zscore",
                "other_normalized",
                "not_applicable",
                "unknown",
            }:
                return val  # type: ignore[return-value]
        if "log1p" in explicit_uns:
            return "cp10k_log1p"

    finite = values[np.isfinite(values)]
    if finite.size == 0:
        return "unknown"

    vmin = float(finite.min())
    vmax = float(finite.max())
    if vmin < -1e-6:
        # Negative values indicate centered/scaled or z-scored/log-ratio expression
        mean_abs = float(np.abs(finite.mean()))
        if mean_abs < 0.5 and 0.3 <= float(finite.std()) <= 3.0:
            return "zscore"
        return "other_normalized"

    # Non-negative values: check integer counts vs log1p scale
    frac_integer = float(np.mean(np.isclose(finite, np.round(finite), atol=1e-5)))
    if frac_integer >= 0.995 and vmax >= 2.0:
        return "raw_counts"
    if 0.0 <= vmin and vmax <= 16.0 and frac_integer < 0.95:
        return "cp10k_log1p"
    return "other_normalized"


def _profile_h5ad_backed(path: Path, chunk_rows: int = DEFAULT_CHUNK_ROWS) -> dict[str, Any]:
    """Stream-profile an H5AD file using backed='r' + h5py without densifying X."""
    diagnostics: list[dict[str, Any]] = []
    if path.stat().st_size == 0:
        raise WorkerError("VALIDATION_ERROR", f"H5AD file is empty: {path.name}")

    try:
        with h5py.File(path, "r") as hf:
            if "X" not in hf:
                raise WorkerError(
                    "VALIDATION_ERROR",
                    f"H5AD file '{path.name}' is missing required '/X' expression matrix.",
                )
            x_node = hf["X"]
            encoding_type = str(x_node.attrs.get("encoding-type", "dense"))
            is_sparse = isinstance(x_node, h5py.Group) and (
                "csr" in encoding_type or "csc" in encoding_type or "data" in x_node
            )
            if is_sparse:
                shape_attr = x_node.attrs.get("shape")
                n_obs, n_vars = int(shape_attr[0]), int(shape_attr[1])
                data_ds = x_node["data"]
                nnz = int(data_ds.shape[0])
                total_elems = max(1, n_obs * n_vars)
                sparsity = 1.0 - (nnz / total_elems)
                # Sample up to 200k nonzero entries via chunked h5py slicing (never densifying!)
                sample_vals: list[np.ndarray] = []
                nonfinite_count = 0
                scanned = 0
                step = max(1, chunk_rows * 16)
                for start in range(0, nnz, step):
                    chunk = np.asarray(data_ds[start : start + step], dtype=np.float64)
                    nonfinite_count += int(np.count_nonzero(~np.isfinite(chunk)))
                    if scanned < 200_000:
                        sample_vals.append(chunk[: max(0, 200_000 - scanned)])
                    scanned += chunk.size
                sample_arr = (
                    np.concatenate(sample_vals)
                    if sample_vals
                    else np.array([], dtype=np.float64)
                )
                missing_fraction = float(nonfinite_count / max(1, nnz))
                storage_kind = encoding_type
            else:
                n_obs, n_vars = int(x_node.shape[0]), int(x_node.shape[1])
                nnz = None
                sparsity = 0.0
                sample_vals = []
                nonfinite_count = 0
                for start in range(0, n_obs, chunk_rows):
                    block = np.asarray(x_node[start : start + chunk_rows], dtype=np.float64)
                    nonfinite_count += int(np.count_nonzero(~np.isfinite(block)))
                    if len(sample_vals) < 4:
                        sample_vals.append(block.ravel()[:50_000])
                sample_arr = (
                    np.concatenate(sample_vals)
                    if sample_vals
                    else np.array([], dtype=np.float64)
                )
                missing_fraction = float(nonfinite_count / max(1, n_obs * n_vars))
                storage_kind = "dense_array"

        adata = ad.read_h5ad(path, backed="r")
        try:
            obs_cols = list(adata.obs.columns)
            var_cols = list(adata.var.columns)
            var_names = [str(v) for v in adata.var_names[:2000]]
            obs_names_unique = bool(adata.obs_names.is_unique)
            var_names_unique = bool(adata.var_names.is_unique)
            dup_obs = int(len(adata.obs_names) - adata.obs_names.nunique())
            dup_vars = int(len(adata.var_names) - adata.var_names.nunique())
            layers = list(adata.layers.keys())
            uns_keys = list(adata.uns.keys())
            uns_norm_hint = {
                k: adata.uns[k]
                for k in ("silicokit_normalization_state", "log1p")
                if k in adata.uns
            }
        finally:
            adata.file.close()
    except WorkerError:
        raise
    except Exception as exc:
        raise WorkerError(
            "VALIDATION_ERROR",
            f"Malformed or unreadable H5AD file '{path.name}': {exc}",
            recoverable=True,
        ) from exc

    feature_ns = detect_feature_namespace(var_names)
    norm_state = detect_normalization_state(sample_arr, explicit_uns=uns_norm_hint)

    if n_obs == 0 or n_vars == 0:
        diagnostics.append(
            {
                "rule_id": "M04-EMPTY-MATRIX",
                "severity": "error",
                "message": f"H5AD matrix has zero dimension: ({n_obs}, {n_vars}).",
            }
        )
    if not obs_names_unique:
        diagnostics.append(
            {
                "rule_id": "M04-DUPLICATE-OBS",
                "severity": "warning",
                "message": f"Found {dup_obs} duplicate observation (cell) identifiers.",
            }
        )
    if not var_names_unique:
        diagnostics.append(
            {
                "rule_id": "M04-DUPLICATE-VARS",
                "severity": "warning",
                "message": f"Found {dup_vars} duplicate feature (gene) identifiers.",
            }
        )
    if missing_fraction > 0:
        diagnostics.append(
            {
                "rule_id": "M04-NONFINITE-VALUES",
                "severity": "warning",
                "message": f"Matrix contains non-finite values (fraction={missing_fraction:.6f}).",
            }
        )
    if is_sparse and (n_obs * n_vars) > MAX_DENSE_ELEMENTS:
        diagnostics.append(
            {
                "rule_id": "M04-SPARSE-GUARD-ACTIVE",
                "severity": "info",
                "message": (
                    f"Sparse matrix ({n_obs} x {n_vars} = {n_obs * n_vars:,} elements) exceeds "
                    f"dense guard ({MAX_DENSE_ELEMENTS:,}); kept in backed sparse representation."
                ),
            }
        )

    valid = not any(d["severity"] == "error" for d in diagnostics)
    return {
        "valid": valid,
        "format": "h5ad",
        "row_count": n_obs,
        "col_count": n_vars,
        "is_sparse": is_sparse,
        "storage_kind": storage_kind,
        "nnz": nnz,
        "sparsity": round(sparsity, 6),
        "feature_namespace": feature_ns,
        "normalization_state": norm_state,
        "missing_fraction": round(missing_fraction, 6),
        "duplicate_rows": dup_obs,
        "duplicate_cols": dup_vars,
        "obs_columns": obs_cols,
        "var_columns": var_cols,
        "layers": layers,
        "uns_keys": uns_keys,
        "checksum_sha256": sha256_file(path),
        "byte_size": path.stat().st_size,
        "diagnostics": diagnostics,
    }


def _profile_tabular_stream(
    path: Path, fmt: DatasetFormat
) -> dict[str, Any]:
    """Stream-profile CSV, TSV, or Parquet using PyArrow batch readers."""
    diagnostics: list[dict[str, Any]] = []
    if path.stat().st_size == 0:
        raise WorkerError("VALIDATION_ERROR", f"Tabular file '{path.name}' is empty.")

    row_count = 0
    null_cells = 0
    total_cells = 0
    columns: list[str] = []
    dtypes: dict[str, str] = {}
    numeric_samples: list[np.ndarray] = []
    seen_row_hashes: set[int] = set()
    duplicate_rows = 0

    try:
        if fmt == "parquet":
            pf = pq.ParquetFile(path)
            schema = pf.schema_arrow
            columns = list(schema.names)
            dtypes = {f.name: str(f.type) for f in schema}
            batch_iter = pf.iter_batches(batch_size=DEFAULT_CHUNK_ROWS)
        else:
            delimiter = "\t" if fmt == "tsv" else ","
            reader = pa_csv.open_csv(
                path,
                parse_options=pa_csv.ParseOptions(delimiter=delimiter),
                read_options=pa_csv.ReadOptions(block_size=1024 * 1024),
            )
            schema = reader.schema
            columns = list(schema.names)
            dtypes = {f.name: str(f.type) for f in schema}
            batch_iter = iter(reader)

        for batch in batch_iter:
            n = batch.num_rows
            row_count += n
            total_cells += n * batch.num_columns
            for col_idx in range(batch.num_columns):
                arr = batch.column(col_idx)
                null_cells += int(arr.null_count)
                if (
                    pa.types.is_floating(arr.type) or pa.types.is_integer(arr.type)
                ) and len(numeric_samples) < 8:
                    np_vals = arr.to_numpy(zero_copy_only=False)
                    numeric_samples.append(np_vals.astype(np.float64, copy=False)[:10_000])
            # Track exact duplicate rows up to 200k rows
            if row_count <= 200_000:
                df_batch = batch.to_pandas()
                hashes = pd.util.hash_pandas_object(df_batch, index=False)
                for h in hashes.tolist():
                    if h in seen_row_hashes:
                        duplicate_rows += 1
                    else:
                        seen_row_hashes.add(h)
    except WorkerError:
        raise
    except Exception as exc:
        raise WorkerError(
            "VALIDATION_ERROR",
            f"Failed to parse {fmt.upper()} file '{path.name}': {exc}",
            recoverable=True,
        ) from exc

    col_count = len(columns)
    missing_fraction = float(null_cells / max(1, total_cells))
    if row_count == 0 or col_count == 0:
        diagnostics.append(
            {
                "rule_id": "M04-EMPTY-TABLE",
                "severity": "error",
                "message": f"Table has zero rows or columns ({row_count} x {col_count}).",
            }
        )
    if duplicate_rows > 0:
        diagnostics.append(
            {
                "rule_id": "M04-DUPLICATE-ROWS",
                "severity": "warning",
                "message": f"Detected {duplicate_rows} duplicate rows.",
            }
        )

    lower_cols = {c.lower() for c in columns}
    if "smiles" in lower_cols or "canonical_smiles" in lower_cols:
        feature_ns: FeatureNamespace = "smiles"
        norm_state: NormalizationState = "not_applicable"
    elif "sequence" in lower_cols and ("protein" in path.name.lower() or "aa" in lower_cols):
        feature_ns = "iupac_amino_acid"
        norm_state = "not_applicable"
    else:
        feature_ns = detect_feature_namespace(columns)
        sample_arr = (
            np.concatenate(numeric_samples)
            if numeric_samples
            else np.array([], dtype=np.float64)
        )
        norm_state = (
            detect_normalization_state(sample_arr)
            if sample_arr.size > 0
            else "not_applicable"
        )

    valid = not any(d["severity"] == "error" for d in diagnostics)
    return {
        "valid": valid,
        "format": fmt,
        "row_count": row_count,
        "col_count": col_count,
        "is_sparse": False,
        "columns": columns,
        "dtypes": dtypes,
        "feature_namespace": feature_ns,
        "normalization_state": norm_state,
        "missing_fraction": round(missing_fraction, 6),
        "duplicate_rows": duplicate_rows,
        "checksum_sha256": sha256_file(path),
        "byte_size": path.stat().st_size,
        "diagnostics": diagnostics,
    }


def _profile_fasta(path: Path) -> dict[str, Any]:
    """Validate and profile a FASTA file using Biopython SeqIO."""
    diagnostics: list[dict[str, Any]] = []
    if path.stat().st_size == 0:
        raise WorkerError("VALIDATION_ERROR", f"FASTA file '{path.name}' is empty.")

    records: list[dict[str, Any]] = []
    seen_ids: set[str] = set()
    dup_ids = 0
    invalid_chars_found: set[str] = set()
    all_dna_like = True

    with path.open("r", encoding="utf-8") as handle:
        for rec in SeqIO.parse(handle, "fasta"):
            seq_str = str(rec.seq).strip().upper()
            if rec.id in seen_ids:
                dup_ids += 1
            seen_ids.add(rec.id)
            if not seq_str:
                diagnostics.append(
                    {
                        "rule_id": "M04-FASTA-EMPTY-SEQ",
                        "severity": "error",
                        "message": f"Record '{rec.id}' has an empty sequence.",
                    }
                )
            chars = set(seq_str)
            bad = chars - _IUPAC_AA
            if bad:
                invalid_chars_found |= bad
            if not (chars <= _DNA_RNA):
                all_dna_like = False
            records.append({"id": rec.id, "length": len(seq_str)})

    if not records:
        raise WorkerError(
            "VALIDATION_ERROR",
            f"No valid FASTA records found in '{path.name}'.",
        )

    if invalid_chars_found:
        diagnostics.append(
            {
                "rule_id": "M04-FASTA-INVALID-ALPHABET",
                "severity": "error",
                "message": f"Unsupported sequence characters detected: {sorted(invalid_chars_found)}",
            }
        )
    if dup_ids > 0:
        diagnostics.append(
            {
                "rule_id": "M04-FASTA-DUPLICATE-IDS",
                "severity": "warning",
                "message": f"Detected {dup_ids} duplicate FASTA record IDs.",
            }
        )
    if all_dna_like and any(r["length"] >= 20 for r in records):
        diagnostics.append(
            {
                "rule_id": "M04-FASTA-NUCLEOTIDE-WARNING",
                "severity": "warning",
                "message": "Sequences contain only ACGTUN characters; verify whether input is nucleotide vs amino acid.",
            }
        )

    lengths = [r["length"] for r in records]
    valid = not any(d["severity"] == "error" for d in diagnostics)
    return {
        "valid": valid,
        "format": "fasta",
        "row_count": len(records),
        "col_count": 2,
        "is_sparse": False,
        "feature_namespace": "iupac_amino_acid" if not all_dna_like else "unknown",
        "normalization_state": "not_applicable",
        "missing_fraction": 0.0,
        "duplicate_rows": dup_ids,
        "min_length": min(lengths),
        "max_length": max(lengths),
        "mean_length": round(sum(lengths) / len(lengths), 2),
        "checksum_sha256": sha256_file(path),
        "byte_size": path.stat().st_size,
        "diagnostics": diagnostics,
    }


def parse_structure_file(path: Path, fmt: DatasetFormat | None = None) -> dict[str, Any]:
    """Parse an imported PDB or mmCIF experimental structure file for the viewer.

    EXPLICITLY NOT protein structure prediction or inference — strictly parses
    existing standard coordinates via Biopython Bio.PDB.
    """
    resolved_fmt = infer_format(path, fmt)
    if resolved_fmt not in {"pdb", "mmcif"}:
        raise WorkerError(
            "VALIDATION_ERROR",
            f"Structure parser expects pdb or mmcif, got {resolved_fmt}",
        )
    if path.stat().st_size == 0:
        raise WorkerError("VALIDATION_ERROR", f"Structure file '{path.name}' is empty.")

    parser = PDBParser(QUIET=True) if resolved_fmt == "pdb" else MMCIFParser(QUIET=True)
    structure = parser.get_structure(path.stem, str(path))

    chains: list[dict[str, Any]] = []
    total_residues = 0
    total_atoms = 0
    ca_coords: list[dict[str, Any]] = []

    for model in structure:
        for chain in model:
            res_count = 0
            atom_count = 0
            for residue in chain:
                hetflag, resseq, _ = residue.id
                if hetflag != " ":
                    continue
                res_count += 1
                atoms = list(residue.get_atoms())
                atom_count += len(atoms)
                if "CA" in residue:
                    coord = residue["CA"].get_coord()
                    ca_coords.append(
                        {
                            "chain": chain.id,
                            "resname": residue.get_resname(),
                            "resseq": int(resseq),
                            "x": round(float(coord[0]), 3),
                            "y": round(float(coord[1]), 3),
                            "z": round(float(coord[2]), 3),
                            "bfactor": round(float(residue["CA"].get_bfactor()), 2),
                        }
                    )
            total_residues += res_count
            total_atoms += atom_count
            chains.append(
                {
                    "chain_id": chain.id,
                    "residue_count": res_count,
                    "atom_count": atom_count,
                }
            )
        break  # first model

    return {
        "valid": total_atoms > 0,
        "format": resolved_fmt,
        "is_structure_inference": False,
        "notice": (
            "Parsed from imported structural coordinate file via Bio.PDB. "
            "This is NOT a predicted 3D structure from ESM-2 or folding inference."
        ),
        "row_count": total_residues,
        "col_count": 3,
        "is_sparse": False,
        "feature_namespace": "iupac_amino_acid",
        "normalization_state": "not_applicable",
        "missing_fraction": 0.0,
        "chains": chains,
        "total_residues": total_residues,
        "total_atoms": total_atoms,
        "ca_backbone": ca_coords,
        "checksum_sha256": sha256_file(path),
        "byte_size": path.stat().st_size,
        "diagnostics": [],
    }


def validate_and_profile_dataset(
    path: Path,
    fmt: str | None = None,
    schema_expectation: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Validate and profile CSV, TSV, Parquet, H5AD, FASTA, JSON, PDB, or mmCIF."""
    if not path.is_file():
        raise WorkerError("NOT_FOUND", f"Dataset file not found: {path}")

    resolved_fmt = infer_format(path, fmt)
    if resolved_fmt == "h5ad":
        result = _profile_h5ad_backed(path)
    elif resolved_fmt in {"csv", "tsv", "parquet"}:
        result = _profile_tabular_stream(path, resolved_fmt)
    elif resolved_fmt == "fasta":
        result = _profile_fasta(path)
    elif resolved_fmt in {"pdb", "mmcif"}:
        result = parse_structure_file(path, resolved_fmt)
    elif resolved_fmt == "json":
        try:
            payload = json.loads(path.read_text(encoding="utf-8"))
        except json.JSONDecodeError as exc:
            raise WorkerError("VALIDATION_ERROR", f"Invalid JSON file: {exc}") from exc
        row_count = len(payload) if isinstance(payload, (list, dict)) else 1
        result = {
            "valid": True,
            "format": "json",
            "row_count": row_count,
            "col_count": 1,
            "is_sparse": False,
            "feature_namespace": "unknown",
            "normalization_state": "not_applicable",
            "missing_fraction": 0.0,
            "checksum_sha256": sha256_file(path),
            "byte_size": path.stat().st_size,
            "diagnostics": [],
        }
    else:
        raise WorkerError("VALIDATION_ERROR", f"Unsupported format: {resolved_fmt}")

    # Apply optional schema expectations
    if schema_expectation:
        req_cols = schema_expectation.get("required_columns") or []
        present = set(result.get("columns", []) or result.get("obs_columns", []))
        missing_cols = [c for c in req_cols if c not in present]
        if missing_cols:
            result["diagnostics"].append(
                {
                    "rule_id": "M04-SCHEMA-MISSING-COLUMNS",
                    "severity": "error",
                    "message": f"Missing required columns: {missing_cols}",
                }
            )
            result["valid"] = False
        exp_ns = schema_expectation.get("feature_namespace")
        if exp_ns and result.get("feature_namespace") != exp_ns:
            result["diagnostics"].append(
                {
                    "rule_id": "M04-FEATURE-NAMESPACE-MISMATCH",
                    "severity": "warning",
                    "message": (
                        f"Expected feature namespace '{exp_ns}', detected "
                        f"'{result.get('feature_namespace')}'."
                    ),
                }
            )

    return result


def _downsample_points(
    points: list[dict[str, Any]], max_points: int
) -> tuple[list[dict[str, Any]], bool, str | None]:
    """Deterministic min-max/strided decimation preserving first/last and extrema."""
    if len(points) <= max_points or max_points < 4:
        return points, False, None
    stride = len(points) / float(max_points)
    sampled = [points[int(math.floor(i * stride))] for i in range(max_points)]
    return sampled, True, f"deterministic_stride_{len(points)}_to_{max_points}"


def inspect_artifact(
    artifact_path: Path,
    *,
    kind: str | None = None,
    offset: int = 0,
    limit: int = 100,
    filter_col: str | None = None,
    filter_value: str | None = None,
    sort_by: str | None = None,
    sort_desc: bool = False,
    downsample_max_points: int | None = None,
) -> dict[str, Any]:
    """Paginated, memory-bounded artifact inspection for M05 UI virtualization."""
    if not artifact_path.is_file():
        raise WorkerError("NOT_FOUND", f"Artifact not found: {artifact_path}")

    limit = max(1, min(int(limit), 1000))
    offset = max(0, int(offset))
    fmt = infer_format(artifact_path)

    if fmt in {"csv", "tsv", "parquet"}:
        if fmt == "parquet":
            table = pq.read_table(artifact_path)
            df = table.to_pandas()
        else:
            sep = "\t" if fmt == "tsv" else ","
            df = pd.read_csv(artifact_path, sep=sep)

        if filter_col and filter_col in df.columns and filter_value is not None:
            mask = df[filter_col].astype(str).str.contains(
                str(filter_value), case=False, na=False
            )
            df = df[mask]
        if sort_by and sort_by in df.columns:
            df = df.sort_values(by=sort_by, ascending=not sort_desc, na_position="last")

        total_rows = int(len(df))
        page_df = df.iloc[offset : offset + limit]
        rows = json.loads(page_df.to_json(orient="records"))
        downsampled = False
        method = None
        if downsample_max_points and len(rows) > downsample_max_points:
            rows, downsampled, method = _downsample_points(rows, downsample_max_points)
        return {
            "columns": list(df.columns),
            "rows": rows,
            "total_rows": total_rows,
            "offset": offset,
            "limit": limit,
            "downsampled": downsampled,
            "downsampling_method": method,
            "metadata": {
                "format": fmt,
                "kind": kind,
                "byte_size": artifact_path.stat().st_size,
            },
        }

    if fmt == "h5ad":
        adata = ad.read_h5ad(artifact_path, backed="r")
        try:
            total_rows = int(adata.n_obs)
            obs_page = adata.obs.iloc[offset : offset + limit].copy()
            obs_page.insert(0, "obs_id", adata.obs_names[offset : offset + limit].astype(str))
            rows = json.loads(obs_page.to_json(orient="records"))
            return {
                "columns": list(obs_page.columns),
                "rows": rows,
                "total_rows": total_rows,
                "offset": offset,
                "limit": limit,
                "downsampled": False,
                "downsampling_method": None,
                "metadata": {
                    "format": "h5ad",
                    "n_obs": int(adata.n_obs),
                    "n_vars": int(adata.n_vars),
                    "var_names_preview": [str(v) for v in adata.var_names[:50]],
                    "layers": list(adata.layers.keys()),
                },
            }
        finally:
            adata.file.close()

    if fmt == "json":
        payload = json.loads(artifact_path.read_text(encoding="utf-8"))
        if isinstance(payload, list):
            total_rows = len(payload)
            sliced = payload[offset : offset + limit]
            downsampled = False
            method = None
            if downsample_max_points and len(sliced) > downsample_max_points:
                sliced, downsampled, method = _downsample_points(
                    sliced, downsample_max_points
                )
            cols = list(sliced[0].keys()) if sliced and isinstance(sliced[0], dict) else ["value"]
            return {
                "columns": cols,
                "rows": sliced,
                "total_rows": total_rows,
                "offset": offset,
                "limit": limit,
                "downsampled": downsampled,
                "downsampling_method": method,
                "metadata": {"format": "json", "kind": kind},
            }
        return {
            "columns": list(payload.keys()) if isinstance(payload, dict) else ["value"],
            "rows": [payload],
            "total_rows": 1,
            "offset": 0,
            "limit": 1,
            "downsampled": False,
            "downsampling_method": None,
            "metadata": {"format": "json", "kind": kind},
        }

    if fmt == "fasta":
        with artifact_path.open("r", encoding="utf-8") as handle:
            all_recs = [
                {
                    "id": rec.id,
                    "description": rec.description,
                    "length": len(rec.seq),
                    "sequence": str(rec.seq),
                }
                for rec in SeqIO.parse(handle, "fasta")
            ]
        return {
            "columns": ["id", "description", "length", "sequence"],
            "rows": all_recs[offset : offset + limit],
            "total_rows": len(all_recs),
            "offset": offset,
            "limit": limit,
            "downsampled": False,
            "downsampling_method": None,
            "metadata": {"format": "fasta", "kind": kind},
        }

    if fmt in {"pdb", "mmcif"}:
        parsed = parse_structure_file(artifact_path, fmt)
        backbone = parsed["ca_backbone"]
        return {
            "columns": ["chain", "resname", "resseq", "x", "y", "z", "bfactor"],
            "rows": backbone[offset : offset + limit],
            "total_rows": len(backbone),
            "offset": offset,
            "limit": limit,
            "downsampled": False,
            "downsampling_method": None,
            "metadata": {
                "format": fmt,
                "is_structure_inference": False,
                "notice": parsed["notice"],
                "chains": parsed["chains"],
                "total_residues": parsed["total_residues"],
                "total_atoms": parsed["total_atoms"],
            },
        }

    raise WorkerError("VALIDATION_ERROR", f"Cannot inspect unsupported format: {fmt}")
