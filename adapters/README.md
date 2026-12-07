# Scientific Model Adapters

This directory holds first-party and reference scientific model adapters matching `SCIENTIFIC_MODELS.md` and the worker contract in `workers/python/`:

- `cellgemma/` — CellGemma E4B two-stage perturbation prediction adapter (pinned revision, official decoder & controls assets)
- `txgemma/` — TxGemma 2B Predict TDC task adapter (with explicit Health AI Developer Foundation gating/terms handling)
- `esm2/` — ESM-2 protein embedding adapter (`facebook/esm2_t6_8M_UR50D`)
- Optional & SDK example adapters (e.g., API-connected AlphaGenome, contributor SDK reference adapter)

Adapters are wired in subsequent milestones after the scientific reference spike and canonical contracts land. No fabricated outputs or placeholder predictions are permitted.
