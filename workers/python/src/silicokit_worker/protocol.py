"""Complete framed NDJSON JSON-RPC 2.0 stdio server for SilicoKit scientific workers.

Implements docs/contracts-spec.md Section 3 & ADR-004:
- All 11 mandatory RPC methods: handshake, capabilities, preflight, install,
  validate, run, cancel, inspect, evaluate, export, health.
- Single-line UTF-8 NDJSON over stdin/stdout (4 MiB max frame size).
- All diagnostic logging and Python warnings routed strictly to stderr.
- Monotonic per-job streaming event notifications with ring-buffer replay.
- Cooperative cancellation + graceful SIGTERM/SIGINT handling.
- Real memory/timing telemetry via psutil & resource.getrusage.
"""

from __future__ import annotations

import collections
import importlib.metadata
import json
import logging
import os
import platform
import signal
import sys
import threading

# Never write __pycache__/*.pyc into signed macOS .app/Contents/Resources bundles.
sys.dont_write_bytecode = True
import time
import warnings
from pathlib import Path
from typing import Any, Literal, TextIO

from silicokit_worker.adapter_base import (
    AdapterContext,
    CallbackProgressEmitter,
    CancelledError,
    ThreadCancelToken,
    WorkerError,
)
from silicokit_worker.data.importers import (
    inspect_artifact,
    validate_and_profile_dataset,
)
from silicokit_worker.data.preparation import export_artifact
from silicokit_worker.evaluation.metrics import evaluate_perturbation_predictions
from silicokit_worker.models import (
    RPC_PROTOCOL_VERSION,
    ProjectScope,
    utc_now_iso,
)
from silicokit_worker.registry import AdapterRegistry
from silicokit_worker.telemetry import (
    PhaseTimer,
    detect_devices,
    get_mps_allocated_bytes,
    get_rss_bytes,
    get_ru_maxrss_bytes,
    sha256_file,
)

WORKER_VERSION = "0.1.0"
MAX_FRAME_BYTES = 4 * 1024 * 1024  # 4 MiB per ADR-004
EVENT_RING_CAPACITY = 2048

RpcMethod = Literal[
    "handshake",
    "capabilities",
    "preflight",
    "install",
    "validate",
    "run",
    "cancel",
    "inspect",
    "evaluate",
    "export",
    "health",
]

SUPPORTED_METHODS: tuple[RpcMethod, ...] = (
    "handshake",
    "capabilities",
    "preflight",
    "install",
    "validate",
    "run",
    "cancel",
    "inspect",
    "evaluate",
    "export",
    "health",
)


def _configure_stderr_logging() -> logging.Logger:
    logger = logging.getLogger("silicokit")
    if not logger.handlers:
        handler = logging.StreamHandler(sys.stderr)
        handler.setFormatter(
            logging.Formatter("%(asctime)s [%(levelname)s] %(name)s: %(message)s")
        )
        logger.addHandler(handler)
    logger.setLevel(logging.INFO)
    logger.propagate = False
    warnings.showwarning = lambda msg, cat, fn, lineno, file=None, line=None: (
        sys.stderr.write(f"[warning] {cat.__name__}: {msg} ({fn}:{lineno})\n")
    )
    return logger


logger = _configure_stderr_logging()


def _installed_scientific_packages() -> dict[str, str]:
    tracked = (
        "numpy",
        "scipy",
        "pandas",
        "pyarrow",
        "anndata",
        "h5py",
        "scikit-learn",
        "rdkit",
        "biopython",
        "torch",
        "transformers",
        "safetensors",
        "huggingface-hub",
        "pydantic",
        "psutil",
        "httpx",
        "mlx",
        "mlx-lm",
    )
    versions: dict[str, str] = {}
    for pkg in tracked:
        try:
            versions[pkg] = importlib.metadata.version(pkg)
        except importlib.metadata.PackageNotFoundError:
            continue
    return versions


def _resolve_within_scope(
    raw_path: str | Path,
    scope: ProjectScope,
    *,
    allow_outside_root: bool = False,
) -> Path:
    p = Path(raw_path)
    if scope.project_root and not p.is_absolute():
        p = Path(scope.project_root) / p
    resolved = p.resolve()
    if scope.project_root and not allow_outside_root:
        root_resolved = Path(scope.project_root).resolve()
        try:
            resolved.relative_to(root_resolved)
        except ValueError as exc:
            raise WorkerError(
                "PATH_OUTSIDE_ROOT",
                f"Path '{raw_path}' resolves outside project_root '{root_resolved}'.",
                recoverable=False,
                remediation="Use a path inside the active SilicoKit project workspace.",
            ) from exc
    return resolved


class WorkerServer:
    """Stateful JSON-RPC 2.0 worker runtime handling all 11 SilicoKit methods."""

    def __init__(
        self,
        *,
        registry: AdapterRegistry | None = None,
        stdout: TextIO | None = None,
    ) -> None:
        self.registry = registry if registry is not None else AdapterRegistry()
        self._stdout = stdout if stdout is not None else sys.stdout
        self._write_lock = threading.Lock()
        self._started_monotonic = time.perf_counter()
        self._active_tokens: dict[str, ThreadCancelToken] = {}
        self._event_buffers: dict[str, collections.deque[dict[str, Any]]] = {}
        self._event_seqs: dict[str, int] = {}
        self._lock = threading.Lock()

    def _write_json_line(self, payload: dict[str, Any]) -> None:
        line = json.dumps(payload, separators=(",", ":"), ensure_ascii=False)
        encoded = line.encode("utf-8")
        if len(encoded) > MAX_FRAME_BYTES:
            raise WorkerError(
                "INTERNAL_ERROR",
                f"RPC message exceeds 4 MiB frame limit ({len(encoded)} bytes); pass large artifacts by file reference.",
                recoverable=False,
            )
        with self._write_lock:
            self._stdout.write(line + "\n")
            self._stdout.flush()

    def emit_event(
        self,
        job_id: str,
        phase: str,
        progress: float | None,
        message: str,
        artifact_refs: list[dict[str, Any]] | None = None,
    ) -> dict[str, Any]:
        with self._lock:
            seq = self._event_seqs.get(job_id, 0) + 1
            self._event_seqs[job_id] = seq
            buf = self._event_buffers.setdefault(
                job_id, collections.deque(maxlen=EVENT_RING_CAPACITY)
            )
            notification = {
                "jsonrpc": "2.0",
                "protocol_version": RPC_PROTOCOL_VERSION,
                "method": "event",
                "params": {
                    "seq": seq,
                    "job_id": job_id,
                    "phase": phase,
                    "progress": progress,
                    "message": message,
                    "artifact_refs": artifact_refs or [],
                    "resource_sample": {"rss_bytes": get_rss_bytes()},
                    "timestamp": utc_now_iso(),
                },
            }
            buf.append(notification)
        self._write_json_line(notification)
        return notification

    def cancel_job(self, job_id: str, reason: str | None = None) -> dict[str, Any]:
        with self._lock:
            token = self._active_tokens.get(job_id)
        if token is not None:
            token.cancel(reason or "Cancelled via RPC")
            return {"acknowledged": True, "job_id": job_id, "state": "cancelling"}
        return {"acknowledged": False, "job_id": job_id, "state": "not_running"}

    def cancel_all_active(self, reason: str = "Worker received termination signal") -> None:
        with self._lock:
            tokens = list(self._active_tokens.values())
        for tok in tokens:
            tok.cancel(reason)

    def _error_response(
        self,
        req_id: Any,
        *,
        rpc_code: int,
        err_code: str,
        message: str,
        recoverable: bool = True,
        remediation: str | None = None,
        details: dict[str, Any] | None = None,
        legacy_envelope: bool = False,
    ) -> dict[str, Any]:
        if legacy_envelope:
            return {
                "version": RPC_PROTOCOL_VERSION,
                "request_id": str(req_id or ""),
                "error": {
                    "code": err_code,
                    "message": message,
                    "recoverable": recoverable,
                    "details": details,
                },
            }
        data: dict[str, Any] = {
            "code": err_code,
            "recoverable": recoverable,
        }
        if remediation:
            data["remediation"] = remediation
        if details is not None:
            data["details"] = details
        return {
            "jsonrpc": "2.0",
            "protocol_version": RPC_PROTOCOL_VERSION,
            "id": req_id,
            "error": {
                "code": rpc_code,
                "message": message,
                "data": data,
            },
        }

    def _ok_response(
        self, req_id: Any, result: Any, *, legacy_envelope: bool = False
    ) -> dict[str, Any]:
        if legacy_envelope:
            return {
                "version": RPC_PROTOCOL_VERSION,
                "request_id": str(req_id or ""),
                "result": result,
            }
        return {
            "jsonrpc": "2.0",
            "protocol_version": RPC_PROTOCOL_VERSION,
            "id": req_id,
            "result": result,
        }

    def handle_line(self, raw_line: str) -> dict[str, Any]:
        if len(raw_line.encode("utf-8")) > MAX_FRAME_BYTES:
            return self._error_response(
                None,
                rpc_code=-32600,
                err_code="VALIDATION_ERROR",
                message="Request frame exceeds 4 MiB maximum size.",
                recoverable=True,
            )

        try:
            payload = json.loads(raw_line)
        except json.JSONDecodeError as exc:
            return self._error_response(
                None,
                rpc_code=-32700,
                err_code="PARSE_ERROR",
                message=f"Invalid JSON input: {exc.msg}",
                recoverable=True,
            )

        if not isinstance(payload, dict):
            return self._error_response(
                None,
                rpc_code=-32600,
                err_code="INVALID_REQUEST",
                message="JSON-RPC envelope must be a JSON object.",
                recoverable=True,
            )

        # Support canonical JSON-RPC 2.0 envelope (docs/contracts-spec.md)
        # AND legacy Phase-1 scaffold envelope (`version` + `request_id`).
        legacy = ("jsonrpc" not in payload) and ("request_id" in payload)
        req_id = payload.get("request_id") if legacy else payload.get("id")
        proto_ver = (
            str(payload.get("version", ""))
            if legacy
            else str(payload.get("protocol_version", RPC_PROTOCOL_VERSION))
        )
        method = payload.get("method")
        params = payload.get("params")
        if params is None:
            params = {}

        if not legacy and payload.get("jsonrpc") != "2.0":
            return self._error_response(
                req_id,
                rpc_code=-32600,
                err_code="INVALID_REQUEST",
                message="Missing or invalid 'jsonrpc': expected '2.0'.",
                recoverable=True,
            )

        if proto_ver != RPC_PROTOCOL_VERSION:
            return self._error_response(
                req_id,
                rpc_code=-32600,
                err_code="UNSUPPORTED_PROTOCOL_VERSION",
                message=f"Expected protocol_version '{RPC_PROTOCOL_VERSION}', got '{proto_ver}'.",
                recoverable=False,
                legacy_envelope=legacy,
            )

        if req_id is None or not isinstance(method, str) or not isinstance(params, dict):
            return self._error_response(
                req_id,
                rpc_code=-32600,
                err_code="INVALID_REQUEST",
                message="Required fields: id, method (string), params (object).",
                recoverable=True,
                legacy_envelope=legacy,
            )

        raw_scope = payload.get("project_scope")
        if isinstance(raw_scope, dict):
            scope = ProjectScope.model_validate(raw_scope)
        elif isinstance(raw_scope, str):
            scope = ProjectScope(project_id=raw_scope)
        else:
            scope = ProjectScope()

        try:
            result = self._dispatch(method, params, scope)
            return self._ok_response(req_id, result, legacy_envelope=legacy)
        except WorkerError as exc:
            return self._error_response(
                req_id,
                rpc_code=exc.rpc_code,
                err_code=exc.code,
                message=exc.message,
                recoverable=exc.recoverable,
                remediation=exc.remediation,
                details=exc.details,
                legacy_envelope=legacy,
            )
        except Exception as exc:
            logger.exception("Unhandled error executing RPC method '%s'", method)
            return self._error_response(
                req_id,
                rpc_code=-32603,
                err_code="INTERNAL_ERROR",
                message=f"{type(exc).__name__}: {exc}",
                recoverable=False,
                legacy_envelope=legacy,
            )

    def _dispatch(
        self, method: str, params: dict[str, Any], scope: ProjectScope
    ) -> dict[str, Any]:
        if method == "handshake":
            return self._handle_handshake(params)
        if method == "capabilities":
            return self._handle_capabilities(params)
        if method == "preflight":
            return self._handle_preflight(params)
        if method == "install":
            return self._handle_install(params, scope)
        if method == "validate":
            return self._handle_validate(params, scope)
        if method == "run":
            return self._handle_run(params, scope)
        if method == "cancel":
            return self.cancel_job(
                str(params.get("job_id", "")), params.get("reason")
            )
        if method == "inspect":
            return self._handle_inspect(params, scope)
        if method == "evaluate":
            return self._handle_evaluate(params, scope)
        if method == "export":
            return self._handle_export(params, scope)
        if method == "health":
            return self._handle_health()
        raise WorkerError(
            "NOT_FOUND",
            f"Unknown RPC method: {method}",
            recoverable=False,
            rpc_code=-32601,
        )

    def _handle_handshake(self, params: dict[str, Any]) -> dict[str, Any]:
        replayed: list[dict[str, Any]] = []
        replay_since = params.get("replay_since_seq")
        job_id = params.get("job_id")
        if replay_since is not None and job_id:
            since_int = int(replay_since)
            with self._lock:
                buf = self._event_buffers.get(str(job_id), ())
                replayed = [
                    ev for ev in buf if int(ev["params"]["seq"]) > since_int
                ]

        return {
            "worker": "silicokit-worker",
            "worker_version": WORKER_VERSION,
            "protocol_version": RPC_PROTOCOL_VERSION,
            "python_version": platform.python_version(),
            "platform": platform.platform(),
            "machine": platform.machine(),
            "pid": os.getpid(),
            "devices": detect_devices(),
            "replayed_events": replayed,
        }

    def _handle_capabilities(self, params: dict[str, Any]) -> dict[str, Any]:
        adapter_id = params.get("adapter_id")
        manifests = self.registry.list_manifests(
            adapter_id=str(adapter_id) if adapter_id else None
        )
        return {
            "methods": list(SUPPORTED_METHODS),
            "adapters": manifests,
            "adapters_loaded": self.registry.loaded_adapter_ids(),
            "installed_packages": _installed_scientific_packages(),
            "manifest_errors": self.registry.load_errors,
        }

    def _handle_preflight(self, params: dict[str, Any]) -> dict[str, Any]:
        adapter_id = str(params.get("adapter_id", ""))
        task_id = str(params.get("task_id", ""))
        backend = str(params.get("compute_backend") or params.get("backend") or "pytorch_cpu")
        task_params = dict(params.get("params") or {})
        inputs = dict(params.get("inputs") or {})
        if "dataset_ref" in params and "dataset_ref" not in inputs:
            inputs["dataset_ref"] = params["dataset_ref"]
        if "model_revision" in params:
            task_params.setdefault("model_revision", params["model_revision"])

        adapter = self.registry.get_adapter(adapter_id)
        return adapter.preflight(task_id, task_params, inputs, backend)

    def _handle_install(
        self, params: dict[str, Any], scope: ProjectScope
    ) -> dict[str, Any]:
        adapter_id = str(params.get("adapter_id", ""))
        artifact_dir_raw = params.get("artifact_dir")
        run_smoke = bool(params.get("run_smoke_test", True))
        backend = str(params.get("backend") or "pytorch_cpu")
        precision = str(params.get("precision") or "float32")
        job_id = str(params.get("job_id") or f"install_{adapter_id}")

        entry = self.registry.get_entry(adapter_id)
        adapter = entry.get_instance()
        timer = PhaseTimer()
        diagnostics: list[dict[str, Any]] = []
        file_checks: list[dict[str, Any]] = []
        verified = True

        model_dir = Path(artifact_dir_raw).resolve() if artifact_dir_raw else None
        timer.start("verify_files")
        if entry.manifest.execution_mode == "local_weights" and model_dir is not None:
            if not model_dir.is_dir():
                verified = False
                diagnostics.append(
                    {
                        "rule_id": "INSTALL-MISSING-DIR",
                        "severity": "error",
                        "message": f"Artifact directory does not exist: {model_dir}",
                    }
                )
            elif entry.manifest.revisions:
                rev = entry.manifest.revisions[0]
                for fspec in rev.files:
                    fp = model_dir / fspec.relative_path
                    if not fp.is_file():
                        verified = False
                        file_checks.append(
                            {"path": fspec.relative_path, "present": False, "sha256_ok": False}
                        )
                        diagnostics.append(
                            {
                                "rule_id": "INSTALL-MISSING-FILE",
                                "severity": "error",
                                "message": f"Missing required model file: {fspec.relative_path}",
                            }
                        )
                    else:
                        actual_sha = sha256_file(fp)
                        sha_ok = (fspec.sha256 is None) or (actual_sha == fspec.sha256)
                        if not sha_ok:
                            verified = False
                            diagnostics.append(
                                {
                                    "rule_id": "INSTALL-CHECKSUM-MISMATCH",
                                    "severity": "error",
                                    "message": f"SHA-256 mismatch for {fspec.relative_path}",
                                    "evidence": {
                                        "expected": fspec.sha256,
                                        "actual": actual_sha,
                                    },
                                }
                            )
                        file_checks.append(
                            {
                                "path": fspec.relative_path,
                                "present": True,
                                "byte_size": fp.stat().st_size,
                                "sha256_ok": sha_ok,
                            }
                        )
        timer.stop("verify_files")

        smoke_passed = False
        smoke_result: dict[str, Any] | None = None
        if run_smoke and verified:
            timer.start("smoke_test")
            token = ThreadCancelToken()
            emitter = CallbackProgressEmitter(
                lambda phase, prog, msg, refs: self.emit_event(
                    job_id, phase, prog, msg, refs
                )
            )
            out_dir = (
                Path(scope.project_root) / ".silicokit" / "smoke_tests" / adapter_id
                if scope.project_root
                else Path("/tmp") / "silicokit_smoke" / adapter_id
            )
            out_dir.mkdir(parents=True, exist_ok=True)
            ctx = AdapterContext(
                job_id=job_id,
                project_root=Path(scope.project_root) if scope.project_root else out_dir,
                model_dir=model_dir,
                output_dir=out_dir,
                offline_mode=scope.offline_mode,
                backend_requested=backend,
                precision=precision,
                seed=42,
                cancel=token,
                progress=emitter,
            )
            try:
                smoke_result = adapter.smoke_test(ctx)
                smoke_passed = bool(smoke_result.get("passed", False))
            except WorkerError as exc:
                smoke_passed = False
                diagnostics.append(
                    {
                        "rule_id": f"SMOKE-{exc.code}",
                        "severity": "error",
                        "message": exc.message,
                        "remediation": exc.remediation,
                    }
                )
            timer.stop("smoke_test")

        return {
            "adapter_id": adapter_id,
            "verified": verified,
            "smoke_test_passed": smoke_passed,
            "smoke_result": smoke_result,
            "file_checks": file_checks,
            "timings_ms": timer.finish(),
            "peak_rss_bytes": get_ru_maxrss_bytes(),
            "diagnostics": diagnostics,
        }

    def _handle_validate(
        self, params: dict[str, Any], scope: ProjectScope
    ) -> dict[str, Any]:
        dataset_ref = params.get("dataset_ref")
        if not dataset_ref:
            raise WorkerError("VALIDATION_ERROR", "Missing required parameter 'dataset_ref'.")
        path = _resolve_within_scope(str(dataset_ref), scope)
        return validate_and_profile_dataset(
            path,
            fmt=params.get("format"),
            schema_expectation=params.get("schema_expectation"),
        )

    def _handle_run(
        self, params: dict[str, Any], scope: ProjectScope
    ) -> dict[str, Any]:
        job_id = str(params.get("job_id") or "")
        adapter_id = str(params.get("adapter_id") or "")
        task_id = str(params.get("task_id") or "")
        if not job_id or not adapter_id or not task_id:
            raise WorkerError(
                "VALIDATION_ERROR",
                "run requires 'job_id', 'adapter_id', and 'task_id'.",
            )

        output_dir_raw = params.get("output_dir")
        if not output_dir_raw:
            raise WorkerError("VALIDATION_ERROR", "run requires 'output_dir'.")
        output_dir = _resolve_within_scope(str(output_dir_raw), scope)
        output_dir.mkdir(parents=True, exist_ok=True)

        model_dir_raw = params.get("model_dir")
        model_dir = Path(model_dir_raw).resolve() if model_dir_raw else None

        adapter = self.registry.get_adapter(adapter_id)
        backend = str(params.get("backend") or "pytorch_cpu")
        precision = str(params.get("precision") or "float32")
        seed = params.get("seed")
        task_params = dict(params.get("params") or {})
        if params.get("decoder_id"):
            task_params.setdefault("decoder_id", params["decoder_id"])
        inputs = dict(params.get("inputs") or {})

        # Always run deterministic preflight before executing
        pf = adapter.preflight(task_id, task_params, inputs, backend)
        if not pf.get("passed", False):
            errors = [
                d for d in pf.get("diagnostics", []) if d.get("severity") == "error"
            ]
            first_msg = (
                errors[0]["message"] if errors else "Adapter preflight validation failed."
            )
            first_code = errors[0].get("error_code", "PREFLIGHT_BLOCKED") if errors else "PREFLIGHT_BLOCKED"
            raise WorkerError(
                first_code,
                first_msg,
                recoverable=True,
                remediation=errors[0].get("remediation") if errors else None,
                details={"preflight": pf},
            )

        token = ThreadCancelToken()
        with self._lock:
            self._active_tokens[job_id] = token

        emitter = CallbackProgressEmitter(
            lambda phase, prog, msg, refs: self.emit_event(
                job_id, phase, prog, msg, refs
            )
        )
        ctx = AdapterContext(
            job_id=job_id,
            project_root=Path(scope.project_root).resolve()
            if scope.project_root
            else output_dir.parent,
            model_dir=model_dir,
            output_dir=output_dir,
            offline_mode=scope.offline_mode,
            backend_requested=backend,
            precision=precision,
            seed=int(seed) if seed is not None else None,
            cancel=token,
            progress=emitter,
        )

        timer = PhaseTimer()
        try:
            self.emit_event(job_id, "starting", 0.0, f"Starting {adapter_id}:{task_id}")
            timer.start("execute")
            res = adapter.run(ctx, task_id, task_params, inputs)
            timer.stop("execute")

            timings = dict(res.get("timings_ms") or {})
            timings.setdefault("total", timer.finish()["total"])
            resource_usage = dict(res.get("resource_usage") or {})
            resource_usage.setdefault("peak_rss_bytes", get_ru_maxrss_bytes())
            mps_bytes = get_mps_allocated_bytes()
            if mps_bytes is not None:
                resource_usage.setdefault("peak_gpu_memory_bytes", mps_bytes)

            self.emit_event(
                job_id,
                "completed",
                1.0,
                f"Completed {adapter_id}:{task_id}",
                artifact_refs=res.get("artifacts", []),
            )
            return {
                "status": "completed",
                "job_id": job_id,
                "adapter_id": adapter_id,
                "task_id": task_id,
                "backend_actual": res.get("backend_actual", backend),
                "backend_fallback_reason": res.get("backend_fallback_reason"),
                "artifacts": res.get("artifacts", []),
                "metrics": res.get("metrics", []),
                "timings_ms": timings,
                "resource_usage": resource_usage,
                "summary": res.get("summary", {}),
            }
        except CancelledError:
            self.emit_event(job_id, "cancelled", None, f"Cancelled {adapter_id}:{task_id}")
            raise
        finally:
            with self._lock:
                self._active_tokens.pop(job_id, None)

    def _handle_inspect(
        self, params: dict[str, Any], scope: ProjectScope
    ) -> dict[str, Any]:
        artifact_path_raw = params.get("artifact_path")
        if not artifact_path_raw:
            raise WorkerError("VALIDATION_ERROR", "inspect requires 'artifact_path'.")
        path = _resolve_within_scope(str(artifact_path_raw), scope)
        page = params.get("page") or {}
        flt = params.get("filter") or {}
        srt = params.get("sort") or {}
        return inspect_artifact(
            path,
            kind=params.get("kind"),
            offset=int(page.get("offset", 0)),
            limit=int(page.get("limit", 100)),
            filter_col=flt.get("column"),
            filter_value=flt.get("value"),
            sort_by=srt.get("column"),
            sort_desc=bool(srt.get("descending", False)),
            downsample_max_points=params.get("downsample_max_points"),
        )

    def _handle_evaluate(
        self, params: dict[str, Any], scope: ProjectScope
    ) -> dict[str, Any]:
        # Load either file-referenced JSON payloads or inline dicts
        if "pred_artifact" in params and isinstance(params["pred_artifact"], str):
            pred_path = _resolve_within_scope(params["pred_artifact"], scope)
            pred_data = json.loads(pred_path.read_text(encoding="utf-8"))
        else:
            pred_data = params.get("pred_data") or {}

        obs_digest = params.get("observed_digest_sha256")
        if "obs_dataset_ref" in params and isinstance(params["obs_dataset_ref"], str):
            obs_path = _resolve_within_scope(params["obs_dataset_ref"], scope)
            obs_digest = obs_digest or sha256_file(obs_path)
            obs_data = json.loads(obs_path.read_text(encoding="utf-8"))
        else:
            obs_data = params.get("obs_data") or {}

        output_dir = None
        if params.get("output_dir"):
            output_dir = _resolve_within_scope(str(params["output_dir"]), scope)

        return evaluate_perturbation_predictions(
            pred_genes=pred_data.get("genes") or params.get("pred_genes", []),
            pred_deltas=pred_data.get("deltas") or params.get("pred_deltas", {}),
            obs_genes=obs_data.get("genes") or params.get("obs_genes", []),
            obs_deltas_eval=obs_data.get("eval_deltas")
            or params.get("obs_deltas_eval", {}),
            obs_deltas_fit=obs_data.get("fit_deltas")
            or params.get("obs_deltas_fit", {}),
            pred_normalization_state=str(
                pred_data.get("normalization_state")
                or params.get("pred_normalization_state", "cp10k_log1p")
            ),
            obs_normalization_state=str(
                obs_data.get("normalization_state")
                or params.get("obs_normalization_state", "cp10k_log1p")
            ),
            split_spec=params.get("split_spec"),
            eval_config=params.get("eval_config"),
            blinded_commit_hash=params.get("blinded_commit_hash"),
            observed_digest_sha256=obs_digest,
            replicate_unit=params.get("replicate_unit", "condition"),
            independent_replicate_count=params.get("independent_replicate_count"),
            dataset_domain=params.get("dataset_domain"),
            adapter_id=params.get("adapter_id"),
            declared_training_exposure=params.get("declared_training_exposure"),
            known_training_overlap=bool(params.get("known_training_overlap", False)),
            output_dir=output_dir,
        )

    def _handle_export(
        self, params: dict[str, Any], scope: ProjectScope
    ) -> dict[str, Any]:
        sources_raw = params.get("source_artifacts") or []
        fmt = str(params.get("format") or "")
        out_raw = params.get("output_path")
        if not sources_raw or not fmt or not out_raw:
            raise WorkerError(
                "VALIDATION_ERROR",
                "export requires 'source_artifacts', 'format', and 'output_path'.",
            )
        sources = [str(_resolve_within_scope(str(s), scope)) for s in sources_raw]
        out_path = _resolve_within_scope(str(out_raw), scope)
        return export_artifact(sources, fmt, out_path, options=params.get("options"))

    def _handle_health(self) -> dict[str, Any]:
        with self._lock:
            active_jobs = sorted(self._active_tokens.keys())
        uptime_ms = round((time.perf_counter() - self._started_monotonic) * 1000.0, 2)
        return {
            "alive": True,
            "status": "ok",
            "rss_bytes": get_rss_bytes(),
            "peak_rss_bytes": get_ru_maxrss_bytes(),
            "active_jobs": active_jobs,
            "loaded_models": self.registry.loaded_adapter_ids(),
            "uptime_ms": uptime_ms,
        }

    def serve_stdio(self, stdin: TextIO = sys.stdin) -> None:
        """Run line-framed NDJSON JSON-RPC 2.0 loop over stdin/stdout."""
        for line in stdin:
            stripped = line.strip()
            if not stripped:
                continue
            response = self.handle_line(stripped)
            self._write_json_line(response)


# Module-level convenience functions preserving Phase-1 helper ergonomics
_DEFAULT_SERVER: WorkerServer | None = None


def _get_default_server() -> WorkerServer:
    global _DEFAULT_SERVER
    if _DEFAULT_SERVER is None:
        _DEFAULT_SERVER = WorkerServer()
    return _DEFAULT_SERVER


def handle_line(raw_line: str) -> dict[str, Any]:
    return _get_default_server().handle_line(raw_line)


def serve_stdio(stdin: TextIO = sys.stdin, stdout: TextIO = sys.stdout) -> None:
    server = WorkerServer(stdout=stdout)

    def _sig_handler(signum: int, _frame: Any) -> None:
        logger.info("Received signal %d; cancelling active jobs and unloading.", signum)
        server.cancel_all_active(f"Signal {signum}")
        server.registry.unload_all()
        raise SystemExit(0)

    if threading.current_thread() is threading.main_thread():
        signal.signal(signal.SIGTERM, _sig_handler)
        signal.signal(signal.SIGINT, _sig_handler)

    server.serve_stdio(stdin=stdin)


def main() -> None:
    serve_stdio()


if __name__ == "__main__":
    main()
