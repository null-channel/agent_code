import { describe, expect, it } from "vitest";
import { createRepoDefault, rememberCreateRepo } from "./create-repo";

function memory(): Storage {
  const m = new Map<string, string>();
  return {
    get length() {
      return m.size;
    },
    clear: () => m.clear(),
    getItem: (k) => m.get(k) ?? null,
    key: (i) => Array.from(m.keys())[i] ?? null,
    removeItem: (k) => {
      m.delete(k);
    },
    setItem: (k, v) => {
      m.set(k, v);
    },
  };
}

describe("the remembered choice of creating a GitHub repository", () => {
  it("is off until chosen, and follows the last choice", () => {
    const s = memory();
    expect(createRepoDefault(s)).toBe(false);
    rememberCreateRepo(s, true);
    expect(createRepoDefault(s)).toBe(true);
    rememberCreateRepo(s, false);
    expect(createRepoDefault(s)).toBe(false);
  });

  it("is off without storage", () => {
    expect(createRepoDefault(null)).toBe(false);
    rememberCreateRepo(null, true);
  });
});
