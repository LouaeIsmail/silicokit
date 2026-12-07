"""Memory, timing, device detection, and content hashing utilities for SilicoKit workers."""

from __future__ import annotations

import hashlib
import os
import platform
import resource
import sys
import time
from pathlib import Path
from typing import Any

import psutil


def get_rss_bytes() -> int:
    """Return current process resident set size in bytes."""
    return int(psutil.Process().memory_info().rss)


def get_ru_maxrss_bytes() -> int:
    """Return process peak RSS in bytes (macOS reports bytes; Linux reports KiB)."""
    raw = int(resource.getrusage(resource.RUSAGE_SELF).ru_maxrss)
    if sys.platform == "darwin":
        return raw
    return raw * 1024


def get_mps_allocated_bytes() -> int | None:
    """Return current PyTorch MPS allocated memory bytes if available."""
    try:
        import torch

        if hasattr(torch.backends, "mps") and torch.backends.mps.is_available():
            return int(torch.mps.current_allocated_memory())
    except Exception:
        return None
    return None


def detect_devices() -> dict[str, Any]:
    """Probe local Apple Silicon / PyTorch / MLX acceleration truthfully."""
    mps_available = False
    mlx_available = False
    torch_version: str | None = None
    try:
        import torch

        torch_version = str(torch.__version__)
        mps_available = bool(
            hasattr(torch.backends, "mps") and torch.backends.mps.is_available()
        )
    except Exception:
        pass

    try:
        import mlx.core  # type: ignore[import-not-found]

        mlx_available = True
    except Exception:
        mlx_available = False

    vm = psutil.virtual_memory()
    return {
        "mps_available": mps_available,
        "mlx_available": mlx_available,
        "cpu_count": int(os.cpu_count() or 1),
        "torch_version": torch_version,
        "os": platform.system(),
        "os_release": platform.release(),
        "arch": platform.machine(),
        "total_memory_bytes": int(vm.total),
        "available_memory_bytes": int(vm.available),
    }


def sha256_file(path: Path, chunk_size: int = 1024 * 1024) -> str:
    """Compute lowercase SHA-256 hex digest of a file using streaming chunks."""
    digest = hashlib.sha256()
    with path.open("rb") as f:
        while True:
            chunk = f.read(chunk_size)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def canonical_json_sha256(obj: Any) -> str:
    import json

    encoded = json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode(
        "utf-8"
    )
    return sha256_bytes(encoded)


class PhaseTimer:
    """Simple millisecond phase timer for run telemetry."""

    def __init__(self) -> None:
        self._t0 = time.perf_counter()
        self.timings_ms: dict[str, float] = {}
        self._active: dict[str, float] = {}

    def start(self, phase: str) -> None:
        self._active[phase] = time.perf_counter()

    def stop(self, phase: str) -> float:
        t_start = self._active.pop(phase, self._t0)
        elapsed_ms = round((time.perf_counter() - t_start) * 1000.0, 3)
        self.timings_ms[phase] = elapsed_ms
        return elapsed_ms

    def finish(self) -> dict[str, float]:
        self.timings_ms["total"] = round(
            (time.perf_counter() - self._t0) * 1000.0, 3
        )
        return dict(self.timings_ms)
