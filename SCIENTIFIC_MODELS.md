# Scientific Models: Scope and Limitations

This catalog describes the adapters included in the source snapshot. It does not certify scientific reliability, clinical validity, or independent biology review. Model files are not included in the repository; installation resolves files from the selected upstream revision and applies upstream terms and access requirements.

## Included adapters

| Adapter | Execution and access | Inputs and outputs | Key limits |
|---|---|---|---|
| CellGemma E4B | Local weights; Apache-2.0; large download. | A control expression profile, a perturbation, and a matching dataset-specific decoder produce ranked residual gene tokens and a decoder-based expression estimate. | Requires compatible controls, gene vocabulary, and decoder. A limited internal cross-study comparison did not outperform a fit-split mean-delta baseline; see the result below. |
| ESM-2 8M | Local weights; MIT. | Protein FASTA sequences produce per-protein or per-residue embeddings and optional projections. | Embeddings are not 3D structures, folding predictions, binding affinities, or proof of biological function. Input length is limited by the selected model. |
| ChemBERTa-2 77M MTR | Local weights; MIT. | Validated SMILES produce molecular embeddings, similarity values, optional model task outputs, and separately labeled computed RDKit descriptors. | Upstream weights are published as a PyTorch binary. Installation requires an explicit checksum-specific pickle opt-in. Model outputs are not toxicity, efficacy, or safety conclusions. |
| TxGemma 2B Predict | Local weights; gated by Health AI Developer Foundations terms and Hugging Face access. | SMILES plus a supported benchmark task produce task-specific text and parsed output. | Requires the user to accept current upstream terms and provide their own access token. Outputs are non-clinical benchmark predictions. |
| AlphaGenome API | Hosted API; user credentials and network access required; non-commercial terms apply. | Genomic intervals and selected tracks are sent to the service and returned as regulatory signal outputs. | It is not local inference. Review current service terms before sending coordinates; API outputs have contractual restrictions. |
| K-mer and Biophysics Profiler | Local deterministic Plugin SDK example; MIT. | Protein sequences produce k-mer frequencies and Biopython descriptors. | This is a sequence-composition calculation, not a trained model or structure/function prediction. |

Catalog entries for scGPT, Geneformer, AlphaFold, and ESMFold are unsupported placeholders and cannot be run by this source snapshot.

## Reported cross-study observation

A limited recorded cross-study comparison on measured CRISPRi data reported aggregate delta Pearson r = −0.0254 for zero-shot CellGemma and r = +0.3733 for a mean-delta baseline computed from the disjoint fit split. Reported RMSE values were 0.0331 and 0.0179, respectively. The held-out evaluation contained three perturbations and classified training exposure as domain_overlap_possible. See the [Verification Summary](docs/verification-summary.md) for the dataset source, method, and result record.

CellGemma did not outperform that baseline in this run. The small evaluation does not establish general performance. This result is disclosed as an unfavorable observation, not as independent scientific validation.

## Shared interpretation rules

- Treat outputs as predicted, computed, measured, synthetic, or reference-example data according to their recorded origin. Synthetic fixtures are not measured biology.
- Keep model predictions separate from measured observations and deterministic calculations.
- Use matched baselines, report denominators and data splits, and do not treat individual cells as independent biological replicates when nested within a smaller number of samples.
- A computational assertion records a criterion outcome within a declared scope; it is not proof of a biological claim.
- No adapter provides clinical diagnoses, treatment advice, or evidence that an intervention is safe or effective.

See [Scientific Methodology](docs/scientific-methodology.md), the [User Guide](docs/user-guide.md), and [Third-Party Notices](THIRD_PARTY_NOTICES.md) for details and terms.
