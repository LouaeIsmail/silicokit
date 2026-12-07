# Build and Verify SilicoKit on macOS

This is a source-only repository snapshot. It does not include a prebuilt app, installer, CLI binary, or model weights. The desktop packaging script targets macOS on Apple Silicon.

## Prerequisites

- macOS 13 or newer on Apple Silicon (arm64)
- Xcode Command Line Tools
- Rust 1.80 or newer and Cargo
- Node.js 20 or newer with npm
- Astral uv 0.5 or newer on PATH

## Software checks

From the repository root, install frontend dependencies and run the checks relevant to your change:

    cargo test --workspace --locked
    npm ci
    npm run build
    npm run typecheck
    npm run lint
    npm run test
    uv sync --directory workers/python --frozen
    uv run --directory workers/python pytest -v

These are software checks. A passing test suite or model-reference comparison does not establish biological validity or independent review.

## Build a local app and installer

The packaging script builds the desktop frontend, Rust CLI, and Tauri app; stages worker sources and model manifests; and creates an app bundle and DMG under dist/release. It finds the uv executable on PATH and includes that binary as the app's sidecar. It does not download scientific model weights.

    npm ci
    uv --version
    scripts/package-macos-dmg.sh --out-dir ./dist/release

The script creates a local ad-hoc signed app by default. It can use a Developer ID signing identity already installed in the macOS Keychain when APPLE_SIGNING_IDENTITY is set. The script does not submit the app or DMG for Apple notarization. Do not describe a locally built artifact as notarized unless you have completed and verified that separate process.

Generated binaries and installers belong in dist/release and are ignored by Git. They are not part of this repository snapshot.

## Inspect a local build

Before opening a locally generated DMG, verify its generated SHA-256 checksum. First-launch Gatekeeper behavior depends on whether the app has been signed and notarized. If macOS blocks an unsigned local build, review the app and approve it only if you trust the build source.

For a clean-environment check after packaging, launch the app with a minimal environment and a temporary home directory:

    env -i HOME="$(mktemp -d)" PATH="/usr/bin:/bin:/usr/sbin:/sbin" \
      ./dist/release/SilicoKit.app/Contents/MacOS/silicokit-desktop

## Runtime resources

The app bundle includes the compact uv sidecar, Python worker source, adapter manifests, schemas, reference examples, fixtures, license, and third-party notices. Python environments and model files are provisioned separately when the user selects an adapter. Review each model's current license, access gate, download estimate, and memory estimate in Model Library.

## Code signing and notarization

Signing and notarization are distribution steps separate from compiling this source. Keep signing identities and notarization credentials in a secure local environment; never commit them to the repository or place real values in command history. Consult current Apple and Tauri documentation for the signing and notarization workflow. SilicoKit's packaging script does not perform the notarization submission.
