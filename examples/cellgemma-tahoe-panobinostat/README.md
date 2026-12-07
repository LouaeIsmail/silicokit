# CellGemma E4B reference configuration

This project configures a manual run using the upstream CellGemma E4B model and its dataset-specific decoders. It contains parameters and instructions, not model weights, biological input matrices, or prediction outputs.

The manifest pins the upstream revision and declares the Apache-2.0 license. Model files are retrieved only after the user reviews the current install estimate and terms. The example uses a Tahoe drug decoder for its drug configuration and a separate K562 decoder for its CRISPR configuration.

Open the project in Manual Experiment, review the selected decoder and input requirements, run preflight, and inspect the provenance of any output. A Stage 1 ranked gene-token list is not itself a continuous expression prediction.

Computational outputs are research predictions. They do not establish therapeutic efficacy, clinical safety, or laboratory validation.
