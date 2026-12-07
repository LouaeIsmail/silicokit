"""Independent perturbation evaluation, matched baselines, blinded validation,
and safe assertion AST evaluator (M07, M08, W2, T06, T07)."""

from silicokit_worker.evaluation.assertions import evaluate_assertion_ast
from silicokit_worker.evaluation.baselines import (
    CELLGEMMA_PRETRAINED_DOMAINS,
    audit_split_leakage,
    classify_training_exposure,
    compute_matched_baselines,
)
from silicokit_worker.evaluation.blinded import (
    BlindedCommitment,
    create_blinded_commitment,
    verify_blinded_commitment,
)
from silicokit_worker.evaluation.metrics import (
    evaluate_perturbation_predictions,
    safe_pearsonr,
    safe_spearmanr,
)

__all__ = [
    "BlindedCommitment",
    "CELLGEMMA_PRETRAINED_DOMAINS",
    "audit_split_leakage",
    "classify_training_exposure",
    "compute_matched_baselines",
    "create_blinded_commitment",
    "evaluate_assertion_ast",
    "evaluate_perturbation_predictions",
    "safe_pearsonr",
    "safe_spearmanr",
    "verify_blinded_commitment",
]
