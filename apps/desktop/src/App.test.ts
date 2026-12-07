import { describe, expect, it } from "vitest";
import { SCHEMA_VERSION } from "@silicokit/contracts";

describe("desktop workspace contracts integration", () => {
  it("resolves canonical schema version", () => {
    expect(SCHEMA_VERSION).toBe(1);
  });
});
