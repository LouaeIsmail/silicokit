"""Adapter registry metadata, model preflight, coverage, and fixture integrity checks."""

from __future__ import annotations

import json
from pathlib import Path

import httpx
import numpy as np
import pytest
import torch

from silicokit_worker.adapter_base import (
    AdapterContext,
    CallbackProgressEmitter,
    ThreadCancelToken,
    WorkerError,
)
from silicokit_worker.data.discovery import (
    COVERAGE_NON_NOVELTY_DISCLAIMER,
    search_coverage_catalog,
)
from silicokit_worker.registry import AdapterRegistry
from silicokit_worker.telemetry import sha256_file

REPO_ROOT = Path(__file__).resolve().parents[3]


def test_registry_manifests_match_public_files_and_api_model_has_no_weights() -> None:
    registry = AdapterRegistry()
    assert registry.load_errors == []
    manifests = {m["id"]: m for m in registry.list_manifests()}
    required = {
        "cellgemma-e4b",
        "txgemma-2b-predict",
        "esm2-t6-8m",
        "chemberta-mtr",
        "alphagenome-api",
        "example-plugin-kmer",
    }
    assert required <= set(manifests)

    # Ensure the registry exposes the checked-in public manifests faithfully.
    for adapter_id in ("cellgemma-e4b", "txgemma-2b-predict", "esm2-t6-8m", "chemberta-mtr"):
        expected = json.loads(
            (REPO_ROOT / "adapters" / adapter_id / "manifest.json").read_text(encoding="utf-8")
        )
        actual = manifests[adapter_id]
        assert actual["upstream_repo_id"] == expected["upstream_repo_id"]
        expected_revision = expected["revisions"][0]
        actual_revision = actual["revisions"][0]
        assert actual_revision["upstream_ref"] == expected_revision["upstream_ref"]
        assert len(actual_revision["upstream_ref"]) == 40
        assert all(char in "0123456789abcdef" for char in actual_revision["upstream_ref"].lower())

        expected_files = {
            file_spec["relative_path"]: (file_spec["byte_size"], file_spec["sha256"])
            for file_spec in expected_revision["files"]
        }
        actual_files = {
            file_spec["relative_path"]: (file_spec["byte_size"], file_spec["sha256"])
            for file_spec in actual_revision["files"]
        }
        assert actual_files == expected_files
        assert actual_files
        for byte_size, digest in actual_files.values():
            assert byte_size > 0
            assert len(digest) == 64
            assert all(char in "0123456789abcdef" for char in digest.lower())

    # Hosted API models declare no local weights.
    alphagenome = manifests["alphagenome-api"]
    assert alphagenome["execution_mode"] == "hosted_api"
    assert alphagenome["license_gate"] == "external_api_key"
    assert alphagenome["revisions"][0]["files"] == []


def test_cellgemma_preflight_and_stage2_decoder_math() -> None:
    registry = AdapterRegistry()
    cg = registry.get_adapter("cellgemma-e4b")

    # Valid Tahoe drug preflight
    ok = cg.preflight(
        "perturbation_prediction",
        {
            "decoder_id": "tahoe",
            "perturbation_type": "drug",
            "drug_name": "Panobinostat",
            "drug_smiles": "Cc1[nH]c2ccccc2c1CCNCc1ccc(/C=C/C(=O)NO)cc1",
            "concentration_um": 0.5,
        },
        {},
        "pytorch_mps",
    )
    assert ok["passed"] is True

    # Invalid modality-decoder pairing (drug on k562 CRISPR decoder) MUST fail!
    bad_pair = cg.preflight(
        "perturbation_prediction",
        {
            "decoder_id": "k562",
            "perturbation_type": "drug",
            "drug_name": "Panobinostat",
            "drug_smiles": "Cc1[nH]c2ccccc2c1CCNCc1ccc(/C=C/C(=O)NO)cc1",
            "concentration_um": 0.5,
        },
        {},
        "pytorch_mps",
    )
    assert bad_pair["passed"] is False
    assert any(d["rule_id"] == "CG-MODALITY-DECODER-MISMATCH" for d in bad_pair["diagnostics"])

    # Unsupported decoder rejected
    bad_dec = cg.preflight(
        "perturbation_prediction",
        {"decoder_id": "nonexistent_context", "perturbation_type": "drug", "drug_name": "X", "drug_smiles": "CCO", "concentration_um": 1.0},
        {},
        "pytorch_cpu",
    )
    assert bad_dec["passed"] is False

    # Blanket quantization blocked (PLE protection)
    bad_quant = cg.preflight(
        "perturbation_prediction",
        {
            "decoder_id": "tahoe",
            "perturbation_type": "drug",
            "drug_name": "Panobinostat",
            "drug_smiles": "CCO",
            "concentration_um": 0.5,
            "precision": "int8_ple_safe",
        },
        {},
        "pytorch_mps",
    )
    assert bad_quant["passed"] is False

    # Exact Stage 2 ExpressionDecoder finite & non-negative math test
    mod = cg.__class__.__module__
    cg_mod = __import__(mod, fromlist=["ExpressionDecoder", "reconstruct_stage2"])
    torch.manual_seed(0)
    dec = cg_mod.ExpressionDecoder(input_dim=12, hidden_dims=[16, 8]).eval()
    genes = ["TP53", "MYC", "GAPDH", "ACTB"]
    ctrl = np.array([1.2, 2.5, 4.0, 3.5], dtype=np.float32)
    mean_d = {"TP53": 0.1, "MYC": -0.2, "GAPDH": 0.0, "ACTB": 0.05}
    rec = cg_mod.reconstruct_stage2("+TP53 -MYC +FAKEGENE_OOV", genes, ctrl, mean_d, dec, device="cpu")
    assert rec["up_genes"] == ["TP53"]
    assert rec["down_genes"] == ["MYC"]
    assert rec["dropped_oov_tokens"] == 1
    assert np.all(np.isfinite(rec["predicted_expr"]))
    assert float(rec["predicted_expr"].min()) >= 0.0
    assert np.allclose(rec["predicted_lfc"], rec["predicted_expr"] - ctrl, atol=1e-6)


def test_txgemma_smiles_prompt_parser_and_gate(tmp_path: Path) -> None:
    registry = AdapterRegistry()
    tx = registry.get_adapter("txgemma-2b-predict")
    tx_mod = __import__(tx.__class__.__module__, fromlist=["build_tdc_prompt", "parse_tdc_output"])

    # Valid & invalid SMILES preflight
    ok = tx.preflight(
        "tdc_property_prediction",
        {"tdc_task": "BBB_Martins", "smiles": "CN1C(=O)CN=C(C2=CCCCC2)c2cc(Cl)ccc21"},
        {},
        "pytorch_cpu",
    )
    assert ok["passed"] is True

    bad = tx.preflight(
        "tdc_property_prediction",
        {"tdc_task": "BBB_Martins", "smiles": "NOT_A_VALID_SMILES((("},
        {},
        "pytorch_cpu",
    )
    assert bad["passed"] is False

    # Official TDC prompt format & parsers
    prompt = tx_mod.build_tdc_prompt("BBB_Martins", "CN1C(=O)CN=C(C2=CCCCC2)c2cc(Cl)ccc21")
    assert "Drug SMILES: CN1C(=O)CN=C(C2=CCCCC2)c2cc(Cl)ccc21" in prompt
    assert prompt.endswith("Answer:")

    bbb_b = tx_mod.parse_tdc_output("BBB_Martins", " (B)\n")
    assert bbb_b["parsed"] is True and bbb_b["label"] == "(B)" and bbb_b["unit"] == "binary_class"

    sol = tx_mod.parse_tdc_output("Solubility_AqSolDB", "-2.84 logS")
    assert sol["parsed"] is True and sol["value_num"] == pytest.approx(-2.84)
    assert sol["unit"] == "logS_mol_per_L"

    # Truthful gate error when weights are absent (NEVER fake predictions!)
    ctx = AdapterContext(
        job_id="tx_gate_test",
        project_root=tmp_path,
        model_dir=None,
        output_dir=tmp_path / "out",
        offline_mode=True,
        backend_requested="pytorch_cpu",
        precision="bfloat16",
        seed=42,
        cancel=ThreadCancelToken(),
        progress=CallbackProgressEmitter(),
    )
    with pytest.raises(WorkerError) as exc:
        tx.run(ctx, "tdc_property_prediction", {"tdc_task": "BBB_Martins", "smiles": "CCO"}, {})
    assert exc.value.code == "LICENSE_GATE_REQUIRED"


def test_esm2_and_chemberta_and_alphagenome_preflight(tmp_path: Path) -> None:
    registry = AdapterRegistry()

    # ESM-2 length & alphabet guards
    esm = registry.get_adapter("esm2-t6-8m")
    assert esm.preflight("protein_embedding", {"sequence": "MQIFVKTLTG"}, {}, "pytorch_cpu")["passed"] is True
    assert esm.preflight("protein_embedding", {"sequence": "MQIFV*TLTG"}, {}, "pytorch_cpu")["passed"] is False
    assert esm.preflight("protein_embedding", {"sequence": "A" * 1025}, {}, "pytorch_cpu")["passed"] is False
    assert esm.preflight(
        "protein_embedding", {"sequence": "A" * 1025, "length_policy": "truncate_1022"}, {}, "pytorch_cpu"
    )["passed"] is True

    # ChemBERTa RDKit SMILES validation
    cb = registry.get_adapter("chemberta-mtr")
    assert cb.preflight("molecular_embedding", {"smiles": "CC(=O)Oc1ccccc1C(=O)O"}, {}, "pytorch_cpu")["passed"] is True
    assert cb.preflight("molecular_embedding", {"smiles": "INVALID_SMILES["}, {}, "pytorch_cpu")["passed"] is False

    # AlphaGenome terms, window size, offline gate, and mocked API execution
    ag_manifest = REPO_ROOT / "adapters" / "alphagenome-api" / "manifest.json"
    ag_adapter = registry.get_adapter("alphagenome-api")
    assert (
        ag_adapter.preflight(
            "genomic_track_prediction",
            {"assembly": "GRCh38", "chromosome": "chr22", "start": 0, "end": 16384, "non_commercial_terms_accepted": False},
            {},
            "hosted_api",
        )["passed"]
        is False
    )
    assert (
        ag_adapter.preflight(
            "genomic_track_prediction",
            {"assembly": "GRCh38", "chromosome": "chr22", "start": 0, "end": 5000, "non_commercial_terms_accepted": True},
            {},
            "hosted_api",
        )["passed"]
        is False
    )
    assert (
        ag_adapter.preflight(
            "genomic_track_prediction",
            {"assembly": "GRCh38", "chromosome": "chr22", "start": 0, "end": 16384, "non_commercial_terms_accepted": True},
            {},
            "hosted_api",
        )["passed"]
        is True
    )

    # Mocked HTTP AlphaGenome execution succeeds when online + scoped key provided
    mock_transport = httpx.MockTransport(
        lambda req: httpx.Response(200, json={"tracks": {"RNA_SEQ": [0.1, 0.2, 0.3]}})
    )
    ag_cls = ag_adapter.__class__
    ag_mock = ag_cls(ag_manifest, transport=mock_transport)
    out_dir = tmp_path / "ag_out"
    out_dir.mkdir()
    ctx_online = AdapterContext(
        job_id="ag_test",
        project_root=tmp_path,
        model_dir=None,
        output_dir=out_dir,
        offline_mode=False,
        backend_requested="hosted_api",
        precision="mixed",
        seed=None,
        cancel=ThreadCancelToken(),
        progress=CallbackProgressEmitter(),
    )
    res_ag = ag_mock.run(
        ctx_online,
        "genomic_track_prediction",
        {"assembly": "GRCh38", "chromosome": "chr22", "start": 0, "end": 16384, "non_commercial_terms_accepted": True},
        {"_scoped_api_key": "test-only-dummy-key"},
    )
    assert res_ag["backend_actual"] == "hosted_api"
    assert len(res_ag["artifacts"]) == 1


def test_coverage_explorer_and_fixtures_manifest_integrity() -> None:
    catalog_path = REPO_ROOT / "fixtures" / "coverage_catalog.json"

    exact = search_coverage_catalog(catalog_path, cell_context="A549", perturbation="Panobinostat")
    assert exact["match_status"] == "exact_indexed_match"
    assert exact["disclaimer"] == COVERAGE_NON_NOVELTY_DISCLAIMER
    assert exact["exact_count"] >= 1

    partial = search_coverage_catalog(catalog_path, cell_context="HeLa", perturbation="Panobinostat")
    assert partial["match_status"] == "partial_match"
    assert partial["partial_count"] >= 1

    none_match = search_coverage_catalog(catalog_path, cell_context="HEK293", perturbation="NONEXISTENT_DRUG_999")
    assert none_match["match_status"] == "no_indexed_match"
    assert "does NOT establish biological novelty" in none_match["disclaimer"]

    unk = search_coverage_catalog(catalog_path, cell_context="A549", perturbation="unknown")
    assert unk["match_status"] == "unknown"

    # Verify every entry in fixtures/data_manifest.json matches exact SHA-256 & byte size!
    manifest = json.loads((REPO_ROOT / "fixtures" / "data_manifest.json").read_text(encoding="utf-8"))
    assert manifest["schema_version"] == 1
    assert len(manifest["entries"]) >= 7
    for entry in manifest["entries"]:
        fp = REPO_ROOT / entry["relative_path"]
        assert fp.is_file(), f"Missing fixture: {fp}"
        assert fp.stat().st_size == entry["byte_size"]
        assert sha256_file(fp) == entry["sha256"]
        if entry["data_origin"] == "synthetic":
            assert entry["synthetic_label"] and "SYNTHETIC_TEST_FIXTURE" in entry["synthetic_label"]
