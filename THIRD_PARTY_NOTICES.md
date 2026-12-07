# Third-Party Notices & License Inventory

SilicoKit's original source code is licensed under the **MIT License** (see [`LICENSE`](LICENSE)). SilicoKit relies on, integrates with, or downloads on demand the following third-party software, runtimes, fonts, scientific models, and public data sources. All third-party copyrights, licenses, and upstream restrictions remain in full force.

---

## 1. Bundled or On-Demand Runtimes & Packaging Tools

| Component | Upstream Project | License | Distribution Mode | Compliance Obligations |
|---|---|---|---|---|
| **Astral `uv`** | https://github.com/astral-sh/uv | Dual **MIT** / **Apache-2.0** | Bundled inside `SilicoKit.app/Contents/MacOS/uv-aarch64-apple-darwin` | Preserve MIT / Apache-2.0 license text & copyright notice. |
| **`python-build-standalone`** | https://github.com/astral-sh/python-build-standalone | **Mozilla Public License 2.0 (MPL-2.0)** + **PSF License 2.0** (CPython) | Downloaded on demand by `uv` into user app data (`~/Library/Application Support/SilicoKit/python/`); **not** bundled in `.dmg` | Include MPL-2.0 notice and source code availability link (https://github.com/astral-sh/python-build-standalone) and CPython PSF notice. |
| **Inter Font Family** | https://github.com/rsms/inter | **SIL Open Font License 1.1 (OFL-1.1)** | Bundled font assets / system fallback | Preserve SIL OFL-1.1 notice; fonts may not be sold standalone. |
| **Source Code Pro** | https://github.com/adobe-fonts/source-code-pro | **SIL Open Font License 1.1 (OFL-1.1)** | Bundled font assets / system fallback | Preserve SIL OFL-1.1 notice; reserved font name applies. |

---

## 2. Core Rust Crates (`Cargo.toml` / `Cargo.lock`)

Direct workspace dependencies (MIT / Apache-2.0 / BSD-compatible; full transitive graph auditable via `cargo metadata` / `cargo-deny`):

- `tauri` & `tauri-build` (v2) — Apache-2.0 / MIT
- `tokio`, `futures-util`, `async-trait` — MIT / Apache-2.0
- `serde`, `serde_json`, `serde_yaml` — MIT / Apache-2.0
- `rusqlite` (with bundled SQLite — Public Domain) — MIT
- `reqwest` (with `rustls-tls`), `rustls`, `tokio-rustls` — MIT / Apache-2.0
- `clap`, `anyhow`, `thiserror`, `tracing`, `tracing-subscriber` — MIT / Apache-2.0
- `sha2`, `hex`, `uuid`, `chrono`, `url`, `dirs`, `tempfile`, `zeroize` — MIT / Apache-2.0
- `keyring`, `security-framework` — MIT / Apache-2.0
- `portable-pty` — MIT
- `tar`, `flate2`, `zip` — MIT / Apache-2.0

---

## 3. Frontend & Desktop Packages (`package.json` / `package-lock.json`)

- `react`, `react-dom` — MIT
- `vite`, `vitest` — MIT
- `typescript` — Apache-2.0
- `lucide-react` — ISC
- `@tauri-apps/api` — Apache-2.0 / MIT
- `eslint`, `@eslint/js`, `typescript-eslint`, `eslint-plugin-react-hooks`, `globals` — MIT / BSD-2-Clause

---

## 4. Scientific Python Packages (On-Demand Isolated `uv` Environments)

Installed strictly inside per-adapter isolated virtual environments pinned via `uv.lock` (never into global system Python):

- `numpy`, `scipy`, `pandas`, `scikit-learn`, `anndata`, `h5py`, `pyarrow` — BSD-3-Clause / Apache-2.0
- `torch` (PyTorch) — BSD-3-Clause
- `transformers`, `safetensors`, `huggingface-hub`, `hf-xet`, `tokenizers`, `accelerate` — Apache-2.0
- `mlx`, `mlx-lm`, `mlx-metal` *(Apple Silicon native backend)* — MIT
- `rdkit` — BSD-3-Clause
- `biopython` — Biopython License / BSD-3-Clause
- `pydantic`, `pytest`, `psutil` — MIT / BSD-3-Clause
- `arcinstitute/cell-eval`, `altoslabs/perturbench` *(optional evaluation libraries)* — MIT
- `BioMCP` *(optional external MCP server)* — MIT software; upstream biomedical databases retain individual terms of use (some commercial-restricted sources such as OncoKB require separate review).
- **Optional R Runtime:** SilicoKit does **not** bundle R (GPL-2/GPL-3). Users who wish to run R scripts install R independently from CRAN under R's own license.

---

## 5. Scientific Models (Downloaded On Demand by User — Never Bundled in DMG)

| Model | Publisher & Upstream Repo (Pinned Revision) | License / Governing Terms | Restrictions Summary |
|---|---|---|---|
| **CellGemma E4B** | Google DeepMind — `google/cellgemma-e4b` (`6212145e0131d3744171739ea5232afc6aaa7c76`) | **Apache License 2.0** | Permissive open weights & 13 dataset decoders; research use only in SilicoKit, non-clinical. |
| **ESM-2 (8M)** | Meta AI — `facebook/esm2_t6_8M_UR50D` (`c731040fcd8d73dceaa04b0a8e6329b345b0f5df`) | **MIT License** | Permissive open weights; sequence embeddings only, not 3D structure prediction. |
| **ChemBERTa-77M-MTR** | DeepChem — `DeepChem/ChemBERTa-77M-MTR` (`66b895cab8adebea0cb59a8effa66b2020f204ca`) | **MIT License** (upstream DeepChem repository) | Permissive open weights; native `transformers` RoBERTa (`trust_remote_code=False`); upstream publishes `pytorch_model.bin` (no `.safetensors`), gated by an explicit unchecked-by-default SHA-256-pinned pickle opt-in in `ModelInstallSheet` and loaded with PyTorch `weights_only=True`. |
| **K-mer & Biophysics Profiler** | SilicoKit Plugin SDK Example (`adapters/example-plugin-kmer`) | **MIT License** | Deterministic local plugin (`0 B` external download); uses Biopython ProtParam. |
| **TxGemma 2B Predict** | Google DeepMind — `google/txgemma-2b-predict` (`6b0eb81135ad9e73c9c18409c03e315a5a23a18f`) | **Health AI Developer Foundations (HAI-DEF) Terms of Use** | Gated on Hugging Face (`HTTP 401`); requires user acceptance of HAI-DEF terms and user's own HF token. Non-clinical research use. |
| **MoLFormer-XL** *(evaluated candidate)* | IBM Research — `ibm-research/MoLFormer-XL-both-10pct` (`361063d0ad524ef77cf39b08469f6be770dc550f`) | **Apache License 2.0** | Not selected for the default adapter because it requires custom code. |
| **AlphaGenome (Optional API)** | Google DeepMind — `alphagenome` PyPI SDK | **Apache-2.0 (SDK)** + **AlphaGenome Non-Commercial API Terms of Use** | Hosted API only (no local weights); free tier is strictly **non-commercial** and **prohibits using API outputs to train ML models**. |

---

## 6. Public Biological Datasets & Literature Sources

SilicoKit does not include full third-party biological datasets in this source snapshot. Public catalog metadata and small fixtures are described in `fixtures/data_manifest.json`; users must check the source terms and attribution before downloading or importing any additional dataset.

- **Adamson et al. (2016) K562 Perturb-seq:** The project discusses a limited cross-study evaluation using the public scPerturb harmonization of GEO accession `GSM2406675`. The dataset is not included. The harmonized source identifies a CC-BY-4.0 license; users who obtain it should follow the source's attribution requirements and cite the primary paper: Adamson et al., *A Multiplexed Single-Cell CRISPR Screening Platform Enables Systematic Dissection of the Unfolded Protein Response*, *Cell* 167(7), 1867–1882 (2016), DOI [10.1016/j.cell.2016.11.048](https://doi.org/10.1016/j.cell.2016.11.048), and the scPerturb resource, DOI [10.1038/s41592-023-02144-y](https://doi.org/10.1038/s41592-023-02144-y).
- **scPerturb** (Zenodo / Sander Lab): Dataset-specific terms and attribution apply.
- **CZ CELLxGENE Discover / Census:** Data licenses and CZI service terms vary by resource.
- **Arc Virtual Cell Atlas:** Arc Institute and dataset-specific terms apply.
- **NCBI GEO, PubMed, Europe PMC, and Crossref:** Public data and metadata remain subject to each service's terms of use and attribution requirements.

## 7. MPL-2.0 Source Availability Notice (`python-build-standalone`)

Where SilicoKit provisions CPython runtimes via `uv` using `python-build-standalone` binaries covered under the **Mozilla Public License 2.0 (MPL-2.0)**, unmodified source code and build recipes are publicly available at:
https://github.com/astral-sh/python-build-standalone

Full text of the MPL-2.0 license: https://mozilla.org/MPL/2.0/
