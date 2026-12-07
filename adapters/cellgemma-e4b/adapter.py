"""Official CellGemma E4B two-stage perturbation adapter for SilicoKit (W1, T03).

Implements the exact pinned google/cellgemma-e4b pipeline
(SHA 6212145e0131d3744171739ea5232afc6aaa7c76, Apache 2.0):
- Strict modality-to-decoder compatibility preflight across all 13 official decoders
- Stage 1: Gemma 4 E4B ranked residual gene tokens (persisted separately as `residual_tokens`)
- Stage 2: Dataset-specific PyTorch ExpressionDecoder MLP + `mean_delta_global.json`
  reconstructing finite, non-negative continuous expression and log-fold change
- Zero fabricated outputs; PLE-safe bfloat16 PyTorch MPS/CPU default.
"""

from __future__ import annotations

import gc
import json
from pathlib import Path
from typing import Any

import numpy as np
import pandas as pd
import safetensors.torch
import torch
from rdkit import Chem
from torch import nn

from silicokit_worker.adapter_base import AdapterContext, SilicoKitAdapter, WorkerError
from silicokit_worker.telemetry import PhaseTimer, get_mps_allocated_bytes, get_ru_maxrss_bytes, sha256_file

PROMPT_INSTRUCTION = (
    "Examine how the single-cell sample, captured in 'Source:', responds"
    " transcriptionally to the perturbation under the stated experimental"
    " conditions. You are given the dataset-wide average prediction in 'Mean"
    " Global prediction:' and you need to predict the residual from that mean"
    " to the true final expression."
)

_MEAN_GLOBAL_TASK_ONE_HOT = [0.0] * 7 + [1.0]

DECODER_MODALITY_MAP: dict[str, str] = {
    "tahoe": "drug",
    "l1000": "drug",
    "emeraldbay": "drug",
    "sciplex": "drug",
    "k562": "genetic_knockdown",
    "rpe1": "genetic_knockdown",
    "hepg2": "genetic_knockdown",
    "jurkat": "genetic_knockdown",
    "norman": "genetic_knockdown",
    "vcc": "genetic_knockdown",
    "parse": "cytokine_clinical",
    "dong": "cytokine_clinical",
    "tisch": "cytokine_clinical",
}


class ExpressionDecoder(nn.Module):
    """Exact official CellGemma Stage-2 ExpressionDecoder MLP."""

    def __init__(
        self,
        input_dim: int,
        hidden_dims: list[int],
        max_exp_arg: float = 88.0,
    ) -> None:
        super().__init__()
        self.input_dim = input_dim
        self.max_exp_arg = max_exp_arg
        self.bn0 = nn.BatchNorm1d(input_dim + 1)
        layers: list[nn.Module] = [self.bn0]
        d = input_dim + 1
        for h in hidden_dims:
            layers += [nn.Linear(d, h), nn.ReLU()]
            d = h
        self.mlp = nn.Sequential(*layers, nn.Linear(d, 1))

    def forward(
        self, features: torch.Tensor, control_expression: torch.Tensor
    ) -> torch.Tensor:
        eps = 1e-6
        ctrl = control_expression.view(-1, 1)
        x = self.mlp(torch.cat([features, ctrl], dim=1))
        ctrl_safe = ctrl - torch.where(x >= 0, eps, -eps)
        exp_term = (x / ctrl_safe).clamp(max=self.max_exp_arg)
        neg_delta = ctrl_safe * (torch.exp(exp_term) - 1.0)
        return torch.where(x > 0, x, neg_delta) + eps


def build_source_sentence(
    expr: np.ndarray, gene_names: list[str], top_k: int = 1000
) -> str:
    ranked = [gene_names[i] for i in np.argsort(expr)[::-1] if expr[i] > 0]
    return " ".join(ranked[:top_k])


def build_prompt(
    perturbation_text: str,
    gene_names: list[str],
    ctrl_expr: np.ndarray,
    baseline: np.ndarray,
) -> str:
    return (
        f"{PROMPT_INSTRUCTION}\n\n"
        f"{perturbation_text}\n\n"
        f"Source: {build_source_sentence(ctrl_expr, gene_names)}\n\n"
        f"Mean Global prediction: {build_source_sentence(baseline, gene_names)}\n"
        "Target: "
    )


def wrap_gemma4_turn(prompt: str) -> str:
    return f"<bos><|turn>user\n{prompt}<turn|>\n<|turn>model\n"


def parse_residual_tokens(
    sentence: str, gene_to_idx: dict[str, int]
) -> tuple[list[str], list[str], int]:
    tokens = sentence.split()
    raw_up = [t[1:].upper() for t in tokens if t.startswith("+") and len(t) > 1]
    raw_down = [t[1:].upper() for t in tokens if t.startswith("-") and len(t) > 1]
    up = [g for g in raw_up if g in gene_to_idx]
    down = [g for g in raw_down if g in gene_to_idx]
    dropped = (len(raw_up) - len(up)) + (len(raw_down) - len(down))
    return up, down, dropped


def load_decoder_from_dir(
    model_dir: Path, decoder_id: str, device: str = "cpu"
) -> tuple[ExpressionDecoder, dict[str, float], dict[str, Any]]:
    if decoder_id not in DECODER_MODALITY_MAP:
        raise WorkerError(
            "COMPATIBILITY_MISMATCH",
            f"Unsupported CellGemma decoder '{decoder_id}'. Supported: {sorted(DECODER_MODALITY_MAP)}",
        )
    dec_dir = model_dir / "decoders" / decoder_id
    cfg_path = dec_dir / "config.json"
    weights_path = dec_dir / "model.safetensors"
    mean_path = dec_dir / "mean_delta_global.json"
    for p in (cfg_path, weights_path, mean_path):
        if not p.is_file():
            raise WorkerError(
                "NOT_FOUND",
                f"Required CellGemma decoder asset missing: {p}",
                remediation=f"Install the '{decoder_id}' decoder assets from google/cellgemma-e4b.",
            )
    cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
    decoder = ExpressionDecoder(int(cfg["input_dim"]), list(cfg["hidden_dims"]))
    decoder.load_state_dict(safetensors.torch.load_file(str(weights_path)))
    decoder = decoder.to(device).eval()
    mean_deltas = json.loads(mean_path.read_text(encoding="utf-8"))
    return decoder, mean_deltas, cfg


def reconstruct_stage2(
    response_text: str,
    gene_names: list[str],
    ctrl_expr: np.ndarray,
    mean_deltas: dict[str, float],
    decoder: ExpressionDecoder,
    device: str = "cpu",
) -> dict[str, Any]:
    """Reconstruct continuous expression and LFC from Stage 1 residual tokens + decoder."""
    genes_upper = [g.upper() for g in gene_names]
    gene_to_idx = {g: i for i, g in enumerate(genes_upper)}
    mean_deltas_upper = {k.upper(): float(v) for k, v in mean_deltas.items()}

    missing_in_mean = [g for g in genes_upper if g not in mean_deltas_upper]
    if missing_in_mean:
        raise WorkerError(
            "COMPATIBILITY_MISMATCH",
            f"Control gene vocabulary has {len(missing_in_mean)} genes missing from decoder mean_delta_global.json (e.g. {missing_in_mean[:5]}).",
            remediation="Align control expression genes strictly to the selected decoder vocabulary.",
        )

    ctrl_f32 = np.asarray(ctrl_expr, dtype=np.float32)
    if ctrl_f32.shape != (len(genes_upper),):
        raise WorkerError(
            "VALIDATION_ERROR",
            f"Control vector length ({ctrl_f32.size}) != gene count ({len(genes_upper)}).",
        )
    if not np.all(np.isfinite(ctrl_f32)) or float(ctrl_f32.min()) < 0.0:
        raise WorkerError(
            "NUMERIC_NONFINITE",
            "Control expression vector must contain only finite, non-negative values.",
        )

    mean_vec = np.array([mean_deltas_upper[g] for g in genes_upper], dtype=np.float32)
    baseline = np.maximum(0.0, ctrl_f32 + mean_vec)
    up, down, dropped = parse_residual_tokens(response_text, gene_to_idx)
    residual_vec = np.zeros_like(baseline, dtype=np.float32)

    if up or down:
        features, ctrl_vals, indices = [], [], []
        for is_up, g_list in ((1.0, up), (0.0, down)):
            for rank, gene in enumerate(g_list):
                idx = gene_to_idx[gene]
                features.append(
                    [is_up, float(rank), float(len(up)), float(len(down))]
                    + _MEAN_GLOBAL_TASK_ONE_HOT
                )
                ctrl_vals.append(float(baseline[idx]))
                indices.append(idx)

        feat_t = torch.tensor(features, dtype=torch.float32, device=device)
        ctrl_t = torch.tensor(ctrl_vals, dtype=torch.float32, device=device)
        with torch.no_grad():
            deltas = decoder(feat_t, ctrl_t)
        if device == "mps":
            torch.mps.synchronize()
        residual_vec[indices] = deltas.detach().cpu().numpy().flatten()

    predicted_expr = np.maximum(0.0, baseline + residual_vec)
    predicted_lfc = predicted_expr - ctrl_f32

    if not (np.all(np.isfinite(predicted_expr)) and np.all(np.isfinite(predicted_lfc))):
        raise WorkerError(
            "NUMERIC_NONFINITE",
            "CellGemma Stage 2 reconstruction produced non-finite values.",
            recoverable=False,
        )

    return {
        "genes": genes_upper,
        "up_genes": up,
        "down_genes": down,
        "dropped_oov_tokens": dropped,
        "baseline_expr": baseline,
        "residual_vec": residual_vec,
        "predicted_expr": predicted_expr,
        "predicted_lfc": predicted_lfc,
    }


def _validate_smiles_rdkit(smiles: str) -> str:
    s = smiles.strip()
    if not s:
        raise ValueError("Drug SMILES must be non-empty.")
    mol = Chem.MolFromSmiles(s)
    if mol is None:
        raise ValueError(f"RDKit rejected invalid drug SMILES: {s!r}")
    Chem.SanitizeMol(mol)
    return str(Chem.MolToSmiles(mol, canonical=True))


class CellGemmaAdapter(SilicoKitAdapter):
    def __init__(self, manifest_path: Path) -> None:
        self._manifest_path = manifest_path
        self._manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        self._model: Any = None
        self._tokenizer: Any = None
        self._loaded_dir: Path | None = None
        self._loaded_device: str | None = None

    def manifest(self) -> dict[str, Any]:
        return dict(self._manifest)

    def _resolve_model_dir(self, ctx: AdapterContext) -> Path:
        if ctx.model_dir and ctx.model_dir.is_dir():
            return ctx.model_dir
        from huggingface_hub import snapshot_download

        rev = self._manifest["revisions"][0]["upstream_ref"]
        try:
            return Path(
                snapshot_download(
                    repo_id=self._manifest["upstream_repo_id"],
                    revision=rev,
                    local_files_only=True,
                )
            )
        except Exception as exc:
            raise WorkerError(
                "NOT_FOUND",
                f"CellGemma E4B weights (revision {rev}) are not installed locally.",
                recoverable=True,
                remediation="Install CellGemma E4B from the Model Library before running inference.",
            ) from exc

    def preflight(
        self,
        task_id: str,
        params: dict[str, Any],
        inputs: dict[str, Any],
        backend: str,
    ) -> dict[str, Any]:
        diagnostics: list[dict[str, Any]] = []
        if task_id != "perturbation_prediction":
            diagnostics.append(
                {
                    "rule_id": "CG-TASK-UNSUPPORTED",
                    "severity": "error",
                    "error_code": "VALIDATION_ERROR",
                    "message": f"Unsupported CellGemma task '{task_id}'. Expected 'perturbation_prediction'.",
                }
            )

        if backend not in self._manifest["supported_backends"]:
            diagnostics.append(
                {
                    "rule_id": "CG-BACKEND-UNSUPPORTED",
                    "severity": "error",
                    "error_code": "COMPATIBILITY_MISMATCH",
                    "message": f"Backend '{backend}' unsupported. Supported: {self._manifest['supported_backends']}",
                }
            )

        decoder_id = str(params.get("decoder_id", "")).strip().lower()
        pert_type = str(params.get("perturbation_type", "")).strip().lower()
        if decoder_id not in DECODER_MODALITY_MAP:
            diagnostics.append(
                {
                    "rule_id": "CG-DECODER-UNSUPPORTED",
                    "severity": "error",
                    "error_code": "COMPATIBILITY_MISMATCH",
                    "message": f"Unsupported CellGemma decoder '{decoder_id}'. Supported: {sorted(DECODER_MODALITY_MAP)}",
                    "remediation": "Select one of the 13 official CellGemma dataset decoders.",
                }
            )
        else:
            expected_mod = DECODER_MODALITY_MAP[decoder_id]
            if pert_type != expected_mod:
                diagnostics.append(
                    {
                        "rule_id": "CG-MODALITY-DECODER-MISMATCH",
                        "severity": "error",
                        "error_code": "COMPATIBILITY_MISMATCH",
                        "message": (
                            f"Decoder '{decoder_id}' supports modality '{expected_mod}', "
                            f"not '{pert_type}'."
                        ),
                        "remediation": f"Select a '{pert_type}'-compatible decoder or adjust perturbation modality.",
                    }
                )

        if pert_type == "drug":
            smiles = str(params.get("drug_smiles", "")).strip()
            drug_name = str(params.get("drug_name", "")).strip()
            if not drug_name:
                diagnostics.append(
                    {
                        "rule_id": "CG-DRUG-NAME-MISSING",
                        "severity": "error",
                        "error_code": "VALIDATION_ERROR",
                        "message": "drug_name is required for drug perturbation predictions.",
                    }
                )
            try:
                _validate_smiles_rdkit(smiles)
            except ValueError as exc:
                diagnostics.append(
                    {
                        "rule_id": "CG-SMILES-INVALID",
                        "severity": "error",
                        "error_code": "VALIDATION_ERROR",
                        "message": str(exc),
                    }
                )
            conc = params.get("concentration_um")
            if conc is None or float(conc) < 0:
                diagnostics.append(
                    {
                        "rule_id": "CG-CONCENTRATION-INVALID",
                        "severity": "error",
                        "error_code": "VALIDATION_ERROR",
                        "message": "concentration_um must be a non-negative number.",
                    }
                )
        elif pert_type == "genetic_knockdown":
            gene = str(params.get("target_gene", "")).strip()
            if not gene:
                diagnostics.append(
                    {
                        "rule_id": "CG-TARGET-GENE-MISSING",
                        "severity": "error",
                        "error_code": "VALIDATION_ERROR",
                        "message": "target_gene (HGNC symbol) is required for genetic_knockdown.",
                    }
                )
        elif pert_type == "cytokine_clinical":
            if not str(params.get("cytokine_prompt", "")).strip():
                diagnostics.append(
                    {
                        "rule_id": "CG-CYTOKINE-PROMPT-MISSING",
                        "severity": "error",
                        "error_code": "VALIDATION_ERROR",
                        "message": "cytokine_prompt is required for cytokine_clinical perturbations.",
                    }
                )

        # Validate precision (no silent blanket quantization)
        precision = str(params.get("precision", "bfloat16"))
        if precision not in {"bfloat16", "float32"}:
            diagnostics.append(
                {
                    "rule_id": "CG-PLE-QUANTIZATION-BLOCKED",
                    "severity": "error",
                    "error_code": "COMPATIBILITY_MISMATCH",
                    "message": f"Precision '{precision}' is blocked for CellGemma E4B; Per-Layer Embeddings require bfloat16/float32.",
                }
            )

        passed = not any(d["severity"] == "error" for d in diagnostics)
        mem = self._manifest["revisions"][0]["memory_requirements"].get(backend, {})
        return {
            "passed": passed,
            "diagnostics": diagnostics,
            "estimated_peak_memory_bytes": mem.get("max_bytes"),
        }

    def _ensure_stage1_loaded(self, model_dir: Path, backend: str) -> tuple[str, str | None]:
        from transformers import AutoModelForCausalLM, AutoTokenizer

        fallback_reason: str | None = None
        if backend == "pytorch_mps":
            if torch.backends.mps.is_available():
                device = "mps"
                backend_actual = "pytorch_mps"
            else:
                device = "cpu"
                backend_actual = "pytorch_cpu"
                fallback_reason = "MPS unavailable on host; fell back to PyTorch CPU bfloat16."
        else:
            device = "cpu"
            backend_actual = "pytorch_cpu"

        if (
            self._model is not None
            and self._loaded_dir == model_dir
            and self._loaded_device == device
        ):
            return backend_actual, fallback_reason

        self.unload()
        self._tokenizer = AutoTokenizer.from_pretrained(
            str(model_dir), local_files_only=True, trust_remote_code=False
        )
        self._model = (
            AutoModelForCausalLM.from_pretrained(
                str(model_dir),
                local_files_only=True,
                trust_remote_code=False,
                dtype=torch.bfloat16,
                device_map=None,
            )
            .to(device)
            .eval()
        )
        if device == "mps":
            torch.mps.synchronize()
        self._loaded_dir = model_dir
        self._loaded_device = device
        return backend_actual, fallback_reason

    def smoke_test(self, ctx: AdapterContext) -> dict[str, Any]:
        model_dir = self._resolve_model_dir(ctx)
        # Verify official Stage 2 decoder + mean_delta_global + controls_sample integrity
        controls = json.loads((model_dir / "controls_sample.json").read_text(encoding="utf-8"))
        decoder, mean_deltas, cfg = load_decoder_from_dir(model_dir, "tahoe", device="cpu")
        tahoe_ctrl = controls["tahoe"]
        genes = [g.upper() for g in tahoe_ctrl["genes"]]
        ctrl_vec = np.array(tahoe_ctrl["cells"][0]["expression"], dtype=np.float32)

        # Deterministic Stage 2 smoke verification with 2 valid genes from vocabulary
        sample_tokens = f"+{genes[0]} -{genes[1]}"
        rec = reconstruct_stage2(sample_tokens, genes, ctrl_vec, mean_deltas, decoder, device="cpu")
        return {
            "passed": bool(
                len(rec["genes"]) == len(genes)
                and np.all(np.isfinite(rec["predicted_expr"]))
                and float(rec["predicted_expr"].min()) >= 0.0
            ),
            "decoder_tested": "tahoe",
            "decoder_config": cfg,
            "gene_vocab_size": len(genes),
            "model_dir": str(model_dir),
        }

    def run(
        self,
        ctx: AdapterContext,
        task_id: str,
        params: dict[str, Any],
        inputs: dict[str, Any],
    ) -> dict[str, Any]:
        timer = PhaseTimer()
        ctx.cancel.raise_if_cancelled()
        model_dir = self._resolve_model_dir(ctx)
        decoder_id = str(params["decoder_id"]).lower()
        pert_type = str(params["perturbation_type"]).lower()

        timer.start("prepare")
        ctx.progress.emit("prepare", 0.1, f"Loading {decoder_id} decoder and control expression")
        decoder, mean_deltas, dec_cfg = load_decoder_from_dir(model_dir, decoder_id, device="cpu")

        if "control_genes" in inputs and "control_expression" in inputs:
            genes = [str(g).upper() for g in inputs["control_genes"]]
            ctrl_expr = np.array(inputs["control_expression"], dtype=np.float32)
        else:
            controls = json.loads(
                (model_dir / "controls_sample.json").read_text(encoding="utf-8")
            )
            if decoder_id not in controls:
                raise WorkerError(
                    "NOT_FOUND",
                    f"Decoder '{decoder_id}' not present in controls_sample.json; supply explicit control_expression input.",
                )
            cell_idx = int(params.get("cell_idx", 0))
            cells = controls[decoder_id]["cells"]
            if cell_idx < 0 or cell_idx >= len(cells):
                raise WorkerError(
                    "VALIDATION_ERROR",
                    f"cell_idx {cell_idx} out of range (0..{len(cells) - 1}) for '{decoder_id}'.",
                )
            genes = [str(g).upper() for g in controls[decoder_id]["genes"]]
            ctrl_expr = np.array(cells[cell_idx]["expression"], dtype=np.float32)

        mean_upper = {k.upper(): float(v) for k, v in mean_deltas.items()}
        mean_vec = np.array([mean_upper[g] for g in genes], dtype=np.float32)
        baseline = np.maximum(0.0, ctrl_expr + mean_vec)

        if pert_type == "drug":
            canon_smiles = _validate_smiles_rdkit(str(params["drug_smiles"]))
            pert_text = (
                f"Drug name: {params['drug_name']}\n"
                f"Drug SMILES: {canon_smiles}\n"
                f"Concentration: {params['concentration_um']} uM"
            )
        elif pert_type == "genetic_knockdown":
            kg = json.loads((model_dir / "kg_sentences.json").read_text(encoding="utf-8"))
            target_gene = str(params["target_gene"]).strip().upper()
            if target_gene not in kg:
                raise WorkerError(
                    "COMPATIBILITY_MISMATCH",
                    f"Target gene '{target_gene}' not found in official kg_sentences.json.",
                )
            pert_text = f"Gene knockdown: {kg[target_gene].strip()}"
        else:
            pert_text = str(params["cytokine_prompt"]).strip()

        prompt = build_prompt(pert_text, genes, ctrl_expr, baseline)
        timer.stop("prepare")

        ctx.cancel.raise_if_cancelled()
        timer.start("inference")
        ctx.progress.emit("stage1_generate", 0.3, "Running CellGemma E4B Stage 1 token generation")
        backend_actual, fallback_reason = self._ensure_stage1_loaded(
            model_dir, ctx.backend_requested
        )
        device = "mps" if backend_actual == "pytorch_mps" else "cpu"
        seed = ctx.seed if ctx.seed is not None else 42
        torch.manual_seed(seed)
        if device == "mps":
            torch.mps.manual_seed(seed)

        formatted = wrap_gemma4_turn(prompt)
        enc = self._tokenizer(formatted, return_tensors="pt", add_special_tokens=False).to(device)
        prompt_tokens = int(enc["input_ids"].shape[1])
        eot_id = self._tokenizer.convert_tokens_to_ids("<turn|>")
        max_new_tokens = int(params.get("max_new_tokens", 512))
        do_sample = bool(params.get("do_sample", False))
        gen_kwargs: dict[str, Any] = {
            "max_new_tokens": max_new_tokens,
            "do_sample": do_sample,
            "pad_token_id": self._tokenizer.pad_token_id,
            "eos_token_id": [self._tokenizer.eos_token_id, eot_id],
        }
        if do_sample:
            gen_kwargs["temperature"] = float(params.get("temperature", 0.7))

        with torch.no_grad():
            out_ids = self._model.generate(**enc, **gen_kwargs)
        if device == "mps":
            torch.mps.synchronize()
        gen_ids = out_ids[0, prompt_tokens:].detach().cpu().tolist()
        response_text = self._tokenizer.decode(gen_ids, skip_special_tokens=True).strip()
        timer.stop("inference")

        ctx.cancel.raise_if_cancelled()
        timer.start("decode")
        ctx.progress.emit("stage2_decode", 0.8, f"Reconstructing continuous expression with {decoder_id} decoder")
        rec = reconstruct_stage2(
            response_text, genes, ctrl_expr, mean_deltas, decoder, device="cpu"
        )
        timer.stop("decode")

        # Persist Stage 1 residual tokens separately from Stage 2 continuous expression
        stage1_path = ctx.output_dir / "stage1_residual_tokens.json"
        stage1_payload = {
            "data_origin": "predicted",
            "stage": "stage1_residual_tokens",
            "notice": "Stage 1 ranked residual gene tokens represent deviations from the dataset global mean-shift baseline, NOT continuous expression values.",
            "decoder_id": decoder_id,
            "perturbation_type": pert_type,
            "prompt_tokens": prompt_tokens,
            "generated_tokens": len(gen_ids),
            "up_genes": rec["up_genes"],
            "down_genes": rec["down_genes"],
            "dropped_oov_tokens": rec["dropped_oov_tokens"],
            "raw_response_text": response_text,
        }
        stage1_path.write_text(json.dumps(stage1_payload, indent=2) + "\n", encoding="utf-8")

        stage2_df = pd.DataFrame(
            {
                "gene": rec["genes"],
                "control_expression": ctrl_expr.astype(np.float64),
                "baseline_mean_shift_expression": rec["baseline_expr"].astype(np.float64),
                "stage2_residual_delta": rec["residual_vec"].astype(np.float64),
                "predicted_expression": rec["predicted_expr"].astype(np.float64),
                "predicted_lfc": rec["predicted_lfc"].astype(np.float64),
            }
        )
        stage2_path = ctx.output_dir / "stage2_continuous_expression.parquet"
        stage2_df.to_parquet(stage2_path, index=False)

        lfc_path = ctx.output_dir / "stage2_log_fold_change.csv"
        stage2_df[["gene", "control_expression", "predicted_expression", "predicted_lfc"]].to_csv(
            lfc_path, index=False
        )

        artifacts = [
            {
                "kind": "residual_tokens",
                "media_type": "application/json",
                "data_origin": "predicted",
                "path": str(stage1_path),
                "sha256": sha256_file(stage1_path),
                "byte_size": stage1_path.stat().st_size,
                "metadata": {
                    "decoder_id": decoder_id,
                    "up_count": len(rec["up_genes"]),
                    "down_count": len(rec["down_genes"]),
                    "dropped_oov_tokens": rec["dropped_oov_tokens"],
                },
            },
            {
                "kind": "continuous_expression",
                "media_type": "application/vnd.apache.parquet",
                "data_origin": "predicted",
                "path": str(stage2_path),
                "sha256": sha256_file(stage2_path),
                "byte_size": stage2_path.stat().st_size,
                "metadata": {
                    "decoder_id": decoder_id,
                    "decoder_config": dec_cfg,
                    "gene_count": len(rec["genes"]),
                    "input_scale": "log1p_cp10k",
                    "lfc_formula": "predicted_expr - control_expr (natural log1p scale)",
                    "all_finite": True,
                    "nonnegative_expression": True,
                },
            },
            {
                "kind": "log_fold_change",
                "media_type": "text/csv",
                "data_origin": "predicted",
                "path": str(lfc_path),
                "sha256": sha256_file(lfc_path),
                "byte_size": lfc_path.stat().st_size,
                "metadata": {
                    "lfc_formula": "predicted_expr - control_expr",
                    "log_base": "e",
                    "pseudocount": 1e-6,
                    "units": "log1p_delta",
                    "gene_count": len(rec["genes"]),
                },
            },
        ]

        return {
            "backend_actual": backend_actual,
            "backend_fallback_reason": fallback_reason,
            "artifacts": artifacts,
            "metrics": [],
            "timings_ms": timer.finish(),
            "resource_usage": {
                "peak_rss_bytes": get_ru_maxrss_bytes(),
                "peak_gpu_memory_bytes": get_mps_allocated_bytes() or 0,
            },
            "summary": {
                "decoder_id": decoder_id,
                "gene_count": len(rec["genes"]),
                "parsed_up_count": len(rec["up_genes"]),
                "parsed_down_count": len(rec["down_genes"]),
                "pred_expr_min": round(float(rec["predicted_expr"].min()), 6),
                "pred_expr_max": round(float(rec["predicted_expr"].max()), 6),
            },
        }

    def unload(self) -> None:
        self._model = None
        self._tokenizer = None
        self._loaded_dir = None
        self._loaded_device = None
        gc.collect()
        if hasattr(torch.backends, "mps") and torch.backends.mps.is_available():
            torch.mps.empty_cache()
