"""Delta-first independent perturbation evaluation engine (M07, W2, T06).

Uses established scientific libraries (`scipy.stats`, `scikit-learn`, `numpy`)
with strict normalization-parity guards, replicate-unit pseudoreplication guards,
Benjamini-Hochberg FDR correction, and honest zero-variance / NaN -> inconclusive
semantics (never coercing non-finite correlation to 0.0).
"""

from __future__ import annotations

import json
import math
from pathlib import Path
from typing import Any

import numpy as np
import scipy
import scipy.stats as sp_stats
import sklearn
from sklearn.metrics import mean_absolute_error, mean_squared_error

from silicokit_worker.adapter_base import WorkerError
from silicokit_worker.evaluation.baselines import (
    classify_training_exposure,
    compute_matched_baselines,
)
from silicokit_worker.evaluation.blinded import verify_blinded_commitment
from silicokit_worker.models import MetricSpec, ReplicateUnit, TrainingExposureStatus
from silicokit_worker.telemetry import sha256_file

TOP_K_DEFAULTS = (20, 50, 100)


def safe_pearsonr(x: np.ndarray, y: np.ndarray) -> tuple[float | None, float | None, list[str]]:
    """Compute Pearson r via scipy.stats.pearsonr without silently masking zero-variance/NaN."""
    x_arr = np.asarray(x, dtype=np.float64).ravel()
    y_arr = np.asarray(y, dtype=np.float64).ravel()
    caveats: list[str] = []
    if x_arr.size != y_arr.size or x_arr.size < 2:
        caveats.append("insufficient_denominator: fewer than 2 paired observations")
        return None, None, caveats
    if not (np.all(np.isfinite(x_arr)) and np.all(np.isfinite(y_arr))):
        caveats.append("nonfinite_values: input contains NaN or Inf")
        return None, None, caveats
    if np.ptp(x_arr) == 0.0 or np.ptp(y_arr) == 0.0:
        caveats.append("zero_variance_vector: Pearson correlation undefined for constant vector")
        return None, None, caveats
    res = sp_stats.pearsonr(x_arr, y_arr)
    r_val = float(res.statistic)
    p_val = float(res.pvalue)
    if not math.isfinite(r_val):
        caveats.append("nonfinite_statistic: pearsonr produced non-finite output")
        return None, None, caveats
    return r_val, (p_val if math.isfinite(p_val) else None), caveats


def safe_spearmanr(x: np.ndarray, y: np.ndarray) -> tuple[float | None, float | None, list[str]]:
    """Compute Spearman rho via scipy.stats.spearmanr without masking zero-variance/NaN."""
    x_arr = np.asarray(x, dtype=np.float64).ravel()
    y_arr = np.asarray(y, dtype=np.float64).ravel()
    caveats: list[str] = []
    if x_arr.size != y_arr.size or x_arr.size < 2:
        caveats.append("insufficient_denominator: fewer than 2 paired observations")
        return None, None, caveats
    if not (np.all(np.isfinite(x_arr)) and np.all(np.isfinite(y_arr))):
        caveats.append("nonfinite_values: input contains NaN or Inf")
        return None, None, caveats
    if np.ptp(x_arr) == 0.0 or np.ptp(y_arr) == 0.0:
        caveats.append("zero_variance_vector: Spearman correlation undefined for constant vector")
        return None, None, caveats
    res = sp_stats.spearmanr(x_arr, y_arr)
    rho = float(res.statistic)
    p_val = float(res.pvalue)
    if not math.isfinite(rho):
        caveats.append("nonfinite_statistic: spearmanr produced non-finite output")
        return None, None, caveats
    return rho, (p_val if math.isfinite(p_val) else None), caveats


def _safe_rmse_mae(pred: np.ndarray, obs: np.ndarray) -> tuple[float | None, float | None, list[str]]:
    caveats: list[str] = []
    if pred.size == 0 or obs.size == 0 or pred.size != obs.size:
        caveats.append("insufficient_denominator")
        return None, None, caveats
    if not (np.all(np.isfinite(pred)) and np.all(np.isfinite(obs))):
        caveats.append("nonfinite_values: input contains NaN or Inf")
        return None, None, caveats
    rmse = float(math.sqrt(mean_squared_error(obs, pred)))
    mae = float(mean_absolute_error(obs, pred))
    return rmse, mae, caveats


def _bootstrap_ci_mean(
    values: list[float], *, n_resamples: int = 1000, seed: int = 42, level: float = 0.95
) -> dict[str, Any] | None:
    """Compute non-parametric percentile bootstrap CI only when independent n >= 5."""
    finite_vals = np.array([v for v in values if math.isfinite(v)], dtype=np.float64)
    if finite_vals.size < 5:
        return None
    rng = np.random.default_rng(seed)
    idx = rng.integers(0, finite_vals.size, size=(n_resamples, finite_vals.size))
    means = finite_vals[idx].mean(axis=1)
    alpha = (1.0 - level) / 2.0
    lo, hi = np.quantile(means, [alpha, 1.0 - alpha])
    return {
        "method": f"nonparametric_bootstrap_{n_resamples}",
        "ci_low": round(float(lo), 6),
        "ci_high": round(float(hi), 6),
        "level": level,
    }


def _compute_condition_metrics(
    pred_delta: np.ndarray,
    obs_delta: np.ndarray,
    aligned_genes: list[str],
    *,
    pred_abs: np.ndarray | None = None,
    obs_abs: np.ndarray | None = None,
    pred_cells: np.ndarray | None = None,
    obs_cells: np.ndarray | None = None,
    top_ks: tuple[int, ...] = TOP_K_DEFAULTS,
) -> dict[str, Any]:
    r_all, p_r_all, cav_r = safe_pearsonr(pred_delta, obs_delta)
    rho_all, p_rho_all, cav_rho = safe_spearmanr(pred_delta, obs_delta)
    rmse_all, mae_all, cav_err = _safe_rmse_mae(pred_delta, obs_delta)

    n_genes = len(aligned_genes)
    finite_obs = np.all(np.isfinite(obs_delta)) and np.all(np.isfinite(pred_delta))
    top_k_results: dict[str, Any] = {}
    if finite_obs and n_genes >= 2:
        obs_order = np.argsort(np.abs(obs_delta))[::-1]
        pred_order = np.argsort(np.abs(pred_delta))[::-1]
        for k in top_ks:
            k_eff = min(k, n_genes)
            obs_top_idx = obs_order[:k_eff]
            pred_top_idx = pred_order[:k_eff]
            r_k, _, cav_rk = safe_pearsonr(pred_delta[obs_top_idx], obs_delta[obs_top_idx])
            rho_k, _, cav_rhok = safe_spearmanr(pred_delta[obs_top_idx], obs_delta[obs_top_idx])
            # Directional sign accuracy on observed top-K DEGs (exclude exact zero observed)
            nonzero_mask = obs_delta[obs_top_idx] != 0.0
            if np.any(nonzero_mask):
                dir_acc = float(
                    np.mean(
                        np.sign(pred_delta[obs_top_idx][nonzero_mask])
                        == np.sign(obs_delta[obs_top_idx][nonzero_mask])
                    )
                )
            else:
                dir_acc = None
            obs_set = {aligned_genes[int(i)] for i in obs_top_idx}
            pred_set = {aligned_genes[int(i)] for i in pred_top_idx}
            inter = len(obs_set & pred_set)
            union = len(obs_set | pred_set)
            top_k_results[f"top_{k}"] = {
                "k_effective": k_eff,
                "delta_pearson_r": r_k,
                "delta_spearman_rho": rho_k,
                "direction_accuracy": dir_acc,
                "overlap_fraction": round(inter / max(1, k_eff), 6),
                "jaccard_index": round(inter / max(1, union), 6),
                "caveats": sorted(set(cav_rk + cav_rhok)),
            }

    # Secondary absolute expression metrics (explicitly labeled housekeeping-dominated)
    secondary_abs: dict[str, Any] | None = None
    if pred_abs is not None and obs_abs is not None:
        r_abs, _, cav_abs = safe_pearsonr(pred_abs, obs_abs)
        rmse_abs, _, _ = _safe_rmse_mae(pred_abs, obs_abs)
        secondary_abs = {
            "absolute_pearson_r": r_abs,
            "absolute_rmse": rmse_abs,
            "warning": "secondary_metric: absolute expression correlation is dominated by baseline housekeeping variance; use delta metrics for perturbation accuracy.",
            "caveats": cav_abs,
        }

    # Distributional metrics ONLY for cell-level distributions (suppressed on pseudobulk)
    distributional: dict[str, Any]
    if (
        pred_cells is not None
        and obs_cells is not None
        and pred_cells.ndim == 2
        and obs_cells.ndim == 2
        and pred_cells.shape[0] >= 2
        and obs_cells.shape[0] >= 2
    ):
        e_dists = []
        w_dists = []
        for g in range(min(pred_cells.shape[1], obs_cells.shape[1])):
            pc = pred_cells[:, g]
            oc = obs_cells[:, g]
            if np.all(np.isfinite(pc)) and np.all(np.isfinite(oc)):
                e_dists.append(float(sp_stats.energy_distance(pc, oc)))
                w_dists.append(float(sp_stats.wasserstein_distance(pc, oc)))
        distributional = {
            "available": True,
            "mean_energy_distance": round(float(np.mean(e_dists)), 6) if e_dists else None,
            "mean_wasserstein_1d": round(float(np.mean(w_dists)), 6) if w_dists else None,
            "genes_evaluated": len(e_dists),
        }
    else:
        distributional = {
            "available": False,
            "reason": "suppressed_pseudobulk_only: Energy Distance and 1D Wasserstein require cell-level distributions (>=2 cells per condition).",
        }

    return {
        "denominator_n": n_genes,
        "delta_pearson_r": r_all,
        "delta_pearson_p_raw": p_r_all,
        "delta_spearman_rho": rho_all,
        "delta_spearman_p_raw": p_rho_all,
        "delta_rmse": rmse_all,
        "delta_mae": mae_all,
        "top_k": top_k_results,
        "secondary_absolute": secondary_abs,
        "distributional": distributional,
        "caveats": sorted(set(cav_r + cav_rho + cav_err)),
    }


def _aggregate_condition_suite(
    per_condition: dict[str, dict[str, Any]],
    *,
    prefix: str,
    unit_scale: str,
    split_id: str,
    training_exposure: TrainingExposureStatus,
    normalization_state: str,
    replicate_unit: ReplicateUnit,
    aligned_genes_n: int,
    missing_genes_n: int,
    extra_caveats: list[str],
    suppress_pvalues: bool,
) -> list[MetricSpec]:
    """Build canonical MetricSpec records with explicit denominators, finiteness, and caveats."""
    r_vals = [
        m["delta_pearson_r"]
        for m in per_condition.values()
        if m["delta_pearson_r"] is not None and math.isfinite(m["delta_pearson_r"])
    ]
    rho_vals = [
        m["delta_spearman_rho"]
        for m in per_condition.values()
        if m["delta_spearman_rho"] is not None and math.isfinite(m["delta_spearman_rho"])
    ]
    rmse_vals = [
        m["delta_rmse"]
        for m in per_condition.values()
        if m["delta_rmse"] is not None and math.isfinite(m["delta_rmse"])
    ]
    mae_vals = [
        m["delta_mae"]
        for m in per_condition.values()
        if m["delta_mae"] is not None and math.isfinite(m["delta_mae"])
    ]
    n_conds = len(per_condition)
    missing_r = n_conds - len(r_vals)
    missing_rho = n_conds - len(rho_vals)

    base_caveats = list(extra_caveats)
    if suppress_pvalues:
        base_caveats.append(
            "pseudoreplication_risk: inferential p-values suppressed because replicate_unit is cell_only_pseudoreplicate or independent_n < 3."
        )

    def _make_record(
        key: str,
        name: str,
        vals: list[float],
        missing_n: int,
        unit: str,
        formula: str,
        lib_name: str,
        lib_ver: str,
    ) -> MetricSpec:
        is_fin = len(vals) > 0 and all(math.isfinite(v) for v in vals)
        val_num = round(float(np.mean(vals)), 6) if is_fin else None
        cavs = list(base_caveats)
        if not is_fin:
            cavs.append(
                "nonfinite_or_zero_variance: metric is undefined (zero-variance, NaN, or empty denominator); propagates to inconclusive."
            )
        ci = _bootstrap_ci_mean(vals) if not suppress_pvalues else None
        return MetricSpec(
            metric_key=f"{prefix}/{key}",
            display_name=name,
            value_num=val_num,
            is_finite=is_fin,
            unit=unit,
            formula=formula,
            library_name=lib_name,
            library_version=lib_ver,
            split_id=split_id,
            training_exposure=training_exposure,
            gene_set_label=f"aligned_{aligned_genes_n}_genes",
            normalization_state=normalization_state,
            denominator_n=len(vals),
            missing_n=missing_n + missing_genes_n,
            replicate_unit=replicate_unit,
            uncertainty=ci,  # type: ignore[arg-type]
            caveats=sorted(set(cavs)),
        )

    return [
        _make_record(
            "delta_pearson_r",
            "Mean Per-Condition Delta Pearson r",
            r_vals,
            missing_r,
            "pearson_r",
            "mean_p pearsonr(pred_delta_p, obs_delta_p)",
            "scipy",
            scipy.__version__,
        ),
        _make_record(
            "delta_spearman_rho",
            "Mean Per-Condition Delta Spearman rho",
            rho_vals,
            missing_rho,
            "spearman_rho",
            "mean_p spearmanr(pred_delta_p, obs_delta_p)",
            "scipy",
            scipy.__version__,
        ),
        _make_record(
            "delta_rmse",
            "Mean Per-Condition Delta RMSE",
            rmse_vals,
            n_conds - len(rmse_vals),
            unit_scale,
            "mean_p sqrt(mean((pred_delta_p - obs_delta_p)^2))",
            "scikit-learn",
            sklearn.__version__,
        ),
        _make_record(
            "delta_mae",
            "Mean Per-Condition Delta MAE",
            mae_vals,
            n_conds - len(mae_vals),
            unit_scale,
            "mean_p mean(|pred_delta_p - obs_delta_p|)",
            "scikit-learn",
            sklearn.__version__,
        ),
    ]


def evaluate_perturbation_predictions(
    *,
    pred_genes: list[str],
    pred_deltas: dict[str, list[float] | np.ndarray],
    obs_genes: list[str],
    obs_deltas_eval: dict[str, list[float] | np.ndarray],
    obs_deltas_fit: dict[str, list[float] | np.ndarray] | None = None,
    pred_normalization_state: str = "cp10k_log1p",
    obs_normalization_state: str = "cp10k_log1p",
    split_spec: dict[str, Any] | None = None,
    eval_config: dict[str, Any] | None = None,
    blinded_commit_hash: str | None = None,
    observed_digest_sha256: str | None = None,
    replicate_unit: ReplicateUnit = "condition",
    independent_replicate_count: int | None = None,
    dataset_domain: str | None = None,
    adapter_id: str | None = None,
    declared_training_exposure: TrainingExposureStatus | None = None,
    known_training_overlap: bool = False,
    pred_abs_eval: dict[str, list[float] | np.ndarray] | None = None,
    obs_abs_eval: dict[str, list[float] | np.ndarray] | None = None,
    pred_cells_eval: dict[str, np.ndarray] | None = None,
    obs_cells_eval: dict[str, np.ndarray] | None = None,
    output_dir: Path | None = None,
) -> dict[str, Any]:
    """Run full M07 independent perturbation evaluation with matched baselines & guards."""
    # 1. Normalization parity check (hard block raw vs normalized mismatch!)
    if pred_normalization_state != obs_normalization_state:
        raise WorkerError(
            "COMPATIBILITY_MISMATCH",
            (
                f"Normalization state mismatch: predictions are '{pred_normalization_state}' "
                f"but observed dataset is '{obs_normalization_state}'. "
                "SilicoKit refuses comparing raw counts with normalized expression."
            ),
            recoverable=True,
            remediation="Transform observed data using the matching normalization recipe before evaluating.",
        )
    if pred_normalization_state == "unknown" or obs_normalization_state == "unknown":
        raise WorkerError(
            "COMPATIBILITY_MISMATCH",
            "Cannot evaluate datasets with 'unknown' normalization state.",
            remediation="Verify and record the dataset normalization state in M04 preparation.",
        )

    # 2. Blinded commitment check (if supplied)
    blinded_verification = None
    if blinded_commit_hash is not None:
        if not observed_digest_sha256:
            raise WorkerError(
                "VALIDATION_ERROR",
                "observed_digest_sha256 is required when verifying blinded_commit_hash.",
            )
        blinded_verification = verify_blinded_commitment(
            expected_commitment_sha256=blinded_commit_hash,
            split_spec=split_spec or {},
            eval_config=eval_config or {},
            observed_digest_sha256=observed_digest_sha256,
        )

    # 3. Strict canonical gene alignment
    pred_gene_map = {str(g).strip().upper(): idx for idx, g in enumerate(pred_genes)}
    obs_gene_map = {str(g).strip().upper(): idx for idx, g in enumerate(obs_genes)}
    aligned_genes = sorted(set(pred_gene_map) & set(obs_gene_map))
    if not aligned_genes:
        raise WorkerError(
            "COMPATIBILITY_MISMATCH",
            "Zero overlapping genes between predicted and observed datasets.",
            remediation="Map feature identifiers to matching HGNC symbols in M04 before evaluating.",
        )
    pred_idx = [pred_gene_map[g] for g in aligned_genes]
    obs_idx = [obs_gene_map[g] for g in aligned_genes]
    missing_pred_genes = len(obs_gene_map) - len(aligned_genes)
    missing_obs_genes = len(pred_gene_map) - len(aligned_genes)

    # 4. Matched conditions
    eval_conditions = sorted(set(pred_deltas.keys()) & set(obs_deltas_eval.keys()))
    if not eval_conditions:
        raise WorkerError(
            "COMPATIBILITY_MISMATCH",
            "Zero overlapping perturbation conditions between predictions and eval_split observations.",
        )

    # 5. Replicate-unit pseudoreplication guard
    indep_n = (
        independent_replicate_count
        if independent_replicate_count is not None
        else len(eval_conditions)
    )
    suppress_pvalues = (replicate_unit == "cell_only_pseudoreplicate") or (indep_n < 3)

    # 6. Training exposure classification
    exposure_status, exposure_caveats = classify_training_exposure(
        dataset_domain=dataset_domain,
        adapter_id=adapter_id,
        declared_exposure=declared_training_exposure,
        known_overlap=known_training_overlap,
    )

    # 7. Matched simple baselines strictly from fit_split (with leakage audit!)
    fit_aligned: dict[str, np.ndarray] = {}
    for cond, vec in (obs_deltas_fit or {}).items():
        arr = np.asarray(vec, dtype=np.float64).ravel()
        fit_aligned[cond] = arr[obs_idx]

    baselines_bundle = compute_matched_baselines(
        fit_aligned,
        eval_conditions,
        len(aligned_genes),
        strict_leakage=True,
    )

    # 8. Evaluate model + both baselines on identical gene intersection & eval_split
    per_condition_model: dict[str, dict[str, Any]] = {}
    per_condition_zero: dict[str, dict[str, Any]] = {}
    per_condition_mean: dict[str, dict[str, Any]] = {}

    for cond in eval_conditions:
        p_vec = np.asarray(pred_deltas[cond], dtype=np.float64).ravel()[pred_idx]
        o_vec = np.asarray(obs_deltas_eval[cond], dtype=np.float64).ravel()[obs_idx]
        p_abs = (
            np.asarray(pred_abs_eval[cond], dtype=np.float64).ravel()[pred_idx]
            if (pred_abs_eval and cond in pred_abs_eval)
            else None
        )
        o_abs = (
            np.asarray(obs_abs_eval[cond], dtype=np.float64).ravel()[obs_idx]
            if (obs_abs_eval and cond in obs_abs_eval)
            else None
        )
        p_cells = (
            np.asarray(pred_cells_eval[cond], dtype=np.float64)[:, pred_idx]
            if (pred_cells_eval and cond in pred_cells_eval)
            else None
        )
        o_cells = (
            np.asarray(obs_cells_eval[cond], dtype=np.float64)[:, obs_idx]
            if (obs_cells_eval and cond in obs_cells_eval)
            else None
        )
        per_condition_model[cond] = _compute_condition_metrics(
            p_vec,
            o_vec,
            aligned_genes,
            pred_abs=p_abs,
            obs_abs=o_abs,
            pred_cells=p_cells,
            obs_cells=o_cells,
        )
        per_condition_zero[cond] = _compute_condition_metrics(
            baselines_bundle["zero_change"][cond], o_vec, aligned_genes
        )
        per_condition_mean[cond] = _compute_condition_metrics(
            baselines_bundle["mean_observed_delta"][cond], o_vec, aligned_genes
        )

    # Apply Benjamini-Hochberg FDR across conditions only when inferential p-values are valid
    if not suppress_pvalues:
        valid_p_conds = [
            (c, per_condition_model[c]["delta_pearson_p_raw"])
            for c in eval_conditions
            if per_condition_model[c]["delta_pearson_p_raw"] is not None
        ]
        if valid_p_conds:
            raw_ps = np.array([p for _, p in valid_p_conds], dtype=np.float64)
            fdr_ps = sp_stats.false_discovery_control(raw_ps, method="bh")
            for (c, _), adj_p in zip(valid_p_conds, fdr_ps.tolist()):
                per_condition_model[c]["delta_pearson_p_fdr_bh"] = float(adj_p)
    else:
        for c in eval_conditions:
            per_condition_model[c]["delta_pearson_p_raw"] = None
            per_condition_model[c]["delta_spearman_p_raw"] = None
            per_condition_model[c]["p_values_suppressed"] = True

    split_id = str((split_spec or {}).get("split_id", "heldout-v1"))
    unit_scale = (
        "log1p_delta" if pred_normalization_state == "cp10k_log1p" else pred_normalization_state
    )

    model_metrics = _aggregate_condition_suite(
        per_condition_model,
        prefix="metrics",
        unit_scale=unit_scale,
        split_id=split_id,
        training_exposure=exposure_status,
        normalization_state=pred_normalization_state,
        replicate_unit=replicate_unit,
        aligned_genes_n=len(aligned_genes),
        missing_genes_n=missing_pred_genes + missing_obs_genes,
        extra_caveats=exposure_caveats,
        suppress_pvalues=suppress_pvalues,
    )
    zero_metrics = _aggregate_condition_suite(
        per_condition_zero,
        prefix="baselines/zero_change",
        unit_scale=unit_scale,
        split_id=split_id,
        training_exposure=exposure_status,
        normalization_state=pred_normalization_state,
        replicate_unit=replicate_unit,
        aligned_genes_n=len(aligned_genes),
        missing_genes_n=missing_pred_genes + missing_obs_genes,
        extra_caveats=exposure_caveats,
        suppress_pvalues=suppress_pvalues,
    )
    mean_metrics = _aggregate_condition_suite(
        per_condition_mean,
        prefix="baselines/mean_observed_delta",
        unit_scale=unit_scale,
        split_id=split_id,
        training_exposure=exposure_status,
        normalization_state=pred_normalization_state,
        replicate_unit=replicate_unit,
        aligned_genes_n=len(aligned_genes),
        missing_genes_n=missing_pred_genes + missing_obs_genes,
        extra_caveats=exposure_caveats,
        suppress_pvalues=suppress_pvalues,
    )

    caveats = list(exposure_caveats)
    if suppress_pvalues:
        caveats.append(
            "pseudoreplication_risk: cell-level observations are not independent biological replicates; inferential p-values suppressed."
        )
    if missing_pred_genes > 0 or missing_obs_genes > 0:
        caveats.append(
            f"partial_gene_overlap: evaluated on {len(aligned_genes)} aligned genes "
            f"(missing {missing_pred_genes} observed genes from predictions, {missing_obs_genes} predicted genes from observations)."
        )
    caveats.append(
        "research_only: computational benchmark performance does not establish clinical validity or therapeutic efficacy."
    )

    artifacts: list[dict[str, Any]] = []
    if output_dir is not None:
        output_dir.mkdir(parents=True, exist_ok=True)
        eval_table_path = output_dir / "evaluation_summary.json"
        eval_payload = {
            "split_id": split_id,
            "aligned_gene_count": len(aligned_genes),
            "eval_conditions": eval_conditions,
            "normalization_state": pred_normalization_state,
            "training_exposure_status": exposure_status,
            "replicate_unit": replicate_unit,
            "p_values_suppressed": suppress_pvalues,
            "per_condition_model": per_condition_model,
            "per_condition_zero_baseline": per_condition_zero,
            "per_condition_mean_baseline": per_condition_mean,
        }
        eval_table_path.write_text(json.dumps(eval_payload, indent=2) + "\n", encoding="utf-8")
        artifacts.append(
            {
                "kind": "evaluation_table",
                "media_type": "application/json",
                "data_origin": "computed",
                "path": str(eval_table_path),
                "sha256": sha256_file(eval_table_path),
                "byte_size": eval_table_path.stat().st_size,
                "metadata": {
                    "aligned_gene_count": len(aligned_genes),
                    "condition_count": len(eval_conditions),
                },
            }
        )

    return {
        "split_id": split_id,
        "aligned_gene_count": len(aligned_genes),
        "missing_pred_gene_count": missing_pred_genes,
        "missing_obs_gene_count": missing_obs_genes,
        "eval_condition_count": len(eval_conditions),
        "normalization_state": pred_normalization_state,
        "training_exposure_status": exposure_status,
        "replicate_unit": replicate_unit,
        "p_values_suppressed": suppress_pvalues,
        "blinded_verification": blinded_verification,
        "leakage_checks": baselines_bundle["leakage_audit"],
        "metrics": [m.model_dump(mode="json") for m in model_metrics],
        "baseline_metrics": [
            *(m.model_dump(mode="json") for m in zero_metrics),
            *(m.model_dump(mode="json") for m in mean_metrics),
        ],
        "per_condition": {
            "model": per_condition_model,
            "zero_change_baseline": per_condition_zero,
            "mean_observed_delta_baseline": per_condition_mean,
        },
        "caveats": sorted(set(caveats)),
        "artifacts": artifacts,
    }
