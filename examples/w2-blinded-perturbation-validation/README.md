# Blinded evaluation example configuration

This directory contains a project manifest, split/evaluation configuration, and an example assertion for a held-out perturbation evaluation. It demonstrates configuration structure; it does not include the measured dataset or independent reviewer results.

The intended workflow records the split before comparing predictions with held-out measurements, aligns the declared gene set, compares against simple matched baselines, tracks possible training exposure, and avoids treating individual cells as independent biological replicates. These safeguards do not by themselves validate a model or establish a biological conclusion.

See [Scientific Methodology](../../docs/scientific-methodology.md) and the [user guide](../../docs/user-guide.md). Obtain any dataset separately and follow its license and attribution requirements.
