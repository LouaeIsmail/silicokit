# SilicoKit CLI, MCP Server & Python SDK Reference

The headless CLI (`silicokit`), MCP server (`silicokit mcp serve`), and desktop app (`SilicoKit.app`) all execute through the exact same Rust core (`crates/core`, `crates/installer`, `crates/workers`, `crates/security`) and Python worker protocol (`workers/python`).

---

## 1. Headless CLI (`silicokit`)

Every command supports `--json` for machine-readable output and honors `--offline` to enforce the Rust network kill-switch.

```bash
# Hardware & environment preflight (OS, arm64, unified memory, disk, uv)
silicokit info --json

# Project management (M02)
silicokit project init ./my-study --name "K562 Perturbation Study"
silicokit project status --project ./my-study --json
silicokit project reindex --project ./my-study

# Model registry & transparent installation (M01)
silicokit models list --json
silicokit models quote cellgemma-e4b --variant official-bf16 --json
silicokit models install esm2-t6-8m --accept-license
silicokit models verify esm2-t6-8m
silicokit models uninstall esm2-t6-8m --dry-run

# Deterministic preflight linting & manual execution (M03, M06)
silicokit validate --project ./my-study --draft experiments/esm2-smoke.json --json
silicokit run --project ./my-study --draft experiments/esm2-smoke.json --backend pytorch_mps
silicokit runs list --project ./my-study --json
silicokit runs cancel --project ./my-study --run-id <RUN_ID>

# Datasets, evaluation, assertions & sensitivity (M04, M07, M08, M10)
silicokit dataset import --project ./my-study ./data/sample.h5ad --origin measured --license CC-BY-4.0
silicokit evaluate --project ./my-study --config eval/w2-blinded.json
silicokit assertions eval --project ./my-study --assertion-id <ASSERTION_ID>
silicokit sensitivity run --project ./my-study --spec sensitivity/matrix.json

# Portable project bundles & garbage collection (M11, ADR-003)
silicokit bundle export --project ./my-study --output ./study-v1.silicokit.tar.zst
silicokit bundle inspect ./study-v1.silicokit.tar.zst --json
silicokit bundle import ./study-v1.silicokit.tar.zst --dest ./restored-study
silicokit gc --project ./my-study --dry-run
```

> Use the CLI help output for the command surface available in your build.

---

## 2. MCP Server (`silicokit mcp serve`)

External MCP-compatible agents (e.g., Claude Desktop, Claude Code, Codex, or custom research orchestrators) can connect to SilicoKit's core engine over MCP JSON-RPC 2.0 `stdio` transport:

```bash
# Read-only by default, strictly jailed to --project
silicokit mcp serve --project ./my-study

# Opt-in write/compute scopes (explicit authorization flags)
silicokit mcp serve --project ./my-study --allow-write --allow-compute
```

### Exposed Versioned MCP Tools (`protocol_version: 1.0`)

| Tool Name | Default Scope | Description |
|---|---|---|
| `silicokit.inspect` | `read_only` | Read project summary, dataset metadata/paginated rows, run manifests, and artifact summaries within `--project`. |
| `silicokit.validate` | `read_only` | Run deterministic M06 preflight linter on a proposed experiment draft or workflow DAG. |
| `silicokit.metrics` | `read_only` | Query immutable `MetricRecord`s, denominators, caveats, and `training_exposure_status`. |
| `silicokit.assertions` | `read_only` | Inspect `AssertionRevision`s, `AssertionEvaluation` history, and stale lineage in `evidence_edges`. |
| `silicokit.draft` | Requires `--allow-write` | Create or update an experiment draft, workflow draft, or assertion revision proposal (never overwrites immutable runs). |
| `silicokit.run` | Requires `--allow-compute` | Submit a validated experiment draft to the bounded local compute queue (returns `run_id`). |
| `silicokit.poll` | `read_only` | Poll job status, progress phase, and redacted stderr excerpts for a `run_id`. |
| `silicokit.cancel` | Requires `--allow-compute` | Gracefully cancel an in-flight run and clean up process group resources. |
| `silicokit.export` | Requires `--allow-write` | Generate Markdown/HTML/PDF methods report or secret-free `.silicokit.tar.zst` bundle inside `--project`. |

### Security Guarantees for `silicokit mcp serve`
- Never exposes credentials from macOS Keychain or host environment.
- Rejects any file path escaping `--project` via `crates/security::path_guard`.
- Logs diagnostics exclusively to `stderr` so `stdout` remains clean newline-delimited JSON-RPC 2.0.

---

## 3. Remote Compute Worker (`silicokit worker serve`)

For users who own a separate Linux/macOS GPU workstation (no SilicoKit-hosted backend):

```bash
# Executed on your remote workstation via authenticated SSH tunnel
ssh -o BatchMode=yes -o StrictHostKeyChecking=yes user@gpu-box.lab \
  silicokit worker serve --stdio --workspace /srv/silicokit-jail
```

- Uses the identical framed JSON-RPC 2.0 protocol (`schemas/rpc-protocol.schema.json`).
- Performs mandatory `handshake` verifying protocol version, adapter revision SHA, environment lock hash, and GPU memory before accepting jobs.
- Requires explicit user approval of the upload manifest (filenames, SHA-256 digests, total bytes, destination host) before transferring data.

---

## 4. Python SDK & Notebook Integration

Notebooks (`.ipynb`) and local Python scripts inside a SilicoKit project can read immutable artifacts, runs, metrics, and dataset revisions without duplicating parsing logic:

```python
from pathlib import Path
from silicokit_worker.sdk import ProjectClient  # exposed by workers/python

client = ProjectClient(Path("."))
runs = client.list_runs(adapter_id="esm2-t6-8m")
latest = runs[0]
embeddings_df = client.load_artifact_parquet(latest.output_artifact("embeddings"))
metrics = client.list_metrics(run_id=latest.id)
```

- **Isolation:** Notebook Jupyter kernels run inside a project-scoped isolated `uv` environment (`127.0.0.1` local IPC only when explicitly started by the user) and never receive unrelated provider API keys or Keychain credentials.
- **Immutability:** The Python SDK opens CAS artifacts read-only; derived outputs are registered cleanly as new `DatasetRevision` or `Artifact` entries with explicit provenance.
