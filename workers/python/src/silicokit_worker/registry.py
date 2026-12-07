"""Dynamic adapter registry loading built-in adapters/*/manifest.json and trusted plugins."""

from __future__ import annotations

import importlib.util
import json
import logging
import sys
from pathlib import Path

# Never write __pycache__/*.pyc into signed macOS .app/Contents/Resources/adapters bundles.
sys.dont_write_bytecode = True
from typing import Any

from pydantic import ValidationError

from silicokit_worker.adapter_base import SilicoKitAdapter, WorkerError
from silicokit_worker.models import ModelRegistryManifest

logger = logging.getLogger("silicokit.registry")


def default_repo_adapters_dir() -> Path:
    """Resolve the repository's built-in adapters/ directory."""
    # workers/python/src/silicokit_worker/registry.py -> repo root is parents[4]
    here = Path(__file__).resolve()
    for parent in here.parents:
        candidate = parent / "adapters"
        if candidate.is_dir():
            return candidate
    return Path.cwd() / "adapters"


class RegisteredAdapterEntry:
    """Holds validated manifest metadata and lazily instantiated adapter object."""

    def __init__(
        self,
        manifest: ModelRegistryManifest,
        manifest_path: Path,
        adapter_dir: Path,
        is_plugin: bool = False,
    ) -> None:
        self.manifest = manifest
        self.manifest_path = manifest_path
        self.adapter_dir = adapter_dir
        self.is_plugin = is_plugin
        self._instance: SilicoKitAdapter | None = None

    @property
    def adapter_id(self) -> str:
        return self.manifest.id

    def get_instance(self) -> SilicoKitAdapter:
        if self._instance is not None:
            return self._instance

        module_path = (self.adapter_dir / "adapter.py").resolve()
        # Prevent path escape outside adapter directory
        try:
            module_path.relative_to(self.adapter_dir.resolve())
        except ValueError as exc:
            raise WorkerError(
                "PATH_OUTSIDE_ROOT",
                f"Adapter module escapes adapter directory {self.adapter_dir}",
                recoverable=False,
            ) from exc

        if not module_path.is_file():
            raise WorkerError(
                "NOT_FOUND",
                f"Adapter module not found: {module_path}",
                recoverable=False,
            )

        mod_name = f"silicokit_adapter_{self.adapter_id.replace('-', '_')}"
        spec = importlib.util.spec_from_file_location(mod_name, str(module_path))
        if spec is None or spec.loader is None:
            raise WorkerError(
                "INTERNAL_ERROR",
                f"Failed to construct module spec for {module_path}",
                recoverable=False,
            )
        module = importlib.util.module_from_spec(spec)
        sys.modules[mod_name] = module
        spec.loader.exec_module(module)

        adapter_cls: type[SilicoKitAdapter] | None = None
        for attr in vars(module).values():
            if (
                isinstance(attr, type)
                and issubclass(attr, SilicoKitAdapter)
                and attr is not SilicoKitAdapter
                and attr.__module__ == mod_name
            ):
                adapter_cls = attr
                break

        if adapter_cls is None:
            raise WorkerError(
                "INTERNAL_ERROR",
                f"No concrete SilicoKitAdapter subclass found in {module_path}",
                recoverable=False,
            )
        instance = adapter_cls(self.manifest_path)
        self._instance = instance
        return instance

    def unload(self) -> None:
        if self._instance is not None:
            try:
                self._instance.unload()
            finally:
                self._instance = None


class AdapterRegistry:
    """Discovers and manages built-in and user-approved plugin scientific adapters."""

    def __init__(
        self,
        adapters_dirs: list[Path] | None = None,
        plugin_dirs: list[Path] | None = None,
    ) -> None:
        self._entries: dict[str, RegisteredAdapterEntry] = {}
        self._load_errors: list[dict[str, Any]] = []
        self._adapters_dirs = (
            adapters_dirs if adapters_dirs is not None else [default_repo_adapters_dir()]
        )
        self._plugin_dirs = plugin_dirs or []
        self.refresh()

    def refresh(self) -> None:
        self._entries.clear()
        self._load_errors.clear()

        for base_dir in self._adapters_dirs:
            self._scan_dir(base_dir, is_plugin=False)
        for plugin_dir in self._plugin_dirs:
            self._scan_dir(plugin_dir, is_plugin=True)

    def _scan_dir(self, base_dir: Path, *, is_plugin: bool) -> None:
        if not base_dir.is_dir():
            return
        for manifest_path in sorted(base_dir.glob("*/manifest.json")):
            try:
                raw = json.loads(manifest_path.read_text(encoding="utf-8"))
                manifest = ModelRegistryManifest.model_validate(raw)
                if is_plugin and manifest.trust_level == "builtin_verified":
                    raise ValueError(
                        "Third-party plugin cannot claim trust_level='builtin_verified'"
                    )
                entry = RegisteredAdapterEntry(
                    manifest=manifest,
                    manifest_path=manifest_path,
                    adapter_dir=manifest_path.parent,
                    is_plugin=is_plugin,
                )
                self._entries[manifest.id] = entry
            except (json.JSONDecodeError, ValidationError, ValueError) as exc:
                logger.warning("Skipping invalid adapter manifest %s: %s", manifest_path, exc)
                self._load_errors.append(
                    {"manifest_path": str(manifest_path), "error": str(exc)}
                )

    def list_manifests(self, adapter_id: str | None = None) -> list[dict[str, Any]]:
        if adapter_id is not None:
            entry = self._entries.get(adapter_id)
            return [entry.manifest.model_dump(mode="json")] if entry else []
        return [
            e.manifest.model_dump(mode="json")
            for _, e in sorted(self._entries.items())
        ]

    def get_entry(self, adapter_id: str) -> RegisteredAdapterEntry:
        entry = self._entries.get(adapter_id)
        if entry is None:
            raise WorkerError(
                "NOT_FOUND",
                f"Unknown scientific adapter '{adapter_id}'. Available: {sorted(self._entries)}",
                recoverable=True,
                remediation="Inspect available adapters via `capabilities`.",
            )
        return entry

    def get_adapter(self, adapter_id: str) -> SilicoKitAdapter:
        return self.get_entry(adapter_id).get_instance()

    def loaded_adapter_ids(self) -> list[str]:
        return sorted(
            aid for aid, entry in self._entries.items() if entry._instance is not None
        )

    def unload_all(self) -> None:
        for entry in self._entries.values():
            entry.unload()

    @property
    def load_errors(self) -> list[dict[str, Any]]:
        return list(self._load_errors)
