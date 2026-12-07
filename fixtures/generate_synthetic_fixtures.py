#!/usr/bin/env python3
"""Deterministic generator for clearly labeled SYNTHETIC_TEST_FIXTURE micro-fixtures
and fixtures/data_manifest.json (strictly matching schemas/data-manifest.schema.json).

Synthetic fixtures are strictly for deterministic CI/unit/edge-case testing and
MUST NEVER be presented as biological ground truth or model accuracy evidence.
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

import anndata as ad
import numpy as np
import pandas as pd
import pyarrow as pa
import pyarrow.parquet as pq
import scipy.sparse as sp

FIXTURES_DIR = Path(__file__).resolve().parent
SYN_DIR = FIXTURES_DIR / "synthetic"
SYN_LABEL = "SYNTHETIC_TEST_FIXTURE: Generated programmatically for deterministic CI/edge-case tests only — NOT measured biological data."
FIXED_TIMESTAMP = "2026-12-06T07:30:00.000Z"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    h.update(path.read_bytes())
    return h.hexdigest()


def main() -> None:
    SYN_DIR.mkdir(parents=True, exist_ok=True)
    rng = np.random.default_rng(20261206)

    genes = [
        "TP53", "MYC", "GAPDH", "ACTB", "CDK2", "CDKN1A", "MDM2", "BCL2",
        "BAX", "STAT3", "GATA4", "JUN", "FOS", "EGFR", "KRAS", "BRCA1",
        "BRCA2", "PTEN", "RB1", "E2F1", "CCND1", "VEGFA", "HIF1A", "MTOR",
        "AKT1", "MAPK1", "NFKB1", "RELA", "IL6", "TNF",
    ]
    n_cells = 60
    n_genes = len(genes)

    # 1. Sparse raw integer counts H5AD
    raw_dense = rng.poisson(lam=4.0, size=(n_cells, n_genes)).astype(np.float32)
    raw_dense[rng.random(raw_dense.shape) < 0.65] = 0.0
    perts = (["control"] * 20) + (["PERT_A"] * 10) + (["PERT_B"] * 10) + (["PERT_C"] * 10) + (["PERT_D"] * 10)
    donors = [f"donor_{(i % 4) + 1}" for i in range(n_cells)]
    obs = pd.DataFrame(
        {"perturbation": perts, "donor": donors, "cell_type": ["SYNTHETIC_CELL"] * n_cells},
        index=[f"SYN_CELL_{i:03d}" for i in range(n_cells)],
    )
    var = pd.DataFrame(
        {"ensembl_id": [f"ENSG{10000000000 + i}" for i in range(n_genes)]},
        index=genes,
    )
    ad_raw = ad.AnnData(X=sp.csr_matrix(raw_dense), obs=obs, var=var)
    ad_raw.uns["synthetic_label"] = SYN_LABEL
    ad_raw.uns["silicokit_normalization_state"] = "raw_counts"
    raw_h5ad = SYN_DIR / "synthetic_raw_counts_sparse.h5ad"
    ad_raw.write_h5ad(raw_h5ad)

    # 2. Sparse CP10K + log1p normalized H5AD
    row_sums = np.maximum(raw_dense.sum(axis=1, keepdims=True), 1.0)
    norm_dense = np.log1p((raw_dense / row_sums) * 1e4).astype(np.float32)
    ad_norm = ad.AnnData(X=sp.csr_matrix(norm_dense), obs=obs.copy(), var=var.copy())
    ad_norm.uns["synthetic_label"] = SYN_LABEL
    ad_norm.uns["silicokit_normalization_state"] = "cp10k_log1p"
    ad_norm.uns["log1p"] = {"base": None}
    norm_h5ad = SYN_DIR / "synthetic_normalized_log1p_sparse.h5ad"
    ad_norm.write_h5ad(norm_h5ad)

    # 3. Matched synthetic perturbation evaluation JSON (for deterministic T06 tests)
    fit_deltas = {}
    for p in ["FIT_P1", "FIT_P2", "FIT_P3", "FIT_P4"]:
        fit_deltas[p] = np.round(rng.normal(0.0, 0.35, size=n_genes), 5).tolist()
    eval_deltas = {}
    pred_deltas = {}
    for p in ["EVAL_P1", "EVAL_P2", "EVAL_P3", "EVAL_P4", "EVAL_P5"]:
        true_d = rng.normal(0.0, 0.8, size=n_genes)
        pred_d = 0.82 * true_d + rng.normal(0.0, 0.25, size=n_genes)
        eval_deltas[p] = np.round(true_d, 5).tolist()
        pred_deltas[p] = np.round(pred_d, 5).tolist()

    eval_json = SYN_DIR / "synthetic_perturbation_eval.json"
    eval_json.write_text(
        json.dumps(
            {
                "data_origin": "synthetic",
                "synthetic_label": SYN_LABEL,
                "normalization_state": "cp10k_log1p",
                "genes": genes,
                "fit_deltas": fit_deltas,
                "eval_deltas": eval_deltas,
                "pred_deltas": pred_deltas,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )

    # 4. Synthetic molecules CSV & Parquet
    mol_df = pd.DataFrame(
        [
            {"id": "syn_caffeine", "smiles": "Cn1c(=O)c2c(ncn2C)n(C)c1=O", "label": 1},
            {"id": "syn_aspirin", "smiles": "CC(=O)Oc1ccccc1C(=O)O", "label": 0},
            {"id": "syn_ibuprofen", "smiles": "CC(C)Cc1ccc(C(C)C(=O)O)cc1", "label": 1},
            {"id": "syn_acetaminophen", "smiles": "CC(=O)Nc1ccc(O)cc1", "label": 1},
        ]
    )
    mol_csv = SYN_DIR / "synthetic_molecules.csv"
    mol_df.to_csv(mol_csv, index=False)
    mol_pq = SYN_DIR / "synthetic_molecules.parquet"
    pq.write_table(pa.Table.from_pandas(mol_df, preserve_index=False), mol_pq)

    # 5. Synthetic FASTA
    syn_fasta = SYN_DIR / "synthetic_proteins.fasta"
    syn_fasta.write_text(
        ">syn_pep_1 SYNTHETIC_TEST_FIXTURE benign peptide 1\n"
        "ACDEFGHIKLMNPQRSTVWYACDEFGHIKL\n"
        ">syn_pep_2 SYNTHETIC_TEST_FIXTURE benign peptide 2\n"
        "MNPQRSTVWYACDEFGHIKLMNPQRSTVWY\n"
        ">syn_pep_3 SYNTHETIC_TEST_FIXTURE benign peptide 3\n"
        "GHIKLMNPQRSTVWYACDEFGHIKLMNPQR\n",
        encoding="utf-8",
    )

    # 6. Build fixtures/data_manifest.json strictly matching schemas/data-manifest.schema.json
    coverage_path = FIXTURES_DIR / "coverage_catalog.json"
    entries = [
        {
            "id": "fix_coverage_catalog_v1",
            "name": "Curated scPerturb & Arc VCA Coverage Explorer Snapshot",
            "description": "Bounded public perturbation metadata snapshot for M09 Experiment Coverage Explorer.",
            "data_origin": "reference_example",
            "synthetic_label": None,
            "accession": "scPerturb+ArcVCA-curated-seed",
            "source_url": "https://scperturb.org/",
            "source_revision": "scperturb-2024-10-curated-seed+arc-vca-2026-01",
            "citation_doi": "10.1038/s41592-023-02144-y",
            "license": "CC-BY-4.0",
            "redistribution_allowed": True,
            "organism": "Homo sapiens",
            "assay": "Perturb-seq / sci-Plex / Mosaic / Parse",
            "sample_count": 9,
            "feature_count": None,
            "feature_namespace": "hgnc_symbol",
            "normalization_state": "not_applicable",
            "replicate_unit": "condition",
            "format": "json",
            "relative_path": "fixtures/coverage_catalog.json",
            "sha256": sha256_file(coverage_path),
            "byte_size": coverage_path.stat().st_size,
        },
        {
            "id": "fix_syn_raw_h5ad",
            "name": "Synthetic Sparse Raw Counts H5AD",
            "description": "60-cell x 30-gene sparse CSR raw counts fixture for T05 streaming & preparation tests.",
            "data_origin": "synthetic",
            "synthetic_label": SYN_LABEL,
            "accession": None,
            "source_url": None,
            "source_revision": "seed-20261206",
            "citation_doi": None,
            "license": "MIT",
            "redistribution_allowed": True,
            "organism": "synthetic",
            "assay": "synthetic_scrna",
            "sample_count": n_cells,
            "feature_count": n_genes,
            "feature_namespace": "hgnc_symbol",
            "normalization_state": "raw_counts",
            "replicate_unit": "donor",
            "format": "h5ad",
            "relative_path": "fixtures/synthetic/synthetic_raw_counts_sparse.h5ad",
            "sha256": sha256_file(raw_h5ad),
            "byte_size": raw_h5ad.stat().st_size,
        },
        {
            "id": "fix_syn_norm_h5ad",
            "name": "Synthetic Sparse CP10K+log1p Normalized H5AD",
            "description": "60-cell x 30-gene sparse CSR log1p normalized fixture for double-normalization & parity tests.",
            "data_origin": "synthetic",
            "synthetic_label": SYN_LABEL,
            "accession": None,
            "source_url": None,
            "source_revision": "seed-20261206",
            "citation_doi": None,
            "license": "MIT",
            "redistribution_allowed": True,
            "organism": "synthetic",
            "assay": "synthetic_scrna",
            "sample_count": n_cells,
            "feature_count": n_genes,
            "feature_namespace": "hgnc_symbol",
            "normalization_state": "cp10k_log1p",
            "replicate_unit": "donor",
            "format": "h5ad",
            "relative_path": "fixtures/synthetic/synthetic_normalized_log1p_sparse.h5ad",
            "sha256": sha256_file(norm_h5ad),
            "byte_size": norm_h5ad.stat().st_size,
        },
        {
            "id": "fix_syn_eval_json",
            "name": "Synthetic Perturbation Evaluation Fixture",
            "description": "Disjoint fit_split and eval_split synthetic deltas for deterministic T06 evaluation & baseline tests.",
            "data_origin": "synthetic",
            "synthetic_label": SYN_LABEL,
            "accession": None,
            "source_url": None,
            "source_revision": "seed-20261206",
            "citation_doi": None,
            "license": "MIT",
            "redistribution_allowed": True,
            "organism": "synthetic",
            "assay": "synthetic_perturbation",
            "sample_count": 9,
            "feature_count": n_genes,
            "feature_namespace": "hgnc_symbol",
            "normalization_state": "cp10k_log1p",
            "replicate_unit": "condition",
            "format": "json",
            "relative_path": "fixtures/synthetic/synthetic_perturbation_eval.json",
            "sha256": sha256_file(eval_json),
            "byte_size": eval_json.stat().st_size,
        },
        {
            "id": "fix_syn_molecules_csv",
            "name": "Synthetic Molecule SMILES CSV",
            "description": "4 benign reference SMILES for T05 CSV streaming and RDKit validation tests.",
            "data_origin": "synthetic",
            "synthetic_label": SYN_LABEL,
            "accession": None,
            "source_url": None,
            "source_revision": "seed-20261206",
            "citation_doi": None,
            "license": "MIT",
            "redistribution_allowed": True,
            "organism": None,
            "assay": "small_molecule_smiles",
            "sample_count": 4,
            "feature_count": 3,
            "feature_namespace": "smiles",
            "normalization_state": "not_applicable",
            "replicate_unit": "none",
            "format": "csv",
            "relative_path": "fixtures/synthetic/synthetic_molecules.csv",
            "sha256": sha256_file(mol_csv),
            "byte_size": mol_csv.stat().st_size,
        },
        {
            "id": "fix_syn_molecules_parquet",
            "name": "Synthetic Molecule SMILES Parquet",
            "description": "4 benign reference SMILES in Apache Parquet format for T05 Parquet streaming tests.",
            "data_origin": "synthetic",
            "synthetic_label": SYN_LABEL,
            "accession": None,
            "source_url": None,
            "source_revision": "seed-20261206",
            "citation_doi": None,
            "license": "MIT",
            "redistribution_allowed": True,
            "organism": None,
            "assay": "small_molecule_smiles",
            "sample_count": 4,
            "feature_count": 3,
            "feature_namespace": "smiles",
            "normalization_state": "not_applicable",
            "replicate_unit": "none",
            "format": "parquet",
            "relative_path": "fixtures/synthetic/synthetic_molecules.parquet",
            "sha256": sha256_file(mol_pq),
            "byte_size": mol_pq.stat().st_size,
        },
        {
            "id": "fix_syn_proteins_fasta",
            "name": "Synthetic Protein Sequences FASTA",
            "description": "3 short synthetic 30aa peptides for deterministic FASTA/ESM-2/Plugin tests.",
            "data_origin": "synthetic",
            "synthetic_label": SYN_LABEL,
            "accession": None,
            "source_url": None,
            "source_revision": "seed-20261206",
            "citation_doi": None,
            "license": "MIT",
            "redistribution_allowed": True,
            "organism": "synthetic",
            "assay": "protein_sequence",
            "sample_count": 3,
            "feature_count": 30,
            "feature_namespace": "iupac_amino_acid",
            "normalization_state": "not_applicable",
            "replicate_unit": "none",
            "format": "fasta",
            "relative_path": "fixtures/synthetic/synthetic_proteins.fasta",
            "sha256": sha256_file(syn_fasta),
            "byte_size": syn_fasta.stat().st_size,
        },
    ]

    manifest = {
        "schema_version": 1,
        "manifest_id": "silicokit-fixtures-v1",
        "updated_at": FIXED_TIMESTAMP,
        "entries": entries,
    }
    manifest_path = FIXTURES_DIR / "data_manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"Generated {len(entries)} fixtures and {manifest_path}")


if __name__ == "__main__":
    main()
