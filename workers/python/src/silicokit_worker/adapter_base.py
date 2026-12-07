"""Canonical Python scientific adapter contract (docs/contracts-spec.md Section 5).

Every built-in adapter (`adapters/*/adapter.py`) and third-party plugin MUST
implement `SilicoKitAdapter` and respect `CancelToken`, `ProgressEmitter`,
`offline_mode`, and strict preflight validation.
"""

from __future__ import annotations

import threading
from abc import ABC, abstractmethod
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable, Protocol

from silicokit_worker.models import ErrorCode, StructuredError


class WorkerError(Exception):
    """Structured error raised by adapters and worker subsystems."""

    def __init__(
        self,
        code: ErrorCode,
        message: str,
        *,
        recoverable: bool = True,
        remediation: str | None = None,
        details: dict[str, Any] | None = None,
        rpc_code: int = -32001,
    ) -> None:
        super().__init__(message)
        self.code: ErrorCode = code
        self.message = message
        self.recoverable = recoverable
        self.remediation = remediation
        self.details = details
        self.rpc_code = rpc_code

    def to_structured(self) -> StructuredError:
        return StructuredError(
            code=self.code,
            message=self.message,
            recoverable=self.recoverable,
            remediation=self.remediation,
            details=self.details,
        )


class CancelledError(WorkerError):
    """Raised cooperatively when a job's CancelToken is triggered."""

    def __init__(self, message: str = "Job cancelled by caller") -> None:
        super().__init__(
            code="CANCELLED",
            message=message,
            recoverable=True,
            remediation="Re-run the job if needed.",
            rpc_code=-32002,
        )


class CancelToken(Protocol):
    def is_cancelled(self) -> bool: ...
    def raise_if_cancelled(self) -> None: ...


class ProgressEmitter(Protocol):
    def emit(
        self,
        phase: str,
        progress: float | None,
        message: str,
        artifact_refs: list[dict[str, Any]] | None = None,
    ) -> None: ...


class ThreadCancelToken:
    """Thread-safe cooperative cancellation token."""

    def __init__(self) -> None:
        self._event = threading.Event()
        self._reason: str | None = None

    def cancel(self, reason: str | None = None) -> None:
        self._reason = reason or "Job cancelled by caller"
        self._event.set()

    def is_cancelled(self) -> bool:
        return self._event.is_set()

    def raise_if_cancelled(self) -> None:
        if self._event.is_set():
            raise CancelledError(self._reason or "Job cancelled by caller")


class CallbackProgressEmitter:
    """Progress emitter forwarding structured events to a callback."""

    def __init__(
        self,
        callback: Callable[
            [str, float | None, str, list[dict[str, Any]] | None], None
        ]
        | None = None,
    ) -> None:
        self._callback = callback
        self.events: list[dict[str, Any]] = []

    def emit(
        self,
        phase: str,
        progress: float | None,
        message: str,
        artifact_refs: list[dict[str, Any]] | None = None,
    ) -> None:
        clamped: float | None = None
        if progress is not None:
            clamped = max(0.0, min(1.0, float(progress)))
        entry = {
            "phase": phase,
            "progress": clamped,
            "message": message,
            "artifact_refs": artifact_refs or [],
        }
        self.events.append(entry)
        if self._callback is not None:
            self._callback(phase, clamped, message, artifact_refs or [])


@dataclass(frozen=True)
class AdapterContext:
    job_id: str
    project_root: Path
    model_dir: Path | None
    output_dir: Path
    offline_mode: bool
    backend_requested: str
    precision: str
    seed: int | None
    cancel: CancelToken
    progress: ProgressEmitter


class SilicoKitAdapter(ABC):
    """Base contract for all built-in and plugin scientific model adapters."""

    @abstractmethod
    def manifest(self) -> dict[str, Any]:
        """Return manifest conforming to SilicoKitModelRegistryManifest v1."""

    @abstractmethod
    def preflight(
        self,
        task_id: str,
        params: dict[str, Any],
        inputs: dict[str, Any],
        backend: str,
    ) -> dict[str, Any]:
        """Deterministic scientific, compatibility, schema, and resource checks."""

    @abstractmethod
    def smoke_test(self, ctx: AdapterContext) -> dict[str, Any]:
        """Run minimal real inference verifying weights, tokenizer/decoder, finite outputs, and shapes."""

    @abstractmethod
    def run(
        self,
        ctx: AdapterContext,
        task_id: str,
        params: dict[str, Any],
        inputs: dict[str, Any],
    ) -> dict[str, Any]:
        """Execute full scientific pipeline; write outputs to ctx.output_dir; return artifacts, metrics, timings, backend_actual."""

    def unload(self) -> None:
        """Release model weights and clear MPS/MLX caches."""
        return None
