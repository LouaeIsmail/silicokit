# Recorded Verification Summary

This note summarizes implementation checks recorded during the v0.1.0 development run. It describes bounded software and numerical checks, not independent biology review, clinical validation, or proof that a model is useful for a particular research question. Model outputs remain predictions.

The source snapshot includes the live-check harnesses and their compact result records. It does not include model weights or the measured dataset. The W2 harness expects the separately obtained, openly licensed dataset to be present in the local cache; it skips when the file is absent. The JSON records omit host memory, per-run timing/resource telemetry, and local file paths.

## Adapter and backend checks

The [live adapter harness](../tests/live_validation/test_live_adapters.py) exercises adapter preflight, worker protocol behavior, and selected model runs. Its [recorded results](../tests/live_validation/adapter_parity_results.json) include pinned upstream revisions and numerical comparisons:

| Adapter | Recorded check | Scope |
|---|---|---|
| CellGemma E4B | One deterministic 64-token Stage 1 run matched the upstream reference output; Stage 2 finite/non-negative and expression-delta invariants were checked. | Reference parity and execution checks; not a held-out accuracy result. |
| ESM-2 8M | Adapter output was compared with upstream Transformers output, and CPU/MPS embeddings were compared on the included benign sequence examples. | Small example inputs; embeddings do not establish protein structure or function. |
| ChemBERTa-2 77M MTR | Adapter output was compared with upstream Transformers output, and CPU/MPS embeddings were compared on included benign molecular examples. | Small example inputs; outputs are not safety, toxicity, or efficacy findings. |
| K-mer & Biophysics Profiler | The example plugin completed its local worker workflow. | Deterministic sequence descriptors, not a learned scientific model. |
| TxGemma 2B Predict | Input and prompt checks ran; inference without gated model access returned the expected access error. | No live inference result is claimed. |

These checks show that selected code paths and numerical comparisons ran for the recorded inputs and pinned revisions. They do not establish performance across tasks, datasets, machines, or model versions.

## One limited measured-data comparison

The [W2 harness](../tests/live_validation/test_w2_measured.py) records a cross-study evaluation using the Adamson et al. K562 CRISPRi Perturb-seq data distributed by [scPerturb on Zenodo (DOI 10.5281/zenodo.13350497)](https://doi.org/10.5281/zenodo.13350497), from the [Adamson et al. 2016 paper](https://doi.org/10.1016/j.cell.2016.11.048). The source record identifies the dataset as CC BY 4.0. The dataset itself is not included here.

The harness prepares a sparse CP10K/log1p revision, commits disjoint fit and evaluation perturbations before unblinding, runs CellGemma with the K562 decoder on three held-out perturbations, and compares delta-first metrics with a mean-change baseline fit only on the fit split. The [recorded summary](../tests/live_validation/w2_measured_results.json) reports aggregate delta Pearson **r = −0.0254** for CellGemma and **r = +0.3733** for the mean-change baseline; corresponding delta RMSE values are **0.0331** and **0.0179**. The evaluation has only three independent held-out perturbations, and the model's K562 training exposure is classified as `domain_overlap_possible`; confidence intervals are suppressed.

For these specific data and settings, CellGemma did not outperform the baseline. The result is an unfavorable, narrow observation and does not support a general performance estimate. Metric definitions, leakage handling, and replicate safeguards are described in [Scientific Methodology](scientific-methodology.md). Adapter scope and limitations are in [Scientific Models](../SCIENTIFIC_MODELS.md).
