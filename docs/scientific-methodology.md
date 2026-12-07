# SilicoKit Scientific Methodology & Numerical Reference

- **Version:** 1.0
- **Date:** 2026-12-06
- **Scope:** Authoritative mathematical, biological, statistical, and numerical conventions enforced across SilicoKit adapters (`adapters/`), preflight lint rules (M06), validation evaluators (M07), executable assertions (M08), sensitivity analysis (M10), and coverage exploration (M09).
- **Guiding Standard:** Research-only computational biology workbench. No clinical conclusions, diagnostic claims, therapeutic efficacy or safety assertions, or fabricated confidence scores. Every artifact tags its data origin (measured, predicted, computed, synthetic, or reference example). This document records project conventions; it is not independent biology review or clinical validation.

---

## 1. CellGemma E4B Two-Stage Perturbation Pipeline

**Upstream Reference:** `google/cellgemma-e4b` (Gemma 4 E4B architecture, Apache 2.0), official inference specification (`gemma.ai/models/cellgemma/inference/`) and notebook (`cellgemma-inference.ipynb`).

### 1.1 Input & Context Preconditions (Enforced in M06)
- CellGemma extends the Gemma 4 tokenizer with ~20,000 dedicated human protein-coding gene-symbol tokens.
- Input requires:
  1. A matched unperturbed control expression vector $\mathbf{c} \in \mathbb{R}_{\ge 0}^{G}$ aligned strictly to the decoder's gene vocabulary (HGNC symbols, verified exact order and count $G$).
  2. A supported perturbation specification (small-molecule drug, CRISPR genetic perturbation, or cytokine/clinical treatment) paired with its **matching dataset-specific decoder** from the 10 official pretrained decoders:
     - Small molecules: `tahoe`, `l1000`, `emeraldbay`, `sciplex`
     - CRISPR genetic perturbations: `nadig/replogle`, `vcc`, `norman`
     - Cytokines / clinical studies: `parse`, `dong`, `tisch`
  3. Dataset-specific global mean-shift vector $\bar{\boldsymbol{\delta}}_{\text{global}}$ (`decoders/<dataset>/mean_delta_global.json`).
  4. For genetic/cytokine perturbations, gene knowledge-graph context sentences (`kg_sentences.json`) matching the perturbed gene symbol.
- **Preflight Block:** Pairing an incompatible perturbation modality or cell context with the wrong decoder (e.g., `tahoe` drug decoder on a K562 CRISPRi sample) MUST block execution with `COMPATIBILITY_MISMATCH`.

### 1.2 Stage 1 — Ranked Residual Gene Token Generation
- Baseline-adjusted reference expression used to build the cell-sentence prompt:
  $$\mathbf{b} = \max\!\left(\mathbf{0},\; \mathbf{c} + \bar{\boldsymbol{\delta}}_{\text{global}}\right)$$
- The Gemma 4 E4B causal LM predicts a ranked sequence of signed residual gene tokens (`+GENE` / `-GENE`), representing deviations **relative to the global mean-shift baseline** (not raw absolute expression).
- **Critical Provenance Rule:** Stage 1 ranked residual tokens are persisted as their own `residual_tokens` artifact and **must never be displayed as continuous expression values or log-fold changes**.

### 1.3 Stage 2 — Continuous Expression & Log-Fold Change Reconstruction
- Parsed Stage 1 token features $\mathbf{f}_g$ for each gene $g$ and control expression $c_g$ enter the dataset-specific PyTorch MLP `ExpressionDecoder` (`decoders/<dataset>/model.safetensors` + `config.json`), comprising `BatchNorm1d(input_dim + 1)`, ReLU-activated hidden linear layers, and an output projection $x_g$:
  $$c_{\text{safe},g} = c_g - \begin{cases} +\epsilon & x_g \ge 0 \\ -\epsilon & x_g < 0 \end{cases}, \qquad \epsilon = 10^{-6}$$
  $$\Delta_{\text{neg},g} = c_{\text{safe},g}\left(\exp\!\left(\min\!\left(\frac{x_g}{c_{\text{safe},g}},\; 88.0\right)\right) - 1\right)$$
  $$\hat{\Delta}_g = \begin{cases} x_g + \epsilon & x_g > 0 \\ \Delta_{\text{neg},g} + \epsilon & x_g \le 0 \end{cases}$$
- Final reconstructed post-perturbation expression guarantees finiteness and non-negativity ($\hat{y}_g \ge 0$):
  $$\hat{y}_g = \max\!\left(0,\; b_g + \hat{\Delta}_g\right) \quad \text{(pinned to exact notebook baseline + delta aggregation)}$$
- **Log-Fold Change (LFC) Definition:**
  - Single-cell expression scales differ across datasets (`log1p(CP10K)` vs linear normalized counts). SilicoKit records `input_scale`, `log_base`, `pseudocount`, and `lfc_formula` explicitly in every `continuous_expression` and `log_fold_change` artifact:
    - If expression is in natural `log1p` space (standard Scanpy/CellGemma control scale): $\text{LFC}_{\log_2}(g) = \frac{\hat{y}_g - c_g}{\ln 2}$ (or exact $\log_2\!\left(\frac{\exp(\hat{y}_g) - 1 + \epsilon}{\exp(c_g) - 1 + \epsilon}\right)$ when matching notebook convention — pinned verbatim to verified `cellgemma-inference.ipynb`).
    - If expression is in linear normalized count space: $\text{LFC}_{\log_2}(g) = \log_2\!\left(\frac{\hat{y}_g + \epsilon}{c_g + \epsilon}\right)$.
  - **Verification Invariant (T03):** Every reconstructed tensor is checked for `isfinite(y_hat).all()`, `(y_hat >= 0).all()`, exact vocabulary alignment, and parity against the independent upstream reference pipeline.

### 1.4 Apple Silicon Precision & Quantization Policy
- **Reference Path:** PyTorch `bfloat16` on Apple Silicon MPS (with CPU fallback only when explicitly recorded in `backend_fallback_reason`).
- **MLX / Quantization Rule:** Because Gemma 4 E4B uses **Per-Layer Embeddings (PLE)**, blanket 4-bit/8-bit quantization destroys inference quality. Any optional MLX quantized backend MUST preserve `embed*` and `per_layer_*` weights in native `bfloat16`, display its quantization label prominently, never substitute silently for the `bf16` reference, and report measured parity error vs reference.
- **Parity Tolerances:** Use greedy decoding for deterministic Stage 1 comparisons. Compare Stage 2 continuous expression with the declared tolerance against the upstream reference, and investigate any divergence.

---

## 2. TxGemma 2B Predict (`google/txgemma-2b-predict`)

**Upstream Reference:** `google/txgemma-2b-predict` (Gemma 2 architecture, gated under **Health AI Developer Foundations Terms of Use**).

1. **Strict TDC Prompt Fidelity:** Load templates verbatim from official `tdc_prompts.json` (`Instructions:`, `Context:`, `Question:`, `Drug SMILES: <canonical_smiles>`, `Answer:`). Never paraphrase or alter prompt framing.
2. **Benign Reference Tasks & Units:**
   - Default classification task: **`BBB_Martins`** — binary output `(A) does not cross the BBB` vs `(B) crosses the BBB` (research permeability prediction, non-clinical).
   - Default regression task: **`Solubility_AqSolDB`** — numeric aqueous solubility in **$\log S$ ($\log_{10}\text{ mol/L}$)**.
3. **SMILES Validation (RDKit):** Parse input SMILES with `rdkit.Chem.MolFromSmiles(smiles)` + `SanitizeMol` + canonicalization (`MolToSmiles(..., canonical=True)`). Reject syntactically invalid, empty, or valence-invalid SMILES during M06 preflight; record both user-supplied and canonical SMILES in run provenance.
4. **Output Parsing & No Invented Confidence:** Store raw generated text alongside deterministic regex-parsed label/scalar. Never convert raw next-token softmax probability into a "clinical probability" or "efficacy score."

---

## 3. ESM-2 Small Protein Embeddings (`facebook/esm2_t6_8M_UR50D`)

**Upstream Reference:** `facebook/esm2_t6_8M_UR50D` (MIT License, 6 transformer layers, ~8M parameters, hidden dimension $D = 320$, max context 1,024 tokens).

1. **Sequence Validation:** Accept standard 20 IUPAC amino acids plus ESM-supported ambiguity tokens (`B, U, Z, O, X`). Strip whitespace/FASTA headers cleanly; warn if sequence resembles pure nucleotide (`ACGTU` only, length $\ge 20$); reject empty sequences, stop codons (`*`), or unsupported characters.
2. **Length Guard:** Because `<cls>` and `<eos>` occupy 2 tokens, maximum unchunked sequence length is **1,022 amino acids**. Sequences $> 1022$ residues fail M06 preflight by default unless the user explicitly selects a documented windowing or truncation policy (recorded in run params; never silent truncation).
3. **Special-Token Masked Pooling:** Given hidden states $H \in \mathbb{R}^{B \times T \times 320}$ and token IDs $\mathbf{t}$:
   $$m_{b,i} = \mathbb{I}\!\left[t_{b,i} \notin \{\text{CLS}, \text{EOS}, \text{PAD}\}\right]$$
   $$\mathbf{e}^{\text{mean}}_b = \frac{\sum_{i=1}^{T} m_{b,i}\, H_{b,i}}{\sum_{i=1}^{T} m_{b,i}}$$
   Supported selectable modes: `residue_mean` (default, parity-checked against `facebookresearch/esm` `rep[1:L+1].mean(0)` within `atol=1e-4` MPS / `1e-5` CPU), `residue_max`, `cls_token`, and `per_residue` ($L \times 320$).
4. **Scientific Scope & Projections:** ESM-2 embeddings are **sequence representations — never 3D folded structures, binding affinities, or functional proofs**. Dimensionality projections require $N \ge 3$ sequences for PCA (showing explained variance per PC) and $N \ge 15$ for UMAP. PDB/mmCIF structure viewing is a separate file-import inspector.

---

## 4. Independent Evaluation, Baselines & Leakage Auditing (M07, W2)

Single-cell perturbation benchmarks (`cell-eval`, `PerturBench`, `scPerturb`) highlight four failure modes that SilicoKit guards deterministically:

### 4.1 Delta-First Metric Suite (Preventing the Control-Correlation Trap)
Raw expression profiles of the same cell line share high housekeeping correlation ($r > 0.95$) even when a model predicts zero perturbation effect. Therefore, every perturbation evaluation computes metrics on **expression shifts** $\Delta \mathbf{x}_p = \boldsymbol{\mu}_{p} - \boldsymbol{\mu}_{\text{ctrl}}$:
- **Primary Delta Metrics:**
  - Per-perturbation Pearson $r(\Delta \hat{\mathbf{x}}_p, \Delta \mathbf{x}^{\text{obs}}_p)$ and Spearman $\rho$ across: (a) all aligned expressed genes and (b) observed top-$K$ DEGs ($K \in \{20, 50, 100\}$).
  - RMSE and MAE on $\Delta \mathbf{x}_p$ (same unit as input scale).
  - **Directional Sign Accuracy** on top-$K$ DEGs (fraction where $\operatorname{sign}(\Delta \hat{x}_{p,g}) = \operatorname{sign}(\Delta x^{\text{obs}}_{p,g})$).
  - **Top-$K$ / Common-DEG Overlap & Jaccard Index** between predicted and observed top-$K$ shifted genes.
- **Distributional Metrics (Cell-Level Data Only):** Energy Distance (**E-distance**) and 1D/sliced Wasserstein distance via established libraries (`scipy.stats`, `cell-eval`). Suppressed with explicit explanation when inputs are pseudobulk means only.
- **Secondary Metrics:** Absolute post-perturbation Pearson/MSE (clearly labeled *secondary — dominated by baseline housekeeping variance*).

### 4.2 Mandatory Matched Baselines & Leakage Guard
Every W2 evaluation automatically computes two matched baselines on the exact same gene intersection and `eval_split`:
1. **Zero-Change Control Baseline:** $\Delta \hat{\mathbf{x}}^{(0)}_p = \mathbf{0}$ (tests whether the model beats predicting no effect).
2. **Training-Split Mean Perturbation Delta Baseline:**
   $$\Delta \hat{\mathbf{x}}^{(\text{mean})}_p = \frac{1}{|P_{\text{fit}}|} \sum_{q \in P_{\text{fit}}} \Delta \mathbf{x}^{\text{obs}}_q$$
   computed **strictly over `fit_split` perturbations ($P_{\text{fit}} \cap P_{\text{eval}} = \emptyset$)**.
- **Leakage Checks (Automated in M06 & T06):**
  - Assert zero perturbation-ID overlap (and zero cell-barcode overlap) between `fit_split` and `eval_split`.
  - Assert observed outcome arrays for `eval_split` are hashed into a `BlindedCommitment` (`sha256(split_spec + eval_config + observed_digest)`) **before** unblinding and held completely outside predictor/agent inputs.
  - Classify and prominently display `training_exposure_status`:
    - `verified_disjoint_split`: Documented split confirmed excluded from model pretraining/decoder fitting.
    - `domain_overlap_possible`: Dataset belongs to one of the model's pretrained decoder domains (e.g., `tahoe`, `norman`, `replogle`, `vcc`, `sciplex`, `l1000`, `parse`, `dong`, `tisch`) without cryptographic proof of holdout exclusion.
    - `known_training_exposure`: Perturbation/context known to overlap training data.
    - `unknown`: Upstream pretraining corpus overlap cannot be determined.

### 4.3 Replicate-Unit & Statistical Testing Guard (No Pseudoreplication)
- Single-cell datasets often contain thousands of cells from 1–3 biological replicates (wells/donors). Running a two-sample t-test or Wilcoxon test treating individual cells as independent samples inflates false positives drastically.
- **Rule:** Every `MetricRecord` records `replicate_unit` (`well | donor | batch | condition | cell_only_pseudoreplicate | none`).
  - If `replicate_unit == "cell_only_pseudoreplicate"` or `denominator_n < 3`: suppress inferential p-values, emit caveat `"pseudoreplication_risk: cell-level observations are not independent biological replicates"`, and compute non-parametric bootstrap confidence intervals across independent perturbations/replicates only when $n_{\text{independent}} \ge 5$.
  - Multiple testing across genes/conditions applies Benjamini-Hochberg FDR (`scipy.stats.false_discovery_control`) and reports both raw and adjusted values with exact denominator $N$.
  - Zero-variance vectors, `NaN`, or `Inf` produce `is_finite: false` and propagate to `inconclusive` (never silently cast to `0.0`).

---

## 4.4 Recorded cross-study comparison and limits

A limited recorded cross-study comparison on a measured CRISPRi dataset reported aggregate delta Pearson r = −0.0254 for zero-shot CellGemma and r = +0.3733 for a mean-delta baseline calculated from the disjoint fit split. The corresponding reported RMSE values were 0.0331 and 0.0179. The held-out evaluation contained three perturbations, and training exposure was classified as domain_overlap_possible. The [Verification Summary](verification-summary.md) identifies the data source, method, and result record.

In that run, CellGemma did not outperform the simple baseline. The small number of perturbations does not support broad claims about model performance. This observation is included as an unfavorable result, not as independent scientific validation.

## 5. Executable Assertions & Evidence Invalidation Semantics (M08)

- **Separation of Claim vs Criterion:** Claim text is human-authored scientific framing; the criterion AST is a deterministic, side-effect-free predicate evaluated in Rust, as described in ARCHITECTURE.md.
- **Status Semantics:**
  - `criterion_met`: Deterministic numeric/set predicate evaluated true on finite, scope-matched evidence. **Caveat always attached:** *"Computational criterion met within declared split and tolerance; not statistical proof or biological validation."*
  - `criterion_not_met`: Predicate evaluated false on valid finite evidence (negative results are valid scientific evidence).
  - `inconclusive`: Any operand is `NaN`/`Inf`, missing, below `min_denominator_n`, fails scope/split parity between `metric_ref` and `baseline_ref`, or violates replicate-unit preconditions.
  - `stale`: An upstream node connected via `evidence_edges` changed revision (dataset, preprocessing, model, decoder, or parameters). Historical evaluation rows remain immutable for diffing.
  - `error`: Evaluator configuration or schema failure.
- **Selective Re-evaluation:** Editing only an assertion threshold creates a new `AssertionRevision` and evaluates against existing immutable `MetricRecord`s without re-running model inference.

---

## 6. Sensitivity Analysis (M10) & Coverage Explorer (M09) Rules

- **Sensitivity Analysis (M10):** Every branch runs deterministic M06 preflight; incompatible parameter combinations fail early and are reported in the exported matrix alongside successful branches. Comparisons always display shared denominators (gene intersection size, sample count, split ID) and label findings as *stable* or *sensitive across tested variations* — never claiming causal invariance or universal robustness.
- **Experiment Coverage Explorer (M09):** Indexes bounded, explicitly declared public metadata snapshots (e.g., curated Arc Virtual Cell Atlas / `scPerturb` metadata with source revision SHA and refresh timestamp). Every matrix cell distinguishes:
  - `exact_indexed_match` (cell context + perturbation + assay match within catalog snapshot)
  - `partial_match` (e.g., same perturbation in different cell line or dose/time)
  - `no_indexed_match`
  - `unknown` (missing/unmapped identifier)
- **Mandatory Coverage Disclaimer:** UI and exports always display: *"Coverage reflects only the bounded local catalog snapshot (revision & date shown). 'No indexed match' indicates absence from this index — it does NOT establish biological novelty or absence of published literature."*
