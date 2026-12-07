"""Matched simple baselines and automated leakage / training-exposure auditing (M07, W2, T06)."""

from __future__ import annotations

from typing import Any

import numpy as np

from silicokit_worker.adapter_base import WorkerError
from silicokit_worker.models import TrainingExposureStatus

# Exact 13 pretrained decoder domains verified in google/cellgemma-e4b
CELLGEMMA_PRETRAINED_DOMAINS: frozenset[str] = frozenset(
    {
        "dong",
        "emeraldbay",
        "hepg2",
        "jurkat",
        "k562",
        "l1000",
        "norman",
        "parse",
        "rpe1",
        "sciplex",
        "tahoe",
        "tisch",
        "vcc",
        "replogle",
        "nadig",
    }
)


def audit_split_leakage(
    fit_perturbations: list[str],
    eval_perturbations: list[str],
    *,
    fit_barcodes: list[str] | None = None,
    eval_barcodes: list[str] | None = None,
    strict: bool = True,
) -> dict[str, Any]:
    """Verify strict disjointness between fit_split and eval_split (perturbation IDs & cell barcodes)."""
    fit_set = {str(p).strip() for p in fit_perturbations if str(p).strip()}
    eval_set = {str(p).strip() for p in eval_perturbations if str(p).strip()}
    pert_overlap = sorted(fit_set & eval_set)

    barcode_overlap: list[str] = []
    if fit_barcodes is not None and eval_barcodes is not None:
        barcode_overlap = sorted(set(fit_barcodes) & set(eval_barcodes))

    passed = (len(pert_overlap) == 0) and (len(barcode_overlap) == 0)
    report = {
        "passed": passed,
        "fit_perturbation_count": len(fit_set),
        "eval_perturbation_count": len(eval_set),
        "perturbation_overlap": pert_overlap,
        "barcode_overlap_count": len(barcode_overlap),
        "barcode_overlap_sample": barcode_overlap[:20],
    }
    if strict and not passed:
        raise WorkerError(
            "PREFLIGHT_BLOCKED",
            (
                f"Split leakage detected: {len(pert_overlap)} overlapping perturbations "
                f"and {len(barcode_overlap)} overlapping cell barcodes between fit_split and eval_split."
            ),
            recoverable=True,
            remediation="Ensure fit_split and eval_split are strictly disjoint before fitting baselines or evaluating.",
            details=report,
        )
    return report


def classify_training_exposure(
    *,
    dataset_domain: str | None = None,
    adapter_id: str | None = None,
    declared_exposure: TrainingExposureStatus | None = None,
    known_overlap: bool = False,
) -> tuple[TrainingExposureStatus, list[str]]:
    """Classify training_exposure_status honestly without overclaiming independence."""
    caveats: list[str] = []
    if known_overlap:
        caveats.append(
            "known_training_exposure: evaluated perturbation/context overlaps model training or decoder data."
        )
        return "known_training_exposure", caveats

    if declared_exposure == "verified_disjoint_split":
        return "verified_disjoint_split", caveats

    dom = (dataset_domain or "").strip().lower()
    if (
        adapter_id
        and "cellgemma" in adapter_id.lower()
        and any(tok in dom for tok in CELLGEMMA_PRETRAINED_DOMAINS)
    ):
        caveats.append(
            f"domain_overlap_possible: dataset domain '{dataset_domain}' matches a pretrained "
            "CellGemma decoder domain without cryptographic proof of holdout exclusion."
        )
        return "domain_overlap_possible", caveats

    if declared_exposure is not None:
        return declared_exposure, caveats

    caveats.append(
        "training_exposure_unknown: upstream pretraining corpus overlap cannot be determined."
    )
    return "unknown", caveats


def compute_matched_baselines(
    fit_observed_deltas: dict[str, np.ndarray],
    eval_conditions: list[str],
    gene_count: int,
    *,
    strict_leakage: bool = True,
) -> dict[str, Any]:
    """Compute matched simple baselines strictly from fit_split perturbations.

    Returns:
    1. zero_change: delta = 0 for all genes/conditions
    2. mean_observed_delta: mean observed delta across fit_split perturbations
    """
    leakage = audit_split_leakage(
        list(fit_observed_deltas.keys()), eval_conditions, strict=strict_leakage
    )

    zero_preds = {
        cond: np.zeros(gene_count, dtype=np.float64) for cond in eval_conditions
    }

    if fit_observed_deltas:
        stacked = np.vstack(
            [np.asarray(v, dtype=np.float64).reshape(-1) for v in fit_observed_deltas.values()]
        )
        if stacked.shape[1] != gene_count:
            raise WorkerError(
                "COMPATIBILITY_MISMATCH",
                f"Baseline fit_split gene dimension ({stacked.shape[1]}) != aligned gene count ({gene_count}).",
            )
        mean_vec = np.nanmean(stacked, axis=0)
        mean_preds = {cond: mean_vec.copy() for cond in eval_conditions}
    else:
        mean_vec = np.full(gene_count, np.nan, dtype=np.float64)
        mean_preds = {cond: mean_vec.copy() for cond in eval_conditions}

    return {
        "leakage_audit": leakage,
        "fit_condition_count": len(fit_observed_deltas),
        "zero_change": zero_preds,
        "mean_observed_delta": mean_preds,
    }
