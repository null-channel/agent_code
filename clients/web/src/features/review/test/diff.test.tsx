// The diff viewer: parsing, line numbers, renames, deletions, binary files, very large
// diffs, lazy highlighting, and the diff a recorded scenario carries.

import type { FileDiff } from "@agentcode/protocol";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { loadViews } from "../../../test/fixtures";
import { FileList } from "../changes/FileList";
import { DIFF_CHUNK, DIFF_LINE_LIMIT, DiffView } from "../diff/DiffView";
import { languageOf } from "../diff/language";
import { countLines, parseUnified } from "../diff/parse";
import { HAND_BUILT } from "./helpers";

function file(path: string): FileDiff {
  const f = HAND_BUILT.find((x) => x.path === path);
  if (f === undefined) throw new Error(path);
  return f;
}

describe("parseUnified", () => {
  it("numbers old and new lines from the hunk header and drops the file headers", () => {
    const lines = parseUnified(file("src/lib.rs").unified);
    expect(lines.map((l) => [l.kind, l.old ?? null, l.new ?? null, l.text])).toEqual([
      ["hunk", null, null, "@@ -1,3 +1,4 @@"],
      ["context", 1, 1, "pub fn answer() -> u32 {"],
      ["del", 2, null, "    41"],
      ["add", null, 2, "    42"],
      ["add", null, 3, "    // the answer"],
      ["context", 3, 4, "}"],
    ]);
  });

  it("keeps the no-newline note and counts what it parsed", () => {
    const lines = parseUnified(file("notes.txt").unified);
    expect(lines.at(-1)).toEqual({ kind: "note", text: "No newline at end of file" });
    expect(countLines(lines)).toEqual({ added: 0, removed: 2 });
  });

  it("never throws on text that is not a diff", () => {
    for (const junk of ["", "\n\n", "@@ nonsense @@", "+++", "@@ -1,99 +1 @@\n+x", "\\"]) {
      expect(() => parseUnified(junk)).not.toThrow();
    }
    expect(parseUnified("hello\nworld").map((l) => l.kind)).toEqual(["meta", "meta"]);
  });
});

describe("languageOf", () => {
  it("finds a language from the extension or the name, and nothing for unknown files", () => {
    expect(languageOf("crates/x/src/lib.rs")).toBe("rust");
    expect(languageOf("web/App.tsx")).toBe("typescript");
    expect(languageOf("Makefile")).toBe("makefile");
    expect(languageOf("README")).toBeUndefined();
    expect(languageOf("x.unknownext")).toBeUndefined();
  });
});

describe("DiffView", () => {
  it("shows a modified file with line numbers and highlights it once the highlighter loads", async () => {
    const { container } = render(<DiffView file={file("src/lib.rs")} />);
    const table = screen.getByRole("table", { name: "Diff of src/lib.rs" });
    const rows = within(table).getAllByRole("row");
    expect(rows.map((r) => r.getAttribute("data-line"))).toEqual([
      "hunk",
      "context",
      "del",
      "add",
      "add",
      "context",
    ]);
    // Old number, new number, sign, text.
    const cells = within(rows[3] as HTMLElement).getAllByRole("cell");
    expect(cells.map((c) => c.textContent)).toEqual(["", "2", "+", "    42"]);
    expect(screen.getByText("+2")).toBeTruthy();
    expect(screen.getByText("-1")).toBeTruthy();
    expect(container.querySelector('[data-change="modified"]')?.textContent).toBe("Modified");
    await waitFor(() => expect(container.querySelector('[class*="hljs-"]')).not.toBeNull());
  });

  it("shows a rename with its old path", () => {
    render(<DiffView file={file("src/new_name.rs")} />);
    const region = screen.getByRole("region", { name: "src/new_name.rs" });
    expect(region.textContent).toContain("src/old_name.rs → src/new_name.rs");
    expect(region.querySelector('[data-change="renamed"]')?.textContent).toBe("Renamed");
    // The rename headers are in the header line, not repeated as diff lines.
    expect(region.textContent).not.toContain("rename from");
    const first = within(region).getAllByRole("row")[1] as HTMLElement;
    expect(within(first).getAllByRole("cell")[0]?.textContent).toBe("10");
  });

  it("shows a deletion and a binary file without a text diff", () => {
    render(
      <>
        <DiffView file={file("notes.txt")} />
        <DiffView file={file("logo.png")} />
      </>,
    );
    const deleted = screen.getByRole("region", { name: "notes.txt" });
    expect(deleted.querySelector('[data-change="deleted"]')?.textContent).toBe("Deleted");
    expect(
      within(deleted)
        .getAllByRole("row")
        .filter((r) => r.dataset.line === "del"),
    ).toHaveLength(2);
    const binary = screen.getByRole("region", { name: "logo.png" });
    expect(binary.textContent).toContain("Binary file added: there is no text diff to show.");
    expect(within(binary).queryByRole("table")).toBeNull();
  });

  it("renders a change kind this version does not know neutrally", () => {
    render(<DiffView file={{ ...file("src/lib.rs"), change: "copied" }} />);
    expect(document.querySelector('[data-change="copied"]')?.textContent).toBe("copied");
  });

  it("shortens a very large diff and shows the rest on request", async () => {
    const n = DIFF_LINE_LIMIT + 150;
    const body = Array.from({ length: n }, (_, i) => `+line ${i}`).join("\n");
    const big: FileDiff = {
      path: "big.txt",
      change: "added",
      added: n,
      removed: 0,
      binary: false,
      unified: `@@ -0,0 +1,${n} @@\n${body}\n`,
    };
    render(<DiffView file={big} />);
    const table = screen.getByRole("table", { name: "Diff of big.txt" });
    expect(within(table).getAllByRole("row")).toHaveLength(DIFF_LINE_LIMIT);
    expect(screen.getByText(/Showing 400 of 551 lines/)).toBeTruthy();
    await userEvent.setup().click(screen.getByRole("button", { name: "Show the other 151 lines" }));
    const all = table.closest("[data-diff-rows]") as HTMLElement;
    await waitFor(() => expect(within(all).getAllByRole("row")).toHaveLength(n + 1));
  });

  it("shows a huge diff in full a chunk at a time, never all in one step", async () => {
    const n = 5 * DIFF_CHUNK + 7;
    const body = Array.from({ length: n }, (_, i) => `+line ${i}`).join("\n");
    const big: FileDiff = {
      path: "huge.txt",
      change: "added",
      added: n,
      removed: 0,
      binary: false,
      unified: `@@ -0,0 +1,${n} @@\n${body}\n`,
    };
    render(<DiffView file={big} />);
    const table = screen.getByRole("table", { name: "Diff of huge.txt" });
    const all = table.closest("[data-diff-rows]") as HTMLElement;
    const rows = () => all.querySelectorAll("tr").length;
    // Count each step the list grows by.
    const steps: number[] = [];
    const observer = new MutationObserver(() => {
      if (steps.at(-1) !== rows()) steps.push(rows());
    });
    observer.observe(all, { childList: true, subtree: true });
    await userEvent.setup().click(screen.getByRole("button", { name: /Show the other/ }));
    await waitFor(() => expect(rows()).toBe(n + 1), { timeout: 10_000 });
    observer.disconnect();
    for (let i = 1; i < steps.length; i++) {
      expect((steps[i] ?? 0) - (steps[i - 1] ?? 0)).toBeLessThanOrEqual(DIFF_CHUNK);
    }
    expect(steps.length).toBeGreaterThan(4);
    // A table per chunk, so that adding one never lays out the rows before it again; the
    // line numbers of every chunk get one width, so they line up.
    const tables = all.querySelectorAll("table");
    expect(tables).toHaveLength(6);
    const from = (5 * DIFF_CHUNK + 1).toLocaleString("en-US");
    const to = (n + 1).toLocaleString("en-US");
    expect(tables[5]?.getAttribute("aria-label")).toBe(`Diff of huge.txt, lines ${from} to ${to}`);
    const widths = new Set(
      [...all.querySelectorAll("tr > td:first-child")].map((td) => (td as HTMLElement).style.width),
    );
    expect(widths.size).toBe(1);
  });

  it("renders the diff the recorded tool_diff scenario carries", () => {
    const view = loadViews("tool_diff")[0];
    const items = (view?.final.turns.flatMap((t) => t.items) ?? []) as unknown as {
      kind: string;
      content?: { type: string; path: string; unified: string; added: number; removed: number }[];
    }[];
    const blocks = items.flatMap((i) => (i.content ?? []).filter((c) => c.type === "diff"));
    expect(blocks.length).toBeGreaterThan(0);
    const files: FileDiff[] = blocks.map((b) => ({
      path: b.path,
      change: "modified",
      added: b.added,
      removed: b.removed,
      binary: false,
      unified: b.unified,
    }));
    for (const f of files) {
      // The parser agrees with the recorded counts.
      expect(countLines(parseUnified(f.unified))).toEqual({ added: f.added, removed: f.removed });
    }
    render(<DiffView file={files[0] as FileDiff} />);
    const table = screen.getByRole("table", { name: `Diff of ${files[0]?.path}` });
    expect(table.textContent).toContain("42");
  });
});

describe("FileList", () => {
  it("lists files with their counts and opens each diff in place", async () => {
    const user = userEvent.setup();
    render(<FileList files={HAND_BUILT} label="Changed files" />);
    const list = screen.getByRole("list", { name: "Changed files" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(4);
    expect(screen.getByText(/4 files/).textContent).toContain("changed");
    expect(screen.queryByRole("table")).toBeNull();
    await user.click(screen.getByRole("button", { name: "src/lib.rs: show diff" }));
    expect(screen.getByRole("table", { name: "Diff of src/lib.rs" })).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "src/lib.rs: hide diff" }));
    expect(screen.queryByRole("table")).toBeNull();
  });
});
