# Changelog

Changes to SilicoKit are recorded here. Version numbers describe source and package state; a changelog entry does not mean an installer has been released.

## Unreleased — 0.1.0 development snapshot

This public snapshot contains source code and documentation. It does not include a signed macOS app, installer, or model weights.

### Added

- Native macOS desktop workbench and headless command-line interface sharing a Rust core.
- Python scientific worker runtime with model adapters for CellGemma E4B, ESM-2 8M, ChemBERTa-2, TxGemma 2B Predict, AlphaGenome’s hosted API, and a deterministic K-mer plugin example.
- Project, dataset, run, artifact, metric, assertion, workflow, citation, and portable-bundle workflows.
- Sparse-data handling, reproducibility metadata, blinded evaluation and matched-baseline workflows, literature search, and report export.
- Optional extension mechanisms, MCP integration, user-owned remote compute, and assistant providers with explicit approval controls.
- Research-focused documentation, small reference projects, and explicitly labeled synthetic fixtures.

### Scope and limitations

- This is a source snapshot, not a binary release. No signed or notarized installer is published here.
- Independent external biology review has not been completed. Technical checks do not establish scientific reliability or clinical validity.
- A limited internal CellGemma cross-study evaluation did not outperform its mean-delta baseline. The result and its limits are summarized in the scientific methodology documentation.
- SilicoKit is for non-clinical research and education. Predictions are not diagnoses, treatment recommendations, or evidence of safety or efficacy.
