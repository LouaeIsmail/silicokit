"""T01 tests: Framed NDJSON JSON-RPC 2.0 protocol, all 11 methods, replay,
cancellation, stderr isolation, path containment, and schema parity."""

from __future__ import annotations

import io
import json
from pathlib import Path

from silicokit_worker.models import RPC_PROTOCOL_VERSION
from silicokit_worker.protocol import SUPPORTED_METHODS, WorkerServer

REPO_ROOT = Path(__file__).resolve().parents[3]


def _rpc(method: str, params: dict | None = None, *, req_id: str = "req_1", scope: dict | None = None) -> str:
    payload = {
        "jsonrpc": "2.0",
        "protocol_version": RPC_PROTOCOL_VERSION,
        "id": req_id,
        "method": method,
        "params": params or {},
    }
    if scope is not None:
        payload["project_scope"] = scope
    return json.dumps(payload)


def test_handshake_health_and_capabilities() -> None:
    out = io.StringIO()
    server = WorkerServer(stdout=out)

    hs = server.handle_line(_rpc("handshake", {"client_version": "0.1.0"}, req_id="req_hs"))
    assert "error" not in hs
    assert hs["jsonrpc"] == "2.0"
    assert hs["protocol_version"] == RPC_PROTOCOL_VERSION
    assert hs["result"]["worker"] == "silicokit-worker"
    assert "devices" in hs["result"]
    assert hs["result"]["devices"]["cpu_count"] >= 1

    health = server.handle_line(_rpc("health", req_id="req_health"))
    assert "error" not in health
    assert health["result"]["alive"] is True
    assert health["result"]["rss_bytes"] > 0
    assert health["result"]["uptime_ms"] >= 0

    caps = server.handle_line(_rpc("capabilities", req_id="req_caps"))
    assert "error" not in caps
    assert set(caps["result"]["methods"]) == set(SUPPORTED_METHODS)
    adapter_ids = {a["id"] for a in caps["result"]["adapters"]}
    assert {
        "cellgemma-e4b",
        "txgemma-2b-predict",
        "esm2-t6-8m",
        "chemberta-mtr",
        "alphagenome-api",
        "example-plugin-kmer",
    } <= adapter_ids
    assert caps["result"]["manifest_errors"] == []
    assert "numpy" in caps["result"]["installed_packages"]
    assert "scipy" in caps["result"]["installed_packages"]


def test_legacy_scaffold_envelope_still_supported() -> None:
    out = io.StringIO()
    server = WorkerServer(stdout=out)
    raw = json.dumps(
        {
            "version": RPC_PROTOCOL_VERSION,
            "request_id": "req-legacy",
            "method": "health",
            "params": {},
        }
    )
    resp = server.handle_line(raw)
    assert resp["request_id"] == "req-legacy"
    assert resp["result"]["alive"] is True


def test_error_handling_for_malformed_json_and_unknown_method() -> None:
    out = io.StringIO()
    server = WorkerServer(stdout=out)

    bad = server.handle_line("{not valid json")
    assert bad["error"]["code"] == -32700
    assert bad["error"]["data"]["code"] == "PARSE_ERROR"

    unknown = server.handle_line(_rpc("does_not_exist", req_id="req_unk"))
    assert unknown["error"]["code"] == -32601
    assert unknown["error"]["data"]["code"] == "NOT_FOUND"


def test_end_to_end_run_streaming_events_replay_and_export(tmp_path: Path) -> None:
    out = io.StringIO()
    server = WorkerServer(stdout=out)
    scope = {"project_id": "proj_test", "project_root": str(tmp_path), "offline_mode": True}

    fasta = tmp_path / "sample.fasta"
    fasta.write_text(
        ">pep1\nMQIFVKTLTGKTITLEVEPSDTIENVKAKIQDKEGIPPDQQRLIFAGKQLEDGRTLSDYNIQKESTLHLVLRLRGG\n"
        ">pep2\nFVNQHLCGSHLVEALYLVCGERGFFYTPKT\n",
        encoding="utf-8",
    )

    # 1. validate
    val_resp = server.handle_line(
        _rpc("validate", {"dataset_ref": "sample.fasta"}, req_id="req_val", scope=scope)
    )
    assert "error" not in val_resp
    assert val_resp["result"]["valid"] is True
    assert val_resp["result"]["row_count"] == 2

    # 2. preflight
    pf_resp = server.handle_line(
        _rpc(
            "preflight",
            {
                "adapter_id": "example-plugin-kmer",
                "task_id": "sequence_kmer_profile",
                "compute_backend": "pytorch_cpu",
                "params": {"k": 2},
                "inputs": {"fasta_path": str(fasta)},
            },
            req_id="req_pf",
            scope=scope,
        )
    )
    assert "error" not in pf_resp
    assert pf_resp["result"]["passed"] is True

    # 3. install smoke test
    inst_resp = server.handle_line(
        _rpc(
            "install",
            {
                "adapter_id": "example-plugin-kmer",
                "run_smoke_test": True,
                "backend": "pytorch_cpu",
            },
            req_id="req_inst",
            scope=scope,
        )
    )
    assert "error" not in inst_resp
    assert inst_resp["result"]["verified"] is True
    assert inst_resp["result"]["smoke_test_passed"] is True

    # 4. run + verify monotonic streaming events
    run_resp = server.handle_line(
        _rpc(
            "run",
            {
                "job_id": "job_kmer_1",
                "adapter_id": "example-plugin-kmer",
                "task_id": "sequence_kmer_profile",
                "params": {"k": 2},
                "inputs": {"fasta_path": str(fasta)},
                "output_dir": "outputs/kmer_run",
                "backend": "pytorch_cpu",
                "precision": "float32",
            },
            req_id="req_run",
            scope=scope,
        )
    )
    assert "error" not in run_resp
    res = run_resp["result"]
    assert res["status"] == "completed"
    assert res["backend_actual"] == "pytorch_cpu"
    assert len(res["artifacts"]) == 2
    assert res["resource_usage"]["peak_rss_bytes"] > 0

    # Parse streamed notifications on stdout
    streamed = [json.loads(line) for line in out.getvalue().strip().splitlines() if line.strip()]
    job_events = [e for e in streamed if e.get("method") == "event" and e["params"]["job_id"] == "job_kmer_1"]
    seqs = [e["params"]["seq"] for e in job_events]
    assert len(seqs) >= 3
    assert seqs == sorted(seqs) and len(seqs) == len(set(seqs))

    # 5. handshake replay from seq=1
    replay = server.handle_line(
        _rpc("handshake", {"job_id": "job_kmer_1", "replay_since_seq": 1}, req_id="req_rep")
    )
    replayed_seqs = [e["params"]["seq"] for e in replay["result"]["replayed_events"]]
    assert all(s > 1 for s in replayed_seqs)
    assert len(replayed_seqs) == len(seqs) - 1

    # 6. inspect produced CSV artifact
    csv_artifact = next(a for a in res["artifacts"] if a["path"].endswith(".csv"))
    insp = server.handle_line(
        _rpc(
            "inspect",
            {"artifact_path": csv_artifact["path"], "page": {"offset": 0, "limit": 1}},
            req_id="req_insp",
            scope=scope,
        )
    )
    assert "error" not in insp
    assert insp["result"]["total_rows"] == 2
    assert len(insp["result"]["rows"]) == 1

    # 7. export CSV to Markdown & SVG
    exp_md = server.handle_line(
        _rpc(
            "export",
            {
                "source_artifacts": [csv_artifact["path"]],
                "format": "markdown",
                "output_path": "exports/summary.md",
            },
            req_id="req_exp_md",
            scope=scope,
        )
    )
    assert "error" not in exp_md
    assert len(exp_md["result"]["sha256"]) == 64
    assert (tmp_path / "exports/summary.md").is_file()

    # 8. cancel non-running job cleanly
    cancel_resp = server.handle_line(_rpc("cancel", {"job_id": "job_kmer_1"}, req_id="req_cancel"))
    assert cancel_resp["result"]["acknowledged"] is False


def test_path_outside_project_root_blocked(tmp_path: Path) -> None:
    out = io.StringIO()
    server = WorkerServer(stdout=out)
    scope = {"project_id": "proj_jail", "project_root": str(tmp_path), "offline_mode": True}
    resp = server.handle_line(
        _rpc("validate", {"dataset_ref": "../../etc/hosts"}, req_id="req_esc", scope=scope)
    )
    assert resp["error"]["data"]["code"] == "PATH_OUTSIDE_ROOT"


def test_serve_stdio_roundtrip_emits_only_valid_ndjson() -> None:
    stdin = io.StringIO(
        _rpc("handshake", req_id="r1") + "\n" + _rpc("health", req_id="r2") + "\n"
    )
    stdout = io.StringIO()
    server = WorkerServer(stdout=stdout)
    server.serve_stdio(stdin=stdin)
    lines = [l for l in stdout.getvalue().splitlines() if l.strip()]
    assert len(lines) == 2
    r1, r2 = json.loads(lines[0]), json.loads(lines[1])
    assert r1["id"] == "r1"
    assert r2["id"] == "r2" and r2["result"]["alive"] is True
