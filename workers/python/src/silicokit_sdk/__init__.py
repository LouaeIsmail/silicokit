"""SilicoKit Python SDK for notebooks and reproducible analysis scripts (M11, ADR-014).

Allows Jupyter notebooks and user scripts to inspect project artifacts, profile
datasets, run adapters via the exact same engine, and evaluate perturbation runs.
"""

from __future__ import annotations

from pathlib import Path
from typing import Any

from silicokit_worker.data.discovery import (
    search_cellxgene,
    search_coverage_catalog,
    search_geo,
    search_literature,
)
from silicokit_worker.data.importers import inspect_artifact, validate_and_profile_dataset
from silicokit_worker.data.preparation import export_artifact, prepare_dataset
from silicokit_worker.evaluation.assertions import evaluate_assertion_ast
from silicokit_worker.evaluation.blinded import (
    create_blinded_commitment,
    verify_blinded_commitment,
)
from silicokit_worker.evaluation.metrics import evaluate_perturbation_predictions
from silicokit_worker.registry import AdapterRegistry

__version__ = "0.1.0"


class SilicoKitWorkspace:
    """Ergonomic Python entry point bound to a local SilicoKit project root."""

    def __init__(self, project_root: str | Path, *, offline_mode: bool = True) -> None:
        self.project_root = Path(project_root).resolve()
        self.offline_mode = offline_mode
        self.registry = AdapterRegistry()

    def list_adapters(self) -> list[dict[str, Any]]:
        return self.registry.list_manifests()

    def validate_dataset(
        self, path: str | Path, *, fmt: str | None = None
    ) -> dict[str, Any]:
        return validate_and_profile_dataset(Path(path), fmt=fmt)

    def prepare_dataset(
        self,
        source_path: str | Path,
        output_path: str | Path,
        steps: list[dict[str, Any]],
    ) -> dict[str, Any]:
        return prepare_dataset(Path(source_path), Path(output_path), steps)

    def inspect_artifact(
        self, path: str | Path, *, offset: int = 0, limit: int = 100
    ) -> dict[str, Any]:
        return inspect_artifact(Path(path), offset=offset, limit=limit)


__all__ = [
    "SilicoKitWorkspace",
    "__version__",
    "create_blinded_commitment",
    "evaluate_assertion_ast",
    "evaluate_perturbation_predictions",
    "export_artifact",
    "inspect_artifact",
    "prepare_dataset",
    "search_cellxgene",
    "search_coverage_catalog",
    "search_geo",
    "search_literature",
    "validate_and_profile_dataset",
    "verify_blinded_commitment",
]
