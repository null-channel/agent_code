import { describe, expect, it } from "vitest";
import { packageName } from "./index.js";

describe("skeleton", () => {
  it("exports its package name", () => {
    expect(packageName).toBe("@agentcode/driver-claude");
  });
});
