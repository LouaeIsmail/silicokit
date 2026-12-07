"""Independently developed third-party Plugin SDK example adapter (M13, T12).

Computes deterministic normalized k-mer spectra and Biopython ProtParam
physicochemical descriptors (molecular weight, aromaticity, instability index,
isoelectric point, Kyte-Doolittle GRAVY hydropathy) without downloading weights.
"""

from __future__ import annotations

import json
from collections import Counter
from pathlib import Path
from typing import Any

import numpy as np
import pandas as pd
from Bio import SeqIO
from Bio.SeqUtils.ProtParam import ProteinAnalysis

from silicokit_worker.adapter_base import AdapterContext, SilicoKitAdapter, WorkerError
from silicokit_worker.telemetry import PhaseTimer, get_ru_maxrss_bytes, sha256_file

CANONICAL_AA = frozenset("ACDEFGHIKLMNPQRSTVWY")


def _extract_seqs(params: dict[str, Any], inputs: dict[str, Any]) -> list[dict[str, str]]:
    out: list[dict[str, str]] = []
    if inputs.get("fasta_path"):
        p = Path(str(inputs["fasta_path"]))
        if not p.is_file():
            raise WorkerError("NOT_FOUND", f"FASTA file not found: {p}")
        with p.open("r", encoding="utf-8") as handle:
            for rec in SeqIO.parse(handle, "fasta"):
                out.append({"id": rec.id, "sequence": str(rec.seq)})
    elif isinstance(inputs.get("sequences"), list):
        for idx, item in enumerate(inputs["sequences"]):
            if isinstance(item, dict):
                out.append(
                    {
                        "id": str(item.get("id") or f"seq_{idx}"),
                        "sequence": str(item.get("sequence", "")),
                    }
                )
            else:
                out.append({"id": f"seq_{idx}", "sequence": str(item)})
    elif params.get("sequence"):
        out.append({"id": str(params.get("sequence_id") or "seq_0"), "sequence": str(params["sequence"])})
    return out


class KmerBiophysicsPluginAdapter(SilicoKitAdapter):
    def __init__(self, manifest_path: Path) -> None:
        self._manifest_path = manifest_path
        self._manifest = json.loads(manifest_path.read_text(encoding="utf-8"))

    def manifest(self) -> dict[str, Any]:
        return dict(self._manifest)

    def preflight(
        self,
        task_id: str,
        params: dict[str, Any],
        inputs: dict[str, Any],
        backend: str,
    ) -> dict[str, Any]:
        diagnostics: list[dict[str, Any]] = []
        if task_id != "sequence_kmer_profile":
            diagnostics.append(
                {
                    "rule_id": "PLUG-KMER-TASK",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"Unsupported task '{task_id}'. Expected 'sequence_kmer_profile'.",
                }
            )
        k = int(params.get("k", 2))
        if k < 1 or k > 4:
            diagnostics.append(
                {
                    "rule_id": "PLUG-KMER-RANGE",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"k must be between 1 and 4, got {k}.",
                }
            )
        try:
            seqs = _extract_seqs(params, inputs)
        except WorkerError as exc:
            diagnostics.append(
                {
                    "rule_id": "PLUG-KMER-INPUT",
                    "severity": "error",
                    "error_code": exc.code,
                    "message": exc.message,
                }
            )
            seqs = []
        if not seqs and not diagnostics:
            diagnostics.append(
                {
                    "rule_id": "PLUG-KMER-EMPTY",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": "Provide at least one amino-acid sequence.",
                }
            )
        for item in seqs:
            cleaned = item["sequence"].strip().upper()
            if len(cleaned) < k:
                diagnostics.append(
                    {
                        "rule_id": "PLUG-KMER-TOO-SHORT",
                        "severity": "error",
                        "error_code": "VALIDATION_ERROR",
                        "message": f"Sequence '{item['id']}' length ({len(cleaned)}) < k ({k}).",
                    }
                )
            bad = sorted(set(cleaned) - CANONICAL_AA)
            if bad:
                diagnostics.append(
                    {
                        "rule_id": "PLUG-KMER-ALPHABET",
                        "severity": "error",
                        "error_code": "VALIDATION_ERROR",
                        "message": f"Sequence '{item['id']}' contains non-canonical residues: {bad}",
                    }
                )
        return {
            "passed": not any(d["severity"] == "error" for d in diagnostics),
            "diagnostics": diagnostics,
            "estimated_peak_memory_bytes": 50_000_000,
        }

    def smoke_test(self, ctx: AdapterContext) -> dict[str, Any]:
        res = self.run(
            ctx,
            "sequence_kmer_profile",
            {"k": 2},
            {"sequences": [{"id": "insulin_b", "sequence": "FVNQHLCGSHLVEALYLVCGERGFFYTPKT"}]},
        )
        return {"passed": bool(res["summary"]["sequence_count"] == 1), "backend_actual": "pytorch_cpu"}

    def run(
        self,
        ctx: AdapterContext,
        task_id: str,
        params: dict[str, Any],
        inputs: dict[str, Any],
    ) -> dict[str, Any]:
        timer = PhaseTimer()
        ctx.cancel.raise_if_cancelled()
        k = int(params.get("k", 2))
        seqs = _extract_seqs(params, inputs)

        timer.start("inference")
        ctx.progress.emit("compute", 0.25, f"Computing {k}-mer spectra and ProtParam features for {len(seqs)} sequences")
        all_kmers: set[str] = set()
        kmer_counts_list: list[Counter[str]] = []
        biophysics_rows: list[dict[str, Any]] = []

        for item in seqs:
            ctx.cancel.raise_if_cancelled()
            seq = item["sequence"].strip().upper()
            counts = Counter(seq[i : i + k] for i in range(len(seq) - k + 1))
            all_kmers.update(counts.keys())
            kmer_counts_list.append(counts)

            pa = ProteinAnalysis(seq)
            biophysics_rows.append(
                {
                    "sequence_id": item["id"],
                    "length_aa": len(seq),
                    "molecular_weight_da": round(float(pa.molecular_weight()), 4),
                    "aromaticity": round(float(pa.aromaticity()), 6),
                    "isoelectric_point": round(float(pa.isoelectric_point()), 4),
                    "gravy_hydropathy": round(float(pa.gravy()), 6),
                    "instability_index": round(float(pa.instability_index()), 4),
                }
            )

        vocab = sorted(all_kmers)
        kmer_rows: list[dict[str, Any]] = []
        for item, counts in zip(seqs, kmer_counts_list):
            total = max(1, sum(counts.values()))
            row: dict[str, Any] = {"sequence_id": item["id"], "k": k}
            for tok in vocab:
                row[f"kmer_{tok}"] = round(counts.get(tok, 0) / total, 6)
            kmer_rows.append(row)
        timer.stop("inference")

        bio_csv = ctx.output_dir / "biophysics_summary.csv"
        pd.DataFrame(biophysics_rows).to_csv(bio_csv, index=False)

        kmer_parquet = ctx.output_dir / f"kmer_{k}_profile.parquet"
        pd.DataFrame(kmer_rows).to_parquet(kmer_parquet, index=False)

        artifacts = [
            {
                "kind": "evaluation_table",
                "media_type": "text/csv",
                "data_origin": "computed",
                "path": str(bio_csv),
                "sha256": sha256_file(bio_csv),
                "byte_size": bio_csv.stat().st_size,
                "metadata": {"library": "biopython.SeqUtils.ProtParam", "sequence_count": len(seqs)},
            },
            {
                "kind": "embeddings",
                "media_type": "application/vnd.apache.parquet",
                "data_origin": "computed",
                "path": str(kmer_parquet),
                "sha256": sha256_file(kmer_parquet),
                "byte_size": kmer_parquet.stat().st_size,
                "metadata": {"k": k, "vocab_size": len(vocab)},
            },
        ]

        return {
            "backend_actual": "pytorch_cpu",
            "backend_fallback_reason": None,
            "artifacts": artifacts,
            "metrics": [],
            "timings_ms": timer.finish(),
            "resource_usage": {"peak_rss_bytes": get_ru_maxrss_bytes()},
            "summary": {
                "sequence_count": len(seqs),
                "k": k,
                "kmer_vocab_size": len(vocab),
                "mean_gravy": round(
                    float(np.mean([r["gravy_hydropathy"] for r in biophysics_rows])), 6
                ),
            },
        }
