"""Blinded split & evaluation configuration commitment before unblinding (M07, W2, T06)."""

from __future__ import annotations

from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

from silicokit_worker.adapter_base import WorkerError
from silicokit_worker.models import utc_now_iso
from silicokit_worker.telemetry import canonical_json_sha256, sha256_file


@dataclass(frozen=True)
class BlindedCommitment:
    commitment_sha256: str
    split_spec_sha256: str
    eval_config_sha256: str
    observed_digest_sha256: str
    committed_at: str
    split_id: str

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


def create_blinded_commitment(
    split_spec: dict[str, Any],
    eval_config: dict[str, Any],
    observed_source: Path | str,
    *,
    observed_is_digest: bool = False,
) -> BlindedCommitment:
    """Commit split_spec, evaluation config, and observed outcome digest before unblinding."""
    if observed_is_digest:
        obs_digest = str(observed_source).lower().strip()
    else:
        obs_path = Path(observed_source)
        if not obs_path.is_file():
            raise WorkerError("NOT_FOUND", f"Observed dataset file not found: {obs_path}")
        obs_digest = sha256_file(obs_path)

    split_sha = canonical_json_sha256(split_spec)
    cfg_sha = canonical_json_sha256(eval_config)
    combined = canonical_json_sha256(
        {
            "split_spec_sha256": split_sha,
            "eval_config_sha256": cfg_sha,
            "observed_digest_sha256": obs_digest,
        }
    )
    return BlindedCommitment(
        commitment_sha256=combined,
        split_spec_sha256=split_sha,
        eval_config_sha256=cfg_sha,
        observed_digest_sha256=obs_digest,
        committed_at=utc_now_iso(),
        split_id=str(split_spec.get("split_id", "heldout-v1")),
    )


def verify_blinded_commitment(
    expected_commitment_sha256: str,
    split_spec: dict[str, Any],
    eval_config: dict[str, Any],
    observed_digest_sha256: str,
) -> dict[str, Any]:
    """Verify that neither split, evaluation configuration, nor observed data changed post-commit."""
    recomputed = create_blinded_commitment(
        split_spec=split_spec,
        eval_config=eval_config,
        observed_source=observed_digest_sha256,
        observed_is_digest=True,
    )
    matched = recomputed.commitment_sha256 == expected_commitment_sha256.lower().strip()
    if not matched:
        raise WorkerError(
            "CHECKSUM_MISMATCH",
            "Blinded commitment verification failed: split_spec, eval_config, or observed data was modified after commitment.",
            recoverable=False,
            remediation="Restore the exact committed split/config or create a new blinded evaluation commitment.",
            details={
                "expected_commitment_sha256": expected_commitment_sha256,
                "recomputed_commitment_sha256": recomputed.commitment_sha256,
            },
        )
    return {
        "verified": True,
        "commitment_sha256": recomputed.commitment_sha256,
        "unblinded_at": utc_now_iso(),
    }
