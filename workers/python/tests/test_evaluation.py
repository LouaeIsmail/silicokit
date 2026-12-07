"""T06 & T07 tests: Independent delta-first perturbation evaluation, scipy/sklearn parity,
normalization-parity guard, matched simple baselines, leakage audit, blinded commitment,
replicate-unit pseudoreplication guard, zero-variance/NaN inconclusive handling, and Assertion AST."""

from __future__ import annotations

import json
import math
from pathlib import Path

import numpy as np
import pytest
import scipy.stats as sp_stats
from sklearn.metrics import mean_absolute_error, mean_squared_error

from silicokit_worker.adapter_base import WorkerError
from silicokit_worker.evaluation import (
    create_blinded_commitment,
    evaluate_assertion_ast,
    evaluate_perturbation_predictions,
    verify_blinded_commitment,
)
from silicokit_worker.telemetry import sha256_file

REPO_ROOT = Path(__file__).resolve().parents[3]
SYN_EVAL = REPO_ROOT / "fixtures" / "synthetic" / "synthetic_perturbation_eval.json"


def test_delta_metrics_parity_against_scipy_and_sklearn(tmp_path: Path) -> None:
    payload = json.loads(SYN_EVAL.read_text(encoding="utf-8"))
    split_spec = {"split_id": "heldout-v1", "fit": sorted(payload["fit_deltas"]), "eval": sorted(payload["eval_deltas"])}
    eval_config = {"metrics": ["delta_pearson_r", "delta_spearman_rho", "delta_rmse", "delta_mae"]}
    obs_sha = sha256_file(SYN_EVAL)

    # 1. Create blinded commitment before unblinding
    commitment = create_blinded_commitment(split_spec, eval_config, SYN_EVAL)
    assert len(commitment.commitment_sha256) == 64

    # 2. Evaluate with verified commitment
    res = evaluate_perturbation_predictions(
        pred_genes=payload["genes"],
        pred_deltas=payload["pred_deltas"],
        obs_genes=payload["genes"],
        obs_deltas_eval=payload["eval_deltas"],
        obs_deltas_fit=payload["fit_deltas"],
        pred_normalization_state="cp10k_log1p",
        obs_normalization_state="cp10k_log1p",
        split_spec=split_spec,
        eval_config=eval_config,
        blinded_commit_hash=commitment.commitment_sha256,
        observed_digest_sha256=obs_sha,
        replicate_unit="condition",
        dataset_domain="tahoe",
        adapter_id="cellgemma-e4b",
        output_dir=tmp_path,
    )

    assert res["blinded_verification"]["verified"] is True
    assert res["leakage_checks"]["passed"] is True
    assert res["training_exposure_status"] == "domain_overlap_possible"
    assert res["p_values_suppressed"] is False

    # Independent scipy/sklearn exact parity check across all 5 heldout conditions
    expected_rs, expected_rhos, expected_rmses, expected_maes = [], [], [], []
    gene_order = sorted(payload["genes"])
    idx = [payload["genes"].index(g) for g in gene_order]
    for cond in sorted(payload["eval_deltas"]):
        p = np.array(payload["pred_deltas"][cond])[idx]
        o = np.array(payload["eval_deltas"][cond])[idx]
        expected_rs.append(float(sp_stats.pearsonr(p, o).statistic))
        expected_rhos.append(float(sp_stats.spearmanr(p, o).statistic))
        expected_rmses.append(float(math.sqrt(mean_squared_error(o, p))))
        expected_maes.append(float(mean_absolute_error(o, p)))

    by_key = {m["metric_key"]: m for m in res["metrics"]}
    assert by_key["metrics/delta_pearson_r"]["value_num"] == pytest.approx(np.mean(expected_rs), abs=1e-5)
    assert by_key["metrics/delta_spearman_rho"]["value_num"] == pytest.approx(np.mean(expected_rhos), abs=1e-5)
    assert by_key["metrics/delta_rmse"]["value_num"] == pytest.approx(np.mean(expected_rmses), abs=1e-5)
    assert by_key["metrics/delta_mae"]["value_num"] == pytest.approx(np.mean(expected_maes), abs=1e-5)
    # 5 independent conditions -> bootstrap CI computed
    assert by_key["metrics/delta_pearson_r"]["uncertainty"] is not None

    # Zero-change baseline has zero variance -> Pearson r is undefined (is_finite=False, NEVER 0.0!)
    base_by_key = {m["metric_key"]: m for m in res["baseline_metrics"]}
    assert base_by_key["baselines/zero_change/delta_pearson_r"]["is_finite"] is False
    assert base_by_key["baselines/zero_change/delta_pearson_r"]["value_num"] is None
    assert base_by_key["baselines/mean_observed_delta/delta_pearson_r"]["is_finite"] is True

    # Assertion AST beats mean baseline -> criterion_met with non-proof caveat
    all_metrics = res["metrics"] + res["baseline_metrics"]
    ast = {
        "op": "difference_gte",
        "left": {"kind": "metric_ref", "ref": "metrics/delta_pearson_r"},
        "right": {"kind": "baseline_ref", "ref": "baselines/mean_observed_delta/delta_pearson_r"},
        "threshold": 0.05,
    }
    eval_ast = evaluate_assertion_ast(ast, all_metrics, scope={"evaluation_split": "heldout-v1", "min_denominator_n": 3})
    assert eval_ast["status"] == "criterion_met"
    assert any("not statistical proof" in c.lower() for c in eval_ast["caveats"])

    # Threshold-only update -> criterion_not_met without re-running model
    ast_strict = {**ast, "threshold": 5.0}
    eval_strict = evaluate_assertion_ast(ast_strict, all_metrics, scope={"evaluation_split": "heldout-v1"})
    assert eval_strict["status"] == "criterion_not_met"

    # Referencing non-finite zero-change Pearson -> inconclusive!
    ast_inconc = {
        "op": "gte",
        "left": {"kind": "baseline_ref", "ref": "baselines/zero_change/delta_pearson_r"},
        "right": {"kind": "constant", "value": 0.0},
    }
    eval_inconc = evaluate_assertion_ast(ast_inconc, all_metrics)
    assert eval_inconc["status"] == "inconclusive"


def test_normalization_mismatch_and_leakage_and_tampered_commitment_blocked() -> None:
    payload = json.loads(SYN_EVAL.read_text(encoding="utf-8"))

    # 1. Raw counts vs cp10k_log1p rejected
    with pytest.raises(WorkerError) as exc_norm:
        evaluate_perturbation_predictions(
            pred_genes=payload["genes"],
            pred_deltas=payload["pred_deltas"],
            obs_genes=payload["genes"],
            obs_deltas_eval=payload["eval_deltas"],
            obs_deltas_fit=payload["fit_deltas"],
            pred_normalization_state="cp10k_log1p",
            obs_normalization_state="raw_counts",
        )
    assert exc_norm.value.code == "COMPATIBILITY_MISMATCH"

    # 2. Split leakage (overlapping perturbation ID between fit and eval) rejected
    leaked_fit = {**payload["fit_deltas"], "EVAL_P1": payload["eval_deltas"]["EVAL_P1"]}
    with pytest.raises(WorkerError) as exc_leak:
        evaluate_perturbation_predictions(
            pred_genes=payload["genes"],
            pred_deltas=payload["pred_deltas"],
            obs_genes=payload["genes"],
            obs_deltas_eval=payload["eval_deltas"],
            obs_deltas_fit=leaked_fit,
        )
    assert exc_leak.value.code == "PREFLIGHT_BLOCKED"

    # 3. Tampered blinded commitment rejected
    commitment = create_blinded_commitment({"split_id": "v1"}, {"k": 20}, SYN_EVAL)
    with pytest.raises(WorkerError) as exc_blind:
        verify_blinded_commitment(
            commitment.commitment_sha256,
            {"split_id": "v1_TAMPERED"},
            {"k": 20},
            commitment.observed_digest_sha256,
        )
    assert exc_blind.value.code == "CHECKSUM_MISMATCH"


def test_pseudoreplication_guard_and_nan_handling_and_unsafe_ast() -> None:
    genes = ["G1", "G2", "G3", "G4"]
    res = evaluate_perturbation_predictions(
        pred_genes=genes,
        pred_deltas={"P1": [1.0, 2.0, 3.0, 4.0], "P2": [1.0, float("nan"), 2.0, 3.0]},
        obs_genes=genes,
        obs_deltas_eval={"P1": [1.1, 1.9, 3.2, 3.8], "P2": [0.5, 1.0, 1.5, 2.0]},
        obs_deltas_fit={"F1": [0.2, -0.1, 0.3, -0.2]},
        replicate_unit="cell_only_pseudoreplicate",
    )
    assert res["p_values_suppressed"] is True
    assert any("pseudoreplication_risk" in c for c in res["caveats"])
    assert res["per_condition"]["model"]["P1"]["delta_pearson_p_raw"] is None
    assert res["per_condition"]["model"]["P2"]["delta_pearson_r"] is None
    assert res["per_condition"]["model"]["P1"]["distributional"]["available"] is False

    # Arbitrary/unsafe operator rejected cleanly (no eval)
    bad_ast = evaluate_assertion_ast({"op": "__import__('os').system('id')"}, res["metrics"])
    assert bad_ast["status"] == "error"
