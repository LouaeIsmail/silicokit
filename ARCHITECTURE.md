# SilicoKit Architecture

SilicoKit combines a native macOS workbench, a headless CLI, and isolated Python scientific workers around shared Rust contracts. This overview describes the source layout and main data flow; it is not scientific validation or a security certification.

## Components

| Area | Responsibility |
|---|---|
| apps/desktop | Tauri desktop shell and React/TypeScript interface. |
| crates/core | Project and run records, storage, validation rules, evaluation workflows, assertions, bundles, and citations. |
| crates/installer | Hardware preflight, model revision resolution, downloads, checksums, and isolated runtime setup. |
| crates/workers | Worker process lifecycle, compute queue, assistant/provider integrations, MCP, notebooks, terminal, and remote-worker protocol. |
| crates/security | Secret handling, path checks, archive extraction rules, network policy, and approval enforcement. |
| crates/cli | Headless commands using the same Rust engine as the desktop app. |
| workers/python | Scientific adapter runtime, data loading, model execution, metrics, and Python SDK. |
| packages/contracts and packages/ui | Shared TypeScript schemas, validators, and interface components. |
| adapters | Built-in scientific model integrations and a plugin example. |
| schemas, examples, fixtures, and tests | Data contracts, reference projects, small licensed or synthetic examples, and automated checks. |

## Run and data flow

A user selects a scientific adapter, input data, parameters, and a compute target separately. The desktop or CLI sends a typed request to the Rust engine. The engine validates project scope and adapter requirements before starting a worker. Python workers report progress and results through the framed worker protocol; large outputs are referenced as files rather than embedded in UI messages.

Projects keep versioned metadata for datasets, runs, artifacts, metrics, workflow revisions, assertions, and citations. Scientific outputs include provenance such as input revisions, adapter/model revision, parameters, backend, and data origin. The database supports indexing and recovery alongside project records and content-addressed artifacts.

## Model installation and execution

Adapter manifests describe upstream revision, license or access gate, tasks, files, inputs, outputs, backend requirements, and limitations. Model files are resolved for the selected revision and checked before an adapter is marked ready. Model weights are downloaded only when the user chooses an install action; the repository does not include those weights.

Model, compute-target, and optional assistant choices use separate interfaces. The application does not silently substitute a model or backend. Hosted APIs and remote workers are distinct from local inference and can transfer data outside the device when selected.

## Evaluation and evidence

Evaluation records align predicted results with measured data and compare against declared baselines. The workflow records splits, units, denominators, missingness, and caveats. Synthetic fixtures remain labeled and are not biological evidence. Assertion results describe whether a computational criterion was met within its declared inputs and tolerance; they do not prove a biological claim.

Changes to upstream inputs can mark dependent evidence stale while retaining prior records. A threshold-only assertion edit can be evaluated against existing metrics without repeating inference.

## Security boundaries

Rust is responsible for filesystem boundaries, network policy, archive handling, and permission checks. Python workers, plugins, MCP servers, and assistant proposals are treated as untrusted inputs. Credential use and external actions are intended to be explicit. See [SECURITY.md](SECURITY.md) and the [threat model](docs/threat-model.md) for the detailed boundaries.

## Extension points and related guides

Scientific adapters extend the worker runtime through versioned manifests and isolated Python environments. Markdown skills provide optional context to reasoning sessions; they do not grant permissions. MCP and remote workers use explicit scopes and project boundaries.

- [Scientific model catalog and limitations](SCIENTIFIC_MODELS.md)
- [User guide](docs/user-guide.md)
- [Scientific methodology](docs/scientific-methodology.md)
- [Plugin SDK](docs/plugin-sdk.md)
- [CLI and SDK reference](docs/cli-and-sdk.md)
- [Reproducible builds](docs/reproducible-builds.md)
