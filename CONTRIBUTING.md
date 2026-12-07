# Contributing to SilicoKit

Thanks for considering a contribution. SilicoKit is a research-use computational biology workbench. Contributions should keep data provenance explicit, separate predictions from measurements, preserve user control over network access, and avoid clinical claims.

## Repository map

    apps/desktop/       Tauri desktop shell and React/TypeScript interface
    crates/             Rust core, installer, security, workers, and CLI
    packages/           Shared TypeScript contracts and UI components
    workers/python/     Isolated scientific worker runtime
    adapters/           Built-in scientific adapters and plugin example
    schemas/             JSON Schemas for project, model, workflow, and RPC data
    examples/            Small reference projects
    fixtures/            Licensed metadata and labeled synthetic test data
    tests/               Unit, integration, schema, security, and performance tests
    docs/                User, contributor, scientific, security, and build guides

Start with [ARCHITECTURE.md](ARCHITECTURE.md), [SCIENTIFIC_MODELS.md](SCIENTIFIC_MODELS.md), the [user guide](docs/user-guide.md), and the [scientific methodology](docs/scientific-methodology.md). Adapter authors should also read the [Plugin SDK guide](docs/plugin-sdk.md). Security boundaries are described in [SECURITY.md](SECURITY.md) and the [threat model](docs/threat-model.md).

## Development environment

The desktop application targets macOS on Apple Silicon. The repository uses Rust 1.80 or newer, Node.js 20 or newer with npm, Astral uv 0.5 or newer, and Xcode Command Line Tools for native macOS builds. See [Reproducible Builds](docs/reproducible-builds.md) for setup and build commands.

Before opening a pull request, run the checks relevant to your changes. The build guide lists the workspace, frontend, and Python commands. Do not weaken an assertion to hide an incorrect result; record failures and explain any check that cannot run locally.

## Scientific adapter checklist

- Declare the upstream model, immutable revision, SPDX license, terms or access gate, supported tasks, backends, and known limitations.
- Define input and output schemas, units, normalization assumptions, and data-origin labels.
- Resolve actual download size from the pinned files. Do not bundle multi-gigabyte weights.
- Prefer safetensors and disable arbitrary remote model code. Any pickle exception must be explicit, narrowly scoped, checksum-pinned, and user-approved.
- Use the shared worker interface, cancellation, progress, error reporting, and provenance recording.
- Add benign reference inputs and negative cases. Label synthetic fixtures clearly; never present them as measured biology.
- Compare against an appropriate upstream reference when feasible, state numerical tolerances, and report limits honestly. An implementation parity check is not independent biology review.

## Data and security

Do not commit API keys, Hugging Face tokens, private datasets, local caches, model weights, generated build output, or personal machine paths. Check redistribution rights and add provenance to the data manifest before adding any data. Keep outbound data transfer opt-in and explain which service receives it.

## License

By submitting an original contribution, you agree that it is licensed under the MIT License. Preserve third-party notices and update [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) when dependencies, fonts, models, or datasets change.
