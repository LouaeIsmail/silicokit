import assert from "node:assert/strict";
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { ModelInstallSheet, ScientificModelPicker } from "../../packages/ui/dist/index.js";

// 1. AlphaGenome (unconfigured) — ZERO local stages, ZERO raw enum slugs, ZERO `@ api-v1`!
const agUnconfiguredHtml = renderToStaticMarkup(
  React.createElement(ModelInstallSheet, {
    open: true,
    plan: {
      adapterId: "alphagenome-api",
      displayName: "AlphaGenome (Hosted API)",
      variantId: "hosted-api-v1",
      publisher: "Google DeepMind",
      upstreamRepoId: "",
      upstreamCommitSha: "api-v1",
      executionMode: "hosted_api",
      precision: "mixed",
      backendLabel: "hosted_api",
      licenseSpdx: "LicenseRef-AlphaGenome-NonCommercial-API",
      licenseUrl: "https://deepmind.google/science/alphagenome/",
      licenseGate: "external_api_key",
      usageRestrictions: [
        "non_commercial_research_only",
        "external_api_key_required",
        "no_ml_training_on_outputs",
        "explicit_network_egress_required",
      ],
      installState: "not_installed",
      networkDownloadBytes: 0,
      cachedBytesReused: 0,
      additionalInstalledBytes: 0,
      tempPeakDiskBytes: 0,
      availableDiskBytes: 500_000_000_000,
      runtimeDownloadBytes: null,
      estimatedPeakMemory: null,
      apiConnected: false,
      apiKeyConfigured: false,
    },
    progress: { stage: "ready", bytesDone: 0, bytesTotal: 0 },
    onClose: () => {},
    onStartInstall: () => {},
    onOpenSettings: () => {},
  }),
);

assert.ok(agUnconfiguredHtml.includes("AlphaGenome Hosted API · api-v1"), "Expected formatted hosted API source");
assert.ok(!agUnconfiguredHtml.includes("@ api-v1"), "Must not render blank-prefix `@ api-v1`");
assert.ok(!agUnconfiguredHtml.includes("0 B / 0 B"), "Must not render fake `0 B / 0 B` local progress");
assert.ok(!agUnconfiguredHtml.includes("Download weights"), "Hosted API must never render local weight stages");
assert.ok(!agUnconfiguredHtml.includes("SHA-256 verify"), "Hosted API must never render SHA-256 verify stage");
assert.ok(!agUnconfiguredHtml.includes("non_commercial_research_only"), "Must not leak raw snake_case enum slugs");
assert.ok(!agUnconfiguredHtml.includes("external_api_key_required"), "Must not leak raw snake_case enum slugs");
assert.ok(agUnconfiguredHtml.includes("Non-commercial research only"), "Expected formatted restriction text");
assert.ok(agUnconfiguredHtml.includes("Not configured (add alphagenome_api_key in Settings)"), "Expected real unconfigured Keychain status");
assert.ok(agUnconfiguredHtml.includes("Open Settings"), "Expected Open Settings button");

// 2. ScientificModelPicker: unconfigured AlphaGenome vs configured AlphaGenome (no conflicting badges!)
const pickerHtml = renderToStaticMarkup(
  React.createElement(ScientificModelPicker, {
    models: [
      {
        pickerKind: "scientific_model",
        adapterId: "alphagenome-api",
        displayName: "AlphaGenome (Hosted API)",
        variantId: "hosted-api-v1",
        versionLabel: "api-v1",
        publisher: "Google DeepMind",
        taskId: "genomic_track_prediction",
        taskLabel: "Genomic Tracks",
        executionMode: "hosted_api",
        installState: "not_installed",
        validationStatus: "blocked_gate",
        licenseSpdx: "LicenseRef-AlphaGenome-NonCommercial-API",
        licenseGate: "external_api_key",
        precision: "mixed",
        backendLabel: "hosted_api",
        compatible: true,
      },
      {
        pickerKind: "scientific_model",
        adapterId: "alphagenome-api-connected",
        displayName: "AlphaGenome Configured",
        variantId: "hosted-api-v1",
        versionLabel: "api-v1",
        publisher: "Google DeepMind",
        taskId: "genomic_track_prediction",
        taskLabel: "Genomic Tracks",
        executionMode: "hosted_api",
        installState: "ready",
        validationStatus: "blocked_gate",
        licenseSpdx: "LicenseRef-AlphaGenome-NonCommercial-API",
        licenseGate: "external_api_key",
        precision: "mixed",
        backendLabel: "hosted_api",
        compatible: true,
      },
      {
        pickerKind: "scientific_model",
        adapterId: "cellgemma-e4b",
        displayName: "CellGemma E4B",
        variantId: "official-bf16",
        versionLabel: "6212145",
        publisher: "Google DeepMind",
        taskId: "perturbation_prediction",
        taskLabel: "Perturbation Prediction",
        executionMode: "local_weights",
        installState: "not_installed",
        validationStatus: "smoke_tested",
        licenseSpdx: "Apache-2.0",
        licenseGate: "open",
        precision: "bfloat16",
        backendLabel: "pytorch_mps",
        remainingDownloadBytes: 15_605_677_626,
        compatible: true,
      },
    ],
    onSelectReadyModel: () => {},
    onRequestInstall: () => {},
    onOpenDetails: () => {},
  }),
);

assert.ok(pickerHtml.includes("Not configured"), "Unconfigured hosted API must show Not configured");
assert.ok(pickerHtml.includes(">Connect<"), "Unconfigured hosted API must show Connect");
assert.ok(pickerHtml.includes("Connected"), "Configured hosted API must show Connected");
assert.ok(pickerHtml.includes(">Use<"), "Configured hosted API must show Use (never ✓ Connect!)");
assert.ok(pickerHtml.includes("API key configured"), "Configured hosted API must not show Access gate required");
assert.ok(pickerHtml.includes("flex-direction:column"), "Row layout must stack cleanly to prevent narrow-column overlap");

// 3. ChemBERTa-2 SHA-256-pinned pickle opt-in gate in ModelInstallSheet
const chemSha = "7882205587d3985c07e425632d0e57ba0fc2fc778e3b47aab02aef9b7961407f";
const chemHtml = renderToStaticMarkup(
  React.createElement(ModelInstallSheet, {
    open: true,
    plan: {
      adapterId: "chemberta-mtr",
      displayName: "ChemBERTa-2 (77M MTR)",
      variantId: "official-fp32",
      publisher: "DeepChem",
      upstreamRepoId: "DeepChem/ChemBERTa-77M-MTR",
      upstreamCommitSha: "66b895cab8adebea0cb59a8effa66b2020f204ca",
      executionMode: "local_weights",
      precision: "float32",
      backendLabel: "pytorch_mps",
      licenseSpdx: "MIT",
      licenseUrl: "https://github.com/deepchem/deepchem/blob/master/LICENSE",
      licenseGate: "open",
      usageRestrictions: ["research_only", "non_clinical", "upstream_pytorch_bin_weights_only_load"],
      installState: "not_installed",
      networkDownloadBytes: 14_071_251,
      cachedBytesReused: 0,
      additionalInstalledBytes: 14_071_251,
      tempPeakDiskBytes: 20_000_000,
      availableDiskBytes: 500_000_000_000,
      runtimeDownloadBytes: null,
      estimatedPeakMemory: { minBytes: 180_000_000, maxBytes: 450_000_000, provenance: "estimated" },
      pickleArtifacts: [{ relativePath: "pytorch_model.bin", sha256: chemSha }],
    },
    onClose: () => {},
    onStartInstall: () => {},
  }),
);

assert.ok(chemHtml.includes('data-security-gate="pickle_override"'), "Expected pickle opt-in security gate");
assert.ok(chemHtml.includes("pytorch_model.bin"), "Expected pickle filename");
assert.ok(chemHtml.includes(chemSha), "Expected full pinned SHA-256 digest");
assert.ok(chemHtml.includes("disabled=\"\""), "Install CTA must stay disabled until pickle opt-in is checked");

console.log("ALL UI PICKER & INSTALL SHEET ASSERTIONS PASSED (AlphaGenome, ChemBERTa pickle opt-in, ScientificModelPicker responsive layout)");
