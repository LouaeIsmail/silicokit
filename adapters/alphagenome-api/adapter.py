"""Optional AlphaGenome hosted API adapter for SilicoKit (W3, SCIENTIFIC_MODELS.md).

- Zero local weights (`execution_mode: "hosted_api"`, Connect action)
- Strictly enforces offline_mode block, non-commercial terms acceptance, and API key presence
- Validates GRCh38/GRCm39 genomic intervals and supported window sizes
- Never fabricates genomic tracks when credentials or network are absent.
"""

from __future__ import annotations

import json
import os
import re
from pathlib import Path
from typing import Any

import httpx

from silicokit_worker.adapter_base import AdapterContext, SilicoKitAdapter, WorkerError
from silicokit_worker.telemetry import PhaseTimer, get_ru_maxrss_bytes, sha256_file

SUPPORTED_ASSEMBLIES = frozenset({"GRCh38", "GRCm39"})
SUPPORTED_WINDOW_LENGTHS = frozenset({16_384, 131_072, 524_288, 1_048_576})
SUPPORTED_TRACKS = frozenset(
    {"RNA_SEQ", "ATAC", "DNASE", "CAGE", "CHIP_HISTONE", "SPLICE_SITES"}
)
CHROM_RE = re.compile(r"^chr([1-9]|1[0-9]|2[0-2]|X|Y|M)$")
DEFAULT_ENDPOINT = "https://alphagenome.googleapis.com/v1/intervals:predict"


class AlphaGenomeApiAdapter(SilicoKitAdapter):
    def __init__(
        self,
        manifest_path: Path,
        *,
        transport: httpx.BaseTransport | None = None,
    ) -> None:
        self._manifest_path = manifest_path
        self._manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        self._transport = transport

    def manifest(self) -> dict[str, Any]:
        return dict(self._manifest)

    def preflight(
        self,
        task_id: str,
        params: dict[str, Any],
        inputs: dict[str, Any],
        backend: str,
    ) -> dict[str, Any]:
        diagnostics: list[dict[str, Any]] = []
        if task_id != "genomic_track_prediction":
            diagnostics.append(
                {
                    "rule_id": "AG-TASK-UNSUPPORTED",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"Unsupported task '{task_id}'. Expected 'genomic_track_prediction'.",
                }
            )
        if backend != "hosted_api":
            diagnostics.append(
                {
                    "rule_id": "AG-BACKEND-HOSTED-ONLY",
                    "severity": "error",
                    "error_code": "COMPATIBILITY_MISMATCH",
                    "message": f"AlphaGenome is an API-only adapter ('hosted_api'), not '{backend}'.",
                }
            )
        if not bool(params.get("non_commercial_terms_accepted", False)):
            diagnostics.append(
                {
                    "rule_id": "AG-TERMS-REQUIRED",
                    "severity": "error",
                    "error_code": "LICENSE_GATE_REQUIRED",
                    "message": "Explicit acceptance of AlphaGenome non-commercial research terms is required before connecting.",
                    "remediation": "Review https://deepmind.google/science/alphagenome/ and acknowledge terms.",
                }
            )

        assembly = str(params.get("assembly", "GRCh38"))
        if assembly not in SUPPORTED_ASSEMBLIES:
            diagnostics.append(
                {
                    "rule_id": "AG-ASSEMBLY-UNSUPPORTED",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"Unsupported assembly '{assembly}'. Supported: {sorted(SUPPORTED_ASSEMBLIES)}",
                }
            )
        chrom = str(params.get("chromosome", ""))
        if not CHROM_RE.match(chrom):
            diagnostics.append(
                {
                    "rule_id": "AG-CHROM-INVALID",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"Invalid chromosome identifier '{chrom}' (expected e.g. 'chr22').",
                }
            )

        start = int(params.get("start", -1))
        end = int(params.get("end", -1))
        length = end - start
        if start < 0 or end <= start:
            diagnostics.append(
                {
                    "rule_id": "AG-INTERVAL-BOUNDS",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"Invalid genomic interval [{start}, {end}).",
                }
            )
        elif length not in SUPPORTED_WINDOW_LENGTHS:
            diagnostics.append(
                {
                    "rule_id": "AG-WINDOW-SIZE-INVALID",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": (
                        f"Interval length {length} bp is not one of AlphaGenome's supported "
                        f"window lengths: {sorted(SUPPORTED_WINDOW_LENGTHS)}."
                    ),
                }
            )

        tracks = params.get("output_tracks") or ["RNA_SEQ"]
        bad_tracks = [t for t in tracks if t not in SUPPORTED_TRACKS]
        if bad_tracks:
            diagnostics.append(
                {
                    "rule_id": "AG-TRACKS-UNSUPPORTED",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"Unsupported output tracks: {bad_tracks}",
                }
            )

        passed = not any(d["severity"] == "error" for d in diagnostics)
        return {
            "passed": passed,
            "diagnostics": diagnostics,
            "estimated_peak_memory_bytes": 0,
            "estimated_peak_disk_bytes": 0,
        }

    def smoke_test(self, ctx: AdapterContext) -> dict[str, Any]:
        if ctx.offline_mode:
            raise WorkerError(
                "OFFLINE_MODE_BLOCKED",
                "AlphaGenome API cannot run in Offline Mode.",
                recoverable=True,
            )
        api_key = os.environ.get("ALPHAGENOME_API_KEY")
        if not api_key:
            raise WorkerError(
                "AUTH_REQUIRED",
                "AlphaGenome API key not configured. No local weights exist for this adapter.",
                recoverable=True,
                remediation="Configure your AlphaGenome API key in Settings -> Credentials (macOS Keychain).",
            )
        return {"passed": True, "connection_mode": "hosted_api", "local_weights_bytes": 0}

    def run(
        self,
        ctx: AdapterContext,
        task_id: str,
        params: dict[str, Any],
        inputs: dict[str, Any],
    ) -> dict[str, Any]:
        timer = PhaseTimer()
        ctx.cancel.raise_if_cancelled()
        if ctx.offline_mode:
            raise WorkerError(
                "OFFLINE_MODE_BLOCKED",
                "AlphaGenome hosted API is blocked while Offline Mode is enabled.",
                recoverable=True,
            )

        api_key = str(inputs.get("_scoped_api_key") or os.environ.get("ALPHAGENOME_API_KEY") or "").strip()
        if not api_key:
            raise WorkerError(
                "AUTH_REQUIRED",
                "AlphaGenome API key missing. Refusing to fabricate genomic tracks.",
                recoverable=True,
                remediation="Supply your own AlphaGenome API key via macOS Keychain.",
            )

        endpoint = str(params.get("endpoint_url") or DEFAULT_ENDPOINT)
        req_body = {
            "organism": "HOMO_SAPIENS" if params["assembly"] == "GRCh38" else "MUS_MUSCULUS",
            "assembly": params["assembly"],
            "interval": {
                "chromosome": params["chromosome"],
                "start": int(params["start"]),
                "end": int(params["end"]),
            },
            "requested_outputs": list(params.get("output_tracks") or ["RNA_SEQ"]),
        }

        timer.start("inference")
        ctx.progress.emit("api_request", 0.3, f"Calling AlphaGenome API for {params['chromosome']}:{params['start']}-{params['end']}")
        with httpx.Client(timeout=60.0, transport=self._transport) as client:
            resp = client.post(
                endpoint,
                headers={
                    "x-goog-api-key": api_key,
                    "Content-Type": "application/json",
                },
                json=req_body,
            )
            if resp.status_code in {401, 403}:
                raise WorkerError(
                    "AUTH_FAILED",
                    f"AlphaGenome API rejected credentials (HTTP {resp.status_code}).",
                    recoverable=True,
                )
            resp.raise_for_status()
            payload = resp.json()
        timer.stop("inference")

        out_path = ctx.output_dir / "alphagenome_tracks.json"
        out_path.write_text(
            json.dumps(
                {
                    "data_origin": "predicted",
                    "execution_mode": "hosted_api",
                    "request": req_body,
                    "response": payload,
                },
                indent=2,
            )
            + "\n",
            encoding="utf-8",
        )
        return {
            "backend_actual": "hosted_api",
            "backend_fallback_reason": None,
            "artifacts": [
                {
                    "kind": "genomic_tracks",
                    "media_type": "application/json",
                    "data_origin": "predicted",
                    "path": str(out_path),
                    "sha256": sha256_file(out_path),
                    "byte_size": out_path.stat().st_size,
                    "metadata": {
                        "assembly": params["assembly"],
                        "chromosome": params["chromosome"],
                        "start": int(params["start"]),
                        "end": int(params["end"]),
                    },
                }
            ],
            "metrics": [],
            "timings_ms": timer.finish(),
            "resource_usage": {"peak_rss_bytes": get_ru_maxrss_bytes()},
            "summary": {
                "assembly": params["assembly"],
                "interval": f"{params['chromosome']}:{params['start']}-{params['end']}",
                "tracks": req_body["requested_outputs"],
            },
        }
