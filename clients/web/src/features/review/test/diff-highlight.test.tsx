// A huge diff shown in full is highlighted once, whole, not again at every chunk it grows
// by (which highlighted every line shown so far each time and re-rendered every chunk).

import type { FileDiff } from "@agentcode/protocol";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { DIFF_CHUNK, DIFF_LINE_LIMIT, DiffView } from "../diff/DiffView";

const calls = vi.hoisted(() => ({ n: 0 }));

vi.mock("lowlight", async (original) => {
  const real = await original<typeof import("lowlight")>();
  return {
    ...real,
    createLowlight: (...args: Parameters<typeof real.createLowlight>) => {
      const lowlight = real.createLowlight(...args);
      const highlight = lowlight.highlight.bind(lowlight);
      lowlight.highlight = (...a: Parameters<typeof highlight>) => {
        calls.n += 1;
        return highlight(...a);
      };
      return lowlight;
    },
  };
});

it("highlights a huge diff once when it is shown in full", async () => {
  const n = 4 * DIFF_CHUNK + 3;
  const body = Array.from({ length: n }, (_, i) => `+let a${i} = 1;`).join("\n");
  const big: FileDiff = {
    path: "huge.ts",
    change: "added",
    added: n,
    removed: 0,
    binary: false,
    unified: `@@ -0,0 +1,${n} @@\n${body}\n`,
  };
  render(<DiffView file={big} />);
  const table = screen.getByRole("table", { name: "Diff of huge.ts" });
  // The first lines are highlighted as they are.
  await waitFor(() => expect(calls.n).toBe(DIFF_LINE_LIMIT - 1));
  calls.n = 0;
  await userEvent.setup().click(screen.getByRole("button", { name: /Show the other/ }));
  const all = table.closest("[data-diff-rows]") as HTMLElement;
  await waitFor(() => expect(all.querySelectorAll("tr").length).toBe(n + 1), {
    timeout: 10_000,
  });
  // The last row is highlighted too, and every line was highlighted once, not per chunk.
  await waitFor(() =>
    expect(all.querySelector("table:last-child tr:last-child span[class^='hljs']")).not.toBeNull(),
  );
  expect(calls.n).toBe(n);
});
