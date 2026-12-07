# SilicoKit User Guide

**New to SilicoKit? Start here.** This guide explains the workbench, its model adapters, and the limits of each workflow. This source snapshot does not include a prebuilt app or model weights. Some local workflows can run without an AI account after their model files are installed; searches, hosted APIs, model downloads, and remote workers need a network connection.

> **Research use only.** SilicoKit outputs are model predictions or computed summaries for non-clinical research and teaching. They are not diagnoses, treatment recommendations, or proof that a drug is safe or effective.

**Contents**

1. [Your first workflow](#1-your-first-workflow)
2. [Workspace map: what each screen does](#2-workspace-map-what-each-screen-does)
3. [The three pickers (and why they are separate)](#3-the-three-pickers)
4. [Scientific models: inputs, outputs and real limits](#4-scientific-models-inputs-outputs-and-real-limits)
5. [Reading results honestly: Measured vs Predicted vs Computed](#5-reading-results-honestly)
6. [End-to-end workflows W1–W5](#6-end-to-end-workflows-w1w5)
7. [Installing models: sizes, gated access and the pickle opt-in](#7-installing-models)
8. [Offline mode, privacy and where your data goes](#8-offline-mode-privacy-and-where-your-data-goes)
9. [Keyboard shortcuts](#9-keyboard-shortcuts)
10. [Glossary](#10-glossary)

---

## 1. Your first workflow

This repository is source-only. To build the desktop application, follow [Reproducible Builds](reproducible-builds.md) on macOS with Apple Silicon. No installer or model weights are included in this snapshot.

After building the app:

1. Open the ESM-2 protein-embedding reference project from the Welcome screen.
2. In Model Library, review the current download estimate and upstream terms, then install ESM-2 if needed. The displayed size is resolved from the selected revision.
3. Select a compatible local compute target, review preflight checks, and run the example.
4. Inspect the result provenance and the distinction between Predicted, Computed, Measured, and Synthetic values. Export a report or a project bundle if useful.

For CLI workflows and exact commands, see the [CLI, MCP Server & Python SDK Reference](cli-and-sdk.md).

---

## 2. Workspace map: what each screen does

You can open every screen from the **left sidebar**, the **command palette** (**⌘K**) or the **tab bar**. Screens open as tabs, so you can keep several open at once.

| Screen | In plain English | Use it when you want to… | Needs internet? |
|---|---|---|---|
| **Welcome** | Your home page: system check, optional setup, example projects, recent projects. | Start fresh, open an example, or check that your Mac can run a model. | No |
| **Model Library** | The catalog of scientific models, with license, size, gate status and install/uninstall buttons. | Install, repair, verify or remove a model, or add a custom adapter. | To download |
| **Manual Experiment** | A form for one run: **1** model, **2** compute target, **3** parameters, **4** preflight checks, then **Validate → Run**. | Run a model on your own input without any AI assistant. | No (once installed) |
| **Data Workspace** | Import your data files or search public repositories. Changes you make never touch the original file. | Bring in `.h5ad`, `.csv`, `.parquet`, FASTA or SMILES data and prepare it (e.g., normalize). | Only for public search |
| **Results Inspector** | Tables, plots and provenance for a finished run, plus report exports. | Understand a result and export Markdown/HTML/PDF/CSV. | No |
| **Blinded Validation** (*Validation & Debug*) | Compares predictions with **real measured data** on a held-out set you lock in advance, next to simple baselines. | Find out whether a model actually beats a naive guess on your data. | No |
| **Assertions & Evidence** | Testable pass/fail criteria (e.g., "model beats baseline by ≥ 0.05"), each linked to the runs and data it depends on. | Record what you expected and see if it held. Results go **Stale** automatically when the inputs change. | No |
| **Coverage Explorer** | Searches a local catalog of published perturbation experiments. | See whether a similar experiment has already been measured. "No match" means "not in this catalog", **not** "novel". | No (local catalog) |
| **Sensitivity Matrix** | Runs one experiment across a grid of settings (up to 256 branches) and compares them. | Check whether your conclusion changes with normalization, parameters or model version. | No |
| **Workflow DAG & Bundles** | A visual pipeline of typed steps, plus export/import of portable project bundles. | Chain steps (data → model → evaluation → report) and share a reproducible project. | No |
| **Literature Library** | Searches PubMed, Europe PMC and Crossref and saves citations to your project. | Find papers, link them to experiments, and export BibTeX/RIS. | Yes (search only) |
| **Notebooks & Terminal** | Python/R notebook cells and a real terminal, both opened in your project folder. | Do custom analysis on project artifacts. | No |
| **Extensions & MCP** | Manage MCP servers (e.g., BioMCP), adapter plugins, Markdown skills and opt-in desktop control. | Add tools or custom models. Advanced users. | Depends on the extension |
| **Compute Queue** | Live memory use, running/queued jobs, compute targets and remote workers (SSH/mTLS). | See what is running, cancel or unload a job, or connect your own remote machine. | Only for remote workers |
| **Optional Assistant** (right pane) | Hidden by default. An optional AI helper that can **Ask**, **Plan** or act as an **Agent**, using the same engine as the manual screens. Every change it wants to make must be approved by you. | Get help planning or interpreting a run. Never required. | Yes, unless you use a local model endpoint |
| **Settings & Security** | Appearance, credentials (stored in the macOS Keychain), cache locations, privacy and Offline Mode. | Paste a Hugging Face token or API key, turn on Offline Mode, change the theme. | No |

**Toolbar (always visible):** **Validate** (**⇧⌘V**), **Run** (**⌘↵**), **Cancel** (**⌘.**), the **Offline Mode** toggle, the command palette (**⌘K**) and the Assistant toggle.
**Bottom drawer:** run queue, live logs (secrets are removed automatically) and resource monitor.

---

## 3. The three pickers

SilicoKit never mixes these three choices, and it never swaps one model for another without asking you:

1. **Scientific Model.** The model that does the science, e.g., ESM-2 or CellGemma. It is filtered by task. Chat/LLM models never appear here.
2. **Compute Target.** Where the model runs: **PyTorch MPS** (Apple GPU), **PyTorch CPU**, **MLX** (Apple's ML framework, where supported), your own **remote worker** over SSH/mTLS, or a **hosted API** (only for API-based models such as AlphaGenome). The picker always shows where your data will go.
3. **Assistant Provider & Model** (optional, in the Assistant pane). The AI that helps you reason: Codex CLI, Claude Code CLI, Gemini CLI, the OpenAI / Anthropic / Gemini APIs, or a local OpenAI-compatible endpoint.

---

## 4. Scientific models: inputs, outputs and real limits

The descriptions below summarize adapter scope. They are not independent biology review or clinical validation. Upstream model terms and access requirements continue to apply.



### CellGemma E4B: single-cell perturbation response

- **What it does:** estimates how gene expression may change after a perturbation such as a drug, CRISPR knockdown, or cytokine in a supported cell context.
- **Inputs:** a matched unperturbed control profile, a perturbation, and a dataset-specific decoder. The selected decoder must match the dataset and perturbation type.
- **Outputs:** a ranked list of residual genes predicted to increase or decrease, followed by a decoder-based continuous expression estimate. The ranked list alone is not a continuous expression prediction.
- **Limits:** unsupported contexts and mismatched decoders should be rejected before a run. The model is large; inspect the live download and memory estimates in Model Library. Outputs are research predictions, not clinical evidence.
- **Limited unfavorable comparison:** A recorded internal cross-study evaluation on measured CRISPRi data reported aggregate delta Pearson r = −0.0254 for CellGemma and r = +0.3733 for a disjoint fit-split mean-delta baseline. It used three held-out perturbations and classified training exposure as domain_overlap_possible. CellGemma did not outperform that baseline in this narrow run. It does not establish general model performance.

### ESM-2 8M: protein sequence embeddings

- **What it's for:** turning protein sequences into numeric vectors, so you can compare, cluster or use them as features.
- **Input:** one or more protein sequences (FASTA), each ≤ 1,022 amino acids. For longer sequences you must explicitly choose truncation or sliding windows; otherwise they are rejected.
- **Output:** a 320-number vector per protein (`residue_mean`, `residue_max` or `cls_token` pooling) or per amino acid (`per_residue`), plus an optional 2-D PCA projection (needs ≥ 3 sequences).
- **Size:** `facebook/esm2_t6_8M_UR50D`, MIT, ungated, about 31 MB of weights.
- **Real limits:** embeddings are **not** 3-D structures, folding predictions, binding affinities or proof of function. It is the smallest ESM-2 variant, chosen for speed, not accuracy. The Structure Viewer only displays PDB/mmCIF files you import; it does not predict structures.

### ChemBERTa-2 (77M MTR): small-molecule embeddings

- **What it's for:** numeric representations of small molecules for similarity, clustering or as features.
- **Input:** a table of SMILES strings. Each one is checked and standardized with RDKit; invalid SMILES are rejected.
- **Output:** a 384-number embedding per molecule, pairwise cosine similarities, and (optionally) the model's multi-task head outputs, which are standardized scores relative to the PubChem training data. RDKit descriptors (molecular weight, logP, TPSA, H-bond donors/acceptors) are shown separately and labeled **Computed**, not **Predicted**.
- **Size:** `DeepChem/ChemBERTa-77M-MTR`, MIT, ungated, about 14 MB.
- **Real limits:**
  - Outputs are not toxicity, safety or efficacy results.
  - The upstream project publishes its weights only as a Python "pickle" file (`pytorch_model.bin`). Pickle files can run code when loaded, so SilicoKit requires you to tick an **explicit opt-in** that approves only that file's exact SHA-256 checksum. See [§7](#7-installing-models).

### TxGemma 2B Predict: therapeutic property benchmarks (gated)

- **What it's for:** benchmark-style property predictions from the Therapeutics Data Commons (TDC).
- **Input:** a molecule as SMILES (RDKit-validated) plus one supported task: **`BBB_Martins`** (does it cross the blood-brain barrier? yes/no) or **`Solubility_AqSolDB`** (log solubility in mol/L).
- **Output:** the model's text answer, parsed into the task's own units. No invented probabilities or confidence scores.
- **Size and access:** `google/txgemma-2b-predict`, about 10.48 GB, **gated** under the Health AI Developer Foundations terms. You must accept the terms on Hugging Face yourself and paste your own read token in **Settings → Credentials**.
- **Real limits:** these are benchmark predictions, not clinical evidence. Only the two tasks above are wired up.

### AlphaGenome (optional hosted API)

- **What it's for:** predicting regulatory genomic signal tracks across a DNA interval, using Google DeepMind's hosted service.
- **Input:** genome assembly (GRCh38/GRCm39), chromosome, start/end (window sizes 16,384 / 131,072 / 524,288 / 1,048,576 bp), and the output tracks you want.
- **Output:** track-specific signal values returned by the API.
- **Access:** no local download (the button says **Connect**). You need your own AlphaGenome API key, and you must accept the non-commercial terms, which include **no training of ML models on the outputs**. Your genomic coordinates are sent to Google's servers, and SilicoKit shows you exactly what will be sent first. It does not work in Offline Mode.

### K-mer & Biophysics Profiler (Plugin SDK example)

- **What it's for:** a simple, deterministic, non-neural profiler. Its main job is to show how third parties can add their own adapters with the Plugin SDK.
- **Input:** protein sequences and a k-mer length `k` from 1 to 4.
- **Output:** normalized k-mer frequency vectors and Biopython ProtParam descriptors (molecular weight, aromaticity, isoelectric point, GRAVY hydropathy), all labeled **Computed**.
- **Size:** none (0 B). It ships with the source in `adapters/example-plugin-kmer/`. MIT.
- **Real limits:** it does not predict structure or function. It is sequence composition only.

### Not supported (catalog only)

scGPT, Geneformer, AlphaFold and ESMFold appear only as **Unsupported / Not installed** links to their upstream pages. They cannot be run in this version.

---

## 5. Reading results honestly

Every number in SilicoKit carries an origin label. The labels use text and pattern as well as color, so they still work in grayscale and for color-blind readers:

| Label | Meaning |
|---|---|
| **Measured** | Came from a real experiment (e.g., an imported Perturb-seq dataset). |
| **Predicted** | Produced by a scientific model. It may be wrong. |
| **Computed** | A deterministic calculation, e.g., an RDKit descriptor, a correlation or a baseline. |
| **Synthetic fixture** | Made-up test data used only to exercise the software. Never use it as scientific evidence. |

Assertion outcomes are `criterion-met`, `criterion-not-met`, `inconclusive` (e.g., not enough data or a metric that can't be computed), `error` or `stale` (inputs changed since evaluation). None of them means "proven". **Negative results are valid results**, and SilicoKit keeps them.

Two traps the app protects you from:

- **High raw correlation is misleading.** Predicted and observed *absolute* expression can correlate at r > 0.99 just because housekeeping genes dominate. SilicoKit evaluates *changes* versus control first.
- **Cells are not independent replicates.** Thousands of cells from one sample are not thousands of experiments. Confidence intervals are suppressed when there are too few independent units (e.g., n = 3 perturbations).

---

## 6. End-to-end workflows (W1–W5)

### W1: CellGemma reference experiment

1. **Welcome → Reference Workflows → CellGemma E4B · Tahoe Panobinostat → Open.**
2. Install CellGemma from the install sheet. Review the license (Apache-2.0), the live-resolved size and the memory estimate, and choose the decoder(s) you need (e.g., `tahoe` for cancer drug screens, `k562` for K562 CRISPRi).
3. In **Manual Experiment**, check the control profile, perturbation, seed and precision, and pick a compute target (PyTorch MPS or MLX).
4. **Validate.** This checks gene vocabulary, decoder pairing, non-negative controls and available memory.
5. **Run.** In **Results Inspector**, look at the ranked residual genes (Stage 1), then the expression and log-fold-change table (Stage 2).
6. Export a methods report or CSV. The run is immutable, and its provenance records the exact revision, backend and settings.

### W2: Evaluation against measured data

1. **Data Workspace → Import** a licensed measured dataset (e.g., an scPerturb `.h5ad`), or search public repositories. Large sparse matrices are read on demand, not loaded into memory all at once.
2. Check the detected gene ID type (symbol vs Ensembl) and normalization (raw counts vs log-normalized). Preparation creates a new derived version; the original file is never modified.
3. **Blinded Validation:** choose the fit split (used only for the baseline) and the held-out evaluation split, then **lock** the split. The locked split is fingerprinted before any predictions are compared.
4. Run the evaluation. It compares the model with a zero-change baseline and a fit-split mean-change baseline, on the same genes.
5. Review per-condition metrics, training-exposure status and caveats. The example directory contains configuration only; the measured dataset is not included. A limited negative comparison is summarized in the [scientific methodology](scientific-methodology.md).

### W3: Other models

- **ESM-2**: see [§1](#1-your-first-workflow).
- **ChemBERTa-2**: open **ChemBERTa-77M-MTR · Molecular Properties**, tick the pickle opt-in during install, run, and compare the embeddings with the RDKit descriptors.
- **TxGemma**: accept the HAI-DEF terms on Hugging Face, paste your read token in **Settings → Credentials**, then run `BBB_Martins` or `Solubility_AqSolDB` (example in `examples/txgemma-bbb-solubility/`).
- **AlphaGenome**: click **Connect**, accept the terms, paste your API key, preview the payload, then run.

### W4: Optional assistant-assisted research

1. Open the Assistant pane. Pick a provider and model. Signed-in CLIs are detected using their official `login status` commands; SilicoKit never reads their token files.
2. Choose **Ask** (read-only questions), **Plan** (proposes drafts you can approve and run) or **Agent** (proposes tool calls).
3. Each tool call that changes files, runs compute or uses the network shows an **Approval** card with the exact arguments. Click **Approve** or **Deny**.
4. Click **Switch to Manual Mode** at any time. The assistant and the manual screens share the same project files and engine.

### W5: Branch, sweep, track evidence and share

1. **Sensitivity Matrix:** add axes (normalization, a parameter, a threshold, a model revision), preview the branch count, then run. Failed branches stay visible.
2. **Assertions & Evidence:** write a criterion visually or in YAML. Changing only a threshold re-evaluates instantly without re-running the model. Changing an upstream dataset or model marks dependent results **Stale**.
3. **Coverage Explorer:** check whether similar measured experiments exist in the local catalog.
4. **Workflow DAG & Bundles:** export a `.silicokit-bundle.tar.gz` (manifests, workflows, assertions, environment locks, pinned model references and checksums; no secrets, no weights by default). Import it into a fresh folder, verify checksums and re-run.

---

## 7. Installing models

- **Install button labels:**
  - `Install <Model> · X.Y GB`: the exact remaining download, resolved live from the pinned revision.
  - `Resume · X.Y GB remaining`: continues an interrupted download.
  - `Calculate download size`: shown while offline, or before the size has been resolved.
  - `Connect`: shown for hosted API models.
- **The install sheet lists six things separately:** model download, runtime dependency download, extra installed footprint, temporary peak disk, available disk, and estimated peak memory.
- **Ready means verified:** every file passed its SHA-256 check, an isolated Python environment was created, and a real smoke test passed.
- **Gated models (TxGemma):** accept the terms on the model's Hugging Face page, create a read token, then paste it in **Settings → Credentials → Hugging Face Token**. The token is stored in the macOS Keychain, or kept in memory for this session only if you choose that. It is never written to plain files, logs or bundles.
- **Pickle opt-in (ChemBERTa-2 only):** by default SilicoKit accepts only `safetensors` weights, which cannot run code when loaded. ChemBERTa-2's upstream publishes only `pytorch_model.bin`. The install sheet shows its filename and SHA-256 checksum with an **unchecked** opt-in box. Only that exact file is approved, and it is loaded with `trust_remote_code=False` and PyTorch's safe `weights_only` loader.
- **Uninstall and repair:** use **Model Library**. Uninstall is reference-counted, so files that other installed models or past runs still use are kept.

---

## 8. Offline mode, privacy and where your data goes

- Turn on **Offline Mode** from the toolbar or **Settings → Privacy**. Installed models, data preparation, evaluation, assertions, sensitivity sweeps, workflows, notebooks, the terminal, reports and bundles all keep working.
- Anything that needs the network (model downloads, public dataset or literature search, hosted APIs, remote workers, cloud assistant providers) is blocked with a clear message. SilicoKit never quietly falls back to a cloud service.
- There is no SilicoKit account, server or telemetry. Data leaves your Mac only when you choose a network action, and SilicoKit tells you where it is going.

---

## 9. Keyboard shortcuts

| Action | Shortcut |
|---|---|
| Command palette | **⌘K** (or **⇧⌘P**) |
| Validate experiment | **⇧⌘V** |
| Run experiment (Manual Experiment tab) | **⌘↵** |
| Cancel active run | **⌘.** |
| Close tab / close window | **⌘W** / **⇧⌘W** |
| Reopen closed tab | **⇧⌘T** |
| Show all shortcuts | **⌘/** |

---

## 10. Glossary

- **Adapter:** SilicoKit's wrapper around one scientific model. It defines the model's inputs, outputs, checks and license.
- **Baseline:** a simple reference prediction (e.g., "no change" or "the average change seen in training"). A useful model should beat it.
- **Blinded / held-out split:** data you set aside and lock **before** looking at how predictions compare with it.
- **Decoder (CellGemma):** a dataset-specific component that turns CellGemma's ranked gene list into expression values.
- **Embedding:** a list of numbers representing a protein or molecule, useful for comparison but not directly interpretable.
- **MPS / MLX:** Apple-GPU back-ends for PyTorch and for Apple's own ML framework.
- **Preflight / Validate:** deterministic checks that catch incompatible inputs before anything runs.
- **Provenance:** the full record of how a result was produced (model revision, data version, parameters, backend, timing).
- **Stale:** a result whose inputs have changed since it was computed.

More detail: [scientific methodology](scientific-methodology.md) · [CLI and SDK](cli-and-sdk.md) · [Plugin SDK](plugin-sdk.md) · [threat model](threat-model.md) · [reproducible builds](reproducible-builds.md)
