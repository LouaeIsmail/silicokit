import { describe, expect, it } from "vitest";
import { formatInstallActionLabel, type ModelInstallQuote } from "./index.js";

const sampleQuote: ModelInstallQuote = {
  model_name: "CellGemma E4B",
  upstream_revision: "pinned-sha",
  is_api_only: false,
  size_verified: true,
  total_download_bytes: 15_600_000_000,
  cached_bytes: 0,
  runtime_dependency_bytes: 1_200_000_000,
  installed_footprint_bytes: 16_800_000_000,
  temporary_peak_bytes: 17_000_000_000,
  available_disk_bytes: 200_000_000_000,
  estimated_peak_memory_min_bytes: null,
  estimated_peak_memory_max_bytes: null,
  gated_access_required: true,
  license: "Gemma Terms of Use",
};

describe("formatInstallActionLabel", () => {
  it("formats resolved decimal GB download action", () => {
    expect(formatInstallActionLabel(sampleQuote)).toBe("Install CellGemma E4B · 15.6 GB");
  });

  it("formats partial resume action excluding cached bytes", () => {
    expect(
      formatInstallActionLabel({
        ...sampleQuote,
        cached_bytes: 5_000_000_000,
      }),
    ).toBe("Resume · 10.6 GB remaining");
  });

  it("returns Calculate download size when unverified", () => {
    expect(
      formatInstallActionLabel({
        ...sampleQuote,
        size_verified: false,
      }),
    ).toBe("Calculate download size");
  });

  it("returns Connect for API-only models", () => {
    expect(
      formatInstallActionLabel({
        ...sampleQuote,
        is_api_only: true,
        total_download_bytes: null,
      }),
    ).toBe("Connect");
  });
});
