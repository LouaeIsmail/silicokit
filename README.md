# SilicoKit

**A local-first computational biology workbench for Apple Silicon.** SilicoKit brings scientific models, measured datasets, reproducible experiments, and result review into one macOS desktop app, with a headless CLI for automation.

SilicoKit is open-source software under the MIT License. It is built for research and education, with a manual workflow that works without an AI assistant, cloud account, or LLM API key.

> **Research and education only.** SilicoKit outputs model predictions and computed summaries. They are not diagnoses, treatment recommendations, clinical evidence, or substitutes for experimental validation. Performance depends on the model, data, and task; results must be evaluated in context.

## Source-only repository

This repository contains application source, examples, and documentation. It does **not** include a signed or notarized app download, model weights, or large research datasets. Build the app from source using the steps below. Model weights are fetched separately only when you choose to install a model.

## See SilicoKit

![SilicoKit walkthrough preview](docs/demo/silicokit-walkthrough-preview.gif)

The preview shows the desktop workbench. It is not a scientific performance benchmark; see the model notes and evaluation guidance below for what has and has not been verified.

## Who it is for

SilicoKit is for computational biologists, wet-lab researchers who want a local analysis workbench, students, and developers building scientific model adapters. It combines:

- **Local scientific model runs** with pinned model revisions, explicit license and access information, checksum checks, resource estimates, and recorded backends.
- **A manual-first research workflow** for importing datasets, preparing derived revisions, validating inputs, running experiments, and inspecting outputs.
- **Perturbation evaluation** that compares predicted changes with measured changes and simple matched baselines, while recording split, provenance, and training-exposure caveats.
- **Evidence and reproducibility tools** for assertions, sensitivity sweeps, workflows, citations, reports, and portable project bundles.
- **Optional AI assistance** with approval controls. Assistant use is separate from scientific models and never required to run the manual workflow.
- **A CLI, MCP interface, and Python SDK** that use the same core project and worker protocols as the desktop app.

The app is designed for macOS on Apple Silicon. Some source components advertise Linux support, but this README does not claim that the complete desktop experience has been verified across other platforms.

## Start manually, with no AI provider

A small protein-embedding example is a practical first workflow:

1. Build and open SilicoKit using the [source setup](#build-from-source).
2. Create or open a project from the Welcome screen.
3. In Model Library, inspect and install **ESM-2 (t6 8M UR50D)**. Its weights are roughly 31 MB; the installer shows the resolved download and resource estimate before installation.
4. Open the **ESM-2 Protein Sequence Embeddings** example in the project browser or from [examples/esm2-ubiquitin-insulin](examples/esm2-ubiquitin-insulin/README.md).
5. Run it from **Manual Experiment**, then inspect the 320-dimensional embeddings and provenance in Results Inspector.

This workflow does not require an AI account or API key. The supplied FASTA sequences are reference inputs, not a validation set or evidence of biological function. ESM-2 embeddings are not protein structures.

## What is implemented and what has been exercised

The table distinguishes a supported path from a scientific claim. The [Recorded Verification Summary](docs/verification-summary.md) links to the included harnesses and compact records for the v0.1.0 backend and evaluation checks. These checks cover selected inputs and settings; they do not establish model accuracy for other datasets or research questions.

| Adapter | Task and access | Backend evidence recorded for v0.1.0 | Limits and prerequisites |
|---|---|---|---|
| **CellGemma E4B** | Local two-stage perturbation modeling; Apache-2.0; open weights | Recorded selected-run and upstream reference-parity checks; the separate measured-data comparison did not beat its fit-split baseline | Large download (about 15.6 GB for the referenced files) and high memory use; review the current install estimate. Requires a matching dataset decoder and compatible input context. Ranked residual tokens are not expression values. |
| **ESM-2 t6 8M UR50D** | Local protein-sequence embeddings; MIT; ungated | Recorded upstream-reference and CPU/MPS parity checks on small example inputs | Produces 320-dimensional sequence embeddings, not 3D structures, folding predictions, binding affinity, or proof of function. Sequences above the supported length need an explicit policy. |
| **ChemBERTa-2 77M MTR** | Local SMILES embeddings and model head outputs; MIT; ungated | Recorded upstream-reference and CPU/MPS parity checks on small example inputs | Produces 384-dimensional embeddings and standardized task outputs. The upstream weight file is a pickle-format checkpoint, so installation requires explicit opt-in to its pinned SHA-256. Outputs are not toxicity, safety, or efficacy findings. |
| **K-mer & Biophysics Profiler** | Deterministic example adapter; MIT; no model download | Recorded local worker workflow check | Computes sequence composition and descriptors; it is not a learned predictor. |
| **TxGemma 2B Predict** | Gated local model for two benchmark tasks; access requires accepting the upstream HAI-DEF terms and a user Hugging Face token | Install planning and prompt/input checks are implemented; live inference was blocked without approved model access | No live-run claim. The supported tasks are benchmark predictions for BBB_Martins and Solubility_AqSolDB. These are not clinical conclusions. |
| **AlphaGenome API** | Optional hosted genomic-interval service; requires the user's API key and acceptance of current upstream terms | Connection and request-payload preview are implemented; no live request is claimed | When used, the selected genomic coordinates leave the machine for the service. It is unavailable in Offline Mode. Review current upstream terms before use. |
| **scGPT, Geneformer, AlphaFold, ESMFold** | Catalog references only | Not executable in this version | They are not installed or supported model adapters. |

The app resolves download sizes and model file checksums from pinned revisions. Treat the current Model Library and upstream model pages as the source of truth for access, terms, and disk needs. Third-party model and data licenses remain separate from the MIT license for SilicoKit code.

### One measured negative result

A cross-study CellGemma perturbation evaluation on three independent perturbations recorded delta Pearson correlation **r = -0.0254** for CellGemma and **r = +0.3733** for the fit-split mean-change baseline. The recorded methods, data source, limits, and result file are linked in the [Verification Summary](docs/verification-summary.md). On that specific evaluation, CellGemma did not beat the simple baseline. With only three independent perturbations, the result does not support a reliable confidence interval. This is one narrow result, not a general estimate of CellGemma performance.

SilicoKit emphasizes change-versus-control metrics because absolute expression correlations can be dominated by shared housekeeping signal. It also tracks the independent replicate unit; cells from the same well or donor are not independent biological replicates.

## Common workflows

### Local model inference

Install a model from Model Library, review its license and resource estimate, then use **Manual Experiment** to select the model, input data, parameters, and compute backend. Validate before running. Results include the selected model revision, configuration, backend, and other provenance needed to interpret the run.

### Single-cell perturbation evaluation

Import a dataset you are licensed to use, preserve the original file, and prepare derived revisions for normalization or gene alignment. Lock a fit/evaluation split before comparing predictions. Review delta-first metrics against zero-change and fit-split mean-change baselines, and inspect the training-exposure and replicate-unit caveats.

See [examples/w2-blinded-perturbation-validation](examples/w2-blinded-perturbation-validation/README.md) for the reference workflow. It documents the evaluation structure and does not bundle or fabricate a measured biological result.

### Molecule and protein workflows

Use the [ChemBERTa molecular embeddings example](examples/chemberta-molecular-embeddings/README.md) for SMILES input, or the [ESM-2 example](examples/esm2-ubiquitin-insulin/README.md) for protein sequences. The [CellGemma example](examples/cellgemma-tahoe-panobinostat/README.md) demonstrates a decoder-specific workflow. The [TxGemma example](examples/txgemma-bbb-solubility/README.md) requires separate upstream access approval.

### Optional assistant and MCP workflows

The AI assistant is an optional interface for planning and working with a project. It uses separately selected providers and models; it is not the scientific model being evaluated. Changes, compute, and network actions are subject to the app's approval controls.

The MCP server is read-only by default. Write and compute scopes require explicit flags. See [CLI, MCP, and Python SDK reference](docs/cli-and-sdk.md) for command examples and protocol details.

## How SilicoKit treats results

Results are labeled by origin:

| Label | Meaning |
|---|---|
| **Measured** | Imported from an experiment or dataset. |
| **Predicted** | Produced by a scientific model. Predictions can be wrong. |
| **Computed** | Produced by a deterministic calculation or metric. |
| **Synthetic fixture** | Artificial test data, labeled as such and not biological evidence. |

An assertion marked met means that a declared computational criterion was satisfied on the specified evidence and scope. It does not mean the biological claim is proven. Changed upstream inputs can mark dependent evidence stale. Negative or inconclusive outcomes remain visible.

Read [Scientific Methodology](docs/scientific-methodology.md) for metric definitions, baseline rules, split and leakage handling, replicate safeguards, and adapter-specific conventions. Read [Scientific Models](SCIENTIFIC_MODELS.md) for the model catalog and scope notes.

## Privacy and security

SilicoKit has no SilicoKit-hosted backend, account requirement, or mandatory AI-provider key. There is no silent cloud fallback. Local workflows can be used without enabling an assistant or hosted API.

Network access occurs when you choose an action that needs it, such as downloading a model, searching a public literature or dataset source, using a hosted model API, or calling a cloud assistant provider. Offline Mode blocks network access through the app's policy layer. AlphaGenome is a hosted service; review its payload before sending and understand that the selected coordinates are transmitted.

API credentials and Hugging Face tokens are stored in macOS Keychain or, if chosen, session-only memory. They are not included in project bundles. Model files are checksum-verified; unsafe pickle-format weights require explicit user approval for the exact pinned file. See [Security Policy](SECURITY.md) and [Threat Model](docs/threat-model.md).

## Build from source

### Requirements

- macOS 13 or newer on Apple Silicon (arm64)
- Xcode Command Line Tools
- Rust and Cargo (Rust 1.80 or newer)
- Node.js 20 or newer and npm
- Astral uv 0.5 or newer

The Python worker uses an isolated uv-managed environment. Model weights and large research datasets are not part of the source checkout.

### Run the desktop app in development

~~~bash
git clone https://github.com/louaeismail/silicokit.git
cd silicokit
npm ci
npm run dev:desktop
~~~

The first setup may need network access to install locked software dependencies. The desktop app provisions its Python runtime and model-specific environments when needed.

### Build the desktop app and CLI

~~~bash
npm ci
npm run build
cargo tauri build --target aarch64-apple-darwin
cargo build --release --locked -p silicokit-cli --target aarch64-apple-darwin
~~~

The Tauri build creates a local app bundle. A locally built app may be unsigned or ad-hoc signed and may show a macOS Gatekeeper warning. Apple Developer ID signing and notarization are distribution steps for packaged macOS apps; they are not prerequisites for reading, modifying, or building this open-source source code. This repository does not include a signed app download.

For fully pinned build, test, and packaging instructions, see [Reproducible Builds](docs/reproducible-builds.md).

## CLI, Python SDK, and extensions

The headless **silicokit** CLI supports project management, model installation and verification, experiment validation and runs, datasets, evaluation, assertions, sensitivity analyses, bundles, and preflight information.

~~~bash
silicokit info --json
silicokit project init ./my-study --name "My Research Project"
silicokit models list --json
~~~

The examples above show command shapes, not a substitute for reviewing model terms or validating a scientific protocol. See [CLI, MCP, and Python SDK Reference](docs/cli-and-sdk.md) for supported flags, machine-readable output, MCP scopes, remote-worker boundaries, and Python SDK usage.

The [Plugin SDK](docs/plugin-sdk.md) documents how to add a scientific adapter. Plugins run in isolated environments with declared manifests and permissions. Markdown skills for assistants are a separate, untrusted context mechanism; they do not grant system permissions.

## Project map

| Path | Contents |
|---|---|
| **apps/desktop/** | Tauri desktop shell and React/TypeScript interface |
| **crates/** | Rust domain core, installer, workers, security, and CLI |
| **packages/** | Shared UI and TypeScript contracts |
| **workers/python/** | Isolated scientific worker, data pipeline, evaluation, and Python SDK |
| **adapters/** | Scientific model adapters and the example plugin |
| **schemas/** | Versioned JSON schemas |
| **examples/** | Reference project files and input examples |
| **fixtures/** | Small licensed inputs and clearly labeled synthetic test fixtures |
| **docs/** | User guide, scientific methodology, extension guide, build notes, and threat model |

For a screen-by-screen introduction, see the [User Guide](docs/user-guide.md). For system boundaries and components, see [Architecture](ARCHITECTURE.md).

## Troubleshooting

| Symptom | What to check |
|---|---|
| A model will not install | Review its license/access gate, network availability, free disk, and the install sheet's resolved size and peak-memory estimate. Gated models require acceptance on the upstream service; SilicoKit does not bypass access controls. |
| A model fails preflight | Check input type, sequence or molecule limits, normalization state, and whether a CellGemma decoder matches the cell context and perturbation. |
| A run is blocked in Offline Mode | Model downloads, public search, hosted services, remote workers, and cloud providers need network access. Installed local workflows continue to work. |
| A run needs more memory | Check the selected backend's estimate, close other memory-heavy applications, or select a smaller supported task. Do not assume the app can safely fit a model by swapping precision silently. |
| Results differ from expectations | Confirm the model revision, backend, data origin, input scale, gene intersection, decoder, split, and baselines in run provenance. Compare predictions with measured data and matched baselines. |
| The macOS app will not open | A locally built or otherwise unsigned app may trigger Gatekeeper. Use only a build you trust; the reproducible-build guide explains local packaging and signing status. |

If the steps above do not resolve an issue, include the app version, macOS version, architecture, adapter ID, and a redacted error message in a GitHub issue. Do not attach unpublished datasets, API tokens, or private research data.

## Contributing

Contributions are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md), which covers the architecture, development setup, adapter requirements, scientific evidence, and license. Please keep predictions, computations, measurements, and synthetic fixtures clearly distinguished. Do not present synthetic test data as biological evidence.

Report security issues using the private reporting path described in [SECURITY.md](SECURITY.md), rather than a public issue.

## License and third-party materials

SilicoKit's original source is distributed under the [MIT License](LICENSE). Third-party models, model weights, datasets, and services have their own licenses, terms, and access requirements; review those separately before downloading or using them. Notices are collected in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Documentation

- [User Guide](docs/user-guide.md): screens, first-run workflow, examples, and glossary.
- [Scientific Methodology](docs/scientific-methodology.md): metric definitions, baselines, leakage checks, and scientific caveats.
- [Recorded Verification Summary](docs/verification-summary.md): v0.1.0 adapter parity checks and the measured-data comparison with sources and limits.
- [Scientific Models](SCIENTIFIC_MODELS.md): supported model catalog and limitations.
- [CLI, MCP, and Python SDK](docs/cli-and-sdk.md): headless commands, MCP server, remote worker, and SDK.
- [Plugin SDK](docs/plugin-sdk.md): build scientific adapter plugins and author assistant skills.
- [Reproducible Builds](docs/reproducible-builds.md): toolchain, build verification, and app packaging.
- [Threat Model](docs/threat-model.md): security boundaries and threat assumptions.
- [Architecture](ARCHITECTURE.md): application components and data flow.
- [Contributing](CONTRIBUTING.md): development expectations.
- [Security Policy](SECURITY.md): vulnerability reporting.
- [Changelog](CHANGELOG.md): version history.

---

**SilicoKit is a research tool, not a substitute for scientific judgment.**

