# Security Policy

SilicoKit is designed to run locally and to make data transfer, credentials, plugins, and agent actions visible to the researcher. This policy describes the project’s intended boundaries; it is not a security certification or a substitute for independent review.

## Supported versions

| Version | Status |
|---|---|
| 0.1.x source snapshot | Under active development |

## Reporting a vulnerability

Please do not post vulnerability details in a public issue. Use GitHub’s private vulnerability reporting feature for this repository when it is available. If private reporting is unavailable, contact the maintainer through the GitHub profile without including exploit details in a public discussion.

Include the affected component, the commit or version, operating system and architecture, and enough private reproduction information for triage. Avoid attaching unpublished biological data, credentials, or unrelated personal information.

## Security design notes

The implementation uses Rust permission checks for project paths, network policy, archive extraction, and approved tool actions. Credentials are intended to stay in the macOS Keychain or explicit session-only memory. Model loading defaults to safetensors and disallows arbitrary remote code. Offline Mode is intended to block non-loopback network access. See the [threat model](docs/threat-model.md) for details.

These are design and implementation claims, not results of an independent security audit. Please report gaps privately.

## Research scope

SilicoKit is for benign, non-clinical research and education. It must not be used to design or optimize biological hazards. Scientific limitations should be discussed with clear evidence and without sharing restricted or unpublished datasets.
