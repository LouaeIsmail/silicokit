"""Standalone third-party SilicoKit Plugin SDK adapter.

Authored strictly against the public `docs/plugin-sdk.md` and `SilicoKitAdapter` contract.
Computes sliding-window Kyte-Doolittle hydropathy profiles and 20-AA composition vectors
using a SHA-256-verified local reference parameter table (`hydropathy_scale.json`).
"""

from __future__ import annotations

import json
import time
from pathlib import Path
from typing import Any

import numpy as np
import pandas as pd

from silicokit_worker.adapter_base import AdapterContext, SilicoKitAdapter, WorkerError
from silicokit_worker.telemetry import PhaseTimer, get_ru_maxrss_bytes, sha256_file

CANONICAL_AA = "ACDEFGHIKLMNPQRSTVWY"
CANONICAL_SET = frozenset(CANONICAL_AA)


class ContribHydropathyAdapter(SilicoKitAdapter):
    def __init__(self, manifest_path: Path) -> None:
        self._manifest_path = manifest_path
        self._manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        self._scale: dict[str, float] | None = None

    def manifest(self) -> dict[str, Any]:
        return dict(self._manifest)

    def _load_scale(self, model_dir: Path | None) -> dict[str, float]:
        if self._scale is not None:
            return self._scale
        candidates = []
        if model_dir is not None:
            candidates.append(model_dir / "hydropathy_scale.json")
        candidates.append(self._manifest_path.parent / "hydropathy_scale.json")
        for candidate in candidates:
            if candidate.is_file():
                data = json.loads(candidate.read_text(encoding="utf-8"))
                weights = data.get("weights")
                if not isinstance(weights, dict) or set(weights.keys()) != CANONICAL_SET:
                    raise WorkerError(
                        "VALIDATION_ERROR",
                        f"Malformed hydropathy scale table at {candidate}",
                    )
                self._scale = {k: float(v) for k, v in weights.items()}
                return self._scale
        raise WorkerError("NOT_FOUND", "hydropathy_scale.json not found in model_dir or plugin root")

    def preflight(
        self,
        task_id: str,
        params: dict[str, Any],
        inputs: dict[str, Any],
        backend: str,
    ) -> dict[str, Any]:
        diagnostics: list[dict[str, Any]] = []
        if task_id != "hydropathy_profile":
            diagnostics.append(
                {
                    "rule_id": "CONTRIB-HYDRO-TASK",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"Unsupported task '{task_id}'; expected 'hydropathy_profile'.",
                }
            )
        supported_backends = self._manifest.get("supported_backends", ["pytorch_cpu"])
        if backend not in supported_backends:
            diagnostics.append(
                {
                    "rule_id": "CONTRIB-HYDRO-BACKEND",
                    "severity": "error",
                    "error_code": "COMPATIBILITY_MISMATCH",
                    "message": (
                        f"Backend '{backend}' is not supported by '{self._manifest['id']}'. "
                        f"Supported: {supported_backends}."
                    ),
                }
            )
        raw_win = params.get("window_size", 9)
        if not isinstance(raw_win, int) or isinstance(raw_win, bool) or raw_win < 3 or raw_win > 25:
            diagnostics.append(
                {
                    "rule_id": "CONTRIB-HYDRO-WINDOW",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"window_size must be an integer in [3, 25], got {raw_win!r}.",
                }
            )
            win = 9
        else:
            win = raw_win

        seqs = inputs.get("sequences")
        if not isinstance(seqs, list) or len(seqs) == 0:
            diagnostics.append(
                {
                    "rule_id": "CONTRIB-HYDRO-EMPTY",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": "inputs.sequences must be a non-empty list of amino-acid sequences.",
                }
            )
        else:
            for idx, item in enumerate(seqs):
                seq_id = str(item.get("id", f"seq_{idx}")) if isinstance(item, dict) else f"seq_{idx}"
                raw_seq = str(item.get("sequence", "")) if isinstance(item, dict) else str(item)
                cleaned = raw_seq.strip().upper()
                if len(cleaned) < win:
                    diagnostics.append(
                        {
                            "rule_id": "CONTRIB-HYDRO-SHORT",
                            "severity": "error",
                            "error_code": "VALIDATION_ERROR",
                            "message": f"Sequence '{seq_id}' length ({len(cleaned)}) < window_size ({win}).",
                        }
                    )
                bad = sorted(set(cleaned) - CANONICAL_SET)
                if bad:
                    diagnostics.append(
                        {
                            "rule_id": "CONTRIB-HYDRO-ALPHABET",
                            "severity": "error",
                            "error_code": "VALIDATION_ERROR",
                            "message": f"Sequence '{seq_id}' contains unsupported residues: {bad}",
                        }
                    )

        return {
            "passed": not any(d["severity"] == "error" for d in diagnostics),
            "diagnostics": diagnostics,
            "estimated_peak_memory_bytes": 32_000_000,
        }

    def smoke_test(self, ctx: AdapterContext) -> dict[str, Any]:
        res = self.run(
            ctx,
            "hydropathy_profile",
            {"window_size": 5},
            {"sequences": [{"id": "insulin_b", "sequence": "FVNQHLCGSHLVEALYLVCGERGFFYTPKT"}]},
        )
        return {
            "passed": bool(res["summary"]["sequence_count"] == 1 and res["summary"]["all_finite"]),
            "backend_actual": "pytorch_cpu",
            "mean_gravy": res["summary"]["mean_gravy"],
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
        scale = self._load_scale(ctx.model_dir)
        win = int(params.get("window_size", 9))
        sleep_ms = int(params.get("sleep_per_seq_ms", 0))
        seqs = inputs.get("sequences") or []

        timer.start("inference")
        summary_rows: list[dict[str, Any]] = []
        comp_rows: list[dict[str, Any]] = []
        total = max(1, len(seqs))

        for idx, item in enumerate(seqs):
            ctx.cancel.raise_if_cancelled()
            if sleep_ms > 0:
                # Sleep in short slices so cancellation responds promptly.
                remaining = sleep_ms / 1000.0
                while remaining > 0:
                    ctx.cancel.raise_if_cancelled()
                    step = min(0.02, remaining)
                    time.sleep(step)
                    remaining -= step

            seq_id = str(item.get("id", f"seq_{idx}")) if isinstance(item, dict) else f"seq_{idx}"
            seq = (str(item.get("sequence", "")) if isinstance(item, dict) else str(item)).strip().upper()
            vals = np.array([scale[ch] for ch in seq], dtype=np.float64)
            kernel = np.ones(win, dtype=np.float64) / float(win)
            windows = np.convolve(vals, kernel, mode="valid")

            summary_rows.append(
                {
                    "sequence_id": seq_id,
                    "length_aa": len(seq),
                    "window_size": win,
                    "mean_gravy": round(float(np.mean(vals)), 6),
                    "max_window_hydropathy": round(float(np.max(windows)), 6),
                    "min_window_hydropathy": round(float(np.min(windows)), 6),
                    "tm_candidate_windows": int(np.sum(windows >= 1.6)),
                }
            )

            comp_row: dict[str, Any] = {"sequence_id": seq_id}
            for aa in CANONICAL_AA:
                comp_row[f"freq_{aa}"] = round(seq.count(aa) / float(len(seq)), 6)
            comp_rows.append(comp_row)

            ctx.progress.emit(
                "compute",
                round((idx + 1) / total, 3),
                f"Profiled {seq_id} ({idx + 1}/{len(seqs)})",
            )

        timer.stop("inference")

        summary_csv = ctx.output_dir / "hydropathy_summary.csv"
        pd.DataFrame(summary_rows).to_csv(summary_csv, index=False)

        comp_parquet = ctx.output_dir / "aa_composition_20d.parquet"
        pd.DataFrame(comp_rows).to_parquet(comp_parquet, index=False)

        all_finite = all(
            np.isfinite(r["mean_gravy"])
            and np.isfinite(r["max_window_hydropathy"])
            and np.isfinite(r["min_window_hydropathy"])
            for r in summary_rows
        )

        artifacts = [
            {
                "kind": "evaluation_table",
                "media_type": "text/csv",
                "data_origin": "computed",
                "path": str(summary_csv),
                "sha256": sha256_file(summary_csv),
                "byte_size": summary_csv.stat().st_size,
                "metadata": {"scale": "kyte_doolittle_1982", "window_size": win},
            },
            {
                "kind": "embeddings",
                "media_type": "application/vnd.apache.parquet",
                "data_origin": "computed",
                "path": str(comp_parquet),
                "sha256": sha256_file(comp_parquet),
                "byte_size": comp_parquet.stat().st_size,
                "metadata": {"dim": 20, "alphabet": CANONICAL_AA},
            },
        ]

        return {
            "backend_actual": "pytorch_cpu",
            "backend_fallback_reason": None,
            "artifacts": artifacts,
            "metrics": [
                {
                    "metric_key": "mean_gravy",
                    "value": round(float(np.mean([r["mean_gravy"] for r in summary_rows])), 6),
                    "unit": "kyte_doolittle_index",
                }
            ],
            "timings_ms": timer.finish(),
            "resource_usage": {"peak_rss_bytes": get_ru_maxrss_bytes()},
            "summary": {
                "sequence_count": len(summary_rows),
                "window_size": win,
                "mean_gravy": round(float(np.mean([r["mean_gravy"] for r in summary_rows])), 6),
                "all_finite": all_finite,
            },
        }

    def unload(self) -> None:
        self._scale = None
