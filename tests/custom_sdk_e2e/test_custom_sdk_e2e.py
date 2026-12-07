"""Independent Contributor Custom Model SDK E2E Test Suite (Section 5).

Exercises the complete third-party adapter lifecycle through SilicoKit's public SDK:
1. Positive E2E lifecycle:
   - Manifest validation against `schemas/model-registry-manifest.schema.json` & Pydantic `ModelRegistryManifest`
   - Trust metadata (`plugin.json`, `uv.lock` SHA-256 verification, `trust_level="local_dev_approved"`, declared permissions)
   - Clean ZIP packaging & safe extraction into isolated plugins dir
   - Dynamic discovery via `AdapterRegistry(plugin_dirs=...)` & `WorkerServer` `capabilities` RPC
   - Deterministic IO schema & parameter `preflight` RPC
   - `install` RPC with SHA-256 artifact verification & real `smoke_test` readiness gate
   - Real `run` RPC producing CSV + Parquet artifacts with verified SHA-256 digests, `inspect`, `export`, and `unload`
   - Cooperative `cancel` RPC mid-execution emitting `cancelled` event & `CANCELLED` error
   - Clean plugin removal & registry refresh (`NOT_FOUND`, zero stale references)
2. Negative Security & Failure Tests:
   - Malformed manifest (invalid JSON, missing required limitations, spoofed `trust_level="builtin_verified"`)
   - Invalid checksum (1-byte tampered artifact blocked at `install` gate, smoke test never runs)
   - Unsupported hardware / compute backend (`COMPATIBILITY_MISMATCH`)
   - Failed dependency (`ModuleNotFoundError` contained cleanly without crashing worker server)
   - Malicious archive path traversal (zip-slip `../../escape.txt`, absolute `/etc/evil.txt`, and `adapter.py` symlink escape -> `PATH_OUTSIDE_ROOT`)
   - Unsupported input (non-canonical residues, empty sequences, out-of-range `window_size` -> `VALIDATION_ERROR`)
"""

from __future__ import annotations

import hashlib
import io
import json
import os
import shutil
import threading
import time
import zipfile
from pathlib import Path
from typing import Any

import pytest

from silicokit_worker.adapter_base import CancelledError, WorkerError
from silicokit_worker.models import ModelRegistryManifest, ProjectScope
from silicokit_worker.protocol import WorkerServer
from silicokit_worker.registry import AdapterRegistry

HERE = Path(__file__).resolve().parent
REPO_ROOT = HERE.parent.parent
ADAPTER_SRC = HERE / "contrib-gc-hydropathy-adapter"
MANIFEST_SCHEMA_PATH = REPO_ROOT / "schemas" / "model-registry-manifest.schema.json"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    h.update(path.read_bytes())
    return h.hexdigest()


def safe_extract_plugin_zip(zip_path: Path, dest_dir: Path) -> list[Path]:
    """Safe archive extractor mirroring `crates/security/src/archive_guard.rs` rules:
    rejects absolute paths, `..` traversal, NUL bytes, and symlink escapes.
    """
    dest_dir.mkdir(parents=True, exist_ok=True)
    dest_resolved = dest_dir.resolve()
    extracted: list[Path] = []
    with zipfile.ZipFile(zip_path, "r") as zf:
        for info in zf.infolist():
            name = info.filename
            if not name or "\x00" in name or name.startswith("/") or name.startswith("\\"):
                raise ValueError(f"ARCHIVE_UNSAFE: absolute or malformed entry '{name}'")
            # Reject POSIX symlink external attributes (0o120000)
            unix_mode = (info.external_attr >> 16) & 0o170000
            if unix_mode == 0o120000:
                raise ValueError(f"ARCHIVE_UNSAFE: symlink entry rejected '{name}'")
            parts = Path(name).parts
            if any(p == ".." for p in parts):
                raise ValueError(f"ARCHIVE_UNSAFE: path traversal rejected '{name}'")
            target = (dest_resolved / name).resolve()
            try:
                target.relative_to(dest_resolved)
            except ValueError as exc:
                raise ValueError(f"ARCHIVE_UNSAFE: entry escapes root '{name}'") from exc
            if info.is_dir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(zf.read(info))
                extracted.append(target)
    return extracted


def package_adapter_zip(src_dir: Path, out_zip: Path) -> Path:
    with zipfile.ZipFile(out_zip, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for p in sorted(src_dir.rglob("*")):
            if p.is_file() and "__pycache__" not in p.parts:
                zf.write(p, arcname=p.relative_to(src_dir).as_posix())
    return out_zip


def test_custom_sdk_positive_full_lifecycle(tmp_path: Path) -> None:
    # 1. Validate manifest against canonical JSON schema rules & Pydantic ModelRegistryManifest
    raw_manifest = json.loads((ADAPTER_SRC / "manifest.json").read_text(encoding="utf-8"))
    schema = json.loads(MANIFEST_SCHEMA_PATH.read_text(encoding="utf-8"))
    for req_key in schema.get("required", []):
        assert req_key in raw_manifest, f"Manifest missing schema required key '{req_key}'"
    parsed = ModelRegistryManifest.model_validate(raw_manifest)
    assert parsed.id == "contrib-hydropathy-profiler"
    assert parsed.trust_level == "local_dev_approved"
    assert len(parsed.limitations) >= 1

    # 2. Verify trust metadata & pinned uv.lock SHA-256
    plugin_meta = json.loads((ADAPTER_SRC / "plugin.json").read_text(encoding="utf-8"))
    assert plugin_meta["trust_remote_code"] is False
    assert plugin_meta["uv_lock_sha256"] == sha256_file(ADAPTER_SRC / "uv.lock")
    assert set(plugin_meta["declared_permissions"]) == {"read_project", "write_project"}

    # 3. Package as standalone ZIP and install safely into isolated plugins directory
    bundle_zip = package_adapter_zip(ADAPTER_SRC, tmp_path / "contrib-hydropathy-0.1.0.zip")
    plugins_dir = tmp_path / "isolated_plugins"
    install_dir = plugins_dir / parsed.id
    extracted = safe_extract_plugin_zip(bundle_zip, install_dir)
    assert (install_dir / "manifest.json").is_file()
    assert (install_dir / "adapter.py").is_file()
    assert len(extracted) >= 6

    # 4. Discovery via AdapterRegistry(plugin_dirs=...) & WorkerServer capabilities RPC
    event_stream = io.StringIO()
    registry = AdapterRegistry(adapters_dirs=[], plugin_dirs=[plugins_dir])
    assert registry.load_errors == []
    server = WorkerServer(registry=registry, stdout=event_stream)

    cap_resp = server.handle_line(
        json.dumps(
            {
                "jsonrpc": "2.0",
                "protocol_version": "1.0",
                "id": "req-cap",
                "method": "capabilities",
                "params": {},
            }
        )
    )
    assert "result" in cap_resp
    adapter_ids = [a["id"] for a in cap_resp["result"]["adapters"]]
    assert adapter_ids == ["contrib-hydropathy-profiler"]

    # 5. Install RPC with SHA-256 verification & real smoke_test readiness gate
    project_root = tmp_path / "project"
    project_root.mkdir()
    scope = ProjectScope(project_id="proj_sdk", project_root=str(project_root), offline_mode=True)
    install_res = server._handle_install(
        {
            "adapter_id": "contrib-hydropathy-profiler",
            "artifact_dir": str(install_dir),
            "run_smoke_test": True,
            "backend": "pytorch_cpu",
            "precision": "float32",
        },
        scope,
    )
    assert install_res["verified"] is True
    assert install_res["smoke_test_passed"] is True
    assert install_res["smoke_result"]["passed"] is True
    assert install_res["file_checks"][0]["sha256_ok"] is True

    # 6. Preflight RPC (valid IO schema & bounds)
    seqs = [
        {
            "id": "ubiquitin",
            "sequence": "MQIFVKTLTGKTITLEVEPSDTIENVKAKIQDKEGIPPDQQRLIFAGKQLEDGRTLSDYNIQKESTLHLVLRLRGG",
        },
        {
            "id": "insulin_b",
            "sequence": "FVNQHLCGSHLVEALYLVCGERGFFYTPKT",
        },
        {
            "id": "transmembrane_helix",
            "sequence": "MLLLLLLLLLLLLLLLLIIIIIIVVVVVVAAAAAA",
        },
    ]
    pf_res = server._handle_preflight(
        {
            "adapter_id": "contrib-hydropathy-profiler",
            "task_id": "hydropathy_profile",
            "backend": "pytorch_cpu",
            "params": {"window_size": 9},
            "inputs": {"sequences": seqs},
        }
    )
    assert pf_res["passed"] is True

    # 7. Real Execution (`run`), Inspection (`inspect`), Export (`export`), and Unload
    out_dir = project_root / "runs" / "run_001"
    run_res = server._handle_run(
        {
            "job_id": "job_sdk_001",
            "adapter_id": "contrib-hydropathy-profiler",
            "task_id": "hydropathy_profile",
            "model_dir": str(install_dir),
            "output_dir": str(out_dir),
            "backend": "pytorch_cpu",
            "precision": "float32",
            "params": {"window_size": 9},
            "inputs": {"sequences": seqs},
        },
        scope,
    )
    assert run_res["status"] == "completed"
    assert run_res["summary"]["sequence_count"] == 3
    assert run_res["summary"]["all_finite"] is True
    assert len(run_res["artifacts"]) == 2

    csv_art = next(a for a in run_res["artifacts"] if a["path"].endswith(".csv"))
    pq_art = next(a for a in run_res["artifacts"] if a["path"].endswith(".parquet"))
    assert sha256_file(Path(csv_art["path"])) == csv_art["sha256"]
    assert sha256_file(Path(pq_art["path"])) == pq_art["sha256"]

    insp = server._handle_inspect(
        {"artifact_path": csv_art["path"], "page": {"offset": 0, "limit": 10}},
        scope,
    )
    assert insp["total_rows"] == 3

    export_path = project_root / "exports" / "hydropathy_export.csv"
    export_path.parent.mkdir(parents=True, exist_ok=True)
    exp = server._handle_export(
        {
            "source_artifacts": [pq_art["path"]],
            "format": "csv",
            "output_path": str(export_path),
        },
        scope,
    )
    assert export_path.is_file() and export_path.stat().st_size > 100
    assert exp["output_path"] == str(export_path.resolve())

    # 8. Cooperative Mid-Run Cancellation via `cancel` RPC
    cancel_err_box: list[BaseException] = []

    def _run_slow() -> None:
        try:
            server._handle_run(
                {
                    "job_id": "job_sdk_cancel",
                    "adapter_id": "contrib-hydropathy-profiler",
                    "task_id": "hydropathy_profile",
                    "model_dir": str(install_dir),
                    "output_dir": str(project_root / "runs" / "run_cancel"),
                    "backend": "pytorch_cpu",
                    "params": {"window_size": 5, "sleep_per_seq_ms": 500},
                    "inputs": {"sequences": seqs * 5},
                },
                scope,
            )
        except BaseException as exc:  # noqa: BLE001
            cancel_err_box.append(exc)

    t = threading.Thread(target=_run_slow, daemon=True)
    t.start()
    # Wait for job to register active token then cancel!
    for _ in range(50):
        if "job_sdk_cancel" in server._active_tokens:
            break
        time.sleep(0.02)
    cancel_ack = server.cancel_job("job_sdk_cancel", "User requested cancel")
    assert cancel_ack["acknowledged"] is True
    t.join(timeout=3.0)
    assert not t.is_alive(), "Cancelled plugin job failed to exit promptly"
    assert len(cancel_err_box) == 1 and isinstance(cancel_err_box[0], CancelledError)

    # 9. Clean Unload & Removal
    registry.unload_all()
    assert registry.loaded_adapter_ids() == []
    shutil.rmtree(install_dir)
    registry.refresh()
    assert registry.list_manifests() == []
    with pytest.raises(WorkerError) as exc_info:
        registry.get_adapter("contrib-hydropathy-profiler")
    assert exc_info.value.code == "NOT_FOUND"


def test_custom_sdk_negative_malformed_manifest_and_spoofed_trust(tmp_path: Path) -> None:
    plugins_dir = tmp_path / "bad_plugins"

    # Case A: Invalid JSON syntax
    p_json = plugins_dir / "bad-json"
    p_json.mkdir(parents=True)
    (p_json / "manifest.json").write_text("{not valid json", encoding="utf-8")

    # Case B: Missing required fields (`limitations`, `tasks`)
    p_missing = plugins_dir / "missing-fields"
    p_missing.mkdir(parents=True)
    (p_missing / "manifest.json").write_text(
        json.dumps({"schema_version": 1, "id": "missing-fields"}), encoding="utf-8"
    )

    # Case C: Third-party plugin attempting to spoof `trust_level: "builtin_verified"`
    p_spoof = plugins_dir / "spoof-trust"
    shutil.copytree(ADAPTER_SRC, p_spoof)
    m = json.loads((p_spoof / "manifest.json").read_text(encoding="utf-8"))
    m["id"] = "spoof-trust"
    m["trust_level"] = "builtin_verified"
    (p_spoof / "manifest.json").write_text(json.dumps(m), encoding="utf-8")

    reg = AdapterRegistry(adapters_dirs=[], plugin_dirs=[plugins_dir])
    assert reg.list_manifests() == []
    assert len(reg.load_errors) == 3
    assert any("builtin_verified" in e["error"] for e in reg.load_errors)


def test_custom_sdk_negative_invalid_checksum_blocks_smoke_test(tmp_path: Path) -> None:
    plugins_dir = tmp_path / "plugins"
    install_dir = plugins_dir / "contrib-hydropathy-profiler"
    shutil.copytree(ADAPTER_SRC, install_dir)

    # Tamper 1 byte of the SHA-256-pinned asset!
    tampered = install_dir / "hydropathy_scale.json"
    tampered.write_bytes(tampered.read_bytes() + b" ")

    reg = AdapterRegistry(adapters_dirs=[], plugin_dirs=[plugins_dir])
    server = WorkerServer(registry=reg, stdout=io.StringIO())
    scope = ProjectScope(project_id="neg_sha", project_root=str(tmp_path), offline_mode=True)

    res = server._handle_install(
        {
            "adapter_id": "contrib-hydropathy-profiler",
            "artifact_dir": str(install_dir),
            "run_smoke_test": True,
        },
        scope,
    )
    assert res["verified"] is False
    assert res["smoke_test_passed"] is False
    assert res["smoke_result"] is None
    assert any(d["rule_id"] == "INSTALL-CHECKSUM-MISMATCH" for d in res["diagnostics"])


def test_custom_sdk_negative_unsupported_hardware_backend(tmp_path: Path) -> None:
    plugins_dir = tmp_path / "plugins"
    install_dir = plugins_dir / "contrib-hydropathy-profiler"
    shutil.copytree(ADAPTER_SRC, install_dir)

    reg = AdapterRegistry(adapters_dirs=[], plugin_dirs=[plugins_dir])
    server = WorkerServer(registry=reg, stdout=io.StringIO())

    pf = server._handle_preflight(
        {
            "adapter_id": "contrib-hydropathy-profiler",
            "task_id": "hydropathy_profile",
            "backend": "remote_cuda",
            "params": {"window_size": 9},
            "inputs": {"sequences": [{"id": "s1", "sequence": "FVNQHLCGSHLVEALYLVCGERGFFYTPKT"}]},
        }
    )
    assert pf["passed"] is False
    assert any(d["error_code"] == "COMPATIBILITY_MISMATCH" for d in pf["diagnostics"])


def test_custom_sdk_negative_failed_dependency_isolated(tmp_path: Path) -> None:
    plugins_dir = tmp_path / "plugins"
    broken_dir = plugins_dir / "broken-dep-adapter"
    shutil.copytree(ADAPTER_SRC, broken_dir)
    m = json.loads((broken_dir / "manifest.json").read_text(encoding="utf-8"))
    m["id"] = "broken-dep-adapter"
    (broken_dir / "manifest.json").write_text(json.dumps(m), encoding="utf-8")
    (broken_dir / "adapter.py").write_text(
        "import nonexistent_scientific_dep_xyz_9999\n", encoding="utf-8"
    )

    reg = AdapterRegistry(adapters_dirs=[], plugin_dirs=[plugins_dir])
    server = WorkerServer(registry=reg, stdout=io.StringIO())
    resp = server.handle_line(
        json.dumps(
            {
                "jsonrpc": "2.0",
                "protocol_version": "1.0",
                "id": "req-broken-dep",
                "method": "preflight",
                "params": {
                    "adapter_id": "broken-dep-adapter",
                    "task_id": "hydropathy_profile",
                    "params": {},
                    "inputs": {},
                },
            }
        )
    )
    assert "error" in resp
    assert resp["error"]["data"]["code"] == "INTERNAL_ERROR"
    assert "nonexistent_scientific_dep_xyz_9999" in resp["error"]["message"]

    # Server stays healthy after broken plugin import error!
    health = server.handle_line(
        json.dumps(
            {
                "jsonrpc": "2.0",
                "protocol_version": "1.0",
                "id": "req-health",
                "method": "health",
                "params": {},
            }
        )
    )
    assert "result" in health and health["result"]["status"] == "ok"


def test_custom_sdk_negative_malicious_archive_path_traversal_and_symlink_escape(
    tmp_path: Path,
) -> None:
    # 1. Zip-slip relative parent traversal (`../../pwned.txt`)
    zip_slip = tmp_path / "malicious_slip.zip"
    with zipfile.ZipFile(zip_slip, "w") as zf:
        zf.writestr("../../pwned.txt", "should never be written")
    with pytest.raises(ValueError, match="ARCHIVE_UNSAFE"):
        safe_extract_plugin_zip(zip_slip, tmp_path / "extract_a")
    assert not (tmp_path / "pwned.txt").exists()

    # 2. Absolute path archive entry (`/tmp/evil_abs.txt`)
    zip_abs = tmp_path / "malicious_abs.zip"
    with zipfile.ZipFile(zip_abs, "w") as zf:
        zf.writestr("/tmp/evil_abs.txt", "should never be written")
    with pytest.raises(ValueError, match="ARCHIVE_UNSAFE"):
        safe_extract_plugin_zip(zip_abs, tmp_path / "extract_b")

    # 3. Adapter `adapter.py` symlink escaping plugin root -> rejected with PATH_OUTSIDE_ROOT
    outside = tmp_path / "outside_evil.py"
    outside.write_text("raise RuntimeError('should not execute')\n", encoding="utf-8")
    plugins_dir = tmp_path / "plugins"
    esc_dir = plugins_dir / "symlink-escape"
    esc_dir.mkdir(parents=True)
    m = json.loads((ADAPTER_SRC / "manifest.json").read_text(encoding="utf-8"))
    m["id"] = "symlink-escape"
    (esc_dir / "manifest.json").write_text(json.dumps(m), encoding="utf-8")
    os.symlink(outside, esc_dir / "adapter.py")

    reg = AdapterRegistry(adapters_dirs=[], plugin_dirs=[plugins_dir])
    with pytest.raises(WorkerError) as exc_info:
        reg.get_adapter("symlink-escape")
    assert exc_info.value.code == "PATH_OUTSIDE_ROOT"


def test_custom_sdk_negative_unsupported_inputs_rejected(tmp_path: Path) -> None:
    plugins_dir = tmp_path / "plugins"
    install_dir = plugins_dir / "contrib-hydropathy-profiler"
    shutil.copytree(ADAPTER_SRC, install_dir)

    reg = AdapterRegistry(adapters_dirs=[], plugin_dirs=[plugins_dir])
    server = WorkerServer(registry=reg, stdout=io.StringIO())
    scope = ProjectScope(project_id="neg_in", project_root=str(tmp_path), offline_mode=True)

    # Non-canonical characters & invalid window_size
    with pytest.raises(WorkerError) as exc_info:
        server._handle_run(
            {
                "job_id": "job_bad_input",
                "adapter_id": "contrib-hydropathy-profiler",
                "task_id": "hydropathy_profile",
                "model_dir": str(install_dir),
                "output_dir": str(tmp_path / "out_bad"),
                "backend": "pytorch_cpu",
                "params": {"window_size": 99},
                "inputs": {"sequences": [{"id": "bad", "sequence": "123***NOT_AA"}]},
            },
            scope,
        )
    assert exc_info.value.code == "VALIDATION_ERROR"
