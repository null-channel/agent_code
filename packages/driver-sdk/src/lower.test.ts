import { describe, expect, it } from "vitest";
import { lowerInput } from "./lower.js";

describe("lowerInput", () => {
  // Same input and expected text as the Rust test `lowers_every_block_kind` in
  // crates/ac-driver-api/src/lower.rs, so both renderings stay in step.
  it("matches the Rust default rendering", () => {
    const out = lowerInput([
      { type: "text", text: "Fix this." },
      { type: "file", path: "src/lib.rs" },
      { type: "file", path: "src/main.rs", range: { start_line: 10, end_line: 20 } },
      {
        type: "selection",
        path: "a.md",
        range: { start_line: 3, end_line: 3 },
        text: "use ```code```\n",
      },
      { type: "image", media_type: "image/png", data: "AAAA" },
      {
        type: "diagnostics",
        path: "src/main.rs",
        entries: [{ line: 3, severity: "error", message: "expected `;`", source: "rustc" }],
      },
    ]);
    expect(out.text).toBe(
      "Fix this.\n\nFile: src/lib.rs\n\nFile: src/main.rs (lines 10-20)\n\n" +
        "Selection from a.md (line 3):\n````\nuse ```code```\n````\n\n" +
        "Diagnostics for src/main.rs:\n- line 3, error: expected `;` (rustc)",
    );
    expect(out.images).toEqual([{ mediaType: "image/png", data: "AAAA" }]);
    expect(out.skipped).toEqual([]);
  });

  it("skips images without data and unknown blocks", () => {
    const out = lowerInput([
      { type: "image", media_type: "image/png", size: 3 },
      { type: "video", url: "x" } as never,
    ]);
    expect(out.images).toEqual([]);
    expect(out.skipped).toEqual(["image", "video"]);
  });
});
