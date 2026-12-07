# ESM-2 Protein Sequence Embedding Reference Project (W3)

Runs `facebook/esm2_t6_8M_UR50D` (pinned SHA `c731040fcd8d73dceaa04b0a8e6329b345b0f5df`, MIT, ungated) over four benign canonical reference proteins (`proteins_reference.fasta`, UniProt P0CG48, P01308, P00698, P99999).

- **Pooling:** `<cls>`/`<eos>`/`<pad>` excluded residue mean pooling (`320`-dim `float32`) + per-residue `(L, 320)` export + documented 2D PCA projection (`N = 4 >= 3`).
- **Scientific Scope:** ESM-2 embeddings are sequence representations — NOT 3D protein structures, folding predictions, or functional proofs. `sample_backbone_fragment.pdb` is a separate coordinate file strictly for testing the standalone PDB viewer (`is_structure_inference: false`).
