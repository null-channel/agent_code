// Every vector in crates/ac-usage/format-vectors.json, shared with the Rust and Lua
// formatters.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { Billing, Cost, Usage } from "@agentcode/protocol";
import { describe, expect, it } from "vitest";
import {
  COST_LABELS,
  DASH,
  formatCompact,
  formatCost,
  formatCount,
  formatDuration,
  formatMoney,
  formatPercent,
  formatUsage,
  USAGE_LABELS,
  usageRows,
} from "./format.js";

interface Case<I, O> {
  in: I;
  out: O;
  name?: string;
}

interface Vectors {
  version: number;
  dash: string;
  labels: Record<string, string>;
  cost_labels: Record<string, string>;
  count: Case<number, string>[];
  compact: Case<number, string>[];
  money: Case<number, string>[];
  percent: Case<{ used: number; size: number }, string>[];
  duration: Case<number, string>[];
  cost: Case<
    { cost: Cost | null; billing: Billing | null },
    { amount: string; label: string; text: string }
  >[];
  usage: Case<{ usage: Usage; turns: number | null }, Record<string, string>>[];
}

const file = join(
  dirname(fileURLToPath(import.meta.url)),
  "../../../../crates/ac-usage/format-vectors.json",
);
const v = JSON.parse(readFileSync(file, "utf8")) as Vectors;

describe("usage formatting vectors", () => {
  it("has the format this test reads", () => {
    expect(v.version).toBe(1);
    expect(DASH).toBe(v.dash);
    expect(USAGE_LABELS).toEqual(v.labels);
    expect(COST_LABELS).toEqual(v.cost_labels);
  });

  const simple: [keyof Vectors, (n: never) => string][] = [
    ["count", formatCount as (n: never) => string],
    ["compact", formatCompact as (n: never) => string],
    ["money", formatMoney as (n: never) => string],
    ["duration", formatDuration as (n: never) => string],
  ];
  for (const [name, f] of simple) {
    it(`formats ${name}`, () => {
      const cases = v[name] as Case<never, string>[];
      expect(cases.length).toBeGreaterThan(0);
      for (const c of cases) expect(f(c.in), `${name}(${JSON.stringify(c.in)})`).toBe(c.out);
    });
  }

  it("formats percent", () => {
    for (const c of v.percent) expect(formatPercent(c.in.used, c.in.size)).toBe(c.out);
  });

  it("formats cost", () => {
    for (const c of v.cost) expect(formatCost(c.in.cost, c.in.billing), c.name).toEqual(c.out);
  });

  it("formats whole usage records", () => {
    for (const c of v.usage) {
      const view = formatUsage(c.in.usage, c.in.turns);
      expect(view, c.name).toEqual(c.out);
      expect(usageRows(view).map(([label]) => label)).toEqual(Object.values(v.labels));
    }
  });
});
