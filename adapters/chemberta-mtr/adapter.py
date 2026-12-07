"""Real DeepChem/ChemBERTa-77M-MTR molecular embedding & MTR adapter (W3, T04).

- Pinned SHA 66b895cab8adebea0cb59a8effa66b2020f204ca (DeepChem MIT, ungated)
- Native transformers RoBERTa architecture (`trust_remote_code=False`!)
- Strict RDKit SMILES validation & canonicalization
- Separates predicted neural embeddings/MTR outputs (`data_origin="predicted"`)
  from deterministic RDKit physicochemical descriptors (`data_origin="computed"`).
"""

from __future__ import annotations

import gc
import json
from pathlib import Path
from typing import Any

import numpy as np
import pandas as pd
import torch
from rdkit import Chem
from rdkit.Chem import Descriptors
from sklearn.decomposition import PCA

from silicokit_worker.adapter_base import AdapterContext, SilicoKitAdapter, WorkerError
from silicokit_worker.telemetry import (
    PhaseTimer,
    get_mps_allocated_bytes,
    get_ru_maxrss_bytes,
    sha256_file,
)


def extract_molecules(params: dict[str, Any], inputs: dict[str, Any]) -> list[dict[str, str]]:
    """Load molecules from CSV/TSV/Parquet file, inline molecules list, or single SMILES."""
    mols: list[dict[str, str]] = []
    if inputs.get("table_path"):
        p = Path(str(inputs["table_path"]))
        if not p.is_file():
            raise WorkerError("NOT_FOUND", f"Molecule table not found: {p}")
        if p.suffix.lower() == ".parquet":
            df = pd.read_parquet(p)
        elif p.suffix.lower() == ".tsv":
            df = pd.read_csv(p, sep="\t")
        else:
            df = pd.read_csv(p)
        smiles_col = next(
            (c for c in df.columns if c.lower() in {"smiles", "canonical_smiles"}), None
        )
        if smiles_col is None:
            raise WorkerError(
                "VALIDATION_ERROR",
                f"Molecule table '{p.name}' must include a 'smiles' column.",
            )
        id_col = next(
            (c for c in df.columns if c.lower() in {"id", "name", "molecule_id", "compound"}),
            None,
        )
        for idx, row in df.iterrows():
            mols.append(
                {
                    "id": str(row[id_col]) if id_col else f"mol_{idx}",
                    "smiles": str(row[smiles_col]),
                }
            )
    elif isinstance(inputs.get("molecules"), list):
        for idx, item in enumerate(inputs["molecules"]):
            if isinstance(item, dict):
                mols.append(
                    {
                        "id": str(item.get("id") or item.get("name") or f"mol_{idx}"),
                        "smiles": str(item.get("smiles", "")),
                    }
                )
            else:
                mols.append({"id": f"mol_{idx}", "smiles": str(item)})
    elif params.get("smiles"):
        mols.append(
            {
                "id": str(params.get("molecule_id") or "mol_0"),
                "smiles": str(params["smiles"]),
            }
        )
    return mols


def validate_molecule_smiles(smiles: str) -> dict[str, Any]:
    raw = smiles.strip()
    if not raw:
        raise ValueError("SMILES string must be non-empty.")
    mol = Chem.MolFromSmiles(raw)
    if mol is None:
        raise ValueError(f"RDKit rejected invalid SMILES: {raw!r}")
    Chem.SanitizeMol(mol)
    canonical = str(Chem.MolToSmiles(mol, canonical=True))
    return {
        "input_smiles": raw,
        "canonical_smiles": canonical,
        "rdkit_molecular_weight": round(float(Descriptors.MolWt(mol)), 4),
        "rdkit_crippen_logp": round(float(Descriptors.MolLogP(mol)), 4),
        "rdkit_tpsa": round(float(Descriptors.TPSA(mol)), 4),
        "rdkit_hbd": int(Descriptors.NumHDonors(mol)),
        "rdkit_hba": int(Descriptors.NumHAcceptors(mol)),
    }


class ChemBertaMtrAdapter(SilicoKitAdapter):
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
                f"ChemBERTa-77M-MTR weights ({self._manifest['upstream_repo_id']} @ {rev}) are not installed locally.",
                recoverable=True,
                remediation="Install ChemBERTa-2 (77M MTR) from the Model Library before running.",
            ) from exc

    def preflight(
        self,
        task_id: str,
        params: dict[str, Any],
        inputs: dict[str, Any],
        backend: str,
    ) -> dict[str, Any]:
        diagnostics: list[dict[str, Any]] = []
        if task_id != "molecular_embedding":
            diagnostics.append(
                {
                    "rule_id": "CB-TASK-UNSUPPORTED",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"Unsupported task '{task_id}'. Expected 'molecular_embedding'.",
                }
            )
        if backend not in self._manifest["supported_backends"]:
            diagnostics.append(
                {
                    "rule_id": "CB-BACKEND-UNSUPPORTED",
                    "severity": "error",
                    "error_code": "COMPATIBILITY_MISMATCH",
                    "message": f"Backend '{backend}' unsupported. Supported: {self._manifest['supported_backends']}",
                }
            )
        pooling = str(params.get("pooling", "mean"))
        if pooling not in {"mean", "cls"}:
            diagnostics.append(
                {
                    "rule_id": "CB-POOLING-INVALID",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"Unsupported pooling mode '{pooling}'. Expected 'mean' or 'cls'.",
                }
            )

        try:
            mols = extract_molecules(params, inputs)
        except WorkerError as exc:
            diagnostics.append(
                {
                    "rule_id": "CB-INPUT-ERROR",
                    "severity": "error",
                    "error_code": exc.code,
                    "message": exc.message,
                }
            )
            mols = []

        if not mols and not diagnostics:
            diagnostics.append(
                {
                    "rule_id": "CB-EMPTY-INPUT",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": "Provide at least one SMILES via table_path, molecules, or params.smiles.",
                }
            )

        for m in mols:
            try:
                validate_molecule_smiles(m["smiles"])
            except ValueError as exc:
                diagnostics.append(
                    {
                        "rule_id": "CB-SMILES-INVALID",
                        "severity": "error",
                        "error_code": "VALIDATION_ERROR",
                        "message": f"{m['id']}: {exc}",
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
        from transformers import AutoModelForSequenceClassification, AutoTokenizer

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
        # Native transformers RoBERTa — trust_remote_code is strictly False!
        self._tokenizer = AutoTokenizer.from_pretrained(
            str(model_dir), local_files_only=True, trust_remote_code=False
        )
        self._model = (
            AutoModelForSequenceClassification.from_pretrained(
                str(model_dir),
                local_files_only=True,
                trust_remote_code=False,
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

    def smoke_test(self, ctx: AdapterContext) -> dict[str, Any]:
        res = self.run(
            ctx,
            "molecular_embedding",
            {"pooling": "mean", "compute_projection": "none", "include_mtr_head": True},
            {
                "molecules": [
                    {"id": "caffeine", "smiles": "Cn1c(=O)c2c(ncn2C)n(C)c1=O"},
                    {"id": "aspirin", "smiles": "CC(=O)Oc1ccccc1C(=O)O"},
                ]
            },
        )
        return {
            "passed": bool(
                res["summary"]["molecule_count"] == 2 and res["summary"]["all_finite"]
            ),
            "backend_actual": res["backend_actual"],
            "embedding_dim": res["summary"]["embedding_dim"],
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
        pooling = str(params.get("pooling", "mean"))
        compute_proj = str(params.get("compute_projection", "pca"))
        include_mtr = bool(params.get("include_mtr_head", True))

        timer.start("prepare")
        raw_mols = extract_molecules(params, inputs)
        validated: list[dict[str, Any]] = []
        for item in raw_mols:
            info = validate_molecule_smiles(item["smiles"])
            validated.append({"id": item["id"], **info})
        timer.stop("prepare")

        timer.start("inference")
        ctx.progress.emit("inference", 0.2, f"Loading ChemBERTa-77M-MTR on {ctx.backend_requested}")
        backend_actual, fallback_reason = self._ensure_loaded(model_dir, ctx.backend_requested)
        device = "mps" if backend_actual == "pytorch_mps" else "cpu"

        canon_smiles_list = [v["canonical_smiles"] for v in validated]
        encoded = self._tokenizer(
            canon_smiles_list,
            padding=True,
            truncation=True,
            max_length=512,
            return_tensors="pt",
        )
        input_ids = encoded["input_ids"].to(device)
        attention_mask = encoded["attention_mask"].to(device)

        with torch.no_grad():
            outputs = self._model(
                input_ids=input_ids,
                attention_mask=attention_mask,
                output_hidden_states=True,
            )
            last_hidden = outputs.hidden_states[-1]  # (B, T, 384)
            logits = outputs.logits  # (B, 200) multi-task regression outputs

            if pooling == "cls":
                emb = last_hidden[:, 0, :]
            else:
                # Mask out padding + BOS/EOS tokens for clean molecular token pooling
                mask = attention_mask.clone().float()
                for special_id in (
                    self._tokenizer.cls_token_id,
                    self._tokenizer.bos_token_id,
                    self._tokenizer.eos_token_id,
                    self._tokenizer.sep_token_id,
                    self._tokenizer.pad_token_id,
                ):
                    if special_id is not None:
                        mask = mask * (input_ids != special_id).float()
                denom = mask.sum(dim=1, keepdim=True).clamp(min=1.0)
                emb = (last_hidden * mask.unsqueeze(-1)).sum(dim=1) / denom

        if device == "mps":
            torch.mps.synchronize()
        emb_np = emb.detach().cpu().numpy().astype(np.float32)
        logits_np = logits.detach().cpu().numpy().astype(np.float32)
        timer.stop("inference")

        if not (np.all(np.isfinite(emb_np)) and np.all(np.isfinite(logits_np))):
            raise WorkerError(
                "NUMERIC_NONFINITE",
                "ChemBERTa-77M-MTR produced non-finite embeddings or regression outputs.",
            )

        emb_dim = int(emb_np.shape[1])
        emb_rows = []
        for idx, v in enumerate(validated):
            vec = emb_np[idx]
            emb_rows.append(
                {
                    "molecule_id": v["id"],
                    "input_smiles": v["input_smiles"],
                    "canonical_smiles": v["canonical_smiles"],
                    "embedding_dim": emb_dim,
                    "l2_norm": round(float(np.linalg.norm(vec)), 6),
                    **{f"dim_{d}": float(vec[d]) for d in range(emb_dim)},
                }
            )
        emb_parquet = ctx.output_dir / "chemberta_embeddings.parquet"
        pd.DataFrame(emb_rows).to_parquet(emb_parquet, index=False)

        # Separate deterministic RDKit physicochemical descriptors (`data_origin="computed"`)
        rdkit_csv = ctx.output_dir / "rdkit_computed_descriptors.csv"
        pd.DataFrame(validated).to_csv(rdkit_csv, index=False)

        # Pairwise cosine similarity matrix
        norms = np.linalg.norm(emb_np.astype(np.float64), axis=1, keepdims=True)
        normed = emb_np.astype(np.float64) / np.maximum(norms, 1e-12)
        sim_mat = normed @ normed.T
        ids = [v["id"] for v in validated]
        sim_df = pd.DataFrame(sim_mat, index=ids, columns=ids)
        sim_df.insert(0, "molecule_id", ids)
        sim_csv = ctx.output_dir / "chemberta_cosine_similarity.csv"
        sim_df.to_csv(sim_csv, index=False)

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
                    "pooling": pooling,
                    "embedding_dim": emb_dim,
                    "molecule_count": len(validated),
                    "trust_remote_code": False,
                },
            },
            {
                "kind": "evaluation_table",
                "media_type": "text/csv",
                "data_origin": "computed",
                "path": str(rdkit_csv),
                "sha256": sha256_file(rdkit_csv),
                "byte_size": rdkit_csv.stat().st_size,
                "metadata": {
                    "source": "RDKit deterministic physicochemical descriptors (not neural predictions)",
                },
            },
            {
                "kind": "evaluation_table",
                "media_type": "text/csv",
                "data_origin": "computed",
                "path": str(sim_csv),
                "sha256": sha256_file(sim_csv),
                "byte_size": sim_csv.stat().st_size,
                "metadata": {"metric": "pairwise_cosine_similarity"},
            },
        ]

        if include_mtr:
            id2label = getattr(self._model.config, "id2label", {}) or {}
            mtr_cols = [
                str(id2label.get(i, id2label.get(str(i), f"mtr_task_{i}")))
                for i in range(logits_np.shape[1])
            ]
            mtr_df = pd.DataFrame(logits_np, columns=mtr_cols)
            mtr_df.insert(0, "canonical_smiles", canon_smiles_list)
            mtr_df.insert(0, "molecule_id", ids)
            mtr_parquet = ctx.output_dir / "chemberta_mtr_predictions.parquet"
            mtr_df.to_parquet(mtr_parquet, index=False)
            artifacts.append(
                {
                    "kind": "property_predictions",
                    "media_type": "application/vnd.apache.parquet",
                    "data_origin": "predicted",
                    "path": str(mtr_parquet),
                    "sha256": sha256_file(mtr_parquet),
                    "byte_size": mtr_parquet.stat().st_size,
                    "metadata": {
                        "task_count": int(logits_np.shape[1]),
                        "units": "standardized_mtr_zscore",
                        "caveat": "Normalized ChemBERTa-77M-MTR multi-task regression outputs; research-only.",
                    },
                }
            )

        pca_info: dict[str, Any] = {"computed": False}
        if compute_proj == "pca" and len(validated) >= 3:
            pca = PCA(n_components=2, random_state=ctx.seed or 42)
            coords = pca.fit_transform(emb_np)
            evr = [round(float(x), 6) for x in pca.explained_variance_ratio_.tolist()]
            proj_csv = ctx.output_dir / "chemberta_pca_projection.csv"
            pd.DataFrame({"molecule_id": ids, "pc1": coords[:, 0], "pc2": coords[:, 1]}).to_csv(
                proj_csv, index=False
            )
            pca_info = {"computed": True, "explained_variance_ratio": evr}
            artifacts.append(
                {
                    "kind": "evaluation_table",
                    "media_type": "text/csv",
                    "data_origin": "computed",
                    "path": str(proj_csv),
                    "sha256": sha256_file(proj_csv),
                    "byte_size": proj_csv.stat().st_size,
                    "metadata": {"method": "PCA", "explained_variance_ratio": evr},
                }
            )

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
                "molecule_count": len(validated),
                "embedding_dim": emb_dim,
                "mtr_head_dim": int(logits_np.shape[1]),
                "all_finite": True,
                "pca": pca_info,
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
