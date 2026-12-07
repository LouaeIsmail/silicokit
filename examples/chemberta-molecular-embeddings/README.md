# ChemBERTa-2 molecular embedding reference configuration

This project shows an example configuration for the DeepChem ChemBERTa-77M-MTR adapter using a small table of benign reference compounds. It contains no model weights or prediction outputs.

When run, the adapter can produce molecular embeddings and similarity values; optional model task outputs are labeled Predicted. RDKit physicochemical descriptors are separate deterministic calculations labeled Computed. These outputs are not toxicity, safety, or efficacy conclusions.

The upstream weights are published as a PyTorch binary. The install flow requires an explicit checksum-specific pickle opt-in. MPS and CPU selection depends on the host and installed dependencies.
