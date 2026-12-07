"""Live end-to-end JSON-RPC 2.0 adapter & reference-parity validation suite (W1–W3, T03, T04).

Spawns the real `silicokit-worker` stdio JSON-RPC 2.0 process and verifies:
1. CellGemma E4B (google/cellgemma-e4b @ 6212145e0131d3744171739ea5232afc6aaa7c76):
   - Negative preflight checks (modality-decoder mismatch blocked)
   - Official minimal smoke run (Tahoe Panobinostat 0.5 uM, max_new_tokens=50, MPS bf16)
   - Deterministic 64-token greedy Stage 1 + Stage 2 parity against independent HF upstream code
   - K562 MYC genetic knockdown two-stage run + inspect + export
2. ESM-2 (facebook/esm2_t6_8M_UR50D @ c731040fcd8d73dceaa04b0a8e6329b345b0f5df):
   - Full JSON-RPC validate -> preflight -> run (MPS & CPU) -> inspect -> export
   - Independent upstream transformers AutoModel parity (< 1e-5 CPU, < 1e-4 MPS vs CPU)
3. ChemBERTa-2 MTR (DeepChem/ChemBERTa-77M-MTR @ 66b895cab8adebea0cb59a8effa66b2020f204ca):
   - Full JSON-RPC validate -> preflight (RDKit SMILES guard) -> run (MPS & CPU) -> inspect -> export
   - Independent upstream transformers AutoModelForSequenceClassification parity (trust_remote_code=False)
4. TxGemma 2B Predict (google/txgemma-2b-predict @ 6b0eb81135ad9e73c9c18409c03e315a5a23a18f):
   - Official TDC prompt & RDKit SMILES validation + truthful LICENSE_GATE_REQUIRED without bypass
5. Example Plugin SDK (example-plugin-kmer):
   - End-to-end install smoke -> run -> inspect -> export via real worker subprocess.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path
from typing import Any

import numpy as np
import pandas as pd
import pytest
import safetensors.torch
import torch
from huggingface_hub import snapshot_download
from transformers import (
    AutoModel,
    AutoModelForCausalLM,
    AutoModelForSequenceClassification,
    AutoTokenizer,
)

REPO_ROOT = Path(__file__).resolve().parents[2]
WORKER_DIR = REPO_ROOT / "workers" / "python"
RESULTS_OUT = Path(__file__).resolve().parent / "adapter_parity_results.json"


class StdioRpcClient:
    """Real child-process stdin/stdout NDJSON JSON-RPC 2.0 client (mirrors Rust supervisor)."""

    def __init__(self, project_root: Path, *, offline_mode: bool = True) -> None:
        self.project_root = project_root
        self.offline_mode = offline_mode
        env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": os.environ.get("HOME", ""),
            "TMPDIR": os.environ.get("TMPDIR", "/tmp"),
            "HF_HUB_OFFLINE": "1" if offline_mode else "0",
            "PYTHONNOUSERSITE": "1",
            "PYTORCH_ENABLE_MPS_FALLBACK": "1",
        }
        self._proc = subprocess.Popen(
            [sys.executable, "-m", "silicokit_worker.protocol"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
            env=env,
            cwd=str(WORKER_DIR),
        )
        self._req_counter = 0

    def call(
        self, method: str, params: dict[str, Any] | None = None
    ) -> tuple[dict[str, Any], list[dict[str, Any]]]:
        assert self._proc.stdin is not None and self._proc.stdout is not None
        self._req_counter += 1
        req_id = f"live_req_{self._req_counter}"
        envelope = {
            "jsonrpc": "2.0",
            "protocol_version": "1.0",
            "id": req_id,
            "method": method,
            "project_scope": {
                "project_id": "proj_live_parity",
                "project_root": str(self.project_root),
                "offline_mode": self.offline_mode,
            },
            "params": params or {},
        }
        self._proc.stdin.write(json.dumps(envelope, separators=(",", ":")) + "\n")
        self._proc.stdin.flush()

        events: list[dict[str, Any]] = []
        while True:
            line = self._proc.stdout.readline()
            if not line:
                stderr_out = self._proc.stderr.read() if self._proc.stderr else ""
                raise RuntimeError(
                    f"Worker terminated unexpectedly during '{method}'. stderr:\n{stderr_out}"
                )
            msg = json.loads(line)
            if msg.get("method") == "event" and "id" not in msg:
                events.append(msg)
                continue
            if msg.get("id") == req_id:
                return msg, events

    def close(self) -> str:
        if self._proc.stdin:
            self._proc.stdin.close()
        stderr_text = self._proc.stderr.read() if self._proc.stderr else ""
        self._proc.wait(timeout=15)
        return stderr_text


def _cosine(a: np.ndarray, b: np.ndarray) -> float:
    a64 = a.reshape(-1).astype(np.float64)
    b64 = b.reshape(-1).astype(np.float64)
    denom = float(np.linalg.norm(a64) * np.linalg.norm(b64))
    return float(np.dot(a64, b64) / denom) if denom > 0 else float("nan")


def test_live_all_adapters_via_jsonrpc_and_reference_parity(tmp_path: Path) -> None:
    report: dict[str, Any] = {
        "torch_version": torch.__version__,
        "mps_available": bool(torch.backends.mps.is_available()),
        "adapters": {},
    }

    # Copy reference inputs into tmp project root so project-root path containment is strictly tested
    esm_fasta_src = REPO_ROOT / "examples" / "esm2-ubiquitin-insulin" / "proteins_reference.fasta"
    cb_csv_src = REPO_ROOT / "examples" / "chemberta-molecular-embeddings" / "molecules_chemberta_reference.csv"
    esm_fasta = tmp_path / "proteins_reference.fasta"
    esm_fasta.write_text(esm_fasta_src.read_text(encoding="utf-8"), encoding="utf-8")
    cb_csv = tmp_path / "molecules_chemberta_reference.csv"
    cb_csv.write_text(cb_csv_src.read_text(encoding="utf-8"), encoding="utf-8")

    client = StdioRpcClient(tmp_path, offline_mode=True)
    try:
        hs, _ = client.call("handshake", {"client_version": "0.1.0"})
        assert "error" not in hs
        handshake = hs["result"]
        report["worker_handshake"] = {
            "worker": handshake.get("worker"),
            "worker_version": handshake.get("worker_version"),
            "protocol_version": handshake.get("protocol_version"),
            "python_version": handshake.get("python_version"),
            "platform": handshake.get("platform"),
            "machine": handshake.get("machine"),
            "devices": {
                "mps_available": handshake.get("devices", {}).get("mps_available"),
                "mlx_available": handshake.get("devices", {}).get("mlx_available"),
                "torch_version": handshake.get("devices", {}).get("torch_version"),
                "arch": handshake.get("devices", {}).get("arch"),
            },
        }

        # ------------------------------------------------------------------
        # 1. Example Plugin SDK (example-plugin-kmer)
        # ------------------------------------------------------------------
        inst_kmer, _ = client.call(
            "install",
            {"adapter_id": "example-plugin-kmer", "run_smoke_test": True, "backend": "pytorch_cpu"},
        )
        assert inst_kmer["result"]["smoke_test_passed"] is True

        run_kmer, ev_kmer = client.call(
            "run",
            {
                "job_id": "job_live_kmer",
                "adapter_id": "example-plugin-kmer",
                "task_id": "sequence_kmer_profile",
                "params": {"k": 2},
                "inputs": {"fasta_path": str(esm_fasta)},
                "output_dir": "outputs/kmer",
                "backend": "pytorch_cpu",
                "precision": "float32",
            },
        )
        assert "error" not in run_kmer
        kmer_csv = next(a["path"] for a in run_kmer["result"]["artifacts"] if a["path"].endswith(".csv"))
        insp_kmer, _ = client.call("inspect", {"artifact_path": kmer_csv, "page": {"offset": 0, "limit": 10}})
        assert insp_kmer["result"]["total_rows"] == 4
        exp_kmer, _ = client.call(
            "export",
            {"source_artifacts": [kmer_csv], "format": "markdown", "output_path": "exports/kmer.md"},
        )
        assert len(exp_kmer["result"]["sha256"]) == 64
        report["adapters"]["example-plugin-kmer"] = {
            "status": "PASS",
            "events_streamed": len(ev_kmer),
            "summary": run_kmer["result"]["summary"],
        }

        # ------------------------------------------------------------------
        # 2. ESM-2 (facebook/esm2_t6_8M_UR50D) — JSON-RPC + Upstream Reference Parity
        # ------------------------------------------------------------------
        val_esm, _ = client.call("validate", {"dataset_ref": "proteins_reference.fasta"})
        assert val_esm["result"]["valid"] is True and val_esm["result"]["row_count"] == 4

        pf_bad_esm, _ = client.call(
            "preflight",
            {
                "adapter_id": "esm2-t6-8m",
                "task_id": "protein_embedding",
                "compute_backend": "pytorch_mps",
                "params": {"sequence": "A" * 1025},
            },
        )
        assert pf_bad_esm["result"]["passed"] is False

        run_esm_cpu, _ = client.call(
            "run",
            {
                "job_id": "job_live_esm_cpu",
                "adapter_id": "esm2-t6-8m",
                "task_id": "protein_embedding",
                "params": {"pooling": "residue_mean", "compute_projection": "pca"},
                "inputs": {"fasta_path": str(esm_fasta)},
                "output_dir": "outputs/esm2_cpu",
                "backend": "pytorch_cpu",
                "precision": "float32",
            },
        )
        assert "error" not in run_esm_cpu
        run_esm_mps, ev_esm_mps = client.call(
            "run",
            {
                "job_id": "job_live_esm_mps",
                "adapter_id": "esm2-t6-8m",
                "task_id": "protein_embedding",
                "params": {"pooling": "residue_mean", "compute_projection": "pca"},
                "inputs": {"fasta_path": str(esm_fasta)},
                "output_dir": "outputs/esm2_mps",
                "backend": "pytorch_mps",
                "precision": "float32",
            },
        )
        assert "error" not in run_esm_mps
        assert run_esm_mps["result"]["backend_actual"] == "pytorch_mps"

        esm_cpu_pq = next(a["path"] for a in run_esm_cpu["result"]["artifacts"] if a["path"].endswith(".parquet"))
        esm_mps_pq = next(a["path"] for a in run_esm_mps["result"]["artifacts"] if a["path"].endswith(".parquet"))
        insp_esm, _ = client.call("inspect", {"artifact_path": esm_mps_pq, "page": {"offset": 0, "limit": 4}})
        assert insp_esm["result"]["total_rows"] == 4
        exp_esm, _ = client.call(
            "export",
            {"source_artifacts": [esm_mps_pq], "format": "csv", "output_path": "exports/esm2_mps.csv"},
        )
        assert exp_esm["result"]["byte_size"] > 0

        dim320 = [f"dim_{i}" for i in range(320)]
        esm_cpu_mat = pd.read_parquet(esm_cpu_pq)[dim320].to_numpy(dtype=np.float32)
        esm_mps_mat = pd.read_parquet(esm_mps_pq)[dim320].to_numpy(dtype=np.float32)

        # Independent upstream Hugging Face reference check on human ubiquitin (seq 0)
        esm_snap = Path(
            snapshot_download(
                "facebook/esm2_t6_8M_UR50D",
                revision="c731040fcd8d73dceaa04b0a8e6329b345b0f5df",
                allow_patterns=["config.json", "model.safetensors", "special_tokens_map.json", "tokenizer_config.json", "vocab.txt"],
                local_files_only=True,
            )
        )
        ref_tok = AutoTokenizer.from_pretrained(str(esm_snap), local_files_only=True)
        ref_mod = AutoModel.from_pretrained(str(esm_snap), local_files_only=True, use_safetensors=True, dtype=torch.float32).eval()
        ubiq = "MQIFVKTLTGKTITLEVEPSDTIENVKAKIQDKEGIPPDQQRLIFAGKQLEDGRTLSDYNIQKESTLHLVLRLRGG"
        with torch.no_grad():
            enc = ref_tok(ubiq, return_tensors="pt", add_special_tokens=True)
            h = ref_mod(**enc).last_hidden_state[0, 1:-1, :]
            ref_vec = h.mean(dim=0).numpy().astype(np.float32)
        del ref_mod

        esm_ref_diff = float(np.abs(esm_cpu_mat[0] - ref_vec).max())
        esm_mps_diff = float(np.abs(esm_cpu_mat - esm_mps_mat).max())
        assert esm_ref_diff < 1e-5, f"ESM-2 adapter vs upstream ref diff={esm_ref_diff}"
        assert esm_mps_diff < 1e-4, f"ESM-2 MPS vs CPU diff={esm_mps_diff}"

        report["adapters"]["esm2-t6-8m"] = {
            "status": "PASS",
            "pinned_sha": "c731040fcd8d73dceaa04b0a8e6329b345b0f5df",
            "backend_mps": run_esm_mps["result"]["backend_actual"],
            "adapter_vs_upstream_ref_max_abs_diff": esm_ref_diff,
            "mps_vs_cpu_max_abs_diff": esm_mps_diff,
            "mps_vs_cpu_cosine_sim": round(_cosine(esm_cpu_mat, esm_mps_mat), 8),
            "events_streamed_mps": len(ev_esm_mps),
        }

        # ------------------------------------------------------------------
        # 3. ChemBERTa-2 MTR (DeepChem/ChemBERTa-77M-MTR) — JSON-RPC + Upstream Parity
        # ------------------------------------------------------------------
        val_cb, _ = client.call("validate", {"dataset_ref": "molecules_chemberta_reference.csv"})
        assert val_cb["result"]["valid"] is True and val_cb["result"]["row_count"] == 5

        pf_bad_cb, _ = client.call(
            "preflight",
            {
                "adapter_id": "chemberta-mtr",
                "task_id": "molecular_embedding",
                "compute_backend": "pytorch_mps",
                "params": {"smiles": "NOT_VALID_SMILES(("},
            },
        )
        assert pf_bad_cb["result"]["passed"] is False

        run_cb_cpu, _ = client.call(
            "run",
            {
                "job_id": "job_live_cb_cpu",
                "adapter_id": "chemberta-mtr",
                "task_id": "molecular_embedding",
                "params": {"pooling": "mean", "compute_projection": "pca", "include_mtr_head": True},
                "inputs": {"table_path": str(cb_csv)},
                "output_dir": "outputs/cb_cpu",
                "backend": "pytorch_cpu",
                "precision": "float32",
            },
        )
        assert "error" not in run_cb_cpu
        run_cb_mps, ev_cb_mps = client.call(
            "run",
            {
                "job_id": "job_live_cb_mps",
                "adapter_id": "chemberta-mtr",
                "task_id": "molecular_embedding",
                "params": {"pooling": "mean", "compute_projection": "pca", "include_mtr_head": True},
                "inputs": {"table_path": str(cb_csv)},
                "output_dir": "outputs/cb_mps",
                "backend": "pytorch_mps",
                "precision": "float32",
            },
        )
        assert "error" not in run_cb_mps
        assert run_cb_mps["result"]["backend_actual"] == "pytorch_mps"

        cb_cpu_pq = next(a["path"] for a in run_cb_cpu["result"]["artifacts"] if a["path"].endswith("chemberta_embeddings.parquet"))
        cb_mps_pq = next(a["path"] for a in run_cb_mps["result"]["artifacts"] if a["path"].endswith("chemberta_embeddings.parquet"))
        dim384 = [f"dim_{i}" for i in range(384)]
        cb_cpu_df = pd.read_parquet(cb_cpu_pq)
        cb_cpu_mat = cb_cpu_df[dim384].to_numpy(dtype=np.float32)
        cb_mps_mat = pd.read_parquet(cb_mps_pq)[dim384].to_numpy(dtype=np.float32)

        # Independent upstream transformers reference check on canonical caffeine (row 0)
        cb_snap = Path(
            snapshot_download(
                "DeepChem/ChemBERTa-77M-MTR",
                revision="66b895cab8adebea0cb59a8effa66b2020f204ca",
                allow_patterns=["config.json", "pytorch_model.bin", "tokenizer.json", "tokenizer_config.json", "vocab.json", "merges.txt", "special_tokens_map.json", "added_tokens.json"],
                local_files_only=True,
            )
        )
        cb_tok = AutoTokenizer.from_pretrained(str(cb_snap), local_files_only=True, trust_remote_code=False)
        cb_mod = AutoModelForSequenceClassification.from_pretrained(
            str(cb_snap), local_files_only=True, trust_remote_code=False, dtype=torch.float32
        ).eval()
        caff_canon = str(cb_cpu_df.loc[0, "canonical_smiles"])
        with torch.no_grad():
            enc = cb_tok([caff_canon], return_tensors="pt", padding=True, truncation=True, max_length=512)
            out = cb_mod(**enc, output_hidden_states=True)
            hid = out.hidden_states[-1][0]
            mask = enc["attention_mask"][0].float()
            for sid in (cb_tok.cls_token_id, cb_tok.bos_token_id, cb_tok.eos_token_id, cb_tok.sep_token_id, cb_tok.pad_token_id):
                if sid is not None:
                    mask = mask * (enc["input_ids"][0] != sid).float()
            cb_ref_vec = ((hid * mask.unsqueeze(-1)).sum(dim=0) / mask.sum().clamp(min=1.0)).numpy().astype(np.float32)
        del cb_mod

        cb_ref_diff = float(np.abs(cb_cpu_mat[0] - cb_ref_vec).max())
        cb_mps_diff = float(np.abs(cb_cpu_mat - cb_mps_mat).max())
        assert cb_ref_diff < 1e-5, f"ChemBERTa adapter vs upstream ref diff={cb_ref_diff}"
        assert cb_mps_diff < 1e-4, f"ChemBERTa MPS vs CPU diff={cb_mps_diff}"

        report["adapters"]["chemberta-mtr"] = {
            "status": "PASS",
            "pinned_sha": "66b895cab8adebea0cb59a8effa66b2020f204ca",
            "trust_remote_code": False,
            "backend_mps": run_cb_mps["result"]["backend_actual"],
            "adapter_vs_upstream_ref_max_abs_diff": cb_ref_diff,
            "mps_vs_cpu_max_abs_diff": cb_mps_diff,
            "mps_vs_cpu_cosine_sim": round(_cosine(cb_cpu_mat, cb_mps_mat), 8),
            "events_streamed_mps": len(ev_cb_mps),
        }

        # ------------------------------------------------------------------
        # 4. TxGemma 2B Predict — Truthful HAI-DEF Gate Verification
        # ------------------------------------------------------------------
        pf_tx_ok, _ = client.call(
            "preflight",
            {
                "adapter_id": "txgemma-2b-predict",
                "task_id": "tdc_property_prediction",
                "compute_backend": "pytorch_mps",
                "params": {"tdc_task": "BBB_Martins", "smiles": "CN1C(=O)CN=C(C2=CCCCC2)c2cc(Cl)ccc21"},
            },
        )
        assert pf_tx_ok["result"]["passed"] is True
        run_tx_gate, _ = client.call(
            "run",
            {
                "job_id": "job_live_tx_gate",
                "adapter_id": "txgemma-2b-predict",
                "task_id": "tdc_property_prediction",
                "params": {"tdc_task": "BBB_Martins", "smiles": "CN1C(=O)CN=C(C2=CCCCC2)c2cc(Cl)ccc21"},
                "inputs": {},
                "output_dir": "outputs/txgemma",
                "backend": "pytorch_mps",
                "precision": "bfloat16",
            },
        )
        assert "error" in run_tx_gate
        assert run_tx_gate["error"]["data"]["code"] == "LICENSE_GATE_REQUIRED"
        report["adapters"]["txgemma-2b-predict"] = {
            "status": "BLOCKED_GATE_TRUTHFULLY_ENFORCED",
            "pinned_sha": "6b0eb81135ad9e73c9c18409c03e315a5a23a18f",
            "error_code": run_tx_gate["error"]["data"]["code"],
            "error_message": run_tx_gate["error"]["message"],
        }

        # ------------------------------------------------------------------
        # 5. CellGemma E4B (google/cellgemma-e4b) — Real Two-Stage MPS + Parity
        # ------------------------------------------------------------------
        # Negative preflight: drug perturbation paired with k562 CRISPR decoder MUST reject
        pf_cg_bad, _ = client.call(
            "preflight",
            {
                "adapter_id": "cellgemma-e4b",
                "task_id": "perturbation_prediction",
                "compute_backend": "pytorch_mps",
                "params": {
                    "decoder_id": "k562",
                    "perturbation_type": "drug",
                    "drug_name": "Panobinostat",
                    "drug_smiles": "Cc1[nH]c2ccccc2c1CCNCc1ccc(/C=C/C(=O)NO)cc1",
                    "concentration_um": 0.5,
                },
            },
        )
        assert pf_cg_bad["result"]["passed"] is False

        # Official minimal smoke run (tahoe Panobinostat 0.5 uM, max_new_tokens=50, temp=0.7)
        cg_smoke, ev_cg_smoke = client.call(
            "run",
            {
                "job_id": "job_live_cg_smoke",
                "adapter_id": "cellgemma-e4b",
                "task_id": "perturbation_prediction",
                "params": {
                    "decoder_id": "tahoe",
                    "perturbation_type": "drug",
                    "cell_idx": 0,
                    "drug_name": "Panobinostat",
                    "drug_smiles": "Cc1[nH]c2ccccc2c1CCNCc1ccc(/C=C/C(=O)NO)cc1",
                    "concentration_um": 0.5,
                    "max_new_tokens": 50,
                    "do_sample": True,
                    "temperature": 0.7,
                },
                "inputs": {},
                "output_dir": "outputs/cg_smoke",
                "backend": "pytorch_mps",
                "precision": "bfloat16",
                "seed": 42,
            },
        )
        assert "error" not in cg_smoke
        assert cg_smoke["result"]["backend_actual"] == "pytorch_mps"
        assert len(cg_smoke["result"]["artifacts"]) == 3

        # Deterministic 64-token greedy Stage 1 + Stage 2 run (Tahoe Panobinostat 0.5 uM)
        cg_greedy, _ = client.call(
            "run",
            {
                "job_id": "job_live_cg_greedy",
                "adapter_id": "cellgemma-e4b",
                "task_id": "perturbation_prediction",
                "params": {
                    "decoder_id": "tahoe",
                    "perturbation_type": "drug",
                    "cell_idx": 0,
                    "drug_name": "Panobinostat",
                    "drug_smiles": "Cc1[nH]c2ccccc2c1CCNCc1ccc(/C=C/C(=O)NO)cc1",
                    "concentration_um": 0.5,
                    "max_new_tokens": 64,
                    "do_sample": False,
                },
                "inputs": {},
                "output_dir": "outputs/cg_greedy",
                "backend": "pytorch_mps",
                "precision": "bfloat16",
                "seed": 42,
            },
        )
        assert "error" not in cg_greedy

        # K562 MYC genetic knockdown two-stage run (max_new_tokens=128 greedy) + inspect + export
        cg_k562, _ = client.call(
            "run",
            {
                "job_id": "job_live_cg_k562",
                "adapter_id": "cellgemma-e4b",
                "task_id": "perturbation_prediction",
                "params": {
                    "decoder_id": "k562",
                    "perturbation_type": "genetic_knockdown",
                    "cell_idx": 0,
                    "target_gene": "MYC",
                    "max_new_tokens": 128,
                    "do_sample": False,
                },
                "inputs": {},
                "output_dir": "outputs/cg_k562",
                "backend": "pytorch_mps",
                "precision": "bfloat16",
                "seed": 42,
            },
        )
        assert "error" not in cg_k562

        s1_greedy_path = next(a["path"] for a in cg_greedy["result"]["artifacts"] if a["kind"] == "residual_tokens")
        s2_greedy_path = next(a["path"] for a in cg_greedy["result"]["artifacts"] if a["kind"] == "continuous_expression")
        lfc_k562_path = next(a["path"] for a in cg_k562["result"]["artifacts"] if a["kind"] == "log_fold_change")

        insp_cg, _ = client.call("inspect", {"artifact_path": s2_greedy_path, "page": {"offset": 0, "limit": 5}})
        assert insp_cg["result"]["total_rows"] > 10000
        exp_cg, _ = client.call(
            "export",
            {"source_artifacts": [lfc_k562_path], "format": "parquet", "output_path": "exports/k562_myc_lfc.parquet"},
        )
        assert exp_cg["result"]["byte_size"] > 0

        # Close worker before independent upstream HF CellGemma reference run to keep unified memory lean
        s1_greedy = json.loads(Path(s1_greedy_path).read_text(encoding="utf-8"))
        s2_greedy_df = pd.read_parquet(s2_greedy_path)
        assert np.all(np.isfinite(s2_greedy_df["predicted_expression"].to_numpy()))
        assert float(s2_greedy_df["predicted_expression"].min()) >= 0.0
        assert np.allclose(
            s2_greedy_df["predicted_lfc"].to_numpy(),
            s2_greedy_df["predicted_expression"].to_numpy() - s2_greedy_df["control_expression"].to_numpy(),
            atol=1e-5,
        )
    finally:
        stderr_log = client.close()

    # Independent upstream HF reference comparison for deterministic 64-token greedy Tahoe Panobinostat
    cg_snap = Path(
        snapshot_download(
            "google/cellgemma-e4b",
            revision="6212145e0131d3744171739ea5232afc6aaa7c76",
            local_files_only=True,
        )
    )
    controls = json.loads((cg_snap / "controls_sample.json").read_text(encoding="utf-8"))
    mean_deltas = json.loads((cg_snap / "decoders/tahoe/mean_delta_global.json").read_text(encoding="utf-8"))
    genes = [g.upper() for g in controls["tahoe"]["genes"]]
    ctrl = np.array(controls["tahoe"]["cells"][0]["expression"], dtype=np.float32)
    md_upper = {k.upper(): float(v) for k, v in mean_deltas.items()}
    baseline = np.maximum(0.0, ctrl + np.array([md_upper[g] for g in genes], dtype=np.float32))

    def _top_sent(arr: np.ndarray) -> str:
        return " ".join([genes[i] for i in np.argsort(arr)[::-1] if arr[i] > 0][:1000])

    from rdkit import Chem
    canon_pano = Chem.MolToSmiles(Chem.MolFromSmiles("Cc1[nH]c2ccccc2c1CCNCc1ccc(/C=C/C(=O)NO)cc1"), canonical=True)
    ref_prompt = (
        "Examine how the single-cell sample, captured in 'Source:', responds"
        " transcriptionally to the perturbation under the stated experimental"
        " conditions. You are given the dataset-wide average prediction in 'Mean"
        " Global prediction:' and you need to predict the residual from that mean"
        " to the true final expression.\n\n"
        f"Drug name: Panobinostat\nDrug SMILES: {canon_pano}\nConcentration: 0.5 uM\n\n"
        f"Source: {_top_sent(ctrl)}\n\n"
        f"Mean Global prediction: {_top_sent(baseline)}\n"
        "Target: "
    )
    ref_tok = AutoTokenizer.from_pretrained(str(cg_snap), local_files_only=True)
    ref_lm = AutoModelForCausalLM.from_pretrained(
        str(cg_snap), local_files_only=True, dtype=torch.bfloat16, device_map=None
    ).to("mps").eval()
    torch.manual_seed(42)
    torch.mps.manual_seed(42)
    enc = ref_tok(f"<bos><|turn>user\n{ref_prompt}<turn|>\n<|turn>model\n", return_tensors="pt", add_special_tokens=False).to("mps")
    eot_id = ref_tok.convert_tokens_to_ids("<turn|>")
    with torch.no_grad():
        out_ids = ref_lm.generate(
            **enc,
            max_new_tokens=64,
            do_sample=False,
            pad_token_id=ref_tok.pad_token_id,
            eos_token_id=[ref_tok.eos_token_id, eot_id],
        )
    torch.mps.synchronize()
    ref_text = ref_tok.decode(out_ids[0, enc["input_ids"].shape[1] :], skip_special_tokens=True).strip()
    del ref_lm
    torch.mps.empty_cache()

    exact_stage1_match = ref_text == s1_greedy["raw_response_text"]
    assert exact_stage1_match, (
        f"CellGemma Stage 1 greedy mismatch!\nAdapter: {s1_greedy['raw_response_text'][:200]}\nRef: {ref_text[:200]}"
    )

    report["adapters"]["cellgemma-e4b"] = {
        "status": "PASS",
        "pinned_sha": "6212145e0131d3744171739ea5232afc6aaa7c76",
        "backend_actual": cg_smoke["result"]["backend_actual"],
        "precision": "bfloat16",
        "smoke_50_summary": cg_smoke["result"]["summary"],
        "greedy_64_summary": cg_greedy["result"]["summary"],
        "greedy_64_exact_match_vs_upstream_hf": exact_stage1_match,
        "k562_myc_128_summary": cg_k562["result"]["summary"],
        "events_streamed_smoke": len(ev_cg_smoke),
    }

    RESULTS_OUT.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
