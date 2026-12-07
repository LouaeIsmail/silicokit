"""Live local Apple Silicon (MPS & CPU) real model inference verification tests.

Verifies:
1. facebook/esm2_t6_8M_UR50D (MIT, ungated, safetensors) real MPS vs CPU parity on 4 reference proteins
2. DeepChem/ChemBERTa-77M-MTR (MIT, ungated, native RoBERTa, trust_remote_code=False) real MPS vs CPU parity on 5 reference molecules
3. google/cellgemma-e4b (Apache 2.0, ungated) real Stage 2 ExpressionDecoder smoke verification against cached snapshot
"""

from __future__ import annotations

from pathlib import Path

import numpy as np
import pandas as pd
import pytest
import torch

from silicokit_worker.adapter_base import (
    AdapterContext,
    CallbackProgressEmitter,
    ThreadCancelToken,
)
from silicokit_worker.registry import AdapterRegistry

REPO_ROOT = Path(__file__).resolve().parents[3]


def _make_ctx(tmp_path: Path, name: str, backend: str, precision: str = "float32") -> AdapterContext:
    out_dir = tmp_path / name
    out_dir.mkdir(parents=True, exist_ok=True)
    return AdapterContext(
        job_id=f"live_{name}",
        project_root=tmp_path,
        model_dir=None,
        output_dir=out_dir,
        offline_mode=True,
        backend_requested=backend,
        precision=precision,
        seed=42,
        cancel=ThreadCancelToken(),
        progress=CallbackProgressEmitter(),
    )


@pytest.mark.live
def test_live_esm2_mps_and_cpu_parity(tmp_path: Path) -> None:
    registry = AdapterRegistry()
    esm = registry.get_adapter("esm2-t6-8m")
    fasta = REPO_ROOT / "examples" / "esm2-ubiquitin-insulin" / "proteins_reference.fasta"

    res_cpu = esm.run(
        _make_ctx(tmp_path, "esm2_cpu", "pytorch_cpu"),
        "protein_embedding",
        {"pooling": "residue_mean", "compute_projection": "pca"},
        {"fasta_path": str(fasta)},
    )
    assert res_cpu["backend_actual"] == "pytorch_cpu"
    assert res_cpu["summary"]["sequence_count"] == 4
    assert res_cpu["summary"]["embedding_dim"] == 320
    assert res_cpu["summary"]["pca"]["computed"] is True

    cpu_pq = next(a["path"] for a in res_cpu["artifacts"] if a["path"].endswith(".parquet"))
    cpu_df = pd.read_parquet(cpu_pq)
    dim_cols = [f"dim_{i}" for i in range(320)]
    cpu_mat = cpu_df[dim_cols].to_numpy(dtype=np.float32)
    assert cpu_mat.shape == (4, 320)
    assert np.all(np.isfinite(cpu_mat))

    if torch.backends.mps.is_available():
        res_mps = esm.run(
            _make_ctx(tmp_path, "esm2_mps", "pytorch_mps"),
            "protein_embedding",
            {"pooling": "residue_mean", "compute_projection": "pca"},
            {"fasta_path": str(fasta)},
        )
        assert res_mps["backend_actual"] == "pytorch_mps"
        mps_pq = next(a["path"] for a in res_mps["artifacts"] if a["path"].endswith(".parquet"))
        mps_mat = pd.read_parquet(mps_pq)[dim_cols].to_numpy(dtype=np.float32)
        max_diff = float(np.abs(cpu_mat - mps_mat).max())
        assert max_diff < 1e-4, f"ESM-2 MPS vs CPU max_abs_diff={max_diff}"
    esm.unload()


@pytest.mark.live
def test_live_chemberta_mtr_mps_and_cpu_parity(tmp_path: Path) -> None:
    registry = AdapterRegistry()
    cb = registry.get_adapter("chemberta-mtr")
    csv_path = REPO_ROOT / "examples" / "chemberta-molecular-embeddings" / "molecules_chemberta_reference.csv"

    res_cpu = cb.run(
        _make_ctx(tmp_path, "cb_cpu", "pytorch_cpu"),
        "molecular_embedding",
        {"pooling": "mean", "compute_projection": "pca", "include_mtr_head": True},
        {"table_path": str(csv_path)},
    )
    assert res_cpu["backend_actual"] == "pytorch_cpu"
    assert res_cpu["summary"]["molecule_count"] == 5
    assert res_cpu["summary"]["embedding_dim"] == 384
    assert res_cpu["summary"]["all_finite"] is True
    assert res_cpu["summary"]["pca"]["computed"] is True

    cpu_pq = next(a["path"] for a in res_cpu["artifacts"] if a["path"].endswith("chemberta_embeddings.parquet"))
    cpu_df = pd.read_parquet(cpu_pq)
    dim_cols = [f"dim_{i}" for i in range(384)]
    cpu_mat = cpu_df[dim_cols].to_numpy(dtype=np.float32)
    assert cpu_mat.shape == (5, 384)

    if torch.backends.mps.is_available():
        res_mps = cb.run(
            _make_ctx(tmp_path, "cb_mps", "pytorch_mps"),
            "molecular_embedding",
            {"pooling": "mean", "compute_projection": "pca", "include_mtr_head": True},
            {"table_path": str(csv_path)},
        )
        assert res_mps["backend_actual"] == "pytorch_mps"
        mps_pq = next(a["path"] for a in res_mps["artifacts"] if a["path"].endswith("chemberta_embeddings.parquet"))
        mps_mat = pd.read_parquet(mps_pq)[dim_cols].to_numpy(dtype=np.float32)
        max_diff = float(np.abs(cpu_mat - mps_mat).max())
        assert max_diff < 1e-4, f"ChemBERTa-77M-MTR MPS vs CPU max_abs_diff={max_diff}"
    cb.unload()


@pytest.mark.live
def test_live_cellgemma_stage2_smoke_against_cached_snapshot(tmp_path: Path) -> None:
    registry = AdapterRegistry()
    cg = registry.get_adapter("cellgemma-e4b")
    smoke = cg.smoke_test(_make_ctx(tmp_path, "cg_smoke", "pytorch_cpu", "bfloat16"))
    assert smoke["passed"] is True
    assert smoke["decoder_tested"] == "tahoe"
    assert smoke["gene_vocab_size"] > 10000
