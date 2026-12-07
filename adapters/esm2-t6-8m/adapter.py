"""Real facebook/esm2_t6_8M_UR50D protein embedding adapter for SilicoKit (W3, T04).

- Pinned SHA c731040fcd8d73dceaa04b0a8e6329b345b0f5df (MIT, safetensors, trust_remote_code=False)
- Strict IUPAC amino-acid alphabet + nucleotide-like warning + 1,022 aa length guard
- Special-token-excluded pooling (<cls>/<eos>/<pad> masked) matching facebookresearch/esm
- Optional PCA projection export when N >= 3 (reporting explained variance per PC)
- Explicit non-structure disclaimer; PDB/mmCIF structure viewing is strictly separate.
"""

from __future__ import annotations

import gc
import json
from pathlib import Path
from typing import Any

import numpy as np
import pandas as pd
import torch
from Bio import SeqIO
from sklearn.decomposition import PCA

from silicokit_worker.adapter_base import AdapterContext, SilicoKitAdapter, WorkerError
from silicokit_worker.telemetry import (
    PhaseTimer,
    get_mps_allocated_bytes,
    get_ru_maxrss_bytes,
    sha256_file,
)

CANONICAL_AA = frozenset("ACDEFGHIKLMNPQRSTVWY")
AMBIGUOUS_AA = frozenset("BZUOX")
NUCLEOTIDE_CHARS = frozenset("ACGTU")
MAX_RESIDUES = 1022
EMBEDDING_DIM = 320

NON_STRUCTURE_DISCLAIMER = (
    "ESM-2 embeddings are 320-dimensional amino-acid sequence representations — "
    "NOT 3D protein structures, folding predictions, binding affinities, or functional proofs. "
    "Use SilicoKit's separate PDB/mmCIF structure importer to view experimental coordinates."
)


def extract_sequences(params: dict[str, Any], inputs: dict[str, Any]) -> list[dict[str, str]]:
    """Extract protein sequences from FASTA file, inline sequences list, or single sequence."""
    records: list[dict[str, str]] = []
    if inputs.get("fasta_path"):
        fasta_path = Path(str(inputs["fasta_path"]))
        if not fasta_path.is_file():
            raise WorkerError("NOT_FOUND", f"FASTA file not found: {fasta_path}")
        with fasta_path.open("r", encoding="utf-8") as handle:
            for rec in SeqIO.parse(handle, "fasta"):
                records.append({"id": rec.id, "sequence": str(rec.seq)})
    elif isinstance(inputs.get("sequences"), list):
        for idx, item in enumerate(inputs["sequences"]):
            if isinstance(item, dict):
                records.append(
                    {
                        "id": str(item.get("id") or item.get("name") or f"seq_{idx}"),
                        "sequence": str(item.get("sequence", "")),
                    }
                )
            else:
                records.append({"id": f"seq_{idx}", "sequence": str(item)})
    elif params.get("sequence"):
        records.append(
            {
                "id": str(params.get("sequence_id") or "query_0"),
                "sequence": str(params["sequence"]),
            }
        )
    return records


def validate_protein_sequence(
    seq: str,
    *,
    allow_ambiguous: bool = True,
    length_policy: str = "reject",
) -> tuple[str, list[str]]:
    cleaned = "".join(seq.strip().upper().split())
    warnings_list: list[str] = []
    if not cleaned:
        raise ValueError("Protein sequence must be non-empty.")
    allowed = CANONICAL_AA | (AMBIGUOUS_AA if allow_ambiguous else frozenset())
    bad = sorted(set(cleaned) - allowed)
    if bad:
        raise ValueError(
            f"Unsupported amino-acid characters detected: {bad}. "
            "Stop codons ('*'), digits, and non-IUPAC symbols are rejected."
        )
    if len(cleaned) >= 20 and set(cleaned) <= NUCLEOTIDE_CHARS:
        warnings_list.append(
            "Sequence consists solely of A/C/G/T/U characters (>=20 chars); confirm input is amino acid rather than nucleotide."
        )
    if len(cleaned) > MAX_RESIDUES:
        if length_policy == "reject":
            raise ValueError(
                f"Sequence length {len(cleaned)} exceeds ESM-2 max unchunked length {MAX_RESIDUES} "
                "(1,024 tokens minus <cls> and <eos>). Set length_policy='truncate_1022' or 'sliding_window' explicitly."
            )
        if length_policy == "truncate_1022":
            warnings_list.append(
                f"Explicitly truncated sequence from {len(cleaned)} to {MAX_RESIDUES} residues per length_policy='truncate_1022'."
            )
            cleaned = cleaned[:MAX_RESIDUES]
    return cleaned, warnings_list


class Esm2Adapter(SilicoKitAdapter):
    def __init__(self, manifest_path: Path) -> None:
        self._manifest_path = manifest_path
        self._manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        self._model: Any = None
        self._tokenizer: Any = None
        self._loaded_dir: Path | None = None
        self._loaded_device: str | None = None

    def manifest(self) -> dict[str, Any]:
        return dict(self._manifest)

    def _resolve_model_dir(self, ctx: AdapterContext) -> Path:
        if ctx.model_dir and ctx.model_dir.is_dir():
            return ctx.model_dir
        from huggingface_hub import snapshot_download

        rev = self._manifest["revisions"][0]["upstream_ref"]
        allow_patterns = [f["relative_path"] for f in self._manifest["revisions"][0]["files"]]
        try:
            return Path(
                snapshot_download(
                    repo_id=self._manifest["upstream_repo_id"],
                    revision=rev,
                    allow_patterns=allow_patterns,
                    local_files_only=True,
                )
            )
        except Exception as exc:
            raise WorkerError(
                "NOT_FOUND",
                f"ESM-2 weights ({self._manifest['upstream_repo_id']} @ {rev}) are not installed locally.",
                recoverable=True,
                remediation="Install ESM-2 (t6 8M UR50D) from the Model Library before running.",
            ) from exc

    def preflight(
        self,
        task_id: str,
        params: dict[str, Any],
        inputs: dict[str, Any],
        backend: str,
    ) -> dict[str, Any]:
        diagnostics: list[dict[str, Any]] = []
        if task_id != "protein_embedding":
            diagnostics.append(
                {
                    "rule_id": "ESM2-TASK-UNSUPPORTED",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"Unsupported task '{task_id}'. Expected 'protein_embedding'.",
                }
            )
        if backend not in self._manifest["supported_backends"]:
            diagnostics.append(
                {
                    "rule_id": "ESM2-BACKEND-UNSUPPORTED",
                    "severity": "error",
                    "error_code": "COMPATIBILITY_MISMATCH",
                    "message": f"Backend '{backend}' unsupported. Supported: {self._manifest['supported_backends']}",
                }
            )

        pooling = str(params.get("pooling", "residue_mean"))
        if pooling not in {"residue_mean", "residue_max", "cls_token", "per_residue"}:
            diagnostics.append(
                {
                    "rule_id": "ESM2-POOLING-INVALID",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"Unsupported pooling mode '{pooling}'.",
                }
            )

        length_policy = str(params.get("length_policy", "reject"))
        allow_ambig = bool(params.get("allow_ambiguous_iupac", True))
        try:
            records = extract_sequences(params, inputs)
        except WorkerError as exc:
            diagnostics.append(
                {
                    "rule_id": "ESM2-INPUT-MISSING",
                    "severity": "error",
                    "error_code": exc.code,
                    "message": exc.message,
                }
            )
            records = []

        if not records and not diagnostics:
            diagnostics.append(
                {
                    "rule_id": "ESM2-EMPTY-INPUT",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": "Provide at least one protein sequence via fasta_path, sequences, or sequence.",
                }
            )

        for rec in records:
            try:
                _, warns = validate_protein_sequence(
                    rec["sequence"],
                    allow_ambiguous=allow_ambig,
                    length_policy=length_policy,
                )
                for w in warns:
                    diagnostics.append(
                        {
                            "rule_id": "ESM2-SEQUENCE-WARNING",
                            "severity": "warning",
                            "message": f"{rec['id']}: {w}",
                        }
                    )
            except ValueError as exc:
                diagnostics.append(
                    {
                        "rule_id": "ESM2-SEQUENCE-INVALID",
                        "severity": "error",
                        "error_code": "VALIDATION_ERROR",
                        "message": f"{rec['id']}: {exc}",
                    }
                )

        diagnostics.append(
            {
                "rule_id": "ESM2-NON-STRUCTURE-NOTICE",
                "severity": "info",
                "message": NON_STRUCTURE_DISCLAIMER,
            }
        )

        passed = not any(d["severity"] == "error" for d in diagnostics)
        mem = self._manifest["revisions"][0]["memory_requirements"].get(backend, {})
        return {
            "passed": passed,
            "diagnostics": diagnostics,
            "estimated_peak_memory_bytes": mem.get("max_bytes"),
        }

    def _ensure_loaded(self, model_dir: Path, backend: str) -> tuple[str, str | None]:
        from transformers import AutoModel, AutoTokenizer

        fallback_reason: str | None = None
        if backend == "pytorch_mps":
            if torch.backends.mps.is_available():
                device = "mps"
                backend_actual = "pytorch_mps"
            else:
                device = "cpu"
                backend_actual = "pytorch_cpu"
                fallback_reason = "MPS unavailable; fell back to PyTorch CPU float32."
        else:
            device = "cpu"
            backend_actual = "pytorch_cpu"

        if (
            self._model is not None
            and self._loaded_dir == model_dir
            and self._loaded_device == device
        ):
            return backend_actual, fallback_reason

        self.unload()
        self._tokenizer = AutoTokenizer.from_pretrained(
            str(model_dir), local_files_only=True, trust_remote_code=False
        )
        self._model = (
            AutoModel.from_pretrained(
                str(model_dir),
                local_files_only=True,
                trust_remote_code=False,
                use_safetensors=True,
                dtype=torch.float32,
            )
            .to(device)
            .eval()
        )
        if device == "mps":
            torch.mps.synchronize()
        self._loaded_dir = model_dir
        self._loaded_device = device
        return backend_actual, fallback_reason

    def _embed_single_window(self, seq: str, device: str) -> tuple[np.ndarray, np.ndarray]:
        encoded = self._tokenizer(seq, return_tensors="pt", add_special_tokens=True)
        input_ids = encoded["input_ids"].to(device)
        attention_mask = encoded["attention_mask"].to(device)
        special_ids = {
            tid
            for tid in (
                self._tokenizer.cls_token_id,
                self._tokenizer.eos_token_id,
                self._tokenizer.pad_token_id,
            )
            if tid is not None
        }
        with torch.no_grad():
            out = self._model(input_ids=input_ids, attention_mask=attention_mask)
            hidden = out.last_hidden_state[0]  # (T, 320)
            cls_vec = hidden[0].detach().cpu().numpy().astype(np.float32)
            # Special-token masked residue extraction
            ids_cpu = input_ids[0].detach().cpu().tolist()
            mask_indices = [i for i, tid in enumerate(ids_cpu) if tid not in special_ids]
            residue_emb = hidden[mask_indices, :].detach().cpu().numpy().astype(np.float32)
        if device == "mps":
            torch.mps.synchronize()
        return residue_emb, cls_vec

    def smoke_test(self, ctx: AdapterContext) -> dict[str, Any]:
        # Canonical benign human Insulin B-chain (UniProt P01308 residues 25-54, 30 aa)
        res = self.run(
            ctx,
            "protein_embedding",
            {"pooling": "residue_mean", "compute_projection": "none"},
            {
                "sequences": [
                    {
                        "id": "human_insulin_b_chain_30aa",
                        "sequence": "FVNQHLCGSHLVEALYLVCGERGFFYTPKT",
                    }
                ]
            },
        )
        return {
            "passed": bool(res["summary"]["sequence_count"] == 1 and res["summary"]["all_finite"]),
            "backend_actual": res["backend_actual"],
            "embedding_dim": EMBEDDING_DIM,
        }

    def run(
        self,
        ctx: AdapterContext,
        task_id: str,
        params: dict[str, Any],
        inputs: dict[str, Any],
    ) -> dict[str, Any]:
        timer = PhaseTimer()
        ctx.cancel.raise_if_cancelled()
        model_dir = self._resolve_model_dir(ctx)
        pooling = str(params.get("pooling", "residue_mean"))
        length_policy = str(params.get("length_policy", "reject"))
        allow_ambig = bool(params.get("allow_ambiguous_iupac", True))
        compute_proj = str(params.get("compute_projection", "pca"))

        timer.start("prepare")
        raw_records = extract_sequences(params, inputs)
        validated: list[dict[str, Any]] = []
        for rec in raw_records:
            cleaned, warns = validate_protein_sequence(
                rec["sequence"], allow_ambiguous=allow_ambig, length_policy=length_policy
            )
            validated.append({"id": rec["id"], "sequence": cleaned, "warnings": warns})
        timer.stop("prepare")

        timer.start("inference")
        ctx.progress.emit("inference", 0.15, f"Loading ESM-2 on {ctx.backend_requested}")
        backend_actual, fallback_reason = self._ensure_loaded(model_dir, ctx.backend_requested)
        device = "mps" if backend_actual == "pytorch_mps" else "cpu"

        pooled_rows: list[dict[str, Any]] = []
        pooled_vectors: list[np.ndarray] = []
        per_residue_map: dict[str, np.ndarray] = {}

        for idx, item in enumerate(validated):
            ctx.cancel.raise_if_cancelled()
            seq = item["sequence"]
            if len(seq) > MAX_RESIDUES and length_policy == "sliding_window":
                stride = 512
                chunks_res: list[np.ndarray] = []
                cls_vecs: list[np.ndarray] = []
                for start in range(0, len(seq), stride):
                    win = seq[start : start + MAX_RESIDUES]
                    r_emb, c_vec = self._embed_single_window(win, device)
                    chunks_res.append(r_emb)
                    cls_vecs.append(c_vec)
                    if start + MAX_RESIDUES >= len(seq):
                        break
                residue_emb = np.vstack(chunks_res)
                cls_vec = np.mean(np.vstack(cls_vecs), axis=0).astype(np.float32)
            else:
                residue_emb, cls_vec = self._embed_single_window(seq, device)

            if pooling == "residue_mean":
                vec = residue_emb.mean(axis=0).astype(np.float32)
            elif pooling == "residue_max":
                vec = residue_emb.max(axis=0).astype(np.float32)
            elif pooling == "cls_token":
                vec = cls_vec
            else:  # per_residue (also store mean vector for summary table)
                vec = residue_emb.mean(axis=0).astype(np.float32)

            if not (np.all(np.isfinite(residue_emb)) and np.all(np.isfinite(vec))):
                raise WorkerError(
                    "NUMERIC_NONFINITE",
                    f"ESM-2 produced non-finite embeddings for sequence '{item['id']}'.",
                )

            pooled_vectors.append(vec)
            per_residue_map[item["id"]] = residue_emb
            res_norms = np.linalg.norm(residue_emb, axis=1)
            pooled_rows.append(
                {
                    "sequence_id": item["id"],
                    "length_aa": len(seq),
                    "pooling_mode": pooling,
                    "embedding_dim": int(vec.shape[0]),
                    "pooled_l2_norm": round(float(np.linalg.norm(vec)), 6),
                    "mean_residue_l2_norm": round(float(res_norms.mean()), 6),
                    "warnings": item["warnings"],
                    **{f"dim_{d}": float(vec[d]) for d in range(len(vec))},
                }
            )
            ctx.progress.emit(
                "inference",
                0.15 + 0.75 * ((idx + 1) / len(validated)),
                f"Embedded {idx + 1}/{len(validated)} protein sequences",
            )
        timer.stop("inference")

        # Save pooled embeddings (Parquet) and per-residue embeddings (NPZ)
        emb_parquet = ctx.output_dir / "esm2_pooled_embeddings.parquet"
        pd.DataFrame(pooled_rows).to_parquet(emb_parquet, index=False)

        per_res_npz = ctx.output_dir / "esm2_per_residue_embeddings.npz"
        np.savez_compressed(per_res_npz, **per_residue_map)

        artifacts: list[dict[str, Any]] = [
            {
                "kind": "embeddings",
                "media_type": "application/vnd.apache.parquet",
                "data_origin": "predicted",
                "path": str(emb_parquet),
                "sha256": sha256_file(emb_parquet),
                "byte_size": emb_parquet.stat().st_size,
                "metadata": {
                    "model_id": self._manifest["upstream_repo_id"],
                    "pooling_mode": pooling,
                    "embedding_dim": EMBEDDING_DIM,
                    "sequence_count": len(validated),
                    "is_structure_prediction": False,
                    "disclaimer": NON_STRUCTURE_DISCLAIMER,
                },
            },
            {
                "kind": "embeddings",
                "media_type": "application/octet-stream",
                "data_origin": "predicted",
                "path": str(per_res_npz),
                "sha256": sha256_file(per_res_npz),
                "byte_size": per_res_npz.stat().st_size,
                "metadata": {
                    "representation": "per_residue_L_by_320",
                    "sequence_ids": [v["id"] for v in validated],
                    "is_structure_prediction": False,
                },
            },
        ]

        # Optional documented PCA 2D projection (requires N >= 3)
        pca_info: dict[str, Any] = {"computed": False, "reason": "disabled"}
        if compute_proj == "pca":
            if len(pooled_vectors) >= 3:
                mat = np.vstack(pooled_vectors)
                pca = PCA(n_components=2, random_state=ctx.seed or 42)
                coords = pca.fit_transform(mat)
                evr = [round(float(x), 6) for x in pca.explained_variance_ratio_.tolist()]
                proj_df = pd.DataFrame(
                    {
                        "sequence_id": [v["id"] for v in validated],
                        "pc1": coords[:, 0],
                        "pc2": coords[:, 1],
                    }
                )
                proj_csv = ctx.output_dir / "esm2_pca_projection.csv"
                proj_df.to_csv(proj_csv, index=False)
                pca_info = {"computed": True, "explained_variance_ratio": evr}
                artifacts.append(
                    {
                        "kind": "evaluation_table",
                        "media_type": "text/csv",
                        "data_origin": "computed",
                        "path": str(proj_csv),
                        "sha256": sha256_file(proj_csv),
                        "byte_size": proj_csv.stat().st_size,
                        "metadata": {
                            "method": "scikit-learn PCA (n_components=2)",
                            "explained_variance_ratio": evr,
                            "sample_count": len(validated),
                        },
                    }
                )
            else:
                pca_info = {
                    "computed": False,
                    "reason": f"PCA requires N >= 3 sequences (got N={len(pooled_vectors)}).",
                }

        return {
            "backend_actual": backend_actual,
            "backend_fallback_reason": fallback_reason,
            "artifacts": artifacts,
            "metrics": [],
            "timings_ms": timer.finish(),
            "resource_usage": {
                "peak_rss_bytes": get_ru_maxrss_bytes(),
                "peak_gpu_memory_bytes": get_mps_allocated_bytes() or 0,
            },
            "summary": {
                "sequence_count": len(validated),
                "embedding_dim": EMBEDDING_DIM,
                "pooling": pooling,
                "all_finite": True,
                "pca": pca_info,
                "disclaimer": NON_STRUCTURE_DISCLAIMER,
            },
        }

    def unload(self) -> None:
        self._model = None
        self._tokenizer = None
        self._loaded_dir = None
        self._loaded_device = None
        gc.collect()
        if hasattr(torch.backends, "mps") and torch.backends.mps.is_available():
            torch.mps.empty_cache()
