# SilicoKit Plugin SDK & Skills Authoring Guide

SilicoKit supports two distinct, strictly isolated extension mechanisms:
1. **Scientific Adapter Plugins:** Versioned Python adapters with pinned `uv.lock` environments that run inside isolated worker subprocesses and integrate directly into the Model Library, Scientific Model Picker, M03 dynamic experiment forms, M06 preflight linter, and M11 typed Workflow DAG.
2. **Markdown Skills:** Lightweight, human-readable `.md` guidance files for optional reasoning agent sessions. **Skills are untrusted user-level context only — they NEVER grant filesystem, shell, network, or tool permissions.**

---

## 1. Scientific Adapter Plugin Layout

Third-party adapters are installed (after explicit manifest & trust review) under:
`~/Library/Application Support/SilicoKit/plugins/<plugin_id>/<version>/`

```text
my-protein-plugin/
├── manifest.json           # Must validate against schemas/model-registry-manifest.schema.json
├── plugin.json             # Optional trust envelope (uv_lock_sha256, declared_permissions, entry_module)
├── pyproject.toml          # Declares entry point & dependencies
├── uv.lock                 # Reproducible arm64 lockfile (required; SHA-256 pinned in plugin.json)
├── adapter.py              # Subclass of SilicoKitAdapter (must stay inside plugin directory; symlinks escaping root are blocked)
├── tests/
│   └── test_adapter.py     # Unit, negative-input, cancellation, and parity tests
└── LICENSE                 # Explicit third-party license
```

---

## 2. Manifest & Trust Contract (`manifest.json` + `plugin.json`)

Every plugin `manifest.json` must satisfy `schemas/model-registry-manifest.schema.json` and `silicokit_worker.models.ModelRegistryManifest`:
- Set `"trust_level": "local_dev_approved"` (or `"signed_plugin"` for signed releases). **Third-party plugins MUST NOT set `"trust_level": "builtin_verified"`** — `AdapterRegistry` explicitly rejects spoofed `builtin_verified` manifests.
- Pin exact `upstream_ref` commit SHAs and file `sha256` digests for any model weights or reference tables (never unpinned `main` without resolution).
- Use `is_safetensors: true` and `trust_remote_code: false` wherever possible. Pickle weights (`.bin`, `.pt`, `.pth`, `.pkl`) are blocked by default (`SEC-03`) and require explicit user SHA-256-pinned `pickle_override` consent in `ModelInstallSheet`. Requesting `trust_remote_code: true` blocks auto-activation.
- Declare `supported_platforms` (`macos-arm64`, `linux-x86_64`, `linux-arm64`) and `supported_backends` (`pytorch_mps`, `pytorch_cpu`, `mlx_bf16`, `hosted_api`, etc.) accurately; reject unsupported backends in `preflight()` with error code `COMPATIBILITY_MISMATCH`.
- Declare `parameters_json_schema` per task so SilicoKit automatically generates the M03 manual experiment form with labels, units, bounds, and defaults.
- Declare `input_port_type` and `output_port_types` from the canonical semantic port list (`schemas/workflow-dag.schema.json`).
- Declare at least one honest scientific limitation in `limitations` (required by both Rust & Python validators).

For trust-gated installation via `PluginManager` (`crates/workers/src/extensions.rs`), pair `manifest.json` with a `plugin.json` trust record specifying:
- `id` (lowercase slug matching `^[a-z0-9][a-z0-9-]{1,48}$`), `version`, `publisher`, `license_spdx`, `entry_module` (`adapter.py`)
- `uv_lock_sha256`: lowercase 64-char SHA-256 hex digest of `uv.lock` (if `uv.lock` or `version` changes, SilicoKit invalidates the trust grant and requires re-approval)
- `declared_permissions`: explicit minimal scopes (e.g. `["read_project", "write_project"]`)
- `trust_remote_code`: `false`

---

## 3. Implementing `SilicoKitAdapter` (`adapter.py`)

Implement the SilicoKitAdapter interface described in this guide and used by the example adapter in adapters/example-plugin-kmer/.

> **Important Constructor Contract:** `AdapterRegistry.get_instance()` instantiates your `SilicoKitAdapter` subclass with a single positional argument `manifest_path: Path`. Always define `def __init__(self, manifest_path: Path) -> None:`.

```python
import json
from pathlib import Path
from typing import Any
from silicokit_worker.adapter_base import AdapterContext, SilicoKitAdapter, WorkerError


class ExampleHydropathyAdapter(SilicoKitAdapter):
    def __init__(self, manifest_path: Path) -> None:
        self._manifest_path = manifest_path
        self._manifest = json.loads(manifest_path.read_text(encoding="utf-8"))

    def manifest(self) -> dict[str, Any]:
        return dict(self._manifest)

    def preflight(
        self, task_id: str, params: dict[str, Any], inputs: dict[str, Any], backend: str
    ) -> dict[str, Any]:
        # Deterministic M06 checks: validate task, supported backend (`COMPATIBILITY_MISMATCH`),
        # input alphabet/length, and parameter bounds (`VALIDATION_ERROR`).
        # Return { "passed": bool, "diagnostics": [...], "estimated_peak_memory_bytes": int }
        ...

    def smoke_test(self, ctx: AdapterContext) -> dict[str, Any]:
        # Run a real minimal computation verifying shapes, finiteness, and units.
        # Download alone never marks a plugin ready; return { "passed": bool, ... }.
        ...

    def run(
        self, ctx: AdapterContext, task_id: str, params: dict[str, Any], inputs: dict[str, Any]
    ) -> dict[str, Any]:
        # Poll `ctx.cancel.raise_if_cancelled()` at start and inside inner loops so
        # `cancel` RPC aborts promptly with `CancelledError`.
        ctx.cancel.raise_if_cancelled()
        ctx.progress.emit("prepare", 0.1, "Validating input FASTA")
        ...
        # Write artifacts under ctx.output_dir with SHA-256 checksums and return:
        # { "backend_actual", "artifacts", "metrics", "timings_ms", "resource_usage", "summary" }
        ...

    def unload(self) -> None:
        # Release any cached weights / GPU memory
        ...
```

Complete, runnable reference third-party plugins are provided in:
- `adapters/example-plugin-kmer/` (built-in k-mer & Biopython ProtParam reference plugin)
- `tests/custom_sdk_e2e/contrib-gc-hydropathy-adapter/` + `tests/custom_sdk_e2e/test_custom_sdk_e2e.py` (standalone contributor packaging, discovery, execution, cancellation, removal, and negative security test suite)

---

## 4. Plugin Security, Archive Safety & Trust Model

- **Subprocess Isolation:** Plugins are NEVER loaded into the Rust host binary or the Tauri WebView JavaScript runtime. They run solely in dedicated `uv` Python worker subprocesses over framed NDJSON JSON-RPC 2.0.
- **Scrubbed Environment:** Plugin workers receive zero LLM API keys, zero Keychain secrets, and `HF_HUB_OFFLINE=1` after installation.
- **Archive & Path Containment:** Packaged plugin archives (`.zip`/`.tar.gz`) are extracted via `crates/security::extract_zip_safe` / `extract_tar_gz_safe`, rejecting zip-slip `..` traversal, absolute paths, symlinks, executable bits, and decompression bombs (`ARCHIVE_UNSAFE`). `AdapterRegistry` additionally verifies that `adapter.py` resolves strictly within its plugin directory (`PATH_OUTSIDE_ROOT`).
- **SHA-256 Verification Gate:** During `install`, every declared file with a `sha256` digest is verified before `smoke_test()` runs; checksum mismatches fail immediately (`INSTALL-CHECKSUM-MISMATCH`) and never mark the plugin ready.
- **Explicit Trust Grant:** Local development installs (`silicokit plugins install ./my-plugin`) display the plugin's declared permissions, license, `uv.lock` SHA-256, and `trust_remote_code` status, recording a user `Approval` before provisioning the isolated venv.

---

## 5. Authoring Markdown Skills (`skills/<name>/SKILL.md`)

Skills provide reusable research checklists or workflow guidance for optional agent sessions:

```markdown
---
name: single-cell-qc-checklist
version: 1.0.0
scope: project
description: Review normalization state, replicate units, and leakage before W2 validation.
---

# Single-Cell QC Review Guidance

1. Inspect `DatasetRevision.normalization_state` before proposing normalization steps.
2. Verify `replicate_unit` is not `cell_only_pseudoreplicate` prior to inferential tests.
3. Confirm `fit_split` and `eval_split` perturbation IDs are disjoint.
```

- **Untrusted Guidance Invariant:** Skills are reviewed by the user on first activation and injected strictly as untrusted prompt context. Any tool call proposed while following a skill still passes through `crates/security::PolicyEngine` and user `Approval` gates.
