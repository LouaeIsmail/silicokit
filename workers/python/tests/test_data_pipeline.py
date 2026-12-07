"""T05 tests: Dataset discovery (offline guard + mocked APIs), streaming CSV/TSV/Parquet/H5AD,
sparse non-densification guard, PDB viewer parsing, immutable preparation lineage, and export."""

from __future__ import annotations

import json
from pathlib import Path

import anndata as ad
import httpx
import numpy as np
import pandas as pd
import pytest
import scipy.sparse as sp

from silicokit_worker.adapter_base import WorkerError
from silicokit_worker.data.discovery import (
    search_cellxgene,
    search_geo,
    search_literature,
)
from silicokit_worker.data.importers import (
    inspect_artifact,
    parse_structure_file,
    validate_and_profile_dataset,
)
from silicokit_worker.data.preparation import export_artifact, prepare_dataset
from silicokit_worker.telemetry import sha256_file

REPO_ROOT = Path(__file__).resolve().parents[3]
FIXTURES_SYN = REPO_ROOT / "fixtures" / "synthetic"


def test_streaming_profile_all_formats() -> None:
    # Sparse raw H5AD
    h5_raw = validate_and_profile_dataset(FIXTURES_SYN / "synthetic_raw_counts_sparse.h5ad")
    assert h5_raw["valid"] is True
    assert h5_raw["is_sparse"] is True
    assert h5_raw["row_count"] == 60
    assert h5_raw["col_count"] == 30
    assert h5_raw["feature_namespace"] == "hgnc_symbol"
    assert h5_raw["normalization_state"] == "raw_counts"

    # Sparse normalized H5AD
    h5_norm = validate_and_profile_dataset(FIXTURES_SYN / "synthetic_normalized_log1p_sparse.h5ad")
    assert h5_norm["valid"] is True
    assert h5_norm["normalization_state"] == "cp10k_log1p"

    # CSV & Parquet
    csv_prof = validate_and_profile_dataset(FIXTURES_SYN / "synthetic_molecules.csv")
    assert csv_prof["valid"] is True
    assert csv_prof["row_count"] == 4
    assert csv_prof["feature_namespace"] == "smiles"

    pq_prof = validate_and_profile_dataset(FIXTURES_SYN / "synthetic_molecules.parquet")
    assert pq_prof["valid"] is True
    assert pq_prof["row_count"] == 4

    # FASTA
    fa_prof = validate_and_profile_dataset(FIXTURES_SYN / "synthetic_proteins.fasta")
    assert fa_prof["valid"] is True
    assert fa_prof["row_count"] == 3
    assert fa_prof["feature_namespace"] == "iupac_amino_acid"

    # PDB structure file parser (explicitly NOT structure inference!)
    pdb_prof = parse_structure_file(
        REPO_ROOT / "examples" / "esm2-ubiquitin-insulin" / "sample_backbone_fragment.pdb"
    )
    assert pdb_prof["valid"] is True
    assert pdb_prof["is_structure_inference"] is False
    assert pdb_prof["total_residues"] == 4
    assert len(pdb_prof["ca_backbone"]) == 4


def test_malformed_and_empty_fixtures_rejected(tmp_path: Path) -> None:
    empty_csv = tmp_path / "empty.csv"
    empty_csv.write_text("", encoding="utf-8")
    with pytest.raises(WorkerError) as exc:
        validate_and_profile_dataset(empty_csv)
    assert exc.value.code == "VALIDATION_ERROR"

    bad_h5 = tmp_path / "corrupt.h5ad"
    bad_h5.write_bytes(b"not an hdf5 file")
    with pytest.raises(WorkerError) as exc2:
        validate_and_profile_dataset(bad_h5)
    assert exc2.value.code == "VALIDATION_ERROR"

    bad_fa = tmp_path / "bad.fasta"
    bad_fa.write_text(">bad1\nMQIFV123*TLTG\n", encoding="utf-8")
    fa_res = validate_and_profile_dataset(bad_fa)
    assert fa_res["valid"] is False
    assert any(d["rule_id"] == "M04-FASTA-INVALID-ALPHABET" for d in fa_res["diagnostics"])


def test_large_sparse_h5ad_stays_sparse_without_densifying(tmp_path: Path) -> None:
    # 20,000 x 3,000 = 60,000,000 elements (> 50M dense guard), only 500 nonzeros!
    n_obs, n_vars = 20_000, 3_000
    rows = np.arange(500)
    cols = np.arange(500)
    data = np.ones(500, dtype=np.float32) * 5.0
    mat = sp.csr_matrix((data, (rows, cols)), shape=(n_obs, n_vars))
    adata = ad.AnnData(
        X=mat,
        obs=pd.DataFrame({"batch": ["b1"] * n_obs}, index=[f"c{i}" for i in range(n_obs)]),
        var=pd.DataFrame(index=[f"GENE{i}" for i in range(n_vars)]),
    )
    h5_path = tmp_path / "large_sparse.h5ad"
    adata.write_h5ad(h5_path)

    prof = validate_and_profile_dataset(h5_path)
    assert prof["valid"] is True
    assert prof["is_sparse"] is True
    assert prof["nnz"] == 500
    assert any(d["rule_id"] == "M04-SPARSE-GUARD-ACTIVE" for d in prof["diagnostics"])


def test_immutable_preparation_lineage_and_double_normalization_guard(tmp_path: Path) -> None:
    src = FIXTURES_SYN / "synthetic_raw_counts_sparse.h5ad"
    src_sha_before = sha256_file(src)
    derived = tmp_path / "derived_cp10k_log1p.h5ad"

    res = prepare_dataset(
        src,
        derived,
        steps=[
            {"op": "filter_cells", "params": {"min_genes": 1}},
            {"op": "map_feature_ids", "params": {"mapping": {"TP53": "TP53_MAPPED"}}},
            {"op": "normalize_total", "params": {"target_sum": 1e4}},
            {"op": "log1p", "params": {}},
            {"op": "split_holdout", "params": {"group_column": "perturbation", "eval_fraction": 0.25, "seed": 7}},
        ],
    )
    # Original immutable
    assert sha256_file(src) == src_sha_before
    assert res["parent_checksum_sha256"] == src_sha_before
    assert res["is_sparse"] is True
    assert res["normalization_state"] == "cp10k_log1p"
    assert len(res["transform_recipe"]) == 5

    # Re-normalizing derived dataset must be blocked!
    derived2 = tmp_path / "double_norm.h5ad"
    with pytest.raises(WorkerError) as exc:
        prepare_dataset(derived, derived2, steps=[{"op": "normalize_total", "params": {"target_sum": 1e4}}])
    assert exc.value.code == "COMPATIBILITY_MISMATCH"

    # Double log1p must be blocked!
    with pytest.raises(WorkerError) as exc2:
        prepare_dataset(derived, derived2, steps=[{"op": "log1p", "params": {}}])
    assert exc2.value.code == "COMPATIBILITY_MISMATCH"


def test_export_reimport_and_downsampled_inspect(tmp_path: Path) -> None:
    df = pd.DataFrame({"x": np.arange(500), "y": np.sin(np.linspace(0, 10, 500))})
    csv_in = tmp_path / "series.csv"
    df.to_csv(csv_in, index=False)

    pq_out = tmp_path / "series.parquet"
    exp = export_artifact([str(csv_in)], "parquet", pq_out)
    assert exp["byte_size"] > 0 and len(exp["sha256"]) == 64

    reimported = validate_and_profile_dataset(pq_out)
    assert reimported["row_count"] == 500

    insp = inspect_artifact(pq_out, offset=0, limit=500, downsample_max_points=50)
    assert insp["downsampled"] is True
    assert len(insp["rows"]) == 50

    svg_out = tmp_path / "plot.svg"
    exp_svg = export_artifact([str(pq_out)], "svg", svg_out, options={"x_col": "x", "y_col": "y"})
    assert "<svg" in svg_out.read_text(encoding="utf-8")
    assert exp_svg["byte_size"] > 100


def test_offline_blocks_remote_discovery_and_mocked_clients_work(tmp_path: Path) -> None:
    with pytest.raises(WorkerError) as exc:
        search_geo("perturb-seq", offline_mode=True)
    assert exc.value.code == "OFFLINE_MODE_BLOCKED"

    with pytest.raises(WorkerError) as exc2:
        search_cellxgene("K562", offline_mode=True)
    assert exc2.value.code == "OFFLINE_MODE_BLOCKED"

    with pytest.raises(WorkerError) as exc3:
        search_literature("CellGemma", offline_mode=True)
    assert exc3.value.code == "OFFLINE_MODE_BLOCKED"

    def mock_handler(request: httpx.Request) -> httpx.Response:
        url = str(request.url)
        if "esearch.fcgi" in url and "db=gds" in url:
            return httpx.Response(200, json={"esearchresult": {"idlist": ["200133344"]}})
        if "esummary.fcgi" in url and "db=gds" in url:
            return httpx.Response(
                200,
                json={
                    "result": {
                        "200133344": {
                            "accession": "GSE133344",
                            "title": "Norman et al. Perturb-seq",
                            "taxon": "Homo sapiens",
                            "gdstype": "Expression profiling by high throughput sequencing",
                            "n_samples": 8,
                            "pubmedids": ["31395745"],
                        }
                    }
                },
            )
        if "cellxgene.cziscience.com" in url:
            return httpx.Response(
                200,
                json=[
                    {
                        "collection_id": "col_1",
                        "name": "Human PBMC Atlas",
                        "doi": "10.1038/example",
                        "datasets": [
                            {
                                "dataset_id": "ds_1",
                                "title": "PBMC scRNA-seq",
                                "organism": [{"label": "Homo sapiens"}],
                                "assay": [{"label": "10x 3' v3"}],
                                "tissue": [{"label": "blood"}],
                                "cell_count": 12000,
                                "assets": [{"filetype": "H5AD", "filesize": 50000000, "url": "https://example.org/a.h5ad"}],
                            }
                        ],
                    }
                ],
            )
        if "esearch.fcgi" in url and "db=pubmed" in url:
            return httpx.Response(200, json={"esearchresult": {"idlist": ["31395745"]}})
        if "esummary.fcgi" in url and "db=pubmed" in url:
            return httpx.Response(
                200,
                json={
                    "result": {
                        "31395745": {
                            "title": "Exploring genetic interaction manifolds constructed from rich single-cell phenotypes.",
                            "authors": [{"name": "Norman TM"}],
                            "fulljournalname": "Science",
                            "pubdate": "2019 Aug",
                            "articleids": [{"idtype": "doi", "value": "10.1126/science.aax4438"}],
                        }
                    }
                },
            )
        if "europepmc" in url:
            return httpx.Response(
                200,
                json={
                    "resultList": {
                        "result": [
                            {
                                "doi": "10.1126/science.aax4438",
                                "pmid": "31395745",
                                "title": "Exploring genetic interaction manifolds...",
                                "authorString": "Norman TM",
                                "journalTitle": "Science",
                                "pubYear": "2019",
                            }
                        ]
                    }
                },
            )
        if "crossref.org" in url:
            return httpx.Response(
                200,
                json={
                    "message": {
                        "items": [
                            {
                                "DOI": "10.1038/s41592-023-02144-y",
                                "title": ["scPerturb: harmonized single-cell perturbation data"],
                                "author": [{"given": "Stefan", "family": "Peidli"}],
                                "container-title": ["Nature Methods"],
                                "issued": {"date-parts": [[2024]]},
                            }
                        ]
                    }
                },
            )
        return httpx.Response(404)

    transport = httpx.MockTransport(mock_handler)
    geo = search_geo("Norman Perturb-seq", offline_mode=False, transport=transport)
    assert geo["results"][0]["accession"] == "GSE133344"

    cxg = search_cellxgene("PBMC", offline_mode=False, transport=transport)
    assert cxg["results"][0]["accession"] == "ds_1"

    lit = search_literature("Perturb-seq", offline_mode=False, cache_dir=tmp_path, transport=transport)
    # PubMed + Europe PMC returned the same DOI (deduped) + Crossref returned scPerturb = 2 unique papers
    assert lit["total_raw"] == 3
    assert lit["total_deduped"] == 2

    # Cached literature remains readable in offline mode!
    lit_offline = search_literature("Perturb-seq", offline_mode=True, cache_dir=tmp_path)
    assert lit_offline["from_cache"] is True
    assert lit_offline["total_deduped"] == 2
