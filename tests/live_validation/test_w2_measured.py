"""W2 Live Independent Measured-Data Validation Suite (M04, M07, M08, W2, T06).

Uses a real, openly-licensed (CC-BY-4.0) measured human K562 CRISPRi Perturb-seq
dataset from official scPerturb Zenodo (DOI 10.5281/zenodo.13350497):
  AdamsonWeissman2016_GSM2406675_10X001.h5ad (GEO GSM2406675, Adamson et al. Cell 2016,
  DOI 10.1016/j.cell.2016.11.048, 5,768 cells x 35,635 genes, sparse CSC raw counts).

Pipeline verified end-to-end:
1. M04 backed sparse validation without densifying (205M elements > 50M dense guard)
2. M04 immutable raw original -> derived sparse CP10K+log1p preparation with lineage
3. Normalization-parity guard rejects raw_counts vs cp10k_log1p comparison
4. Predeclared disjoint fit_split (4 perts) / eval_split (3 perts) committed via
   BlindedCommitment SHA-256 BEFORE unblinding
5. Real CellGemma E4B two-stage inference (k562 decoder, PyTorch MPS bfloat16) on
   real measured Adamson K562 non-targeting control profile for all 3 held-out perturbations
6. M07 delta-first evaluation vs matched fit_split-only baselines (zero_change &
   mean_observed_delta), leakage audit, honest training_exposure_status classification,
   replicate-unit guard, M08 Assertion AST evaluation, and M05 CSV/MD/SVG exports.

Records exact honest empirical metrics (whether positive or negative) to
tests/live_validation/w2_measured_results.json.
"""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import anndata as ad
import numpy as np
import pandas as pd
import pytest
from huggingface_hub import snapshot_download

from silicokit_worker.adapter_base import (
    AdapterContext,
    CallbackProgressEmitter,
    ThreadCancelToken,
    WorkerError,
)
from silicokit_worker.data.importers import validate_and_profile_dataset
from silicokit_worker.data.preparation import export_artifact, prepare_dataset
from silicokit_worker.evaluation.assertions import evaluate_assertion_ast
from silicokit_worker.evaluation.blinded import create_blinded_commitment
from silicokit_worker.evaluation.metrics import evaluate_perturbation_predictions
from silicokit_worker.registry import AdapterRegistry
from silicokit_worker.telemetry import sha256_file

MEASURED_H5AD = (
    Path.home()
    / ".cache"
    / "silicokit"
    / "datasets"
    / "AdamsonWeissman2016_GSM2406675_10X001.h5ad"
)
RESULTS_OUT = Path(__file__).resolve().parent / "w2_measured_results.json"

CONTROL_LABEL = "62(mod)_pBA581"
FIT_PERT_MAP = {
    "BHLHE40": "BHLHE40_pDS258",
    "CREB1": "CREB1_pDS269",
    "EP300": "EP300_pDS268",
    "SNAI1": "SNAI1_pDS266",
}
EVAL_PERT_MAP = {
    "DDIT3": "DDIT3_pDS263",
    "SPI1": "SPI1_pDS255",
    "ZNF326": "ZNF326_pDS262",
}


def test_w2_real_measured_k562_blinded_validation(tmp_path: Path) -> None:
    if not MEASURED_H5AD.is_file():
        pytest.skip(f"Real measured dataset not cached at {MEASURED_H5AD}")

    # ------------------------------------------------------------------
    # 1. M04 Sparse Backed Validation (never densifying 5,768 x 35,635 = 205M elements)
    # ------------------------------------------------------------------
    raw_sha = sha256_file(MEASURED_H5AD)
    raw_profile = validate_and_profile_dataset(MEASURED_H5AD)
    assert raw_profile["valid"] is True
    assert raw_profile["is_sparse"] is True
    assert raw_profile["row_count"] == 5768
    assert raw_profile["col_count"] == 35635
    assert raw_profile["normalization_state"] == "raw_counts"
    assert any(d["rule_id"] == "M04-SPARSE-GUARD-ACTIVE" for d in raw_profile["diagnostics"])

    # ------------------------------------------------------------------
    # 2. M04 Immutable Preparation (CP10K + log1p preserving sparsity)
    # ------------------------------------------------------------------
    derived_h5 = tmp_path / "adamson2016_cp10k_log1p.h5ad"
    prep_res = prepare_dataset(
        MEASURED_H5AD,
        derived_h5,
        steps=[
            {"op": "normalize_total", "params": {"target_sum": 1e4}},
            {"op": "log1p", "params": {}},
        ],
    )
    assert sha256_file(MEASURED_H5AD) == raw_sha  # Original untouched
    assert prep_res["is_sparse"] is True
    assert prep_res["normalization_state"] == "cp10k_log1p"

    # ------------------------------------------------------------------
    # 3. Compute real measured pseudobulk control & perturbation deltas
    # ------------------------------------------------------------------
    adata = ad.read_h5ad(derived_h5)
    adata.var_names_make_unique()
    obs_genes = [str(g).upper() for g in adata.var_names]
    pert_series = adata.obs["perturbation"].astype(str)

    def _mean_expr(label: str) -> tuple[np.ndarray, int]:
        mask = (pert_series == label).to_numpy()
        sub = adata.X[mask]
        mean_vec = np.asarray(sub.mean(axis=0)).ravel().astype(np.float64)
        return mean_vec, int(mask.sum())

    ctrl_mean, ctrl_n_cells = _mean_expr(CONTROL_LABEL)
    assert ctrl_n_cells == 1769

    obs_deltas_fit: dict[str, np.ndarray] = {}
    fit_cell_counts: dict[str, int] = {}
    for gene_sym, raw_label in FIT_PERT_MAP.items():
        m_vec, n_c = _mean_expr(raw_label)
        obs_deltas_fit[gene_sym] = m_vec - ctrl_mean
        fit_cell_counts[gene_sym] = n_c

    obs_deltas_eval: dict[str, np.ndarray] = {}
    obs_abs_eval: dict[str, np.ndarray] = {}
    eval_cell_counts: dict[str, int] = {}
    for gene_sym, raw_label in EVAL_PERT_MAP.items():
        m_vec, n_c = _mean_expr(raw_label)
        obs_deltas_eval[gene_sym] = m_vec - ctrl_mean
        obs_abs_eval[gene_sym] = m_vec
        eval_cell_counts[gene_sym] = n_c

    # ------------------------------------------------------------------
    # 4. Predeclare Blinded Commitment BEFORE running predictions / unblinding
    # ------------------------------------------------------------------
    split_spec = {
        "split_id": "adamson2016-k562-heldout-v1",
        "dataset_accession": "GSM2406675",
        "control_label": CONTROL_LABEL,
        "fit_perturbations": sorted(FIT_PERT_MAP.keys()),
        "eval_perturbations": sorted(EVAL_PERT_MAP.keys()),
    }
    eval_config = {
        "normalization_state": "cp10k_log1p",
        "metrics": ["delta_pearson_r", "delta_spearman_rho", "delta_rmse", "delta_mae"],
        "baselines": ["zero_change", "mean_observed_delta"],
        "replicate_unit": "condition",
    }
    obs_eval_bundle_path = tmp_path / "blinded_observed_eval.json"
    obs_eval_bundle_path.write_text(
        json.dumps(
            {
                "genes": obs_genes,
                "eval_deltas": {k: v.tolist() for k, v in obs_deltas_eval.items()},
                "fit_deltas": {k: v.tolist() for k, v in obs_deltas_fit.items()},
            }
        ),
        encoding="utf-8",
    )
    commitment = create_blinded_commitment(split_spec, eval_config, obs_eval_bundle_path)
    obs_eval_sha = sha256_file(obs_eval_bundle_path)

    # ------------------------------------------------------------------
    # 5. Run REAL CellGemma E4B (k562 decoder, PyTorch MPS bf16) on Adamson K562 control
    # ------------------------------------------------------------------
    cg_snap = Path(
        snapshot_download(
            "google/cellgemma-e4b",
            revision="6212145e0131d3744171739ea5232afc6aaa7c76",
            local_files_only=True,
        )
    )
    k562_mean_deltas = json.loads(
        (cg_snap / "decoders/k562/mean_delta_global.json").read_text(encoding="utf-8")
    )
    k562_genes = [g.upper() for g in k562_mean_deltas.keys()]
    obs_gene_to_idx = {g: i for i, g in enumerate(obs_genes)}
    # Align Adamson real measured control vector into k562 decoder vocabulary
    aligned_ctrl = np.zeros(len(k562_genes), dtype=np.float32)
    matched_count = 0
    for i, g in enumerate(k562_genes):
        if g in obs_gene_to_idx:
            aligned_ctrl[i] = float(ctrl_mean[obs_gene_to_idx[g]])
            matched_count += 1
    assert matched_count > 16000

    registry = AdapterRegistry()
    cg = registry.get_adapter("cellgemma-e4b")
    pred_deltas: dict[str, np.ndarray] = {}
    pred_abs: dict[str, np.ndarray] = {}
    per_pert_run_meta: dict[str, Any] = {}

    try:
        for target_gene in sorted(EVAL_PERT_MAP.keys()):
            out_dir = tmp_path / f"pred_{target_gene}"
            out_dir.mkdir(parents=True, exist_ok=True)
            ctx = AdapterContext(
                job_id=f"w2_cg_{target_gene}",
                project_root=tmp_path,
                model_dir=cg_snap,
                output_dir=out_dir,
                offline_mode=True,
                backend_requested="pytorch_mps",
                precision="bfloat16",
                seed=42,
                cancel=ThreadCancelToken(),
                progress=CallbackProgressEmitter(),
            )
            run_res = cg.run(
                ctx,
                "perturbation_prediction",
                {
                    "decoder_id": "k562",
                    "perturbation_type": "genetic_knockdown",
                    "target_gene": target_gene,
                    "max_new_tokens": 128,
                    "do_sample": False,
                },
                {
                    "control_genes": k562_genes,
                    "control_expression": aligned_ctrl.tolist(),
                },
            )
            s2_pq = next(a["path"] for a in run_res["artifacts"] if a["kind"] == "continuous_expression")
            s2_df = pd.read_parquet(s2_pq)
            pred_deltas[target_gene] = s2_df["predicted_lfc"].to_numpy(dtype=np.float64)
            pred_abs[target_gene] = s2_df["predicted_expression"].to_numpy(dtype=np.float64)
            per_pert_run_meta[target_gene] = {
                "backend_actual": run_res["backend_actual"],
                "summary": run_res["summary"],
            }
    finally:
        cg.unload()

    # ------------------------------------------------------------------
    # 6. Verify normalization-parity guard blocks raw vs normalized comparison
    # ------------------------------------------------------------------
    with pytest.raises(WorkerError) as exc_norm:
        evaluate_perturbation_predictions(
            pred_genes=k562_genes,
            pred_deltas=pred_deltas,
            obs_genes=obs_genes,
            obs_deltas_eval=obs_deltas_eval,
            obs_deltas_fit=obs_deltas_fit,
            pred_normalization_state="cp10k_log1p",
            obs_normalization_state="raw_counts",
        )
    assert exc_norm.value.code == "COMPATIBILITY_MISMATCH"

    # ------------------------------------------------------------------
    # 7. Unblind & Evaluate with M07 Engine + Matched Baselines + M08 Assertions
    # ------------------------------------------------------------------
    eval_out_dir = tmp_path / "w2_eval_outputs"
    eval_res = evaluate_perturbation_predictions(
        pred_genes=k562_genes,
        pred_deltas=pred_deltas,
        obs_genes=obs_genes,
        obs_deltas_eval=obs_deltas_eval,
        obs_deltas_fit=obs_deltas_fit,
        pred_normalization_state="cp10k_log1p",
        obs_normalization_state="cp10k_log1p",
        split_spec=split_spec,
        eval_config=eval_config,
        blinded_commit_hash=commitment.commitment_sha256,
        observed_digest_sha256=obs_eval_sha,
        replicate_unit="condition",
        independent_replicate_count=len(EVAL_PERT_MAP),
        dataset_domain="k562_adamson2016",
        adapter_id="cellgemma-e4b",
        pred_abs_eval=pred_abs,
        obs_abs_eval=obs_abs_eval,
        output_dir=eval_out_dir,
    )
    assert eval_res["blinded_verification"]["verified"] is True
    assert eval_res["leakage_checks"]["passed"] is True
    assert eval_res["training_exposure_status"] == "domain_overlap_possible"
    assert eval_res["aligned_gene_count"] == matched_count

    all_metrics = eval_res["metrics"] + eval_res["baseline_metrics"]
    ast_beats_mean = {
        "op": "difference_gte",
        "left": {"kind": "metric_ref", "ref": "metrics/delta_pearson_r"},
        "right": {"kind": "baseline_ref", "ref": "baselines/mean_observed_delta/delta_pearson_r"},
        "threshold": 0.05,
    }
    ast_finite = {
        "op": "is_finite",
        "value": {"kind": "metric_ref", "ref": "metrics/delta_pearson_r"},
    }
    assert_beats = evaluate_assertion_ast(
        ast_beats_mean, all_metrics, scope={"evaluation_split": "adamson2016-k562-heldout-v1", "min_denominator_n": 3}
    )
    assert_finite = evaluate_assertion_ast(
        ast_finite, all_metrics, scope={"evaluation_split": "adamson2016-k562-heldout-v1"}
    )
    assert assert_finite["status"] == "criterion_met"
    assert assert_beats["status"] in {"criterion_met", "criterion_not_met"}

    # Export per-condition comparison table + scatter SVG
    rows = []
    for cond in sorted(EVAL_PERT_MAP.keys()):
        m = eval_res["per_condition"]["model"][cond]
        b_mean = eval_res["per_condition"]["mean_observed_delta_baseline"][cond]
        b_zero = eval_res["per_condition"]["zero_change_baseline"][cond]
        rows.append(
            {
                "perturbation": cond,
                "eval_cells": eval_cell_counts[cond],
                "model_delta_pearson_r": m["delta_pearson_r"],
                "mean_baseline_delta_pearson_r": b_mean["delta_pearson_r"],
                "model_delta_rmse": m["delta_rmse"],
                "zero_baseline_delta_rmse": b_zero["delta_rmse"],
                "mean_baseline_delta_rmse": b_mean["delta_rmse"],
                "top50_deg_direction_acc": m["top_k"]["top_50"]["direction_accuracy"],
                "top50_deg_pearson_r": m["top_k"]["top_50"]["delta_pearson_r"],
                "secondary_abs_pearson_r": m["secondary_absolute"]["absolute_pearson_r"],
            }
        )
    table_csv = eval_out_dir / "w2_per_condition_comparison.csv"
    pd.DataFrame(rows).to_csv(table_csv, index=False)
    md_exp = export_artifact([str(table_csv)], "markdown", eval_out_dir / "w2_methods_table.md")
    svg_exp = export_artifact(
        [str(table_csv)],
        "svg",
        eval_out_dir / "w2_model_vs_baseline.svg",
        options={
            "x_col": "mean_baseline_delta_pearson_r",
            "y_col": "model_delta_pearson_r",
            "title": "Adamson 2016 K562 Held-out Delta Pearson r: CellGemma vs Mean Baseline",
            "x_label": "Mean-Observed-Delta Baseline Pearson r",
            "y_label": "CellGemma E4B (k562) Delta Pearson r",
        },
    )
    assert md_exp["byte_size"] > 100 and svg_exp["byte_size"] > 100

    # Persist exact empirical evidence JSON
    RESULTS_OUT.write_text(
        json.dumps(
            {
                "dataset": {
                    "name": "AdamsonWeissman2016_GSM2406675_10X001.h5ad",
                    "source": "scPerturb Zenodo (DOI 10.5281/zenodo.13350497)",
                    "geo_accession": "GSM2406675",
                    "citation_doi": "10.1016/j.cell.2016.11.048",
                    "license": "CC-BY-4.0",
                    "byte_size": MEASURED_H5AD.stat().st_size,
                    "sha256": raw_sha,
                    "n_cells": 5768,
                    "n_genes": 35635,
                    "control_label": CONTROL_LABEL,
                    "control_cells": ctrl_n_cells,
                    "fit_cell_counts": fit_cell_counts,
                    "eval_cell_counts": eval_cell_counts,
                },
                "blinded_commitment": commitment.to_dict(),
                "aligned_gene_count": matched_count,
                "k562_decoder_vocab_size": len(k562_genes),
                "cellgemma_runs": per_pert_run_meta,
                "evaluation_summary": {
                    "training_exposure_status": eval_res["training_exposure_status"],
                    "leakage_checks": eval_res["leakage_checks"],
                    "p_values_suppressed": eval_res["p_values_suppressed"],
                    "metrics": eval_res["metrics"],
                    "baseline_metrics": eval_res["baseline_metrics"],
                    "per_condition_table": rows,
                    "caveats": eval_res["caveats"],
                },
                "assertions": {
                    "finiteness_check": assert_finite,
                    "beats_mean_delta_baseline_by_0_05": assert_beats,
                },
                "exports": {
                    "markdown_sha256": md_exp["sha256"],
                    "svg_sha256": svg_exp["sha256"],
                },
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
