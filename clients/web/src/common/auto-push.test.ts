import { describe, expect, it } from "vitest";
import { autoPushDefault, rememberAutoPush } from "./auto-push";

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

describe("the remembered choice of pushing after every turn", () => {
  it("is off until chosen, and follows the last choice", () => {
    const s = memory();
    expect(autoPushDefault(s)).toBe(false);
    rememberAutoPush(s, true);
    expect(autoPushDefault(s)).toBe(true);
    rememberAutoPush(s, false);
    expect(autoPushDefault(s)).toBe(false);
  });

  it("is off without storage", () => {
    expect(autoPushDefault(null)).toBe(false);
    rememberAutoPush(null, true);
  });
});
