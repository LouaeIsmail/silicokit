"""Safe, side-effect-free Assertion Criterion AST evaluator (M08, T07, ADR-008).

NEVER calls Python eval()/exec(). Mirrors the Rust criterion AST semantics:
- Non-finite / NaN / missing / below min_denominator_n / scope mismatch -> `inconclusive`
- Valid boolean true -> `criterion_met` (always attaches non-proof caveat)
- Valid boolean false -> `criterion_not_met` (negative results are valid science)
"""

from __future__ import annotations

import math
from typing import Any

from silicokit_worker.models import AssertionStatus, utc_now_iso

NON_PROOF_CAVEAT = (
    "Computational criterion evaluated within declared split and tolerance; "
    "not statistical proof or biological validation."
)


def _resolve_operand(
    operand: dict[str, Any],
    metrics_by_key: dict[str, dict[str, Any]],
    scope: dict[str, Any],
) -> tuple[float | None, str | None]:
    kind = operand.get("kind")
    if kind == "constant":
        val = float(operand["value"])
        if not math.isfinite(val):
            return None, "nonfinite_constant"
        return val, None

    if kind in {"metric_ref", "baseline_ref"}:
        ref = str(operand["ref"])
        rec = metrics_by_key.get(ref)
        if rec is None:
            return None, f"missing_metric:{ref}"
        if not rec.get("is_finite", False) or rec.get("value_num") is None:
            return None, f"nonfinite_metric:{ref}"
        min_denom = scope.get("min_denominator_n")
        if min_denom is not None and int(rec.get("denominator_n", 0)) < int(min_denom):
            return None, f"below_min_denominator:{ref}"
        req_split = scope.get("evaluation_split")
        if req_split and rec.get("split_id") and rec.get("split_id") != req_split:
            return None, f"split_mismatch:{ref}"
        val = float(rec["value_num"])
        if not math.isfinite(val):
            return None, f"nonfinite_metric:{ref}"
        return val, None

    return None, f"unsupported_operand_kind:{kind}"


def _eval_node(
    node: dict[str, Any],
    metrics_by_key: dict[str, dict[str, Any]],
    scope: dict[str, Any],
    reasons: list[str],
) -> bool | None:
    op = node.get("op")
    if op in {"gt", "gte", "lt", "lte", "eq", "neq"}:
        lv, lerr = _resolve_operand(node["left"], metrics_by_key, scope)
        rv, rerr = _resolve_operand(node["right"], metrics_by_key, scope)
        if lerr or rerr or lv is None or rv is None:
            reasons.extend(e for e in (lerr, rerr) if e)
            return None
        tol = float(node.get("tol", 1e-12))
        if op == "gt":
            return lv > rv
        if op == "gte":
            return lv >= rv
        if op == "lt":
            return lv < rv
        if op == "lte":
            return lv <= rv
        if op == "eq":
            return abs(lv - rv) <= tol
        return abs(lv - rv) > tol

    if op == "between":
        val, err = _resolve_operand(node["value"], metrics_by_key, scope)
        if err or val is None:
            if err:
                reasons.append(err)
            return None
        lo = float(node["min"])
        hi = float(node["max"])
        inc_lo = bool(node.get("inclusive_min", True))
        inc_hi = bool(node.get("inclusive_max", True))
        ok_lo = val >= lo if inc_lo else val > lo
        ok_hi = val <= hi if inc_hi else val < hi
        return ok_lo and ok_hi

    if op == "is_finite":
        val, err = _resolve_operand(node["value"], metrics_by_key, scope)
        if err is not None and not err.startswith("nonfinite_"):
            reasons.append(err)
            return None
        return val is not None and math.isfinite(val)

    if op in {"difference_gte", "difference_lte", "abs_diff_lte", "ratio_gte", "ratio_lte"}:
        lv, lerr = _resolve_operand(node["left"], metrics_by_key, scope)
        rv, rerr = _resolve_operand(node["right"], metrics_by_key, scope)
        if lerr or rerr or lv is None or rv is None:
            reasons.extend(e for e in (lerr, rerr) if e)
            return None
        if op == "difference_gte":
            return (lv - rv) >= float(node["threshold"])
        if op == "difference_lte":
            return (lv - rv) <= float(node["threshold"])
        if op == "abs_diff_lte":
            return abs(lv - rv) <= float(node["tolerance"])
        if rv == 0.0:
            reasons.append("division_by_zero_in_ratio")
            return None
        ratio = lv / rv
        if op == "ratio_gte":
            return ratio >= float(node["threshold"])
        return ratio <= float(node["threshold"])

    if op in {"set_overlap_gte", "jaccard_gte"}:
        left_set = set(node.get("left", []))
        right_set = set(node.get("right", []))
        if not left_set and not right_set:
            reasons.append("empty_sets")
            return None
        inter = len(left_set & right_set)
        if op == "set_overlap_gte":
            score = inter / max(1, min(len(left_set), len(right_set)))
        else:
            score = inter / max(1, len(left_set | right_set))
        return score >= float(node["threshold"])

    if op == "all":
        child_vals = [
            _eval_node(c, metrics_by_key, scope, reasons) for c in node.get("children", [])
        ]
        if any(v is None for v in child_vals):
            return None
        return all(bool(v) for v in child_vals)

    if op == "any":
        child_vals = [
            _eval_node(c, metrics_by_key, scope, reasons) for c in node.get("children", [])
        ]
        if any(v is True for v in child_vals):
            return True
        if any(v is None for v in child_vals):
            return None
        return False

    if op == "not":
        inner = _eval_node(node["child"], metrics_by_key, scope, reasons)
        return None if inner is None else (not inner)

    raise ValueError(f"Unsupported or unsafe criterion AST operator: {op!r}")


def evaluate_assertion_ast(
    criterion_ast: dict[str, Any],
    metrics: list[dict[str, Any]],
    *,
    scope: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Evaluate a validated assertion AST against immutable MetricRecord dicts."""
    metrics_by_key = {str(m["metric_key"]): m for m in metrics}
    scope_dict = scope or {}
    reasons: list[str] = []

    try:
        outcome = _eval_node(criterion_ast, metrics_by_key, scope_dict, reasons)
    except Exception as exc:
        return {
            "status": "error",
            "caveats": [f"ast_evaluation_error: {exc}", NON_PROOF_CAVEAT],
            "evaluated_at": utc_now_iso(),
        }

    status: AssertionStatus
    caveats = [NON_PROOF_CAVEAT]
    if outcome is None:
        status = "inconclusive"
        caveats.extend(sorted(set(reasons)))
    elif outcome:
        status = "criterion_met"
    else:
        status = "criterion_not_met"

    return {
        "status": status,
        "caveats": caveats,
        "evaluated_at": utc_now_iso(),
    }
